use seda_cad::{add_board_text, add_track, add_via, move_footprint, set_outline_rect, sync_board};
use seda_core::{LabelKind, NetLabel, Point2, Project, SchSymbol, Side};
use seda_export::{
    board_mesh3d_binary, board_png_2d, board_png_3d, board_png_3d_with_base, board_step,
    board_step_with_options, bom_to_xlsx, mesh_to_ascii_stl, parse_step_mesh, placement_pdf,
    pos_to_csv, schematic_pdf, StepOptions,
};
use seda_library::Library;
use seda_bom::{build_bom, BomOptions};
use seda_schematic::{find_pin_position, render_schematic_svg};

fn fixture() -> (Library, Project) {
    let lib = Library::builtin();
    let mut project = Project::new("exportfix");
    set_outline_rect(&mut project, 0.0, 0.0, 60.0, 40.0).unwrap();
    for (part, reference, x, y) in [("R_0603", "R1", 50.0, 50.0), ("C_0603", "C1", 70.0, 50.0)] {
        let p = lib.get(part).unwrap();
        project.schematic.symbols.push(SchSymbol {
            id: format!("sym-{reference}"),
            part_id: p.id.clone(),
            reference: reference.into(),
            value: "10k".into(),
            footprint_id: p.default_footprint().map(|f| f.id.clone()).unwrap_or_default(),
            x,
            y,
            rotation: 0.0,
            unit: 1,
            dnp: false,
            locked: false,
        });
    }
    for (pin, name) in [("R1.2", "N1"), ("C1.2", "N1")] {
        let p = find_pin_position(&project, &lib, pin).unwrap();
        let n = project.schematic.labels.len();
        project.schematic.labels.push(NetLabel {
            id: format!("l-{n}"),
            name: name.into(),
            x: p.x,
            y: p.y,
            rotation: 0.0,
            kind: LabelKind::Local,
        });
    }
    for pin in ["R1.1", "C1.1"] {
        let p = find_pin_position(&project, &lib, pin).unwrap();
        project.schematic.no_connects.push(p);
    }
    sync_board(&mut project, &lib);
    move_footprint(&mut project, "R1", Some(10.0), Some(10.0), Some(0.0), None, None).unwrap();
    move_footprint(&mut project, "C1", Some(25.0), Some(10.0), Some(0.0), None, None).unwrap();
    add_track(
        &mut project,
        "N1",
        "F.Cu",
        Some(0.25),
        vec![Point2::new(10.8, 10.0), Point2::new(24.2, 10.0)],
    )
    .unwrap();
    add_via(&mut project, "N1", 17.5, 10.0, Some(0.8), Some(0.4)).unwrap();
    (lib, project)
}

fn assert_valid_pdf(bytes: &[u8], expect_pages: usize) {
    let text = String::from_utf8_lossy(bytes);
    assert!(text.starts_with("%PDF-1.4"));
    assert!(text.contains("/MediaBox [0 0 841.8898 595.2756]"), "A4 landscape MediaBox missing");
    assert!(text.contains(&format!("/Count {expect_pages}")), "page count mismatch: {text:.400}");
    assert!(text.trim_end().ends_with("%%EOF"));
    let startxref_pos = text.rfind("startxref").unwrap();
    let offset: usize = text[startxref_pos + 9..]
        .trim_start()
        .lines()
        .next()
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(bytes[offset..].starts_with(b"xref"), "startxref offset does not point at xref");
    assert!(text.contains(&format!("/Size {}", expect_pages * 2 + 6)));
}

#[test]
fn schematic_pdf_is_a4_landscape_with_xref() {
    let (lib, project) = fixture();
    let pdf = schematic_pdf(&project, &lib).unwrap();
    assert_valid_pdf(&pdf, 1);
    let text = String::from_utf8_lossy(&pdf);
    assert!(text.contains("Schematic"));
    assert!(text.contains("A4 Landscape"));
    assert!(text.contains("R1"));
}

#[test]
fn schematic_svg_and_pdf_improve_pin_and_label_legibility() {
    let (lib, mut project) = fixture();
    // Add a part with named pins so pin-name placement/size is exercised too.
    let mcu = lib.get("STM32F103C8T6").expect("builtin STM32F103C8T6");
    project.schematic.symbols.push(SchSymbol {
        id: "sym-U9".into(),
        part_id: mcu.id.clone(),
        reference: "U9".into(),
        value: "STM32F103C8T6".into(),
        footprint_id: mcu.default_footprint().map(|f| f.id.clone()).unwrap_or_default(),
        x: 90.0,
        y: 50.0,
        rotation: 0.0,
        unit: 1,
        dnp: false,
        locked: false,
    });
    project.schematic.wires.push(seda_core::SchWire {
        id: "w-test".into(),
        points: vec![Point2::new(30.0, 60.0), Point2::new(45.0, 60.0)],
    });
    let svg = render_schematic_svg(&project, &lib);
    assert!(svg.contains("paint-order=\"stroke\""), "text halo missing");
    assert!(svg.contains("font-size=\"1.15\""), "pin number size missing");
    assert!(svg.contains("font-size=\"1.05\""), "pin name size missing");
    assert!(svg.contains("dominant-baseline=\"middle\""));
    assert!(svg.contains("[L] N1"), "label marker missing from SVG");
    assert!(svg.contains("rx=\"0.32\""), "label pill missing from SVG");
    assert!(svg.contains("stroke-width=\"0.42\""), "wire stroke width not upgraded");
    let pdf = schematic_pdf(&project, &lib).unwrap();
    assert_valid_pdf(&pdf, 1);
    let text = String::from_utf8_lossy(&pdf);
    assert!(text.contains("[L] N1"), "label marker missing from PDF");
}

#[test]
fn placement_pdf_has_drawing_and_table_page() {
    let (lib, project) = fixture();
    let pdf = placement_pdf(&project, &lib).unwrap();
    assert_valid_pdf(&pdf, 2);
    let text = String::from_utf8_lossy(&pdf);
    assert!(text.contains("Component Placement Drawing"));
    assert!(text.contains("Placement coordinates"));
    assert!(text.contains("Reference"));
}

#[test]
fn unicode_pdf_embeds_truetype_font_and_maps_text() {
    if !seda_export::font::unicode_font_available() {
        return; // No system Unicode TTF on this machine: ASCII fallback only.
    }
    let (lib, mut project) = fixture();
    project.name = "\u{B4DC}\u{B860}FC".into();
    project.schematic.symbols[0].value = "10k\u{3A9}".into();
    let pdf = schematic_pdf(&project, &lib).unwrap();
    let text = String::from_utf8_lossy(&pdf);
    assert!(text.starts_with("%PDF-1.4"));
    assert!(text.contains("/Subtype /Type0"), "Type0 font missing");
    assert!(text.contains("/Encoding /Identity-H"), "Identity-H missing");
    assert!(text.contains("/FontFile2"), "embedded font file missing");
    assert!(text.contains("/ToUnicode"), "ToUnicode CMap missing");
    assert!(text.contains("/Filter /FlateDecode"), "font stream not deflated");
    assert!(text.contains("/Title <FEFF"), "non-ASCII title not UTF-16BE");
    // ASCII-only PDF stays small and does not embed a font.
    let (lib2, project2) = fixture();
    let pdf2 = schematic_pdf(&project2, &lib2).unwrap();
    let text2 = String::from_utf8_lossy(&pdf2);
    assert!(!text2.contains("/FontFile2"));
    assert!(!text2.contains("/Type0"));
    assert!(text2.contains("/Size 8"));
    // Placement drawing + table also embeds when values/name are non-ASCII.
    let pdf3 = placement_pdf(&project, &lib).unwrap();
    let text3 = String::from_utf8_lossy(&pdf3);
    assert!(text3.contains("/FontFile2") && text3.contains("/Count 2"));
}

#[test]
fn bom_xlsx_is_a_stored_zip_with_bom_and_issue_sheets() {
    let (lib, project) = fixture();
    let report = build_bom(&project, &lib, &BomOptions::default());
    let xlsx = bom_to_xlsx(&report).unwrap();
    assert!(xlsx.starts_with(b"PK\x03\x04"));
    assert_eq!(&xlsx[xlsx.len() - 22..xlsx.len() - 18], b"PK\x05\x06");
    let hay = String::from_utf8_lossy(&xlsx);
    assert!(hay.contains("[Content_Types].xml"));
    assert!(hay.contains("xl/workbook.xml"));
    assert!(hay.contains("xl/worksheets/sheet1.xml"));
    assert!(hay.contains("xl/worksheets/sheet2.xml"));
    assert!(hay.contains("xl/styles.xml"));
    assert!(hay.contains("<sheet name=\"BOM\""));
    assert!(hay.contains("RC0603FR-0710KL"));
    assert!(hay.contains("References"));
    assert!(hay.contains("unverified_sourcing"));
}

