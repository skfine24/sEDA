use seda_cad::{add_track, add_via, move_footprint, set_outline_rect, sync_board};
use seda_core::{LabelKind, NetLabel, Point2, Project, SchSymbol};
use seda_export::{
    board_png_2d, board_png_3d, board_png_3d_with_base, bom_to_xlsx, placement_pdf, pos_to_csv,
    schematic_pdf,
};
use seda_library::Library;
use seda_bom::{build_bom, BomOptions};
use seda_schematic::find_pin_position;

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
