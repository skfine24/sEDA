//! Tolerant `.kicad_pcb` reader for KiCad 9, 10.0.x and 11.

use std::collections::HashMap;
use std::path::Path;

use sha2::{Digest, Sha256};
use seda_routing_core::{
    build_pad_geometry, dist, rotate_ccw, Body3d, Board, CopperLayer, DesignRules, Footprint,
    LayerRole, Net, Pad, PadGeometry, Point2, Side, StackupItem, Track, Via, ViaKind, Zone,
    ZoneFill, SCHEMA_VERSION,
};

use crate::project::{default_netclass, load_project_settings};
use crate::sexpr::SExpr;
use crate::step;
use crate::KicadError;

pub fn parse_board_file(path: &Path) -> Result<Board, KicadError> {
    let bytes = std::fs::read(path)?;
    let revision = hex_sha256(&bytes);
    let text = String::from_utf8_lossy(&bytes);
    let mut board = parse_board_text(&text, &path.to_string_lossy(), &revision)?;
    let project_dir = path.parent().unwrap_or_else(|| Path::new("."));
    let mut settings = load_project_settings(path);
    board.netclasses = settings.netclasses;
    let net_names: Vec<String> = board.nets.iter().map(|n| n.name.clone()).collect();
    crate::project::apply_netclass_patterns(
        &mut board.netclasses,
        &net_names,
        &settings.netclass_patterns,
        &settings.netclass_assignments,
        &mut settings.warnings,
    );
    board.rules = settings.rules;
    board.warnings.extend(settings.warnings);
    let mut dru_warnings = Vec::new();
    board.dru_rules = crate::dru::load_dru_rules(path, &board, &mut dru_warnings);
    board.warnings.extend(dru_warnings);
    attach_3d_heights(&mut board, project_dir);
    Ok(board)
}

