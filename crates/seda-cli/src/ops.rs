//! Typed editing operations shared by the CLI, MCP server and Web UI API.

use serde_json::{json, Value};
use seda_cad::{board_summary, collect_pads, pad_net_map};
use seda_core::{LabelKind, Point2, Project, SchSymbol};
use seda_library::Library;
use seda_schematic::{
    find_pin_position, placed_pins, run_erc, symbol_bbox_world, extract_netlist,
};

pub fn parse_xy(spec: &str) -> Result<Point2, String> {
    let parts: Vec<&str> = spec.split(',').collect();
    if parts.len() != 2 {
        return Err(format!("invalid coordinate '{spec}' (expected x,y)"));
    }
    let x: f64 = parts[0]
        .trim()
        .parse()
        .map_err(|_| format!("invalid x in '{spec}'"))?;
    let y: f64 = parts[1]
        .trim()
        .parse()
        .map_err(|_| format!("invalid y in '{spec}'"))?;
    if !(x.is_finite() && y.is_finite()) {
        return Err(format!("non-finite coordinate in '{spec}'"));
    }
    Ok(Point2::new(x, y))
}

pub fn parse_points(spec: &str) -> Result<Vec<Point2>, String> {
    let mut out = Vec::new();
    // Preferred format: "x,y;x,y;..." Also accept "x,y x,y" when no ';'.
    let chunks: Vec<String> = if spec.contains(';') {
        spec.split(';').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
    } else {
        spec.split_whitespace().map(|s| s.to_string()).collect()
    };
    for c in chunks {
        out.push(parse_xy(&c)?);
    }
    if out.is_empty() {
        return Err("no points supplied".into());
    }
    Ok(out)
}

/// Resolve either `REF.PIN` or `x,y`.
pub fn parse_at(spec: &str, project: &Project, library: &Library) -> Result<Point2, String> {
    if !spec.contains(',') && spec.contains('.') {
        if let Some(p) = find_pin_position(project, library, spec) {
            return Ok(p);
        }
        return Err(format!("pin '{spec}' not found"));
    }
    parse_xy(spec)
}

pub fn parse_label_kind(kind: &str) -> Result<LabelKind, String> {
    match kind.to_lowercase().as_str() {
        "local" | "" => Ok(LabelKind::Local),
        "global" => Ok(LabelKind::Global),
        "power" => Ok(LabelKind::Power),
        other => Err(format!("unknown label kind '{other}' (local, global, power)")),
    }
}

pub fn auto_reference(project: &Project, prefix: &str) -> String {
    let prefix = if prefix.trim().is_empty() { "U" } else { prefix };
    let mut max_n = 0u64;
    for sym in &project.schematic.symbols {
        if let Some(rest) = sym.reference.strip_prefix(prefix) {
            if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
                if let Ok(n) = rest.parse::<u64>() {
                    max_n = max_n.max(n);
                }
            }
        }
    }
    format!("{prefix}{}", max_n + 1)
}