#[test]
fn pcb_png_2d_and_3d_are_valid_png_files() {
    let (lib, project) = fixture();
    let png2 = board_png_2d(&project, &lib, 320, 240).unwrap();
    assert_eq!(&png2[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(u32::from_be_bytes(png2[16..20].try_into().unwrap()), 320);
    assert_eq!(u32::from_be_bytes(png2[20..24].try_into().unwrap()), 240);
    assert!(png2.len() > 500);
    let png3 = board_png_3d(&project, &lib, 320, 240).unwrap();
    assert_eq!(&png3[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(u32::from_be_bytes(png3[16..20].try_into().unwrap()), 320);
    assert_eq!(u32::from_be_bytes(png3[20..24].try_into().unwrap()), 240);
    assert!(png3.len() > 1000);
    assert_ne!(png2, png3);
}

#[test]
fn pos_csv_detailed_and_jlc_formats() {
    let (lib, mut project) = fixture();
    let detailed = pos_to_csv(&project, &lib, false, false);
    assert!(detailed.starts_with("Designator,Mid X,Mid Y,Layer,Rotation,Value,Package,Footprint,MPN,LCSC,DNP"));
    assert!(detailed.contains("C1,25.000,10.000,Top,0.0,10k,0603,C0603,"));
    assert!(detailed.contains("R1,10.000,10.000,Top,0.0,10k,0603,R0603,"));
    assert_eq!(detailed.lines().count(), 3);
    let jlc = pos_to_csv(&project, &lib, true, false);
    assert!(jlc.starts_with("Designator,Mid X,Mid Y,Layer,Rotation\n"));
    assert!(jlc.contains("R1,10.000,10.000,Top,0.0"));
    // DNP part is omitted from JLC CPL.
    if let Some(sym) = project.schematic.symbols.iter_mut().find(|s| s.reference == "R1") {
        sym.dnp = true;
    }
    let jlc2 = pos_to_csv(&project, &lib, true, false);
    assert_eq!(jlc2.lines().count(), 2);
    assert!(!jlc2.contains("R1"));
    // SMD-only filter keeps both fixture parts (both SMD).
    assert_eq!(pos_to_csv(&project, &lib, true, true).lines().count(), 2);
}

#[test]
fn non_rectangular_outline_renders_in_3d_preview() {
    let (lib, mut project) = fixture();
    // Concave L-shaped board outline + a cutout; ear clipping must produce a valid render.
    project.board.outline = vec![
        Point2::new(0.0, 0.0),
        Point2::new(40.0, 0.0),
        Point2::new(40.0, 15.0),
        Point2::new(20.0, 15.0),
        Point2::new(20.0, 35.0),
        Point2::new(0.0, 35.0),
    ];
    project.board.cutouts = vec![vec![
        Point2::new(4.0, 4.0),
        Point2::new(10.0, 4.0),
        Point2::new(10.0, 10.0),
        Point2::new(4.0, 10.0),
    ]];
    let png = board_png_3d(&project, &lib, 320, 240).unwrap();
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    assert!(png.len() > 1000);
}

#[test]
fn external_stl_and_obj_models_render_in_3d_preview() {
    let (lib, mut project) = fixture();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("seda-models-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // ASCII STL unit cube at the footprint origin
    std::fs::write(
        dir.join("cube.stl"),
        "solid cube\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 2 0 0\nvertex 2 2 0\nendloop\nendfacet\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 2 2 0\nvertex 0 2 1\nendloop\nendfacet\nendsolid cube\n",
    )
    .unwrap();
    // OBJ tetrahedron
    std::fs::write(
        dir.join("tetra.obj"),
        "v 0 0 0\nv 2 0 0\nv 0 2 0\nv 0 0 2\nf 1 2 3\nf 1 4 2\nf 2 4 3\nf 3 4 1\n",
    )
    .unwrap();
    project.board.footprints[0].model = Some("cube.stl".into());
    project.board.footprints[0].model_scale = Some(1.0);
    project.board.footprints[1].model = Some("tetra.obj".into());
    let png = board_png_3d_with_base(&project, &lib, Some(&dir), 320, 240).unwrap();
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(u32::from_be_bytes(png[16..20].try_into().unwrap()), 320);
    assert!(png.len() > 1000);
    let _ = std::fs::remove_dir_all(&dir);
}


// ---------------------------------------------------------------------------
// STEP export
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct StepSolidInfo {
    name: String,
    faces: usize,
    edges: usize,
    verts: usize,
    bad_edges: usize,
    bbox: [f64; 6],
}

fn step_refs(s: &str) -> Vec<usize> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'#' {
            let mut j = i + 1;
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            if j > i + 1 {
                if let Ok(v) = s[i + 1..j].parse::<usize>() {
                    out.push(v);
                }
            }
            i = j;
        } else {
            i += 1;
        }
    }
    out
}

fn step_paren_refs(body: &str) -> Vec<usize> {
    let Some(i) = body.find("'',(") else {
        return Vec::new();
    };
    let rest = &body[i + 4..];
    let end = rest.find(')').unwrap_or(rest.len());
    step_refs(&rest[..end])
}

fn step_point_xyz(body: &str) -> Option<[f64; 3]> {
    let i = body.find("',(")? + 3;
    let rest = &body[i..];
    let end = rest.find(')')?;
    let nums: Vec<f64> = rest[..end]
        .split(',')
        .filter_map(|t| t.trim().parse::<f64>().ok())
        .collect();
    if nums.len() == 3 {
        Some([nums[0], nums[1], nums[2]])
    } else {
        None
    }
}

/// Parse the STEP DATA section, check every `#id` reference resolves, and verify
/// that every `MANIFOLD_SOLID_BREP` closed shell uses each undirected edge
/// exactly twice in opposite directions (closed, consistently oriented).
fn validate_step(text: &str) -> (usize, Vec<StepSolidInfo>, Vec<usize>) {
    let data = text
        .split("DATA;\n")
        .nth(1)
        .expect("DATA section")
        .split("\nENDSEC;")
        .next()
        .expect("DATA end");
    let mut ents: std::collections::BTreeMap<usize, String> = std::collections::BTreeMap::new();
    for line in data.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix('#') else { continue };
        let Some((id, body)) = rest.split_once(" = ") else { continue };
        let id: usize = id.parse().expect("entity id");
        let body = body.strip_suffix(';').expect("entity terminator");
        assert!(ents.insert(id, body.to_string()).is_none(), "duplicate entity #{id}");
    }
    let mut missing: Vec<usize> = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for body in ents.values() {
        for r in step_refs(body) {
            if !ents.contains_key(&r) && seen.insert(r) {
                missing.push(r);
            }
        }
    }
    let mut verts: std::collections::BTreeMap<usize, [f64; 3]> = std::collections::BTreeMap::new();
    let mut edges: std::collections::BTreeMap<usize, (usize, usize)> = std::collections::BTreeMap::new();
    for (id, body) in &ents {
        if body.starts_with("VERTEX_POINT(") {
            let p = step_refs(body)[0];
            verts.insert(*id, step_point_xyz(&ents[&p]).expect("vertex point"));
        } else if body.starts_with("EDGE_CURVE(") {
            let r = step_refs(body);
            edges.insert(*id, (r[0], r[1]));
        }
    }
    let mut solids: Vec<StepSolidInfo> = Vec::new();
    for (_, body) in &ents {
        if !body.starts_with("MANIFOLD_SOLID_BREP(") {
            continue;
        }
        let name = body.split('\'').nth(1).unwrap_or("").to_string();
        let shell = step_refs(body)[0];
        let flist = step_refs(&ents[&shell]);
        let mut use_count: std::collections::BTreeMap<(usize, usize), usize> = std::collections::BTreeMap::new();
        let mut dir_count: std::collections::BTreeMap<(usize, usize), i32> = std::collections::BTreeMap::new();
        let mut shell_edges: std::collections::BTreeSet<usize> = std::collections::BTreeSet::new();
        for f in &flist {
            let fb = &ents[f];
            assert!(fb.starts_with("ADVANCED_FACE("), "unexpected face entity: {fb}");
            for b in step_paren_refs(fb) {
                let lp = step_refs(&ents[&b])[0];
                for oe in step_refs(&ents[&lp]) {
                    let ob = &ents[&oe];
                    assert!(ob.starts_with("ORIENTED_EDGE("), "unexpected loop member: {ob}");
                    let ec = step_refs(ob)[0];
                    let forward = ob.ends_with(".T.)");
                    let (v1, v2) = edges[&ec];
                    let (a, b) = if forward { (v1, v2) } else { (v2, v1) };
                    let key = (a.min(b), a.max(b));
                    *use_count.entry(key).or_insert(0) += 1;
                    // Closed edges (full circles, start vertex == end vertex) carry no
                    // vertex-pair direction; open edges must be used in opposite directions.
                    if v1 != v2 {
                        *dir_count.entry(key).or_insert(0) += if a < b { 1 } else { -1 };
                    }
                    shell_edges.insert(ec);
                }
            }
        }
        let bad_edges = use_count
            .iter()
            .filter(|(k, c)| {
                **c != 2 || (dir_count.contains_key(k) && dir_count.get(k).copied().unwrap_or(0) != 0)
            })
            .count();
        let mut vs = std::collections::BTreeSet::new();
        for ec in &shell_edges {
            let (a, b) = edges[ec];
            vs.insert(a);
            vs.insert(b);
        }
        let mut bb = [
            f64::INFINITY,
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ];
        for v in &vs {
            let p = verts[v];
            for k in 0..3 {
                bb[k] = bb[k].min(p[k]);
                bb[k + 3] = bb[k + 3].max(p[k]);
            }
        }
        solids.push(StepSolidInfo {
            name,
            faces: flist.len(),
            edges: shell_edges.len(),
            verts: vs.len(),
            bad_edges,
            bbox: bb,
        });
    }
    (ents.len(), solids, missing)
}

fn approx(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-4
}

#[test]
fn step_export_board_and_components_is_closed_brep_with_colors() {
    let (lib, project) = fixture();
    let out = board_step(&project, &lib, None, false);
    assert!(out.step.starts_with("ISO-10303-21;\nHEADER;"), "{}", &out.step[..80.min(out.step.len())]);
    assert!(out.step.contains("FILE_SCHEMA(('AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'));"));
    assert!(out.step.contains("SI_UNIT(.MILLI.,.METRE.)"));
    assert!(out.step.contains("ADVANCED_BREP_SHAPE_REPRESENTATION"));
    assert!(out.step.contains("MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION"));
    assert!(out.step.trim_end().ends_with("END-ISO-10303-21;"));
    assert!(out.warnings.is_empty(), "{:?}", out.warnings);
    assert_eq!(out.solids, out.components + 1);
    // R1 and C1 are chip bodies (body + 2 metallic end caps = 3 solids each).
    assert_eq!(out.solids, 1 + 6, "solids: {}", out.solids);
    assert_eq!(out.components, 6);
    let (entity_count, solids, missing) = validate_step(&out.step);
    assert!(missing.is_empty(), "unresolved refs: {missing:?}");
    assert!(entity_count > 500);
    assert_eq!(solids.len(), out.solids);
    assert!(out.step.matches("STYLED_ITEM('color'").count() == out.solids);
    assert_eq!(out.step.matches("COLOUR_RGB(").count(), out.solids);
    let board = solids.iter().find(|s| s.name == "PCB").expect("PCB solid");
    assert_eq!(board.bad_edges, 0);
    assert_eq!(board.faces, 6, "top, bottom and 4 side walls");
    assert_eq!(board.edges, 12, "cuboid edge count");
    assert_eq!(board.verts, 8);
    assert!(approx(board.bbox[0], 0.0) && approx(board.bbox[1], 0.0));
    assert!(approx(board.bbox[3], 60.0) && approx(board.bbox[4], 40.0));
    assert!(approx(board.bbox[2], -1.6) && approx(board.bbox[5], 0.0));
    for s in solids.iter().filter(|s| s.name != "PCB") {
        assert_eq!(s.bad_edges, 0, "solid {} not closed", s.name);
        assert!(s.bbox[2] >= -1e-6, "component {} below board top: {}", s.name, s.bbox[2]);
        assert!(s.bbox[5] > 0.0, "component {} has no height", s.name);
    }
    // Component solids are stored in footprint-local coordinates; the assembly
    // places them with NEXT_ASSEMBLY_USAGE_OCCURRENCE + ITEM_DEFINED_TRANSFORMATION.
    let r1 = solids.iter().find(|s| s.name == "R1").expect("R1 body");
    assert!(approx(r1.bbox[0], -0.8) && approx(r1.bbox[3], 0.8), "local x {:?}", r1.bbox);
    assert!(approx(r1.bbox[1], -0.4) && approx(r1.bbox[4], 0.4), "local y {:?}", r1.bbox);
    assert!(approx(r1.bbox[2], 0.0) && approx(r1.bbox[5], 0.45));
    // Assembly hierarchy entities.
    assert!(out.step.contains("NEXT_ASSEMBLY_USAGE_OCCURRENCE("));
    assert!(out.step.contains("CONTEXT_DEPENDENT_SHAPE_REPRESENTATION("));
    assert!(out.step.contains("ITEM_DEFINED_TRANSFORMATION("));
    assert!(out.step.contains(" = SHAPE_REPRESENTATION("));
    // Root assembly + PCB + R1 + C1 products.
    assert_eq!(out.step.matches(" = PRODUCT(").count(), 4);
    assert_eq!(out.step.matches("SHAPE_DEFINITION_REPRESENTATION(").count(), 4);
    assert_eq!(out.step.matches("NEXT_ASSEMBLY_USAGE_OCCURRENCE(").count(), 3);
    // Importing applies the occurrence transforms: components land back at world positions.
    let mesh = parse_step_mesh(&out.step).expect("parse assembly STEP");
    assert_eq!(mesh.solids, out.solids);
    // Board 6 planar faces (quads) + 6 chip boxes x 12 triangular faces = 78 faces;
    // every planar face becomes one triangle or two (quads), 84 triangles total.
    assert_eq!(mesh.faces as usize, 78);
    assert_eq!(mesh.triangles.len(), 84, "12 board triangles + 6 boxes x 12");
    let mut r1_world = 0usize;
    let mut c1_world = 0usize;
    for t in &mesh.triangles {
        let cx = (t[0][0] + t[1][0] + t[2][0]) as f64 / 3.0;
        let cy = (t[0][1] + t[1][1] + t[2][1]) as f64 / 3.0;
        if cx > 9.0 && cx < 11.0 && cy > 9.0 && cy < 11.0 {
            r1_world += 1;
        }
        if cx > 24.0 && cx < 26.0 && cy > 9.0 && cy < 11.0 {
            c1_world += 1;
        }
    }
    assert_eq!(r1_world, 36, "R1 body + 2 caps = 3 boxes x 12 triangles at (10, 10)");
    assert_eq!(c1_world, 36, "C1 body + 2 caps at (25, 10)");
}

#[test]
fn step_export_board_only_cutouts_and_concave_or_clockwise_outline() {
    let (lib, mut project) = fixture();
    project.board.cutouts.push(vec![
        Point2::new(45.0, 5.0),
        Point2::new(55.0, 5.0),
        Point2::new(55.0, 15.0),
        Point2::new(45.0, 15.0),
    ]);
    let out = board_step(&project, &lib, None, true);
    assert_eq!(out.solids, 1);
    assert_eq!(out.components, 0);
    assert_eq!(out.step.matches("MANIFOLD_SOLID_BREP(").count(), 1);
    assert_eq!(out.step.matches("FACE_BOUND(").count(), 2, "cutout inner loops on top and bottom");
    let (_, solids, missing) = validate_step(&out.step);
    assert!(missing.is_empty());
    let board = &solids[0];
    assert_eq!(board.bad_edges, 0);
    // 4 outline walls + 4 cutout walls + top (with 1 hole) + bottom (with 1 hole)
    assert_eq!(board.faces, 10);
    assert!(approx(board.bbox[0], 0.0) && approx(board.bbox[3], 60.0));
    assert!(approx(board.bbox[1], 0.0) && approx(board.bbox[4], 40.0));
    assert!(approx(board.bbox[2], -1.6) && approx(board.bbox[5], 0.0));

    // Concave L-shaped outline (CCW), then reversed (CW) must produce the same closed solid.
    let l_shape = vec![
        Point2::new(0.0, 0.0),
        Point2::new(60.0, 0.0),
        Point2::new(60.0, 20.0),
        Point2::new(30.0, 20.0),
        Point2::new(30.0, 40.0),
        Point2::new(0.0, 40.0),
    ];
    for outline in [l_shape.clone(), l_shape.iter().rev().copied().collect::<Vec<_>>()] {
        project.board.outline = outline;
        project.board.cutouts.clear();
        let out = board_step(&project, &lib, None, true);
        let (_, solids, missing) = validate_step(&out.step);
        assert!(missing.is_empty());
        let board = &solids[0];
        assert_eq!(board.bad_edges, 0);
        assert_eq!(board.faces, 8, "6 side walls + top + bottom");
        assert_eq!(board.verts, 12);
        assert!(approx(board.bbox[3], 60.0) && approx(board.bbox[4], 40.0));
        assert!(approx(board.bbox[2], -1.6) && approx(board.bbox[5], 0.0));
    }
}

#[test]
fn step_export_open_stl_becomes_surface_model_and_roundtrips() {
    let (lib, mut project) = fixture();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("seda-step-models-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // Closed OBJ tetrahedron (4 triangles), z in 0..2.
    std::fs::write(
        dir.join("tetra.obj"),
        "v 0 0 0\nv 2 0 0\nv 0 2 0\nv 0 0 2\nf 1 2 3\nf 1 4 2\nf 2 4 3\nf 3 4 1\n",
    )
    .unwrap();
    // Open STL surface (2 triangles) -> exported as SHELL_BASED_SURFACE_MODEL.
    std::fs::write(
        dir.join("open.stl"),
        "solid open\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 2 0 0\nvertex 2 2 0\nendloop\nendfacet\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 2 2 0\nvertex 0 2 0\nendloop\nendfacet\nendsolid open\n",
    )
    .unwrap();
    project.board.footprints[0].model = Some("tetra.obj".into());
    project.board.footprints[1].model = Some("open.stl".into());
    let out = board_step(&project, &lib, Some(&dir), false);
    let (_, solids, missing) = validate_step(&out.step);
    assert!(missing.is_empty());
    // Board + tetrahedron (R1) as solids; C1's open STL as one surface model.
    assert!(out.warnings.is_empty(), "warnings: {:?}", out.warnings);
    assert_eq!(out.solids, 2);
    assert_eq!(out.components, 1);
    assert_eq!(out.surfaces, 1);
    assert!(out.step.contains("SHELL_BASED_SURFACE_MODEL('C1_surf',"));
    assert!(out.step.contains("OPEN_SHELL("));
    assert!(out.step.contains("MANIFOLD_SURFACE_SHAPE_REPRESENTATION("));
    let tetra = solids.iter().find(|s| s.name == "R1").expect("R1 tetrahedron");
    assert_eq!(tetra.faces, 4);
    assert_eq!(tetra.edges, 6);
    assert_eq!(tetra.verts, 4);
    assert_eq!(tetra.bad_edges, 0);
    // Component solids are in footprint-local coordinates: OBJ extents 0..2 stay local;
    // the import applies the R1 occurrence transform back to (10, 10)..(12, 12).
    assert!(approx(tetra.bbox[0], 0.0) && approx(tetra.bbox[3], 2.0));
    assert!(approx(tetra.bbox[1], 0.0) && approx(tetra.bbox[4], 2.0));
    assert!(approx(tetra.bbox[2], 0.0) && approx(tetra.bbox[5], 2.0));
    let mesh = parse_step_mesh(&out.step).expect("parse external-model STEP");
    // 12 board triangles + 4 tetrahedron + 2 open surface triangles.
    assert_eq!(mesh.triangles.len(), 18, "triangles {}", mesh.triangles.len());
    assert_eq!(mesh.faces, 12, "6 board + 4 tetra + 2 surface faces");
    assert_eq!(mesh.solids, 2);
    let mut near_tetra = 0usize;
    let mut near_surface = 0usize;
    for t in &mesh.triangles {
        let cx = (t[0][0] + t[1][0] + t[2][0]) as f64 / 3.0;
        let cy = (t[0][1] + t[1][1] + t[2][1]) as f64 / 3.0;
        if cx >= 9.99 && cx <= 12.01 && cy >= 9.99 && cy <= 12.01 {
            near_tetra += 1;
        }
        if cx >= 24.99 && cx <= 27.01 && cy >= 9.99 && cy <= 12.01 {
            near_surface += 1;
        }
    }
    assert_eq!(near_tetra, 4, "tetrahedron triangles placed at R1 position: {near_tetra}");
    assert_eq!(near_surface, 2, "open STL triangles placed at C1 position: {near_surface}");
    let _ = std::fs::remove_dir_all(&dir);
}


fn mesh_surface_area(mesh: &seda_export::StepMesh) -> f64 {
    let mut area = 0.0;
    for t in &mesh.triangles {
        let a = [t[0][0] as f64, t[0][1] as f64, t[0][2] as f64];
        let b = [t[1][0] as f64, t[1][1] as f64, t[1][2] as f64];
        let c = [t[2][0] as f64, t[2][1] as f64, t[2][2] as f64];
        let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
        let cr = [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ];
        area += 0.5 * (cr[0] * cr[0] + cr[1] * cr[1] + cr[2] * cr[2]).sqrt();
    }
    area
}

#[test]
fn step_roundtrip_board_with_cutout_area_and_hole_triangulation() {
    let (lib, mut project) = fixture();
    project.board.cutouts.push(vec![
        Point2::new(45.0, 5.0),
        Point2::new(55.0, 5.0),
        Point2::new(55.0, 15.0),
        Point2::new(45.0, 15.0),
    ]);
    let out = board_step(&project, &lib, None, true);
    let mesh = parse_step_mesh(&out.step).expect("parse own STEP");
    assert_eq!(mesh.solids, 1);
    assert_eq!(mesh.faces, 10);
    assert_eq!(mesh.skipped_faces, 0);
    assert!(mesh.warnings.is_empty(), "{:?}", mesh.warnings);
    assert_eq!(mesh.names, vec!["PCB".to_string()]);
    // Box surface 60x40, 10x10 hole through 1.6 mm: 2*(2400-100) + 2*(60+40)*1.6 + 4*10*1.6 = 4984.
    let area = mesh_surface_area(&mesh);
    assert!((area - 4984.0).abs() < 0.05, "surface area {area}");
    // Top/bottom faces (with hole) must produce n+2*h triangles; walls are quads.
    assert!(mesh.triangles.len() >= 16, "triangles {}", mesh.triangles.len());
    let bb = mesh.bbox.unwrap();
    assert!((bb[0] - 0.0).abs() < 1e-4 && (bb[3] - 60.0).abs() < 1e-4);
    assert!((bb[1] - 0.0).abs() < 1e-4 && (bb[4] - 40.0).abs() < 1e-4);
    assert!((bb[2] + 1.6).abs() < 1e-4 && (bb[5] - 0.0).abs() < 1e-4);
}

#[test]
fn step_import_parses_kicad_occt_board_file() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/kicad_board.step");
    let text = std::fs::read_to_string(&path).unwrap();
    let mesh = parse_step_mesh(&text).expect("parse KiCad/OCCT STEP");
    assert_eq!(mesh.solids, 1);
    assert_eq!(mesh.faces, 6, "box board");
    assert_eq!(mesh.skipped_faces, 0, "warnings: {:?}", mesh.warnings);
    assert_eq!(mesh.triangles.len(), 12);
    let bb = mesh.bbox.unwrap();
    // KiCad exports the same 40x30 mm board with y mirrored (-30..0) and z 0..1.51.
    assert!((bb[0] - 0.0).abs() < 1e-3 && (bb[3] - 40.0).abs() < 1e-3);
    assert!((bb[1] + 30.0).abs() < 1e-3 && (bb[4] - 0.0).abs() < 1e-3);
    assert!((bb[2] - 0.0).abs() < 1e-3 && (bb[5] - 1.51).abs() < 2e-3);
    let area = mesh_surface_area(&mesh);
    let expected = 2.0 * 40.0 * 30.0 + 2.0 * (40.0 + 30.0) * 1.51;
    assert!((area - expected).abs() < 0.2, "area {area} vs {expected}");
}

#[test]
fn step_cylinder_body_is_analytic_solid_and_roundtrips() {
    let (mut lib, mut project) = fixture();
    let mut part = lib.get("R_0603").unwrap().clone();
    part.id = "CYL_TEST".into();
    part.footprints[0].id = "CYL_FP".into();
    part.footprints[0].body = Some(seda_core::Body3dDef {
        kind: seda_core::BodyKind3d::Cylinder,
        size_mm: [3.0, 3.0, 2.0],
        offset_mm: [0.0, 0.0],
        color: None,
        pins: None,
    });
    lib.insert(part, "test".into());
    let mut fp = project.board.footprints[0].clone();
    fp.reference = "C1".into();
    fp.part_id = "CYL_TEST".into();
    fp.footprint_id = "CYL_FP".into();
    fp.x = 30.0;
    fp.y = 20.0;
    fp.rotation = 0.0;
    project.board.footprints.push(fp);

    let out = board_step(&project, &lib, None, false);
    assert!(out.step.contains("CYLINDRICAL_SURFACE("), "analytic cylinder surface missing");
    assert_eq!(out.step.matches("CYLINDRICAL_SURFACE(").count(), 1);
    assert!(out.step.matches("CIRCLE(").count() >= 2);
    let (_, solids, missing) = validate_step(&out.step);
    assert!(missing.is_empty());
    for s in &solids {
        assert_eq!(s.bad_edges, 0, "solid {} not closed", s.name);
    }
    let cyl = solids
        .iter()
        .find(|s| s.faces == 3 && s.edges == 3 && s.verts == 2)
        .expect("analytic cylinder solid (2 caps + lateral face)");
    // The analytic cylinder is stored in footprint-local coordinates with its
    // seam vertices at (r, 0, z0..z1); the assembly transform places it at (30, 20).
    assert!((cyl.bbox[0] - 1.5).abs() < 1e-4 && (cyl.bbox[3] - 1.5).abs() < 1e-4, "{:?}", cyl.bbox);
    assert!((cyl.bbox[1] - 0.0).abs() < 1e-4 && (cyl.bbox[4] - 0.0).abs() < 1e-4, "{:?}", cyl.bbox);
    assert!((cyl.bbox[2] - 0.0).abs() < 1e-4 && (cyl.bbox[5] - 2.0).abs() < 1e-4);

    // Roundtrip import: cylinder wall + circular caps become triangles.
    let mesh = parse_step_mesh(&out.step).expect("parse cylinder STEP");
    assert_eq!(mesh.solids, out.solids);
    assert_eq!(mesh.cylinders, 1);
    assert_eq!(mesh.skipped_faces, 0, "warnings: {:?}", mesh.warnings);
    // Bounding box of triangles near the cylinder footprint at (30, 20).
    let mut cb = [f64::INFINITY, f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    for t in &mesh.triangles {
        let cx = (t[0][0] + t[1][0] + t[2][0]) as f64 / 3.0;
        let cy = (t[0][1] + t[1][1] + t[2][1]) as f64 / 3.0;
        if cx > 27.0 && cx < 33.0 && cy > 17.0 && cy < 23.0 {
            for p in t {
                for k in 0..3 {
                    let v = p[k] as f64;
                    cb[k] = cb[k].min(v);
                    cb[k + 3] = cb[k + 3].max(v);
                }
            }
        }
    }
    assert!((cb[0] - 28.5).abs() < 1e-3 && (cb[3] - 31.5).abs() < 1e-3, "x extent {:?}", &cb[0..4]);
    assert!((cb[1] - 18.5).abs() < 1e-3 && (cb[4] - 21.5).abs() < 1e-3, "y extent {:?}", &cb[0..5]);
    assert!((cb[2] - 0.0).abs() < 1e-3 && (cb[5] - 2.05).abs() < 1e-3, "z extent {:?}", &cb[0..6]);
    // Isolate the cylinder footprint: total surface area = board box + analytic cylinder + pin block.
    let mut solo = project.clone();
    solo.board.footprints.retain(|f| f.part_id == "CYL_TEST");
    let solo_out = board_step(&solo, &lib, None, false);
    let solo_mesh = parse_step_mesh(&solo_out.step).expect("parse solo cylinder STEP");
    assert_eq!(solo_mesh.cylinders, 1);
    assert_eq!(solo_mesh.solids, 3, "board + cylinder + pin block: {:?}", solo_mesh.names);
    let area = mesh_surface_area(&solo_mesh);
    let board_area = 2.0 * 60.0 * 40.0 + 2.0 * (60.0 + 40.0) * 1.6;
    let expected_cyl = 2.0 * std::f64::consts::PI * 1.5 * 2.0 + 2.0 * std::f64::consts::PI * 1.5 * 1.5;
    let pin_area = 2.0 * 1.05 * 0.84 + 2.0 * (1.05 + 0.84) * 0.05;
    assert!(
        (area - (board_area + expected_cyl + pin_area)).abs() < 0.6,
        "total area {area} vs {}",
        board_area + expected_cyl + pin_area
    );
}

#[test]
fn step_model_is_used_by_3d_preview_and_step_export() {
    let (lib, mut project) = fixture();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("seda-step-model-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // Write a small closed planar STEP (board-only box) to use as an external component model.
    let model_step = board_step(&project, &lib, None, true).step;
    std::fs::write(dir.join("model.step"), &model_step).unwrap();
    project.board.footprints[0].model = Some("model.step".into());
    project.board.footprints[0].model_scale = Some(1.0);
    // 3D PNG preview reads the .step model through the STEP importer.
    let png = board_png_3d_with_base(&project, &lib, Some(&dir), 320, 240).unwrap();
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    assert!(png.len() > 1000);
    // STEP export reads the same .step model and emits it as a closed solid for R1.
    let out = board_step(&project, &lib, Some(&dir), false);
    assert!(out.warnings.is_empty(), "{:?}", out.warnings);
    let (_, solids, missing) = validate_step(&out.step);
    assert!(missing.is_empty());
    let r1 = solids.iter().find(|s| s.name == "R1").expect("R1 solid from .step model");
    assert_eq!(r1.bad_edges, 0);
    assert_eq!(r1.faces, 12, "imported box = 12 planar triangles");
    // Component solids are footprint-local: model.step box 0..60 x 0..40 x -1.6..0;
    // the R1 occurrence transform places it at (10, 10).
    assert!((r1.bbox[0] - 0.0).abs() < 1e-3 && (r1.bbox[3] - 60.0).abs() < 1e-3);
    assert!((r1.bbox[1] - 0.0).abs() < 1e-3 && (r1.bbox[4] - 40.0).abs() < 1e-3);
    assert!((r1.bbox[2] + 1.6).abs() < 1e-3 && (r1.bbox[5] - 0.0).abs() < 1e-3);
    // World placement on re-import: R1 local origin lands at (10, 10).
    let mesh = parse_step_mesh(&out.step).expect("parse model STEP");
    let mut near_r1 = 0usize;
    for t in &mesh.triangles {
        let cx = (t[0][0] + t[1][0] + t[2][0]) as f64 / 3.0;
        let cy = (t[0][1] + t[1][1] + t[2][1]) as f64 / 3.0;
        if cx > 10.0 && cx < 70.0 && cy > 10.0 && cy < 50.0 {
            near_r1 += 1;
        }
    }
    assert!(near_r1 >= 12, "imported R1 solids placed in world coordinates: {near_r1}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn step_assembly_occurrence_transform_applies_rotation() {
    let (lib, mut project) = fixture();
    // R1 at (10, 10) rotated 90 degrees CCW: local 1.6 (x) x 0.8 (y) chip -> 0.8 x 1.6 in world.
    project.board.footprints[0].rotation = 90.0;
    let out = board_step(&project, &lib, None, false);
    assert!(out.step.contains("ITEM_DEFINED_TRANSFORMATION("));
    let mesh = parse_step_mesh(&out.step).expect("parse rotated assembly");
    assert_eq!(mesh.solids, out.solids);
    let mut bb = [f64::INFINITY, f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    let mut count = 0usize;
    for t in &mesh.triangles {
        let cx = (t[0][0] + t[1][0] + t[2][0]) as f64 / 3.0;
        let cy = (t[0][1] + t[1][1] + t[2][1]) as f64 / 3.0;
        if cx > 9.0 && cx < 11.0 && cy > 9.0 && cy < 11.0 {
            count += 1;
            for p in t {
                for k in 0..3 {
                    let v = p[k] as f64;
                    bb[k] = bb[k].min(v);
                    bb[k + 3] = bb[k + 3].max(v);
                }
            }
        }
    }
    assert!(count >= 36, "R1 triangles near (10, 10): {count}");
    // Caps extend local y to +/-0.416 and local x to +/-0.8; rotated 90 deg:
    // world x = 10 - y_local -> 9.584..10.416, world y = 10 + x_local -> 9.2..10.8.
    assert!((bb[0] - 9.584).abs() < 0.02, "world x min {}", bb[0]);
    assert!((bb[3] - 10.416).abs() < 0.02, "world x max {}", bb[3]);
    assert!((bb[1] - 9.175).abs() < 0.02, "world y min {}", bb[1]);
    assert!((bb[4] - 10.825).abs() < 0.02, "world y max {}", bb[4]);
    assert!(bb[2] > -0.01 && (bb[5] - 0.45).abs() < 0.02, "z {:?}", &bb[2..6.min(5)]);
}

fn mesh_volume(mesh: &seda_export::StepMesh) -> f64 {
    let mut v6 = 0.0;
    for t in &mesh.triangles {
        let a = [t[0][0] as f64, t[0][1] as f64, t[0][2] as f64];
        let b = [t[1][0] as f64, t[1][1] as f64, t[1][2] as f64];
        let c = [t[2][0] as f64, t[2][1] as f64, t[2][2] as f64];
        v6 += a[0] * (b[1] * c[2] - b[2] * c[1]) + a[1] * (b[2] * c[0] - b[0] * c[2]) + a[2] * (b[0] * c[1] - b[1] * c[0]);
    }
    v6 / 6.0
}

#[test]
fn step_fuse_shapes_merges_chip_subparts_into_single_solid() {
    let (lib, mut project) = fixture();
    // Default: PCB + R1 chip (body + 2 caps) + C1 chip (body + 2 caps) = 7 solids.
    let plain = board_step(&project, &lib, None, false);
    assert_eq!(plain.solids, 7);
    let plain_mesh = parse_step_mesh(&plain.step).expect("parse plain");
    let plain_vol = mesh_volume(&plain_mesh);

    let opts = StepOptions {
        fuse_shapes: true,
        ..Default::default()
    };
    let fused = board_step_with_options(&project, &lib, None, &opts);
    assert!(fused.warnings.is_empty(), "{:?}", fused.warnings);
    assert_eq!(fused.solids, 3, "PCB + fused R1 + fused C1");
    assert_eq!(fused.components, 2);
    let (_, solids, missing) = validate_step(&fused.step);
    assert!(missing.is_empty());
    assert_eq!(solids.len(), 3);
    for s in &solids {
        assert_eq!(s.bad_edges, 0, "fused solid {} not closed", s.name);
    }
    let r1 = solids.iter().find(|s| s.name == "R1").expect("fused R1");
    assert!(r1.faces > 12, "fused solid has more faces than one box: {}", r1.faces);
    // Footprint-local extents of the fused chip (caps: x +/-0.825, y +/-0.416, z 0..0.45;
    // tiny CSG separation offsets <= 0.01 mm).
    assert!((r1.bbox[0] + 0.825).abs() < 0.02, "x {:?}", r1.bbox);
    assert!((r1.bbox[3] - 0.825).abs() < 0.02, "x {:?}", r1.bbox);
    assert!((r1.bbox[1] + 0.416).abs() < 0.02, "y {:?}", r1.bbox);
    assert!((r1.bbox[4] - 0.416).abs() < 0.02, "y {:?}", r1.bbox);
    assert!(r1.bbox[2].abs() < 0.02 && (r1.bbox[5] - 0.45).abs() < 0.02, "z {:?}", r1.bbox);

    // Volume (board 60x40x1.6 = 3840):
    //   R1 (0.45 mm body): 0.576 + 2*(0.10769 - 0.09510) = 0.6012
    //   C1 (0.80 mm body): 1.024 + 2*(0.19144 - 0.16905) = 1.0688
    //   fused total ~= 3841.670; unfused sums ~= 3842.198 (double-counted overlap 0.5283).
    let fused_mesh = parse_step_mesh(&fused.step).expect("parse fused");
    assert_eq!(fused_mesh.solids, 3);
    assert_eq!(fused_mesh.skipped_faces, 0);
    let fused_vol = mesh_volume(&fused_mesh);
    assert!((fused_vol - 3841.670).abs() < 0.1, "fused volume {fused_vol}");
    assert!((plain_vol - 3842.198).abs() < 0.1, "plain volume {plain_vol}");
    let removed = plain_vol - fused_vol;
    assert!((removed - 0.528).abs() < 0.03, "double-counted overlap volume {removed}");

    // Rotated footprint: fusion stays closed and the occurrence transform places it correctly.
    project.board.footprints[0].rotation = 90.0;
    let rot = board_step_with_options(&project, &lib, None, &opts);
    assert!(rot.warnings.is_empty(), "{:?}", rot.warnings);
    assert_eq!(rot.solids, 3);
    let (_, rsolids, _) = validate_step(&rot.step);
    assert!(rsolids.iter().all(|s| s.bad_edges == 0));
    let rot_mesh = parse_step_mesh(&rot.step).expect("parse rotated fused");
    assert!((mesh_volume(&rot_mesh) - 3841.670).abs() < 0.1);
}

#[test]
fn step_timestamp_option_is_fixed_in_header() {
    let (lib, project) = fixture();
    let opts = StepOptions {
        timestamp: Some("2026-01-02T03:04:05".into()),
        ..Default::default()
    };
    let out = board_step_with_options(&project, &lib, None, &opts);
    assert!(out.step.contains("FILE_NAME('exportfix.step','2026-01-02T03:04:05',"), "{}", &out.step[..260]);
    let plain = board_step(&project, &lib, None, false);
    assert!(!plain.step.contains("'2026-01-02T03:04:05'"));
}

#[test]
fn step_non_ascii_project_name_uses_part21_unicode_escape() {
    let (lib, mut project) = fixture();
    project.name = "\u{B4DC}\u{B860}FC".into();
    let out = board_step(&project, &lib, None, true);
    assert!(out.step.contains("\\X2\\B4DCB860\\X0\\FC.step"), "file name escape: {}", &out.step[..400]);
    assert!(out.step.contains("PRODUCT('\\X2\\B4DCB860\\X0\\FC'"));
    // Escaped files still parse (header/strings skipped, geometry intact).
    let mesh = parse_step_mesh(&out.step).expect("parse escaped STEP");
    assert_eq!(mesh.solids, 1);
    assert_eq!(mesh.names, vec!["PCB".to_string()]);
}


#[test]
fn step_fuse_shapes_merges_cylinder_body_with_pin_block() {
    let (mut lib, mut project) = fixture();
    let mut part = lib.get("R_0603").unwrap().clone();
    part.id = "CYL_TEST".into();
    part.footprints[0].id = "CYL_FP".into();
    part.footprints[0].body = Some(seda_core::Body3dDef {
        kind: seda_core::BodyKind3d::Cylinder,
        size_mm: [3.0, 3.0, 2.0],
        offset_mm: [0.0, 0.0],
        color: None,
        pins: None,
    });
    lib.insert(part, "test".into());
    let mut fp = project.board.footprints[0].clone();
    fp.reference = "U1".into();
    fp.part_id = "CYL_TEST".into();
    fp.footprint_id = "CYL_FP".into();
    fp.x = 30.0;
    fp.y = 20.0;
    fp.rotation = 0.0;
    project.board.footprints.push(fp);
    project.board.footprints.retain(|f| f.part_id == "CYL_TEST");

    // Default: analytic cylinder solid + pin block solid (no fusion).
    let plain = board_step(&project, &lib, None, false);
    assert_eq!(plain.solids, 3, "PCB + cylinder + pin block");
    assert_eq!(plain.surfaces, 0);
    assert!(plain.step.contains("CYLINDRICAL_SURFACE("));

    let opts = StepOptions {
        fuse_shapes: true,
        ..Default::default()
    };
    let fused = board_step_with_options(&project, &lib, None, &opts);
    assert!(fused.warnings.is_empty(), "{:?}", fused.warnings);
    assert_eq!(fused.solids, 2, "PCB + one fused cylinder/block solid");
    assert_eq!(fused.components, 1);
    assert_eq!(fused.surfaces, 0);
    assert!(!fused.step.contains("CYLINDRICAL_SURFACE("), "fused cylinder becomes a planar polygonal solid");
    let (_, solids, missing) = validate_step(&fused.step);
    assert!(missing.is_empty());
    let u1 = solids.iter().find(|s| s.name == "U1").expect("fused U1");
    assert_eq!(u1.bad_edges, 0);
    assert!(u1.faces > 24, "fused cylinder sides + caps + block: {}", u1.faces);

    // Volume: board 60x40x1.6 = 3840 + 24-gon cylinder (0.5*24*1.5^2*sin(15 deg)*2 = 13.99)
    // + pin block 1.05 x 0.84 x 0.05 = 0.0441 -> ~3854.03 (analytic pi*r^2*h would be 14.137).
    let mesh = parse_step_mesh(&fused.step).expect("parse fused cylinder STEP");
    assert_eq!(mesh.solids, 2);
    assert_eq!(mesh.cylinders, 0, "planar polygonal cylinder after fusion");
    let vol = mesh_volume(&mesh);
    assert!((vol - 3854.03).abs() < 0.25, "fused cylinder volume {vol}");
    let bb = mesh.bbox.unwrap();
    assert!((bb[0] - 0.0).abs() < 0.01 && (bb[3] - 60.0).abs() < 0.01);
    assert!((bb[5] - 2.05).abs() < 0.02, "top of pin block {}", bb[5]);
}


#[test]
fn step_copper_export_emits_tracks_pads_and_via_tube() {
    let (lib, mut project) = fixture();
    // Bottom-layer track in addition to the fixture's top track (N1 F.Cu 0.25 mm)
    // and via (0.8 mm diameter / 0.4 mm drill at 17.5, 10).
    add_track(
        &mut project,
        "N1",
        "B.Cu",
        Some(0.3),
        vec![Point2::new(12.0, 14.0), Point2::new(14.0, 14.0)],
    )
    .unwrap();
    let plain = board_step(&project, &lib, None, false);
    assert_eq!(plain.solids, 7);
    assert!(!plain.step.contains("PRODUCT('Copper'"));

    let opts = StepOptions {
        include_copper: true,
        ..Default::default()
    };
    let out = board_step_with_options(&project, &lib, None, &opts);
    assert!(out.warnings.is_empty(), "{:?}", out.warnings);
    assert!(out.step.contains("PRODUCT('Copper'"));
    // 7 footprint/board solids + 4 top SMD pads + 2 track capsules + 1 via tube = 14.
    assert_eq!(out.solids, 14, "solids {}", out.solids);
    assert_eq!(out.components, 6);
    let (_, solids, missing) = validate_step(&out.step);
    assert!(missing.is_empty());
    assert_eq!(solids.len(), 14);
    for s in &solids {
        assert_eq!(s.bad_edges, 0, "solid {} not closed", s.name);
    }
    // Via tube: 16-gon outer/inner walls + 2 annular rings = 34 faces, 96 edges,
    // 4 rings x 16 vertices = 64 verts.
    let via = solids
        .iter()
        .find(|s| s.faces == 34 && s.edges == 96 && s.verts == 64)
        .expect("via tube solid");
    assert!((via.bbox[0] - 17.1).abs() < 0.01 && (via.bbox[3] - 17.9).abs() < 0.01, "{:?}", via.bbox);
    assert!((via.bbox[1] - 9.6).abs() < 0.01 && (via.bbox[4] - 10.4).abs() < 0.01, "{:?}", via.bbox);
    assert!((via.bbox[2] + 1.635).abs() < 0.005 && (via.bbox[5] - 0.035).abs() < 0.005, "{:?}", via.bbox);
    // Top track capsule prism spans pad-to-pad (10.8..24.2) with 0.25 width and 0.035 thickness.
    let top_track = solids
        .iter()
        .find(|s| s.faces == 16 && s.verts == 28 && s.bbox[2].abs() < 0.002 && (s.bbox[5] - 0.035).abs() < 0.005 && s.bbox[3] > 20.0)
        .expect("top track solid");
    assert!((top_track.bbox[0] - 10.675).abs() < 0.01 && (top_track.bbox[3] - 24.325).abs() < 0.01, "{:?}", top_track.bbox);
    assert!((top_track.bbox[1] - 9.875).abs() < 0.01 && (top_track.bbox[4] - 10.125).abs() < 0.01, "{:?}", top_track.bbox);
    // Bottom track prism at z -1.635..-1.6, 0.3 mm wide.
    let bot_track = solids
        .iter()
        .find(|s| s.faces == 16 && s.verts == 28 && (s.bbox[2] + 1.635).abs() < 0.005 && (s.bbox[5] + 1.6).abs() < 0.005)
        .expect("bottom track solid");
    assert!((bot_track.bbox[0] - 11.85).abs() < 0.01 && (bot_track.bbox[3] - 14.15).abs() < 0.01, "{:?}", bot_track.bbox);
    assert!((bot_track.bbox[1] - 13.85).abs() < 0.01 && (bot_track.bbox[4] - 14.15).abs() < 0.01, "{:?}", bot_track.bbox);
    // Pads: 4 top SMD pad prisms (2 per chip) at z 0..0.035, 0.9 x 0.95 mm.
    let pads: Vec<_> = solids
        .iter()
        .filter(|s| s.bbox[2].abs() < 0.002 && (s.bbox[5] - 0.035).abs() < 0.005 && s.bbox[3] - s.bbox[0] < 1.2 && s.bbox[4] - s.bbox[1] < 1.2)
        .collect();
    assert_eq!(pads.len(), 4, "top pad prisms");
    for p in pads {
        assert!((p.bbox[3] - p.bbox[0] - 0.9).abs() < 0.01, "pad width {:?}", p.bbox);
        assert!((p.bbox[4] - p.bbox[1] - 0.95).abs() < 0.01, "pad height {:?}", p.bbox);
    }
    // Re-import: all copper geometry meshes back (closed tubes/annuli included).
    let mesh = parse_step_mesh(&out.step).expect("parse copper STEP");
    assert_eq!(mesh.solids, 14);
    assert_eq!(mesh.skipped_faces, 0, "warnings: {:?}", mesh.warnings);
    assert_eq!(mesh.cylinders, 0);
    let bb = mesh.bbox.unwrap();
    // Bottom copper extends 0.035 mm below the substrate (-1.635); the top of the
    // mesh is still the C1 chip body (0.8), copper top solids were checked above.
    assert!((bb[2] + 1.635).abs() < 0.005 && (bb[5] - 0.8).abs() < 0.01, "mesh z bbox {:?}", &bb[2..]);
}


#[test]
fn native_3d_renders_bottom_layers_silk_and_fallback_bodies() {
    let (lib, mut project) = fixture();
    add_board_text(&mut project, "BOT", 5.0, 30.0, Some("B.SilkS"), Some(1.0)).unwrap();
    move_footprint(
        &mut project,
        "C1",
        Some(25.0),
        Some(20.0),
        Some(0.0),
        Some(Side::Bottom),
        None,
    )
    .unwrap();
    // Exercise the synthesised fallback body (missing library part, package heuristic).
    if let Some(fp) = project.board.footprints.iter_mut().find(|f| f.reference == "C1") {
        fp.part_id = "missing-part".into();
        fp.footprint_id = "missing-fp".into();
        fp.package = "Drone:TPS63802".into();
        fp.model = None;
    }
    add_track(
        &mut project,
        "N1",
        "B.Cu",
        Some(0.25),
        vec![Point2::new(20.0, 30.0), Point2::new(30.0, 30.0)],
    )
    .unwrap();
    let thickness = project.board.thickness_mm as f32;
    let bin = board_mesh3d_binary(&project, &lib, None);
    assert_eq!(&bin[..8], b"SEDA3D01");
    let n = u32::from_le_bytes(bin[8..12].try_into().unwrap()) as usize;
    let (mut bottom_track, mut bottom_silk, mut fallback_body) = (0usize, 0usize, 0usize);
    let (mut bot_min_y, mut bot_max_y) = (f32::INFINITY, f32::NEG_INFINITY);
    for i in 0..n * 3 {
        let off = 12 + i * 16;
        let x = f32::from_le_bytes(bin[off..off + 4].try_into().unwrap());
        let y = f32::from_le_bytes(bin[off + 4..off + 8].try_into().unwrap());
        let z = f32::from_le_bytes(bin[off + 8..off + 12].try_into().unwrap());
        if (z - (-thickness - 0.018)).abs() < 1e-4 && x > 19.0 && x < 31.0 {
            bottom_track += 1;
        }
        if (z - (-thickness - 0.052)).abs() < 1e-4 && x < 8.0 {
            bottom_silk += 1;
            bot_min_y = bot_min_y.min(y);
            bot_max_y = bot_max_y.max(y);
        }
        if z < -thickness - 0.5 {
            fallback_body += 1;
        }
    }
    assert!(bottom_track > 4, "bottom copper track triangles: {bottom_track}");
    assert!(bottom_silk > 6, "bottom silkscreen triangles: {bottom_silk}");
    // Binary mesh Y is negated: board y 29..30 -> mesh -30..-29.
    assert!(bot_min_y > -30.1 && bot_max_y < -28.9, "bottom text y span {bot_min_y}..{bot_max_y}");
    assert!(fallback_body > 10, "bottom fallback body vertices: {fallback_body}");
}

#[test]
fn step_export_uses_procedural_fallback_body_for_missing_parts() {
    let (lib, mut project) = fixture();
    // Put the missing-model fallback part on the bottom side: its procedural
    // body must mirror below the board substrate, not float above the top.
    move_footprint(
        &mut project,
        "C1",
        Some(25.0),
        Some(20.0),
        Some(0.0),
        Some(Side::Bottom),
        None,
    )
    .unwrap();
    if let Some(fp) = project.board.footprints.iter_mut().find(|f| f.reference == "C1") {
        fp.part_id = "missing-part".into();
        fp.footprint_id = "missing-fp".into();
        fp.package = "Drone:TPS63802".into();
        fp.model = None;
        fp.height_mm = 0.0;
    }
    let thickness = project.board.thickness_mm as f64;
    let out = board_step(&project, &lib, None, false);
    assert!(out.warnings.is_empty(), "{:?}", out.warnings);
    let (_, solids, missing) = validate_step(&out.step);
    assert!(missing.is_empty(), "unresolved refs: {missing:?}");
    let c1: Vec<_> = solids.iter().filter(|s| s.name.starts_with("C1")).collect();
    assert!(c1.len() >= 2, "fallback IC body/leads/cylinder solids: {:?}", c1.iter().map(|s| &s.name).collect::<Vec<_>>());
    assert!(c1.iter().all(|s| s.bad_edges == 0));
    let body = c1.iter().find(|s| s.name == "C1").expect("C1 body solid");
    assert!(
        (body.bbox[5] + thickness).abs() < 1e-4
            && (body.bbox[2] + thickness + 0.85).abs() < 1e-4,
        "bottom fallback body z {:?} (thickness {thickness})",
        body.bbox
    );
    let cyl = c1.iter().find(|s| s.name.contains("cyl")).expect("bottom IC pin-1 cylinder");
    assert!(cyl.bbox[5] < -thickness, "bottom cylinder above board: {:?}", cyl.bbox);
    let mesh = parse_step_mesh(&out.step).expect("parse fallback STEP");
    assert_eq!(mesh.solids, out.solids);
}

#[test]
fn step_silkscreen_exports_refs_and_texts() {
    let (lib, mut project) = fixture();
    add_board_text(&mut project, "TOP", 5.0, 5.0, None, Some(1.0)).unwrap();
    add_board_text(&mut project, "BOT", 50.0, 30.0, Some("B.SilkS"), Some(1.0)).unwrap();
    let plain = board_step(&project, &lib, None, false);
    assert!(!plain.step.contains("PRODUCT('Silkscreen'"));

    let opts = StepOptions {
        include_silkscreen: true,
        ..Default::default()
    };
    let out = board_step_with_options(&project, &lib, None, &opts);
    assert!(out.warnings.is_empty(), "{:?}", out.warnings);
    assert_eq!(out.solids, 7, "silkscreen adds no solids");
    assert_eq!(out.surfaces, 1, "one open Silkscreen surface model");
    assert!(out.step.contains("PRODUCT('Silkscreen'"));
    assert!(out.step.contains("SHELL_BASED_SURFACE_MODEL('Silkscreen',"));
    assert!(out.step.contains("OPEN_SHELL("));
    let (_, solids, missing) = validate_step(&out.step);
    assert!(missing.is_empty());
    assert_eq!(solids.len(), 7);
    assert!(solids.iter().all(|s| s.bad_edges == 0));

    let mesh = parse_step_mesh(&out.step).expect("parse silkscreen STEP");
    assert_eq!(mesh.solids, 7);
    assert_eq!(mesh.skipped_faces, 0, "warnings: {:?}", mesh.warnings);
    assert!(mesh.faces > 78, "silk faces added: {}", mesh.faces);
    let mut top_silk = 0usize;
    let mut bot_silk = 0usize;
    let mut r1_label = 0usize;
    let mut top_text = 0usize;
    let mut old_offset_text = 0usize;
    for t in &mesh.triangles {
        let zs = [t[0][2] as f64, t[1][2] as f64, t[2][2] as f64];
        let cx = (t[0][0] + t[1][0] + t[2][0]) as f64 / 3.0;
        let cy = (t[0][1] + t[1][1] + t[2][1]) as f64 / 3.0;
        if zs.iter().all(|z| (z - 0.01).abs() < 1e-4) {
            top_silk += 1;
            if cx > 9.0 && cx < 11.0 && cy > 7.0 && cy < 9.2 {
                r1_label += 1;
            }
            // "TOP" at (5, 5), size 1.0: KiCad gr_text centers horizontally and
            // sits on its baseline (x 3.79..6.21, y 4.0..5.0).
            if cx > 3.7 && cx < 6.3 && cy > 3.9 && cy < 5.1 {
                top_text += 1;
            }
            // Old top-left anchoring placed glyphs at x 5.0..7.4, y 5.0..6.0.
            if cx > 6.35 && cy > 5.05 && cy < 6.1 {
                old_offset_text += 1;
            }
        }
        if zs.iter().all(|z| (z + 1.61).abs() < 1e-3) {
            bot_silk += 1;
        }
    }
    assert!(top_silk > 30, "top silkscreen triangles: {top_silk}");
    assert!(bot_silk > 20, "bottom silkscreen triangles: {bot_silk}");
    assert!(r1_label >= 6, "R1 reference label triangles above R1: {r1_label}");
    assert!(top_text >= 6, "TOP board text triangles: {top_text}");
    assert_eq!(old_offset_text, 0, "board text must not be anchored top-left");

    // Native 3D mesh must use the same baseline-centered KiCad text placement.
    let bin = board_mesh3d_binary(&project, &lib, None);
    assert_eq!(&bin[..8], b"SEDA3D01");
    let n = u32::from_le_bytes(bin[8..12].try_into().unwrap()) as usize;
    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let (mut r1_min_y, mut r1_max_y) = (f32::INFINITY, f32::NEG_INFINITY);
    let mut r1_ref_tris = 0usize;
    for i in 0..n * 3 {
        let off = 12 + i * 16;
        let x = f32::from_le_bytes(bin[off..off + 4].try_into().unwrap());
        let y = f32::from_le_bytes(bin[off + 4..off + 8].try_into().unwrap());
        let z = f32::from_le_bytes(bin[off + 8..off + 12].try_into().unwrap());
        if (z - 0.052).abs() < 1e-4 && x < 8.0 {
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_y = min_y.min(y);
            max_y = max_y.max(y);
        }
        if (z - 0.052).abs() < 1e-4 && x > 9.0 && x < 11.0 && y < -7.0 && y > -9.2 {
            r1_ref_tris += 1;
            r1_min_y = r1_min_y.min(y);
            r1_max_y = r1_max_y.max(y);
        }
    }
    // Binary mesh negates board Y (Y-up): board y 4..5 becomes -5..-4.
    assert!(min_x > 3.7 && max_x < 6.3, "native text x span {min_x}..{max_x}");
    assert!((min_x + max_x) / 2.0 > 4.9 && (min_x + max_x) / 2.0 < 5.1, "native text centered: {min_x}..{max_x}");
    assert!(min_y > -5.1 && max_y < -3.9, "native text y span {min_y}..{max_y}");
    assert!(r1_ref_tris >= 18, "native R1 reference vertices: {r1_ref_tris}");
    assert!(r1_min_y > -9.2 && r1_max_y < -7.0, "native R1 reference y span {r1_min_y}..{r1_max_y}");
}


#[test]
fn step_copper_export_includes_inner_layers_and_tht_pad_holes() {
    let (lib, mut project) = fixture();
    seda_cad::set_copper_layers(&mut project, 4).unwrap();
    project.board.thickness_mm = 0.98;
    for after in 0..3usize {
        project.board.dielectrics.push(seda_core::DielectricLayer {
            after_layer: after,
            thickness_mm: 0.28,
            epsilon_r: 4.5,
            material: "FR4".into(),
        });
    }
    seda_cad::add_board_footprint(&mut project, &lib, "Conn_01x04", Some("J1"), 30.0, 8.0, 0.0, None, false).unwrap();
    add_track(
        &mut project,
        "N1",
        "In1.Cu",
        Some(0.2),
        vec![Point2::new(15.0, 25.0), Point2::new(25.0, 25.0)],
    )
    .unwrap();
    let opts = StepOptions {
        include_copper: true,
        ..Default::default()
    };
    let out = board_step_with_options(&project, &lib, None, &opts);
    assert!(out.warnings.is_empty(), "{:?}", out.warnings);
    let (_, solids, missing) = validate_step(&out.step);
    assert!(missing.is_empty());
    for s in &solids {
        assert_eq!(s.bad_edges, 0, "solid {} not closed", s.name);
    }
    // Inner-layer track prism on In1.Cu: z = -(0.035 + 0.28) - 0.035 .. -(0.035 + 0.28).
    let in1 = solids
        .iter()
        .find(|s| s.faces == 16 && s.verts == 28 && (s.bbox[2] + 0.35).abs() < 0.003 && (s.bbox[5] + 0.315).abs() < 0.003)
        .expect("In1.Cu track solid");
    assert!((in1.bbox[0] - 14.9).abs() < 0.02 && (in1.bbox[3] - 25.1).abs() < 0.02, "{:?}", in1.bbox);
    // THT pads keep their 1.0 mm drill hole on every layer:
    // pin 1 is a 1.7 mm square (ring with hole: 22 faces), pins 2-4 are circles (tube: 34 faces).
    for k in 0..4usize {
        let (z0, z1) = match k {
            0 => (0.0, 0.035),
            1 => (-0.35, -0.315),
            2 => (-0.665, -0.63),
            _ => (-1.015, -0.98),
        };
        let rect_rings = solids
            .iter()
            .filter(|s| s.faces == 22 && (s.bbox[2] - z0).abs() < 0.003 && (s.bbox[5] - z1).abs() < 0.003)
            .count();
        let circ_rings = solids
            .iter()
            .filter(|s| s.faces == 34 && (s.bbox[2] - z0).abs() < 0.003 && (s.bbox[5] - z1).abs() < 0.003)
            .count();
        assert_eq!(rect_rings, 1, "rect THT ring on layer {k}");
        assert_eq!(circ_rings, 3, "circle THT rings on layer {k}");
    }
    // Plated barrels connect the rings through the board: 4 THT pads (drill r 0.5,
    // 0.025 mm plating -> barrel outer r 0.525) spanning z -1.015..0.035 near J1.
    let barrels: Vec<_> = solids
        .iter()
        .filter(|s| {
            s.faces == 34
                && s.verts == 64
                && (s.bbox[2] + 1.015).abs() < 0.005
                && (s.bbox[5] - 0.035).abs() < 0.005
                && s.bbox[0] > 28.0
        })
        .collect();
    assert_eq!(barrels.len(), 4, "THT pad barrels");
    let pin1 = barrels
        .iter()
        .find(|s| (s.bbox[0] - 29.475).abs() < 0.01)
        .expect("pin1 barrel");
    assert!((pin1.bbox[3] - 30.525).abs() < 0.01, "{:?}", pin1.bbox);
    assert!((pin1.bbox[1] - 3.665).abs() < 0.01 && (pin1.bbox[4] - 4.715).abs() < 0.01, "{:?}", pin1.bbox);
    let rect = solids
        .iter()
        .find(|s| s.faces == 22 && s.bbox[2].abs() < 0.003)
        .expect("top rect pad ring");
    // J1 pin 1 pad centre = (30, 8 - 3.81) = (30, 4.19), 1.7 x 1.7 mm.
    assert!((rect.bbox[0] - 29.15).abs() < 0.01 && (rect.bbox[3] - 30.85).abs() < 0.01, "{:?}", rect.bbox);
    assert!((rect.bbox[1] - 3.34).abs() < 0.01 && (rect.bbox[4] - 5.04).abs() < 0.01, "{:?}", rect.bbox);
    // Re-import: annuli/tubes on 4 layers mesh without skipped faces; bottom copper at z = -1.015.
    let mesh = parse_step_mesh(&out.step).expect("parse inner copper STEP");
    assert_eq!(mesh.skipped_faces, 0, "warnings: {:?}", mesh.warnings);
    let bb = mesh.bbox.unwrap();
    assert!((bb[2] + 1.015).abs() < 0.005, "min z {}", bb[2]);
}


fn cone_step_text() -> String {
    let r0 = 1.0f64;
    let semi = 0.5f64;
    let h = 2.0f64;
    let r1 = r0 + h * semi.tan();
    let seam = ((r1 - r0).powi(2) + h * h).sqrt();
    let dx = (r1 - r0) / seam;
    let dz = h / seam;
    format!(
        r#"ISO-10303-21;
HEADER;
ENDSEC;
DATA;
#1 = CARTESIAN_POINT('',(0.0,0.0,0.0));
#2 = DIRECTION('',(0.0,0.0,1.0));
#3 = DIRECTION('',(1.0,0.0,0.0));
#4 = AXIS2_PLACEMENT_3D('',#1,#2,#3);
#5 = CONICAL_SURFACE('',#4,{r0:.9},{semi:.9});
#10 = CARTESIAN_POINT('',({r0:.9},0.0,0.0));
#11 = VERTEX_POINT('',#10);
#12 = AXIS2_PLACEMENT_3D('',#10,#2,#3);
#13 = CIRCLE('',#12,{r0:.9});
#14 = EDGE_CURVE('',#11,#11,#13,.T.);
#20 = CARTESIAN_POINT('',(0.0,0.0,{h:.9}));
#21 = AXIS2_PLACEMENT_3D('',#20,#2,#3);
#22 = CIRCLE('',#21,{r1:.9});
#23 = CARTESIAN_POINT('',({r1:.9},0.0,{h:.9}));
#24 = VERTEX_POINT('',#23);
#25 = EDGE_CURVE('',#24,#24,#22,.T.);
#30 = DIRECTION('',({dx:.9},0.0,{dz:.9}));
#31 = VECTOR('',#30,1.0);
#32 = LINE('',#10,#31);
#33 = EDGE_CURVE('',#11,#24,#32,.T.);
#40 = ORIENTED_EDGE('',*,*,#14,.T.);
#41 = ORIENTED_EDGE('',*,*,#33,.T.);
#42 = ORIENTED_EDGE('',*,*,#25,.F.);
#43 = ORIENTED_EDGE('',*,*,#33,.F.);
#44 = EDGE_LOOP('',(#40,#41,#42,#43));
#45 = FACE_OUTER_BOUND('',#44,.T.);
#46 = ADVANCED_FACE('',(#45),#5,.T.);
ENDSEC;
END-ISO-10303-21;
"#
    )
}

#[test]
fn step_import_tessellates_conical_surface() {
    let text = cone_step_text();
    let mesh = parse_step_mesh(&text).expect("parse cone STEP");
    assert_eq!(mesh.cones, 1);
    assert_eq!(mesh.cylinders, 0);
    assert_eq!(mesh.faces, 1);
    assert_eq!(mesh.skipped_faces, 0, "warnings: {:?}", mesh.warnings);
    assert!(mesh.warnings.is_empty());
    assert_eq!(mesh.triangles.len(), 48, "24 angular segments x 2");
    let area = mesh_surface_area(&mesh);
    // Frustum lateral area: pi * (r0 + r1) * slant height.
    let r1 = 1.0 + 2.0 * 0.5f64.tan();
    let slant = ((r1 - 1.0).powi(2) + 4.0f64).sqrt();
    let expected = std::f64::consts::PI * (1.0 + r1) * slant;
    assert!((area - expected).abs() < 1.2, "cone lateral area {area} vs {expected}");
    let bb = mesh.bbox.unwrap();
    assert!((bb[0] + r1).abs() < 0.06 && (bb[3] - r1).abs() < 0.01, "x {:?}", &bb[0..4]);
    assert!(bb[2].abs() < 1e-4 && (bb[5] - 2.0).abs() < 1e-4, "z {:?}", &bb[2..6]);
    // Normals must point outward: radial component of each triangle normal is positive.
    let mut outward = 0usize;
    for t in &mesh.triangles {
        let a = [t[0][0] as f64, t[0][1] as f64, t[0][2] as f64];
        let b = [t[1][0] as f64, t[1][1] as f64, t[1][2] as f64];
        let c = [t[2][0] as f64, t[2][1] as f64, t[2][2] as f64];
        let n = [
            (b[1] - a[1]) * (c[2] - a[2]) - (b[2] - a[2]) * (c[1] - a[1]),
            (b[2] - a[2]) * (c[0] - a[0]) - (b[0] - a[0]) * (c[2] - a[2]),
            (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]),
        ];
        let cx = (a[0] + b[0] + c[0]) / 3.0;
        let cy = (a[1] + b[1] + c[1]) / 3.0;
        if n[0] * cx + n[1] * cy > 0.0 {
            outward += 1;
        }
    }
    assert!(outward >= 40, "outward oriented triangles {outward}/48");
    let stl = mesh_to_ascii_stl(&mesh.triangles, "cone");
    assert!(stl.contains("facet normal") && stl.contains("endsolid cone"));
}


#[test]
fn step_drill_holes_cut_through_board_substrate() {
    let (lib, mut project) = fixture();
    seda_cad::add_board_footprint(&mut project, &lib, "MountingHole_3.2mm", Some("H1"), 50.0, 30.0, 0.0, None, false)
        .unwrap();
    // Default: solid substrate (no holes), 7 solids.
    let plain = board_step(&project, &lib, None, false);
    let (_, plain_solids, _) = validate_step(&plain.step);
    let plain_pcb = plain_solids.iter().find(|s| s.name == "PCB").unwrap();
    assert_eq!((plain_pcb.faces, plain_pcb.edges, plain_pcb.verts), (6, 12, 8));

    let opts = StepOptions {
        drill_holes: true,
        ..Default::default()
    };
    let out = board_step_with_options(&project, &lib, None, &opts);
    assert!(out.warnings.is_empty(), "{:?}", out.warnings);
    assert_eq!(out.solids, 7);
    let (_, solids, missing) = validate_step(&out.step);
    assert!(missing.is_empty());
    for s in &solids {
        assert_eq!(s.bad_edges, 0, "solid {} not closed", s.name);
    }
    // Two holes (via 0.4 mm drill at 17.5, 10 and H1 3.2 mm NPTH at 50, 30):
    // each hole adds a 16-gon loop in top and bottom faces plus 16 wall quads.
    let pcb = solids.iter().find(|s| s.name == "PCB").unwrap();
    assert_eq!(pcb.faces, 6 + 2 * 16, "PCB faces");
    assert_eq!(pcb.edges, 12 + 2 * 48, "PCB edges");
    assert_eq!(pcb.verts, 8 + 2 * 32, "PCB verts");

    // Re-import: hole walls appear as triangles spanning the board thickness at both holes.
    let mesh = parse_step_mesh(&out.step).expect("parse drill-hole STEP");
    assert_eq!(mesh.solids, 7);
    assert_eq!(mesh.skipped_faces, 0, "warnings: {:?}", mesh.warnings);
    let mut h1_wall = 0usize;
    let mut via_wall = 0usize;
    for t in &mesh.triangles {
        let zs = [t[0][2] as f64, t[1][2] as f64, t[2][2] as f64];
        let zmin = zs.iter().cloned().fold(f64::INFINITY, f64::min);
        let zmax = zs.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        if zmax - zmin < 1.0 {
            continue; // only full-thickness wall triangles
        }
        let cx = (t[0][0] + t[1][0] + t[2][0]) as f64 / 3.0;
        let cy = (t[0][1] + t[1][1] + t[2][1]) as f64 / 3.0;
        if ((cx - 50.0).powi(2) + (cy - 30.0).powi(2)).sqrt() < 2.0 {
            h1_wall += 1;
        }
        if ((cx - 17.5).powi(2) + (cy - 10.0).powi(2)).sqrt() < 0.3 {
            via_wall += 1;
        }
    }
    assert_eq!(h1_wall, 32, "H1 16-gon wall quads -> 32 triangles");
    assert_eq!(via_wall, 32, "via 16-gon wall quads -> 32 triangles");
    // Without drill_holes the mesh has no full-thickness wall triangles near H1.
    let plain_mesh = parse_step_mesh(&plain.step).expect("parse plain STEP");
    let plain_h1 = plain_mesh
        .triangles
        .iter()
        .filter(|t| {
            let zs = [t[0][2] as f64, t[1][2] as f64, t[2][2] as f64];
            let zmin = zs.iter().cloned().fold(f64::INFINITY, f64::min);
            let zmax = zs.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
            zmax - zmin > 1.0 && {
                let cx = (t[0][0] + t[1][0] + t[2][0]) as f64 / 3.0;
                let cy = (t[0][1] + t[1][1] + t[2][1]) as f64 / 3.0;
                ((cx - 50.0).powi(2) + (cy - 30.0).powi(2)).sqrt() < 2.0
            }
        })
        .count();
    assert_eq!(plain_h1, 0);
}


fn single_edge_face_step(curve_entity: &str, extra_entities: &str, start_point: &str) -> String {
    format!(
        r#"ISO-10303-21;
HEADER;
ENDSEC;
DATA;
#1 = CARTESIAN_POINT('',(0.0,0.0,0.0));
#2 = DIRECTION('',(0.0,0.0,1.0));
#3 = DIRECTION('',(1.0,0.0,0.0));
#4 = AXIS2_PLACEMENT_3D('',#1,#2,#3);
#5 = PLANE('',#4);
{extra_entities}
#8 = VERTEX_POINT('',{start_point});
#9 = EDGE_CURVE('',#8,#8,{curve_entity},.T.);
#10 = ORIENTED_EDGE('',*,*,#9,.T.);
#11 = EDGE_LOOP('',(#10));
#12 = FACE_OUTER_BOUND('',#11,.T.);
#13 = ADVANCED_FACE('',(#12),#5,.T.);
ENDSEC;
END-ISO-10303-21;
"#
    )
}

#[test]
fn step_import_tessellates_ellipse_edge() {
    let extra = "#6 = ELLIPSE('',#4,3.0,1.5);\n#7 = CARTESIAN_POINT('',(3.0,0.0,0.0));";
    let text = single_edge_face_step("#6", extra, "#7");
    let mesh = parse_step_mesh(&text).expect("parse ellipse STEP");
    assert_eq!(mesh.faces, 1);
    assert_eq!(mesh.skipped_faces, 0, "{:?}", mesh.warnings);
    let n = mesh.triangles.len();
    assert!(n >= 30, "ellipse triangles {n}");
    let area = mesh_surface_area(&mesh);
    // Ellipse area pi*3*1.5 = 14.137; 36-segment inscribed polygon is ~0.5% smaller.
    assert!((area - 14.1).abs() < 0.2, "ellipse area {area}");
    let bb = mesh.bbox.unwrap();
    assert!((bb[0] + 3.0).abs() < 0.02 && (bb[3] - 3.0).abs() < 0.02, "x {:?}", &bb[0..4]);
    assert!((bb[1] + 1.5).abs() < 0.02 && (bb[4] - 1.5).abs() < 0.02, "y {:?}", &bb[0..6]);
}

#[test]
fn step_import_tessellates_bspline_edge() {
    let extra = r#"#20 = CARTESIAN_POINT('',(1.0,0.0,0.0));
#21 = CARTESIAN_POINT('',(0.0,2.0,0.0));
#22 = CARTESIAN_POINT('',(-1.0,0.0,0.0));
#23 = CARTESIAN_POINT('',(0.0,-2.0,0.0));
#24 = CARTESIAN_POINT('',(1.0,0.0,0.0));
#6 = B_SPLINE_CURVE_WITH_KNOTS('',2,(#20,#21,#22,#23,#24),.UNSPECIFIED.,.T.,.F.,(3,1,1,3),(0.0,1.0,2.0,3.0),.UNSPECIFIED.);"#;
    let text = single_edge_face_step("#6", extra, "#20");
    let mesh = parse_step_mesh(&text).expect("parse bspline STEP");
    assert_eq!(mesh.faces, 1);
    assert_eq!(mesh.skipped_faces, 0, "{:?}", mesh.warnings);
    assert!(mesh.triangles.len() >= 20, "bspline triangles {}", mesh.triangles.len());
    let area = mesh_surface_area(&mesh);
    assert!(area > 2.0 && area < 20.0, "bspline closed curve area {area}");
    let bb = mesh.bbox.unwrap();
    assert!(bb[0] > -1.2 && bb[3] < 1.2 && bb[1] > -2.1 && bb[4] < 2.1, "bbox {bb:?}");
    // Curve endpoints are clamped at the control point (1, 0): first sampled point is near it.
    let has_start = mesh.triangles.iter().any(|t| {
        t.iter().any(|p| {
            ((p[0] - 1.0).powi(2) + p[1].powi(2) + p[2].powi(2)).sqrt() < 1e-3
        })
    });
    assert!(has_start, "bspline curve passes through its start control point");
}