pub fn hex_sha256(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

fn f64_of(expr: Option<&SExpr>, idx: usize) -> Option<f64> {
    expr?.f64_at(idx)
}

fn xy_of(expr: &SExpr, key: &str) -> Option<Point2> {
    let c = expr.get(key)?;
    Some(Point2::new(c.f64_at(1)?, c.f64_at(2)?))
}

fn custom_world(p: Point2, center: Point2, rot: f64) -> Point2 {
    rotate_ccw(p, rot).add(center)
}

fn stroke_capsules(points: &[Point2], closed: bool, r: f64) -> Vec<PadGeometry> {
    let mut out = Vec::new();
    if points.len() < 2 || r <= 0.0 {
        return out;
    }
    let n = if closed { points.len() } else { points.len() - 1 };
    for i in 0..n {
        let a = points[i];
        let b = points[(i + 1) % points.len()];
        if dist(a, b) > 1e-9 {
            out.push(PadGeometry::Capsule { a, b, r });
        }
    }
    out
}

/// Build exact copper geometry for a KiCad `(pad ... custom ...)` from its
/// anchor option and `(primitives ...)` children (gr_poly, gr_line, gr_circle,
/// gr_rect, gr_arc). Primitive coordinates are pad-local and rotated by the
/// pad's absolute orientation (`rot`) around the pad centre (`center`).
/// Returns `None` when no primitive could be interpreted (caller falls back to
/// the bounding rectangle with a warning).
#[allow(clippy::too_many_arguments)]
fn build_custom_pad_geometry(
    pad_expr: &SExpr,
    center: Point2,
    rot: f64,
    sx: f64,
    sy: f64,
    drill: f64,
    reference: &str,
    number: &str,
    warnings: &mut Vec<String>,
) -> Option<PadGeometry> {
    let anchor = pad_expr
        .get("options")
        .and_then(|o| o.get("anchor"))
        .and_then(|a| a.atom_at(1))
        .unwrap_or("circle");
    let anchor_shape = if anchor == "rect" { "rect" } else { "circle" };
    let mut shapes: Vec<PadGeometry> = Vec::new();
    if sx > 0.0 && sy > 0.0 {
        shapes.push(build_pad_geometry(
            anchor_shape,
            center.x,
            center.y,
            sx,
            sy,
            rot,
            0.0,
            drill,
        ));
    }
    let Some(prims) = pad_expr.get("primitives") else {
        return None;
    };
    let mut parsed = 0usize;
    let mut unsupported: std::collections::BTreeSet<String> = Default::default();
    for child in prims.children() {
        let Some(head) = child.head() else {
            continue;
        };
        match head {
            "gr_poly" => {
                let mut pts: Vec<Point2> = Vec::new();
                if let Some(pts_expr) = child.get("pts") {
                    for xy in pts_expr.get_all("xy") {
                        if let (Some(x), Some(y)) = (xy.f64_at(1), xy.f64_at(2)) {
                            pts.push(custom_world(Point2::new(x, y), center, rot));
                        }
                    }
                }
                if pts.len() < 3 {
                    continue;
                }
                let width = f64_of(child.get("width"), 1).unwrap_or(0.0).max(0.0);
                let stroke = width * 0.5;
                let fill = child
                    .get("fill")
                    .and_then(|f| f.atom_at(1))
                    .map(|v| v == "yes" || v == "solid")
                    .unwrap_or(true);
                if fill || width <= 0.0 {
                    shapes.push(PadGeometry::Polygon {
                        points: pts,
                        stroke,
                    });
                } else {
                    let caps = stroke_capsules(&pts, true, stroke);
                    if !caps.is_empty() {
                        shapes.push(PadGeometry::Custom { shapes: caps });
                    }
                }
                parsed += 1;
            }
            "gr_line" => {
                let (Some(s), Some(e)) = (xy_of(child, "start"), xy_of(child, "end")) else {
                    continue;
                };
                let width = f64_of(child.get("width"), 1).unwrap_or(0.0).max(0.0);
                if width <= 0.0 {
                    continue;
                }
                shapes.push(PadGeometry::Capsule {
                    a: custom_world(s, center, rot),
                    b: custom_world(e, center, rot),
                    r: width * 0.5,
                });
                parsed += 1;
            }
            "gr_circle" => {
                let (Some(c), Some(e)) = (xy_of(child, "center"), xy_of(child, "end")) else {
                    continue;
                };
                let width = f64_of(child.get("width"), 1).unwrap_or(0.0).max(0.0);
                let r = dist(c, e) + width * 0.5;
                if r <= 1e-9 {
                    continue;
                }
                shapes.push(PadGeometry::Circle {
                    center: custom_world(c, center, rot),
                    r,
                });
                parsed += 1;
            }
            "gr_rect" => {
                let (Some(s), Some(e)) = (xy_of(child, "start"), xy_of(child, "end")) else {
                    continue;
                };
                let width = f64_of(child.get("width"), 1).unwrap_or(0.0).max(0.0);
                let stroke = width * 0.5;
                let fill = child
                    .get("fill")
                    .and_then(|f| f.atom_at(1))
                    .map(|v| v == "yes" || v == "solid")
                    .unwrap_or(true);
                let lc = Point2::new((s.x + e.x) * 0.5, (s.y + e.y) * 0.5);
                let wc = custom_world(lc, center, rot);
                let hw = (e.x - s.x).abs() * 0.5;
                let hh = (e.y - s.y).abs() * 0.5;
                if !fill && width > 0.0 {
                    let corners = [
                        Point2::new(s.x, s.y),
                        Point2::new(e.x, s.y),
                        Point2::new(e.x, e.y),
                        Point2::new(s.x, e.y),
                    ];
                    let world: Vec<Point2> =
                        corners.iter().map(|p| custom_world(*p, center, rot)).collect();
                    let caps = stroke_capsules(&world, true, stroke);
                    if !caps.is_empty() {
                        shapes.push(PadGeometry::Custom { shapes: caps });
                    }
                } else {
                    shapes.push(PadGeometry::RoundedRect {
                        center: wc,
                        half_w: hw + stroke,
                        half_h: hh + stroke,
                        rot_deg: rot,
                        r_corner: stroke,
                    });
                }
                parsed += 1;
            }
            "gr_arc" => {
                let (Some(s), Some(m), Some(e)) = (
                    xy_of(child, "start"),
                    xy_of(child, "mid"),
                    xy_of(child, "end"),
                ) else {
                    continue;
                };
                let width = f64_of(child.get("width"), 1).unwrap_or(0.0).max(0.0);
                if width <= 0.0 {
                    continue;
                }
                let local = arc_points(s, m, e, 12);
                let world: Vec<Point2> =
                    local.iter().map(|p| custom_world(*p, center, rot)).collect();
                let caps = stroke_capsules(&world, false, width * 0.5);
                if !caps.is_empty() {
                    shapes.push(PadGeometry::Custom { shapes: caps });
                }
                parsed += 1;
            }
            other => {
                unsupported.insert(other.to_string());
            }
        }
    }
    if !unsupported.is_empty() {
        warnings.push(format!(
            "{reference}.{number}: custom pad primitive(s) {:?} not supported; ignored",
            unsupported.iter().collect::<Vec<_>>()
        ));
    }
    if parsed == 0 || shapes.is_empty() {
        return None;
    }
    Some(PadGeometry::Custom { shapes })
}

fn net_from_expr(expr: &SExpr, net_names: &HashMap<i64, String>) -> String {
    if let Some(net) = expr.get("net") {
        if let Some(items) = net.as_list() {
            match items.len() {
                2 => {
                    // Legacy/numeric code-only form `(net 4)` emitted by some
                    // KiCad writers (including sEDA mirrors): resolve the code
                    // through the board net table, falling back to the atom for
                    // KiCad 11 single-name `(net "GND")` syntax.
                    if let Some(atom) = items[1].as_atom() {
                        if let Ok(code) = atom.parse::<i64>() {
                            if let Some(name) = net_names.get(&code) {
                                return name.clone();
                            }
                        }
                        return atom.to_string();
                    }
                    return String::new();
                }
                3 => {
                    if let Some(code) = items[1].as_atom().and_then(|s| s.parse::<i64>().ok()) {
                        return net_names
                            .get(&code)
                            .cloned()
                            .or_else(|| items[2].as_atom().map(|s| s.to_string()))
                            .unwrap_or_default();
                    }
                    return items[2].as_atom().unwrap_or("").to_string();
                }
                _ => {}
            }
        } else if let Some(atom) = net.as_atom() {
            if let Ok(code) = atom.parse::<i64>() {
                return net_names.get(&code).cloned().unwrap_or_default();
            }
            return atom.to_string();
        }
    }
    if let Some(name) = expr.get("net_name").and_then(|n| n.atom_at(1)) {
        return name.to_string();
    }
    String::new()
}

fn copper_names_from_layers(expr: &SExpr, all: &[String]) -> Vec<usize> {
    let mut out = Vec::new();
    if let Some(layers) = expr.get("layers") {
        for atom in layers.atoms() {
            match atom {
                "*.Cu" => {
                    for i in 0..all.len() {
                        out.push(i);
                    }
                }
                "F&B.Cu" => {
                    if !all.is_empty() {
                        out.push(0);
                        out.push(all.len() - 1);
                    }
                }
                _ => {
                    if let Some(idx) = all.iter().position(|n| n == atom) {
                        out.push(idx);
                    }
                }
            }
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

pub fn parse_board_text(text: &str, source: &str, revision: &str) -> Result<Board, KicadError> {
    let root = SExpr::parse(text)?;
    if root.head() != Some("kicad_pcb") {
        return Err(KicadError::NotBoard(format!(
            "root list is {:?}, expected kicad_pcb",
            root.head()
        )));
    }
    let mut warnings: Vec<String> = Vec::new();
    let kicad_version = root
        .get("version")
        .and_then(|v| v.atom_at(1))
        .and_then(|s| s.parse::<u32>().ok());
    let generator_version = root
        .get("generator_version")
        .and_then(|v| v.atom_at(1))
        .map(|s| s.to_string());
    let thickness_mm = root
        .get("general")
        .and_then(|g| f64_of(g.get("thickness"), 1))
        .unwrap_or(1.6);

    // --- copper stack ------------------------------------------------------
    let mut copper_entries: Vec<(String, LayerRole)> = Vec::new();
    if let Some(layers) = root.get("layers") {
        for entry in layers.children() {
            let Some(items) = entry.as_list() else { continue };
            let name = items
                .iter()
                .skip(1)
                .find_map(|i| i.as_atom())
                .unwrap_or("");
            if !name.ends_with(".Cu") {
                continue;
            }
            let kind = items
                .iter()
                .skip(2)
                .find_map(|i| i.as_atom())
                .unwrap_or("signal");
            let role = match kind {
                "power" => LayerRole::Plane,
                "mixed" => LayerRole::Mixed,
                _ => LayerRole::Signal,
            };
            copper_entries.push((name.to_string(), role));
        }
    }
    copper_entries.sort_by_key(|(name, _)| copper_sort_key(name));
    copper_entries.dedup_by(|a, b| a.0 == b.0);
    if copper_entries.is_empty() {
        copper_entries.push(("F.Cu".into(), LayerRole::Signal));
        copper_entries.push(("B.Cu".into(), LayerRole::Signal));
        warnings.push("no copper layers declared; assumed 2-layer F.Cu/B.Cu".into());
    }
    let all_copper: Vec<String> = copper_entries.iter().map(|(n, _)| n.clone()).collect();
    let copper_count = all_copper.len();

    // --- stackup -----------------------------------------------------------
    let mut stackup: Vec<StackupItem> = Vec::new();
    if let Some(items) = root
        .get("setup")
        .and_then(|s| s.get("stackup"))
        .map(|s| s.children())
    {
        for item in items {
            if item.head() != Some("layer") {
                continue;
            }
            let name = item.atom_at(1).unwrap_or("").to_string();
            let kind_raw = item
                .get("type")
                .and_then(|t| t.atom_at(1))
                .unwrap_or("")
                .to_ascii_lowercase();
            let is_copper = kind_raw.contains("copper") || name.ends_with(".Cu");
            let kind = if is_copper {
                "copper"
            } else if kind_raw.is_empty() {
                continue;
            } else {
                "dielectric"
            };
            if kind == "dielectric"
                && (kind_raw.contains("silk")
                    || kind_raw.contains("paste")
                    || kind_raw.contains("mask")
                    || kind_raw.contains("resist"))
            {
                continue;
            }
            let thickness = f64_of(item.get("thickness"), 1).unwrap_or(0.0);
            let epsilon_r = f64_of(item.get("epsilon_r"), 1);
            let material = item
                .get("material")
                .and_then(|m| m.atom_at(1))
                .map(|s| s.to_string());
            stackup.push(StackupItem {
                name: name.clone(),
                kind: kind.to_string(),
                thickness_mm: thickness,
                epsilon_r,
                material,
            });
        }
    }
    let mut copper_layers: Vec<CopperLayer> = Vec::new();
    for (idx, (name, role)) in copper_entries.iter().enumerate() {
        let thickness = stackup
            .iter()
            .find(|s| s.kind == "copper" && &s.name == name)
            .map(|s| s.thickness_mm)
            .filter(|t| *t > 0.0)
            .unwrap_or(0.035);
        copper_layers.push(CopperLayer {
            name: name.clone(),
            stack_index: idx,
            thickness_mm: thickness,
            role: *role,
        });
    }

    // --- nets --------------------------------------------------------------
    let mut net_names: HashMap<i64, String> = HashMap::new();
    let mut declared_nets: Vec<String> = Vec::new();
    for net in root.get_all("net") {
        if let Some(items) = net.as_list() {
            match items.len() {
                2 => {
                    if let Some(name) = items[1].as_atom() {
                        declared_nets.push(name.to_string());
                    }
                }
                3 => {
                    if let (Some(code), Some(name)) =
                        (items[1].as_atom(), items[2].as_atom())
                    {
                        if let Ok(code) = code.parse::<i64>() {
                            net_names.insert(code, name.to_string());
                        }
                        declared_nets.push(name.to_string());
                    }
                }
                _ => {}
            }
        }
    }

    // --- footprints & pads --------------------------------------------------
    let mut footprints: Vec<Footprint> = Vec::new();
    let mut pads: Vec<Pad> = Vec::new();
    let mut unknown_shapes: std::collections::BTreeMap<String, usize> = Default::default();
    for fp_expr in root.get_all("footprint") {
        let lib_id = fp_expr.atom_at(1).unwrap_or("").to_string();
        let layer = fp_expr.get("layer").and_then(|l| l.atom_at(1)).unwrap_or("F.Cu");
        let side = if layer == "B.Cu" { Side::Bottom } else { Side::Top };
        let at = fp_expr.get("at");
        let fx = at.and_then(|a| a.f64_at(1)).unwrap_or(0.0);
        let fy = at.and_then(|a| a.f64_at(2)).unwrap_or(0.0);
        let frot = at.and_then(|a| a.f64_at(3)).unwrap_or(0.0);

        let mut reference = String::new();
        let mut value = String::new();
        for prop in fp_expr.get_all("property") {
            match prop.atom_at(1) {
                Some("Reference") => reference = prop.atom_at(2).unwrap_or("").to_string(),
                Some("Value") => value = prop.atom_at(2).unwrap_or("").to_string(),
                _ => {}
            }
        }
        for text in fp_expr.get_all("fp_text") {
            match text.atom_at(1) {
                Some("reference") if reference.is_empty() => {
                    reference = text.atom_at(2).unwrap_or("").to_string()
                }
                Some("value") if value.is_empty() => {
                    value = text.atom_at(2).unwrap_or("").to_string()
                }
                _ => {}
            }
        }

        let mut attributes: Vec<String> = Vec::new();
        for attr in fp_expr.get_all("attr") {
            for atom in attr.atoms() {
                attributes.push(atom.to_string());
            }
        }
        let locked = attributes.iter().any(|a| a == "locked" || a == "lock")
            || fp_expr
                .get("locked")
                .and_then(|l| l.atom_at(1))
                .map(|v| v == "yes" || v == "true")
                .unwrap_or(false);

        let fp_pos = Point2::new(fx, fy);
        let (courtyard_bbox, courtyard_polygon) = footprint_courtyard(fp_expr, fp_pos, frot);

        let model = fp_expr.get("model");
        let (body_height, model_path) = parse_model_info(model, &mut warnings);

        footprints.push(Footprint {
            reference: reference.clone(),
            value,
            lib_id,
            x: fx,
            y: fy,
            rotation: frot,
            side,
            locked,
            courtyard_bbox,
            courtyard_polygon,
            body: Body3d {
                height_mm: body_height,
                source: if body_height > 0.0 { "step_bbox".into() } else { "none".into() },
                model: model_path,
            },
            attributes,
        });

        for pad_expr in fp_expr.get_all("pad") {
            let number = pad_expr.atom_at(1).unwrap_or("").to_string();
            let pad_type = pad_expr.atom_at(2).unwrap_or("smd");
            let shape = pad_expr.atom_at(3).unwrap_or("rect").to_string();
            let pat = pad_expr.get("at");
            let dx = pat.and_then(|a| a.f64_at(1)).unwrap_or(0.0);
            let dy = pat.and_then(|a| a.f64_at(2)).unwrap_or(0.0);
            let prot_abs = pat.and_then(|a| a.f64_at(3)).unwrap_or(frot);
            let wc = rotate_ccw(Point2::new(dx, dy), frot).add(fp_pos);
            let size = pad_expr.get("size");
            let sx = size.and_then(|s| s.f64_at(1)).unwrap_or(0.0);
            let sy = size.and_then(|s| s.f64_at(2)).unwrap_or(0.0);
            let mut drill = 0.0_f64;
            if let Some(d) = pad_expr.get("drill") {
                for atom in d.atoms() {
                    if let Ok(v) = atom.parse::<f64>() {
                        drill = drill.max(v);
                    }
                }
            }
            let roundrect_ratio = f64_of(pad_expr.get("roundrect_rratio"), 1).unwrap_or(0.25);
            let smd = pad_type == "smd" || pad_type == "connect";
            let npth = pad_type == "np_thru_hole";
            let mut layers = copper_names_from_layers(pad_expr, &all_copper);
            if npth {
                // Non-plated holes have no copper; they remain in the pad list as
                // drilled-hole obstacles only (drill > 0, layers empty).
                layers.clear();
            } else if !smd || drill > 0.0 {
                layers = (0..copper_count).collect();
            } else if layers.is_empty() {
                // SMD pad with no copper layer (for example QFN EPAD paste
                // windows declared only on F.Paste): not copper, skip it so it
                // never becomes a phantom obstacle.
                continue;
            }
            let geometry = if shape == "custom" {
                match build_custom_pad_geometry(
                    pad_expr,
                    wc,
                    prot_abs,
                    sx,
                    sy,
                    drill,
                    &reference,
                    &number,
                    &mut warnings,
                ) {
                    Some(g) => g,
                    None => {
                        *unknown_shapes.entry(shape.clone()).or_default() += 1;
                        build_pad_geometry(
                            &shape,
                            wc.x,
                            wc.y,
                            sx,
                            sy,
                            prot_abs,
                            roundrect_ratio,
                            drill,
                        )
                    }
                }
            } else {
                let g = build_pad_geometry(
                    &shape, wc.x, wc.y, sx, sy, prot_abs, roundrect_ratio, drill,
                );
                if !matches!(shape.as_str(), "circle" | "rect" | "roundrect" | "oval") {
                    *unknown_shapes.entry(shape.clone()).or_default() += 1;
                }
                g
            };
            let net = net_from_expr(pad_expr, &net_names);
            pads.push(Pad {
                id: format!("{}.{}", reference, number),
                reference: reference.clone(),
                number,
                net,
                x: wc.x,
                y: wc.y,
                rotation: prot_abs,
                shape,
                drill_mm: drill,
                layers,
                smd,
                geometry,
            });
        }
    }
    for (shape, count) in unknown_shapes {
        warnings.push(format!(
            "{count} pad(s) with shape '{shape}' approximated as bounding rectangle"
        ));
    }

    // --- tracks, arcs, vias ------------------------------------------------
    let mut tracks: Vec<Track> = Vec::new();
    for seg in root.get_all("segment") {
        let layer_name = seg.get("layer").and_then(|l| l.atom_at(1)).unwrap_or("");
        let Some(layer) = all_copper.iter().position(|n| n == layer_name) else {
            continue;
        };
        let (Some(start), Some(end)) = (xy_of(seg, "start"), xy_of(seg, "end")) else {
            continue;
        };
        tracks.push(Track {
            net: net_from_expr(seg, &net_names),
            layer,
            width: f64_of(seg.get("width"), 1).unwrap_or(0.2),
            points: vec![start, end],
            uuid: seg.get("uuid").and_then(|u| u.atom_at(1)).map(|s| s.to_string()),
            pad_entry: false,
        });
    }
    for arc in root.get_all("arc") {
        let layer_name = arc.get("layer").and_then(|l| l.atom_at(1)).unwrap_or("");
        let Some(layer) = all_copper.iter().position(|n| n == layer_name) else {
            continue;
        };
        let (Some(start), Some(mid), Some(end)) =
            (xy_of(arc, "start"), xy_of(arc, "mid"), xy_of(arc, "end"))
        else {
            continue;
        };
        tracks.push(Track {
            net: net_from_expr(arc, &net_names),
            layer,
            width: f64_of(arc.get("width"), 1).unwrap_or(0.2),
            points: arc_points(start, mid, end, 12),
            uuid: arc.get("uuid").and_then(|u| u.atom_at(1)).map(|s| s.to_string()),
            pad_entry: false,
        });
    }
    let mut vias: Vec<Via> = Vec::new();
    for via in root.get_all("via") {
        let Some(at) = xy_of(via, "at") else { continue };
        let spans: Vec<&str> = via
            .get("layers")
            .map(|l| l.atoms())
            .unwrap_or_default();
        let mut layers: Vec<usize> = Vec::new();
        if spans.len() >= 2 {
            let a = all_copper.iter().position(|n| n == spans[0]);
            let b = all_copper.iter().position(|n| n == spans[1]);
            if let (Some(a), Some(b)) = (a, b) {
                let lo = a.min(b);
                let hi = a.max(b);
                layers = (lo..=hi).collect();
            }
        }
        if layers.is_empty() {
            layers = (0..copper_count).collect();
        }
        let full_span = layers.len() == copper_count
            && layers.first() == Some(&0)
            && layers.last() == Some(&(copper_count.saturating_sub(1)));
        let kind = match via.atom_at(1) {
            Some("micro") => ViaKind::Micro,
            Some("blind") => ViaKind::Blind,
            Some("buried") => ViaKind::Buried,
            _ if !full_span && layers.len() >= 2 => {
                if layers.first().copied().unwrap_or(0) > 0
                    && layers.last().copied().unwrap_or(0) + 1 < copper_count
                {
                    ViaKind::Buried
                } else {
                    ViaKind::Blind
                }
            }
            _ => ViaKind::Through,
        };
        vias.push(Via {
            net: net_from_expr(via, &net_names),
            x: at.x,
            y: at.y,
            diameter: f64_of(via.get("size"), 1).unwrap_or(0.6),
            drill: f64_of(via.get("drill"), 1).unwrap_or(0.3),
            layers,
            uuid: via.get("uuid").and_then(|u| u.atom_at(1)).map(|s| s.to_string()),
            kind,
        });
    }

    // --- zones -------------------------------------------------------------
    let mut zones: Vec<Zone> = Vec::new();
    for zone in root.get_all("zone") {
        let mut layers = Vec::new();
        if let Some(l) = zone.get("layers") {
            for atom in l.atoms() {
                match atom {
                    "*.Cu" => layers.extend(0..copper_count),
                    "F&B.Cu" => {
                        layers.push(0);
                        layers.push(copper_count - 1);
                    }
                    name => {
                        if let Some(i) = all_copper.iter().position(|n| n == name) {
                            layers.push(i);
                        }
                    }
                }
            }
        } else if let Some(l) = zone.get("layer").and_then(|l| l.atom_at(1)) {
            if let Some(i) = all_copper.iter().position(|n| n == l) {
                layers.push(i);
            }
        }
        layers.sort_unstable();
        layers.dedup();
        let mut polygon: Vec<Point2> = Vec::new();
        if let Some(pts) = zone
            .get("polygon")
            .and_then(|p| p.get("pts"))
        {
            for xy in pts.get_all("xy") {
                if let (Some(x), Some(y)) = (xy.f64_at(1), xy.f64_at(2)) {
                    polygon.push(Point2::new(x, y));
                }
            }
        }
        if polygon.len() < 3 && !zone.get("keepout").is_some() {
            continue;
        }
        // Saved zone fills: multiple `filled_polygon` children per layer, each
        // an island polygon of actual filled copper.
        let mut filled: Vec<ZoneFill> = Vec::new();
        for fp in zone.get_all("filled_polygon") {
            let fill_layer = fp
                .get("layer")
                .and_then(|l| l.atom_at(1))
                .and_then(|name| all_copper.iter().position(|n| n == name))
                .or_else(|| layers.first().copied());
            let Some(fill_layer) = fill_layer else {
                continue;
            };
            let mut poly: Vec<Point2> = Vec::new();
            if let Some(pts) = fp.get("pts") {
                for xy in pts.get_all("xy") {
                    if let (Some(x), Some(y)) = (xy.f64_at(1), xy.f64_at(2)) {
                        poly.push(Point2::new(x, y));
                    }
                }
            }
            if poly.len() >= 3 {
                filled.push(ZoneFill {
                    layer: fill_layer,
                    polygon: poly,
                });
            }
        }
        zones.push(Zone {
            net: net_from_expr(zone, &net_names),
            layers,
            name: zone
                .get("name")
                .and_then(|n| n.atom_at(1))
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string()),
            keepout: zone.get("keepout").is_some(),
            clearance_mm: zone
                .get("connect_pads")
                .and_then(|c| c.get("clearance"))
                .and_then(|c| c.f64_at(1))
                .unwrap_or(0.5),
            polygon,
            filled,
        });
    }

    // --- outline -----------------------------------------------------------
    let (outline, outline_closed) = extract_outline(&root, &mut warnings);

    // --- nets --------------------------------------------------------------
    let mut net_map: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    for pad in &pads {
        if !pad.net.is_empty() {
            net_map.entry(pad.net.clone()).or_default().push(pad.id.clone());
        }
    }
    for name in declared_nets {
        if !name.is_empty() {
            net_map.entry(name).or_default();
        }
    }
    for pad in &pads {
        if !pad.net.is_empty() {
            net_map.entry(pad.net.clone()).or_default();
        }
    }
    for v in net_map.values_mut() {
        v.sort();
        v.dedup();
    }
    let nets: Vec<Net> = net_map
        .into_iter()
        .map(|(name, pads)| Net { name, pads })
        .collect();

    let default_nc = vec![default_netclass()];

    Ok(Board {
        schema: SCHEMA_VERSION.to_string(),
        source: source.to_string(),
        revision: revision.to_string(),
        kicad_version,
        generator_version,
        thickness_mm,
        copper_layers,
        stackup,
        outline,
        outline_closed,
        footprints,
        pads,
        nets,
        tracks,
        vias,
        zones,
        netclasses: default_nc,
        rules: DesignRules::default(),
        dru_rules: Vec::new(),
        warnings,
    })
}

fn copper_sort_key(name: &str) -> (u8, u32) {
    if name == "F.Cu" {
        (0, 0)
    } else if name == "B.Cu" {
        (2, 0)
    } else {
        let num = name
            .trim_start_matches("In")
            .trim_end_matches(".Cu")
            .parse::<u32>()
            .unwrap_or(999);
        (1, num)
    }
}

fn footprint_courtyard(fp: &SExpr, pos: Point2, rot: f64) -> (Option<[f64; 4]>, Vec<Point2>) {
    let mut pts: Vec<Point2> = Vec::new();
    for child in fp.children() {
        let head = child.head().unwrap_or("");
        if !matches!(head, "fp_line" | "fp_rect" | "fp_arc" | "fp_circle" | "fp_poly") {
            continue;
        }
        let Some(layer) = child.get("layer").and_then(|l| l.atom_at(1)) else {
            continue;
        };
        if !layer.contains("CrtYd") {
            continue;
        }
        match head {
            "fp_line" => {
                if let (Some(s), Some(e)) = (xy_of(child, "start"), xy_of(child, "end")) {
                    pts.push(s);
                    pts.push(e);
                }
            }
            "fp_rect" => {
                if let (Some(s), Some(e)) = (xy_of(child, "start"), xy_of(child, "end")) {
                    pts.extend([
                        s,
                        Point2::new(e.x, s.y),
                        e,
                        Point2::new(s.x, e.y),
                    ]);
                }
            }
            "fp_arc" => {
                if let (Some(s), Some(m), Some(e)) = (
                    xy_of(child, "start"),
                    xy_of(child, "mid"),
                    xy_of(child, "end"),
                ) {
                    pts.extend(arc_points(s, m, e, 8));
                }
            }
            "fp_circle" => {
                if let (Some(c), Some(e)) = (xy_of(child, "center"), xy_of(child, "end")) {
                    let r = dist(c, e);
                    pts.extend([
                        Point2::new(c.x - r, c.y - r),
                        Point2::new(c.x + r, c.y + r),
                    ]);
                }
            }
            "fp_poly" => {
                if let Some(pts_node) = child.get("pts") {
                    for xy in pts_node.get_all("xy") {
                        if let (Some(x), Some(y)) = (xy.f64_at(1), xy.f64_at(2)) {
                            pts.push(Point2::new(x, y));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if pts.is_empty() {
        return (None, Vec::new());
    }
    let mut bb = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    let mut world: Vec<Point2> = Vec::with_capacity(pts.len());
    for p in pts {
        let w = rotate_ccw(p, rot).add(pos);
        bb[0] = bb[0].min(w.x);
        bb[1] = bb[1].min(w.y);
        bb[2] = bb[2].max(w.x);
        bb[3] = bb[3].max(w.y);
        world.push(w);
    }
    let poly = seda_routing_core::convex_hull_points(&world);
    (Some(bb), poly)
}

fn parse_model_info(model: Option<&SExpr>, _warnings: &mut Vec<String>) -> (f64, Option<String>) {
    let Some(model) = model else {
        return (0.0, None);
    };
    let path = model.atom_at(1).unwrap_or("").to_string();
    let offset = model
        .get("offset")
        .and_then(|o| o.get("xyz"))
        .map(|x| [x.f64_at(1).unwrap_or(0.0), x.f64_at(2).unwrap_or(0.0), x.f64_at(3).unwrap_or(0.0)])
        .unwrap_or([0.0; 3]);
    let scale = model
        .get("scale")
        .and_then(|o| o.get("xyz"))
        .map(|x| [x.f64_at(1).unwrap_or(1.0), x.f64_at(2).unwrap_or(1.0), x.f64_at(3).unwrap_or(1.0)])
        .unwrap_or([1.0; 3]);
    // Height is resolved later once the project directory is known; encode
    // offset/scale into the placeholder by not computing here.
    let _ = (offset, scale);
    (0.0, if path.is_empty() { None } else { Some(path) })
}

fn attach_3d_heights(board: &mut Board, project_dir: &Path) {
    let mut cache: HashMap<String, Option<(f64, f64)>> = HashMap::new();
    let mut missing = 0usize;
    let mut resolved = 0usize;
    for fp in &mut board.footprints {
        let Some(model) = fp.body.model.clone() else {
            missing += 1;
            continue;
        };
        // Re-read offset/scale from the board text is avoided: defaults are
        // identity for KiCad library models (offset 0, scale 1).
        let Some(path) = step::resolve_model(&model, project_dir) else {
            missing += 1;
            continue;
        };
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !matches!(ext.as_str(), "step" | "stp") {
            missing += 1;
            continue;
        }
        let key = path.to_string_lossy().to_string();
        let range = *cache
            .entry(key)
            .or_insert_with(|| step::step_z_range(&path));
        if let Some((zmin, zmax)) = range {
            let height = (zmax - zmin).max(0.0);
            fp.body.height_mm = height;
            fp.body.source = "step_bbox".into();
            resolved += 1;
        } else {
            missing += 1;
        }
    }
    if missing > 0 {
        board.warnings.push(format!(
            "{missing} footprint(s) have no readable STEP 3D model; body height unavailable (0 mm) — 3D height checks are skipped for them"
        ));
    }
    if resolved > 0 {
        board
            .warnings
            .push(format!("3D body height extracted from STEP bbox for {resolved} footprint(s)"));
    }
}

/// Discretize the circular arc through three points.
pub fn arc_points(start: Point2, mid: Point2, end: Point2, steps: usize) -> Vec<Point2> {
    let ax = start.x;
    let ay = start.y;
    let bx = mid.x;
    let by = mid.y;
    let cx = end.x;
    let cy = end.y;
    let d = 2.0 * (ax * (by - cy) + bx * (cy - ay) + cx * (ay - by));
    if d.abs() < 1e-12 {
        return vec![start, mid, end];
    }
    let a2 = ax * ax + ay * ay;
    let b2 = bx * bx + by * by;
    let c2 = cx * cx + cy * cy;
    let ux = (a2 * (by - cy) + b2 * (cy - ay) + c2 * (ay - by)) / d;
    let uy = (a2 * (cx - bx) + b2 * (ax - cx) + c2 * (bx - ax)) / d;
    let center = Point2::new(ux, uy);
    let r = dist(center, start);
    let a0 = (start.y - center.y).atan2(start.x - center.x);
    let a1 = (mid.y - center.y).atan2(mid.x - center.x);
    let a2a = (end.y - center.y).atan2(end.x - center.x);
    let tau = 2.0 * std::f64::consts::PI;
    let norm = |a: f64| ((a % tau) + tau) % tau;
    let ccw_end = norm(a2a - a0);
    let ccw_mid = norm(a1 - a0);
    let sweep = if ccw_mid <= ccw_end + 1e-9 {
        ccw_end
    } else {
        ccw_end - tau
    };
    let n = steps.max(2);
    (0..=n)
        .map(|i| {
            let a = a0 + sweep * i as f64 / n as f64;
            Point2::new(center.x + r * a.cos(), center.y + r * a.sin())
        })
        .collect()
}

fn collect_edge_segments(root: &SExpr, warnings: &mut Vec<String>) -> Vec<(Point2, Point2)> {
    let mut segs: Vec<(Point2, Point2)> = Vec::new();
    let Some(layers) = root.get("layers") else {
        return segs;
    };
    let _ = layers;
    for child in root.children() {
        let head = child.head().unwrap_or("");
        if !head.starts_with("gr_") {
            continue;
        }
        let Some(layer) = child.get("layer").and_then(|l| l.atom_at(1)) else {
            continue;
        };
        if layer != "Edge.Cuts" {
            continue;
        }
        match head {
            "gr_line" => {
                if let (Some(s), Some(e)) = (xy_of(child, "start"), xy_of(child, "end")) {
                    segs.push((s, e));
                }
            }
            "gr_rect" => {
                if let (Some(s), Some(e)) = (xy_of(child, "start"), xy_of(child, "end")) {
                    let p1 = s;
                    let p2 = Point2::new(e.x, s.y);
                    let p3 = e;
                    let p4 = Point2::new(s.x, e.y);
                    segs.extend([(p1, p2), (p2, p3), (p3, p4), (p4, p1)]);
                }
            }
            "gr_arc" => {
                if let (Some(s), Some(m), Some(e)) = (
                    xy_of(child, "start"),
                    xy_of(child, "mid"),
                    xy_of(child, "end"),
                ) {
                    let pts = arc_points(s, m, e, 24);
                    for w in pts.windows(2) {
                        segs.push((w[0], w[1]));
                    }
                }
            }
            "gr_circle" => {
                if let (Some(c), Some(e)) = (xy_of(child, "center"), xy_of(child, "end")) {
                    let r = dist(c, e);
                    let n = 48;
                    for i in 0..n {
                        let t0 = 2.0 * std::f64::consts::PI * i as f64 / n as f64;
                        let t1 = 2.0 * std::f64::consts::PI * (i + 1) as f64 / n as f64;
                        segs.push((
                            Point2::new(c.x + r * t0.cos(), c.y + r * t0.sin()),
                            Point2::new(c.x + r * t1.cos(), c.y + r * t1.sin()),
                        ));
                    }
                }
            }
            "gr_poly" => {
                if let Some(pts) = child.get("pts") {
                    let pts: Vec<Point2> = pts
                        .get_all("xy")
                        .filter_map(|xy| Some(Point2::new(xy.f64_at(1)?, xy.f64_at(2)?)))
                        .collect();
                    for w in pts.windows(2) {
                        segs.push((w[0], w[1]));
                    }
                    if pts.len() >= 3 {
                        segs.push((*pts.last().unwrap(), pts[0]));
                    }
                }
            }
            other => {
                warnings.push(format!("unsupported Edge.Cuts primitive '{other}' ignored"));
            }
        }
    }
    segs
}

fn extract_outline(root: &SExpr, warnings: &mut Vec<String>) -> (Vec<Vec<Point2>>, bool) {
    let segs = collect_edge_segments(root, warnings);
    if segs.is_empty() {
        warnings.push("no Edge.Cuts outline found; routing region is unbounded".into());
        return (vec![], false);
    }
    // Cluster endpoints into vertices.
    let mut verts: Vec<Point2> = Vec::new();
    let mut vertex_of = |p: Point2| -> usize {
        if let Some(i) = verts.iter().position(|v| dist(*v, p) < 0.02) {
            return i;
        }
        verts.push(p);
        verts.len() - 1
    };
    let mut edges: Vec<(usize, usize, Point2, Point2)> = Vec::new();
    for (a, b) in &segs {
        if dist(*a, *b) < 1e-6 {
            continue;
        }
        let u = vertex_of(*a);
        let v = vertex_of(*b);
        if u != v {
            edges.push((u, v, *a, *b));
        }
    }
    let mut adjacency: Vec<Vec<usize>> = vec![Vec::new(); verts.len()];
    for (i, e) in edges.iter().enumerate() {
        adjacency[e.0].push(i);
        adjacency[e.1].push(i);
    }
    let mut used = vec![false; edges.len()];
    let mut loops: Vec<Vec<Point2>> = Vec::new();
    let mut all_closed = true;
    for start_edge in 0..edges.len() {
        if used[start_edge] {
            continue;
        }
        let start_v = edges[start_edge].0;
        let mut cur_edge = start_edge;
        let mut cur_v = start_v;
        let mut pts: Vec<Point2> = Vec::new();
        let mut closed = false;
        loop {
            used[cur_edge] = true;
            let e = edges[cur_edge];
            pts.push(verts[cur_v]);
            let next_v = if e.0 == cur_v { e.1 } else { e.0 };
            cur_v = next_v;
            if cur_v == start_v {
                closed = true;
                break;
            }
            let Some(next_edge) = adjacency[cur_v].iter().copied().find(|i| !used[*i]) else {
                pts.push(verts[cur_v]);
                break;
            };
            cur_edge = next_edge;
        }
        if closed {
            if pts.len() >= 3 {
                loops.push(pts);
            }
        } else {
            all_closed = false;
            warnings.push("Edge.Cuts outline has open segment(s); convex hull used as fallback".into());
            if pts.len() >= 3 {
                loops.push(convex_hull(&pts));
            }
        }
    }
    loops.sort_by(|a, b| {
        seda_routing_core::polygon_area(b)
            .partial_cmp(&seda_routing_core::polygon_area(a))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    if loops.len() > 1 {
        for hole in &loops[1..] {
            if let Some(p) = hole.first() {
                if !seda_routing_core::point_in_polygon(*p, &loops[0]) {
                    warnings.push(
                        "multiple disjoint Edge.Cuts loops detected; only the largest is treated as the board and the rest as cutouts".into(),
                    );
                    break;
                }
            }
        }
    }
    (loops, all_closed)
}

fn convex_hull(points: &[Point2]) -> Vec<Point2> {
    let mut pts = points.to_vec();
    pts.sort_by(|a, b| {
        a.x.partial_cmp(&b.x)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.y.partial_cmp(&b.y).unwrap_or(std::cmp::Ordering::Equal))
    });
    pts.dedup_by(|a, b| (a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() < 1e-9);
    if pts.len() <= 2 {
        return pts;
    }
    let cross = |o: Point2, a: Point2, b: Point2| -> f64 {
        (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x)
    };
    let mut lower: Vec<Point2> = Vec::new();
    for &p in &pts {
        while lower.len() >= 2 && cross(lower[lower.len() - 2], lower[lower.len() - 1], p) <= 0.0 {
            lower.pop();
        }
        lower.push(p);
    }
    let mut upper: Vec<Point2> = Vec::new();
    for &p in pts.iter().rev() {
        while upper.len() >= 2 && cross(upper[upper.len() - 2], upper[upper.len() - 1], p) <= 0.0 {
            upper.pop();
        }
        upper.push(p);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}