#[allow(clippy::too_many_arguments)]
pub fn add_part(
    project: &mut Project,
    library: &Library,
    part_id: &str,
    reference: Option<String>,
    value: Option<String>,
    footprint_id: Option<String>,
    x: Option<f64>,
    y: Option<f64>,
    rotation: f64,
) -> Result<Value, String> {
    let part = library
        .get(part_id)
        .ok_or_else(|| format!("unknown library part '{part_id}'"))?;
    let reference = match reference {
        Some(r) if !r.trim().is_empty() => r.trim().to_string(),
        _ => auto_reference(project, &part.ref_prefix),
    };
    if project.schematic.symbols.iter().any(|s| s.reference == reference) {
        return Err(format!("reference '{reference}' already exists"));
    }
    if let Some(fp) = &footprint_id {
        if !fp.is_empty() && part.footprint(fp).is_none() {
            return Err(format!(
                "part '{}' has no footprint '{}' (available: {})",
                part.id,
                fp,
                part.footprints
                    .iter()
                    .map(|f| f.id.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
    if !rotation.is_finite() {
        return Err("rotation must be finite".into());
    }
    let n = project.schematic.symbols.len();
    let x = x.unwrap_or_else(|| 40.0 + (n % 4) as f64 * 35.0);
    let y = y.unwrap_or_else(|| 35.0 + (n / 4) as f64 * 28.0);
    let sym = SchSymbol {
        id: seda_core::stable_id(&format!("sym:{}:{}:{}", project.name, reference, n)),
        part_id: part.id.clone(),
        reference: reference.clone(),
        value: value.unwrap_or_else(|| part.name.clone()),
        footprint_id: footprint_id
            .or_else(|| part.default_footprint().map(|f| f.id.clone()))
            .unwrap_or_default(),
        x,
        y,
        rotation,
        unit: 1,
        dnp: false,
        locked: false,
    };
    let pins = part.symbol.pin_world(&sym);
    project.schematic.symbols.push(sym.clone());
    Ok(json!({
        "ok": true,
        "symbol": sym,
        "pins": pins,
        "footprint_available": part.footprints.iter().map(|f| f.id.clone()).collect::<Vec<_>>(),
    }))
}

pub fn add_wire(project: &mut Project, points: Vec<Point2>) -> Result<Value, String> {
    if points.len() < 2 {
        return Err("wire needs at least 2 points".into());
    }
    if points.iter().any(|p| !p.x.is_finite() || !p.y.is_finite()) {
        return Err("wire coordinates must be finite".into());
    }
    let id = seda_core::stable_id(&format!(
        "wire:{}:{}:{}",
        project.name,
        project.schematic.wires.len(),
        seda_core::sha256_hex_str(&format!("{:?}", points))
    ));
    project
        .schematic
        .wires
        .push(seda_core::SchWire { id: id.clone(), points: points.clone() });
    Ok(json!({ "ok": true, "id": id, "points": points }))
}

pub fn connect_pins(
    project: &mut Project,
    library: &Library,
    from: &str,
    to: &str,
) -> Result<Value, String> {
    let a = find_pin_position(project, library, from)
        .ok_or_else(|| format!("pin '{from}' not found"))?;
    let b = find_pin_position(project, library, to)
        .ok_or_else(|| format!("pin '{to}' not found"))?;
    if (a.x - b.x).abs() < 1e-6 && (a.y - b.y).abs() < 1e-6 {
        return Err(format!("pins {from} and {to} are already at the same point"));
    }
    let id = seda_core::stable_id(&format!(
        "wire:{}:{}:connect:{}:{}",
        project.name,
        project.schematic.wires.len(),
        from,
        to
    ));
    project.schematic.wires.push(seda_core::SchWire {
        id: id.clone(),
        points: vec![a, b],
    });
    Ok(json!({ "ok": true, "id": id, "from": from, "to": to, "points": [a, b] }))
}

pub fn add_label(
    project: &mut Project,
    name: &str,
    at: Point2,
    kind: LabelKind,
) -> Result<Value, String> {
    if name.trim().is_empty() {
        return Err("label name must not be empty".into());
    }
    let id = seda_core::stable_id(&format!(
        "label:{}:{}:{}:{}",
        project.name,
        project.schematic.labels.len(),
        name,
        at.x
    ));
    let label = seda_core::NetLabel {
        id: id.clone(),
        name: name.trim().to_string(),
        x: at.x,
        y: at.y,
        rotation: 0.0,
        kind,
    };
    project.schematic.labels.push(label.clone());
    Ok(json!({ "ok": true, "label": label }))
}

pub fn add_junction(project: &mut Project, at: Point2) -> Result<Value, String> {
    if !project.schematic.junctions.iter().any(|p| p.q() == at.q()) {
        project.schematic.junctions.push(at);
    }
    Ok(json!({ "ok": true, "at": at }))
}

pub fn add_no_connect(project: &mut Project, at: Point2) -> Result<Value, String> {
    if !project.schematic.no_connects.iter().any(|p| p.q() == at.q()) {
        project.schematic.no_connects.push(at);
    }
    Ok(json!({ "ok": true, "at": at }))
}

pub fn move_symbol(
    project: &mut Project,
    reference: &str,
    x: Option<f64>,
    y: Option<f64>,
    rotation: Option<f64>,
) -> Result<Value, String> {
    let sym = project
        .schematic
        .symbols
        .iter_mut()
        .find(|s| s.reference == reference)
        .ok_or_else(|| format!("symbol '{reference}' not found"))?;
    if let Some(x) = x {
        if !x.is_finite() {
            return Err("x must be finite".into());
        }
        sym.x = x;
    }
    if let Some(y) = y {
        if !y.is_finite() {
            return Err("y must be finite".into());
        }
        sym.y = y;
    }
    if let Some(r) = rotation {
        if !r.is_finite() {
            return Err("rotation must be finite".into());
        }
        sym.rotation = r;
    }
    Ok(json!({ "ok": true, "reference": reference, "x": sym.x, "y": sym.y, "rotation": sym.rotation }))
}

pub fn set_symbol_field(
    project: &mut Project,
    library: &Library,
    reference: &str,
    value: Option<String>,
    footprint_id: Option<String>,
    dnp: Option<bool>,
    locked: Option<bool>,
) -> Result<Value, String> {
    let part_id = project
        .schematic
        .symbols
        .iter()
        .find(|s| s.reference == reference)
        .map(|s| s.part_id.clone())
        .ok_or_else(|| format!("symbol '{reference}' not found"))?;
    if let Some(fp) = &footprint_id {
        if let Some(part) = library.get(&part_id) {
            if !fp.is_empty() && part.footprint(fp).is_none() {
                return Err(format!("part '{part_id}' has no footprint '{fp}'"));
            }
        }
    }
    let sym = project
        .schematic
        .symbols
        .iter_mut()
        .find(|s| s.reference == reference)
        .unwrap();
    if let Some(v) = value {
        sym.value = v;
    }
    if let Some(f) = footprint_id {
        sym.footprint_id = f;
    }
    if let Some(d) = dnp {
        sym.dnp = d;
    }
    if let Some(l) = locked {
        sym.locked = l;
    }
    Ok(json!({ "ok": true, "symbol": sym }))
}

pub fn schematic_describe(project: &Project, library: &Library) -> Value {
    let mut symbols = Vec::new();
    for sym in &project.schematic.symbols {
        let Some(part) = library.get(&sym.part_id) else {
            symbols.push(json!({
                "id": sym.id, "reference": sym.reference, "part_id": sym.part_id,
                "error": "unknown library part", "x": sym.x, "y": sym.y, "rotation": sym.rotation,
            }));
            continue;
        };
        let pins = part.symbol.pin_world(sym);
        let fp = part.footprint(&sym.footprint_id);
        symbols.push(json!({
            "id": sym.id,
            "reference": sym.reference,
            "value": sym.value,
            "part_id": sym.part_id,
            "mpn": part.mpn,
            "manufacturer": part.manufacturer,
            "footprint_id": fp.map(|f| f.id.clone()).unwrap_or_default(),
            "package": fp.map(|f| f.package.clone()).unwrap_or_default(),
            "x": sym.x, "y": sym.y, "rotation": sym.rotation,
            "unit": sym.unit, "dnp": sym.dnp, "locked": sym.locked,
            "in_bom": part.in_bom, "on_board": part.on_board,
            "body_rect": part.symbol.body_rect,
            "body_world": symbol_bbox_world(sym, part),
            "pins": pins,
        }));
    }
    let pins: Vec<Value> = placed_pins(project, library)
        .into_iter()
        .map(|p| {
            json!({
                "key": format!("{}.{}", p.reference, p.pin.number),
                "reference": p.reference, "pin": p.pin.number, "name": p.pin.name,
                "electrical_type": p.pin.electrical_type, "x": p.pin.x, "y": p.pin.y,
            })
        })
        .collect();
    let erc = run_erc(project, library);
    let netlist = extract_netlist(project, library);
    json!({
        "name": project.name,
        "revision": project.revision,
        "symbols": symbols,
        "wires": project.schematic.wires,
        "junctions": project.schematic.junctions,
        "labels": project.schematic.labels,
        "no_connects": project.schematic.no_connects,
        "texts": project.schematic.texts,
        "blocks": project.schematic.blocks,
        "pins": pins,
        "stats": {
            "symbols": project.schematic.symbols.len(),
            "wires": project.schematic.wires.len(),
            "labels": project.schematic.labels.len(),
            "junctions": project.schematic.junctions.len(),
            "pins": pins.len(),
            "nets": netlist.nets.len(),
            "erc_errors": erc.errors,
            "erc_warnings": erc.warnings,
        },
        "erc": erc,
        "netlist": netlist,
        "library_warnings": library.warnings,
    })
}

pub fn board_describe(project: &Project, library: &Library) -> Value {
    let pads = collect_pads(project, library);
    let pad_nets = pad_net_map(project, library);
    let footprints: Vec<Value> = project
        .board
        .footprints
        .iter()
        .map(|fp| {
            let fp_pads: Vec<Value> = fp
                .pads
                .iter()
                .map(|p| {
                    let c = fp.pad_world_center(p);
                    let net = pad_nets
                        .get(&(fp.reference.clone(), p.number.clone()))
                        .cloned()
                        .unwrap_or_default();
                    json!({
                        "number": p.number, "net": net,
                        "x": p.x, "y": p.y, "world_x": c.x, "world_y": c.y,
                        "width": p.width, "height": p.height, "shape": p.shape,
                        "smd": p.smd, "drill_mm": p.drill_mm, "plated": p.plated,
                        "layers": p.layers, "rotation": p.rotation,
                    })
                })
                .collect();
            json!({
                "id": fp.id, "reference": fp.reference, "value": fp.value,
                "part_id": fp.part_id, "footprint_id": fp.footprint_id,
                "package": fp.package, "mpn": fp.mpn,
                "x": fp.x, "y": fp.y, "rotation": fp.rotation,
                "side": fp.side, "locked": fp.locked, "board_only": fp.board_only,
                "height_mm": fp.height_mm,
                "model": fp.model, "model_scale": fp.model_scale,
                "model_scale_xyz": fp.model_scale_xyz,
                "model_offset": fp.model_offset, "model_rotation": fp.model_rotation,
                "courtyard_world": fp.courtyard_world(),
                "pads": fp_pads,
            })
        })
        .collect();
    let tracks: Vec<Value> = project
        .board
        .tracks
        .iter()
        .map(|t| {
            json!({
                "id": t.id, "net": t.net, "layer": t.layer,
                "layer_name": project.board.layer_name(t.layer),
                "width": t.width, "points": t.points, "locked": t.locked,
            })
        })
        .collect();
    let vias: Vec<Value> = project
        .board
        .vias
        .iter()
        .map(|v| {
            json!({
                "id": v.id, "net": v.net, "x": v.x, "y": v.y,
                "diameter": v.diameter, "drill": v.drill,
                "layers": v.layer_span(project.board.copper_count()),
                "locked": v.locked,
            })
        })
        .collect();
    let nets: Vec<Value> = pad_nets
        .iter()
        .map(|((r, p), n)| json!({"reference": r, "pad": p, "net": n}))
        .collect();
    json!({
        "summary": board_summary(project),
        "name": project.name,
        "revision": project.revision,
        "layers": project.board.copper_layers,
        "outline": project.board.outline,
        "cutouts": project.board.cutouts,
        "footprints": footprints,
        "tracks": tracks,
        "vias": vias,
        "zones": project.board.zones,
        "texts": project.board.texts,
        "pad_copper": pads,
        "pad_nets": nets,
        "netclasses": project.netclasses,
        "design_rules": project.design_rules,
    })
}
