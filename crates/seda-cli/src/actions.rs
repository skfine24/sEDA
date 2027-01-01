//! Shared typed edit-action executor used by AI edit proposals, CLI `apply-actions`, the Web
//! HTTP `apply_actions` command and MCP `seda_apply_actions`.
//!
//! Actions are validated/applied against a `Project` in memory; callers decide whether to save.
//! No action can read or write arbitrary files.

use serde_json::{json, Value};
use seda_cad::{
    add_board_footprint, add_board_text, add_track, add_via, add_zone, move_footprint,
    remove_footprint, remove_track, remove_via, set_copper_layers, set_footprint_fields,
    set_footprint_model, set_outline_rect,
};
use seda_core::{Point2, Project, Side};
use seda_library::Library;

use crate::ops;
use crate::serve::points_from_json;

pub const MAX_ACTIONS: usize = 2000;

fn opt_str<'a>(action: &'a Value, key: &str) -> Option<&'a str> {
    action.get(key).and_then(|v| v.as_str())
}

fn opt_f64(action: &Value, key: &str) -> Result<Option<f64>, String> {
    match action.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_f64()
            .map(Some)
            .ok_or_else(|| format!("'{key}' must be a number")),
    }
}

fn opt_bool(action: &Value, key: &str) -> Result<Option<bool>, String> {
    match action.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_bool()
            .map(Some)
            .ok_or_else(|| format!("'{key}' must be a boolean")),
    }
}

fn opt_vec3(action: &Value, key: &str) -> Result<Option<[f64; 3]>, String> {
    match action.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(a)) if a.len() == 3 => {
            let mut out = [0.0f64; 3];
            for (i, v) in a.iter().enumerate() {
                let n = v.as_f64().ok_or_else(|| format!("'{key}' must contain numbers"))?;
                if !n.is_finite() {
                    return Err(format!("'{key}' must be finite"));
                }
                out[i] = n;
            }
            Ok(Some(out))
        }
        Some(Value::String(text)) => {
            let vals: Vec<f64> = text
                .split(',')
                .map(|s| s.trim().parse::<f64>())
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| format!("'{key}' must be three comma-separated numbers"))?;
            if vals.len() != 3 || vals.iter().any(|v| !v.is_finite()) {
                return Err(format!("'{key}' must be three finite numbers (x,y,z)"));
            }
            Ok(Some([vals[0], vals[1], vals[2]]))
        }
        Some(_) => Err(format!("'{key}' must be an array [x,y,z] or 'x,y,z'")),
    }
}

fn side_value(action: &Value) -> Result<Option<Side>, String> {
    match opt_str(action, "side") {
        Some(s) if s.eq_ignore_ascii_case("top") => Ok(Some(Side::Top)),
        Some(s) if s.eq_ignore_ascii_case("bottom") || s.eq_ignore_ascii_case("back") => {
            Ok(Some(Side::Bottom))
        }
        Some(other) => Err(format!("unknown side '{other}' (top, bottom)")),
        None => Ok(None),
    }
}

fn point_value(action: &Value, project: &Project, library: &Library) -> Result<Point2, String> {
    if let (Some(x), Some(y)) = (opt_f64(action, "x")?, opt_f64(action, "y")?) {
        return Ok(Point2::new(x, y));
    }
    let spec = opt_str(action, "at")
        .or_else(|| opt_str(action, "at_pin"))
        .ok_or("missing point (x,y or at / at_pin)")?;
    ops::parse_at(spec, project, library)
}

fn waiver_id(check: &str, contains: &str, reason: &str) -> String {
    format!(
        "w-{}",
        &seda_core::sha256_hex_str(&format!("{check}|{contains}|{reason}"))[..8]
    )
}

/// Apply one whitelisted edit action to the in-memory project. Returns the action result JSON.
pub fn apply_edit_action(
    project: &mut Project,
    library: &Library,
    action: &Value,
) -> Result<Value, String> {
    let typ = action
        .get("type")
        .and_then(|v| v.as_str())
        .or_else(|| action.get("cmd").and_then(|v| v.as_str()))
        .ok_or("action is missing string 'type'")?;
    match typ {
        "move_footprint" => {
            let reference = opt_str(action, "reference").ok_or("missing reference")?;
            move_footprint(
                project,
                reference,
                opt_f64(action, "x")?,
                opt_f64(action, "y")?,
                opt_f64(action, "rotation")?,
                side_value(action)?,
                opt_bool(action, "locked")?,
            )?;
            Ok(json!({"ok": true, "type": typ, "reference": reference}))
        }
        "update_footprint" => {
            let reference = opt_str(action, "reference").ok_or("missing reference")?;
            move_footprint(
                project,
                reference,
                opt_f64(action, "x")?,
                opt_f64(action, "y")?,
                opt_f64(action, "rotation")?,
                side_value(action)?,
                opt_bool(action, "locked")?,
            )?;
            let value = opt_str(action, "value");
            let mpn = opt_str(action, "mpn");
            if value.is_some() || mpn.is_some() {
                set_footprint_fields(project, reference, value, mpn)?;
            }
            Ok(json!({"ok": true, "type": typ, "reference": reference}))
        }
        "set_model" => {
            let reference = opt_str(action, "reference").ok_or("missing reference")?;
            let clear = opt_bool(action, "clear")?.unwrap_or(false);
            let model = opt_str(action, "model");
            let offset = opt_vec3(action, "offset")?;
            let rotation = opt_vec3(action, "rotation")?;
            let scale = opt_vec3(action, "scale")?;
            if clear && (model.is_some() || offset.is_some() || rotation.is_some() || scale.is_some()) {
                return Err("clear cannot be combined with model/offset/rotation/scale".into());
            }
            if !clear && model.is_none() && offset.is_none() && rotation.is_none() && scale.is_none() {
                return Err("set_model requires model, offset, rotation, scale or clear".into());
            }
            set_footprint_model(project, reference, model, offset, rotation, scale, clear)?;
            let fp = project
                .board
                .footprints
                .iter()
                .find(|f| f.reference == reference)
                .ok_or("reference not found")?;
            let scale_out = fp
                .model_scale_xyz
                .map(|s| vec![s[0], s[1], s[2]])
                .or_else(|| fp.model_scale.map(|s| vec![s, s, s]))
                .unwrap_or_else(|| vec![1.0, 1.0, 1.0]);
            Ok(json!({
                "ok": true, "type": typ, "reference": reference,
                "model": fp.model, "offset": fp.model_offset,
                "rotation": fp.model_rotation, "scale": scale_out,
            }))
        }
        "add_footprint" => {
            let part = opt_str(action, "part")
                .or_else(|| opt_str(action, "part_id"))
                .ok_or("missing part")?;
            let x = opt_f64(action, "x")?.ok_or("missing x")?;
            let y = opt_f64(action, "y")?.ok_or("missing y")?;
            let reference = add_board_footprint(
                project,
                library,
                part,
                opt_str(action, "reference"),
                x,
                y,
                opt_f64(action, "rotation")?.unwrap_or(0.0),
                side_value(action)?,
                opt_bool(action, "locked")?.unwrap_or(false),
            )?;
            Ok(json!({
                "ok": true, "type": typ, "reference": reference,
                "part_id": part, "board_only": true
            }))
        }
        "remove_footprint" => {
            let reference = opt_str(action, "reference").ok_or("missing reference")?;
            remove_footprint(project, reference)?;
            Ok(json!({"ok": true, "type": typ, "removed": reference}))
        }
        "update_symbol" => {
            let reference = opt_str(action, "reference").ok_or("missing reference")?;
            let value = opt_str(action, "value").map(|s| s.to_string());
            ops::move_symbol(
                project,
                reference,
                opt_f64(action, "x")?,
                opt_f64(action, "y")?,
                opt_f64(action, "rotation")?,
            )?;
            let res = ops::set_symbol_field(
                project,
                library,
                reference,
                value.clone(),
                None,
                opt_bool(action, "dnp")?,
                opt_bool(action, "locked")?,
            )?;
            if let Some(v) = &value {
                if project
                    .board
                    .footprints
                    .iter()
                    .any(|f| f.reference == reference)
                {
                    set_footprint_fields(project, reference, Some(v.as_str()), None)?;
                }
            }
            Ok(res)
        }
        "add_part" => {
            let part = opt_str(action, "part")
                .or_else(|| opt_str(action, "part_id"))
                .ok_or("missing part")?;
            ops::add_part(
                project,
                library,
                part,
                opt_str(action, "reference").map(|s| s.to_string()),
                opt_str(action, "value").map(|s| s.to_string()),
                opt_str(action, "footprint")
                    .or_else(|| opt_str(action, "footprint_id"))
                    .map(|s| s.to_string()),
                opt_f64(action, "x")?,
                opt_f64(action, "y")?,
                opt_f64(action, "rotation")?.unwrap_or(0.0),
            )
        }
        "add_wire" => {
            let points = points_from_json(action.get("points").unwrap_or(&Value::Null))?;
            ops::add_wire(project, points)
        }
        "add_label" => {
            let name = opt_str(action, "name").unwrap_or("").trim().to_string();
            if name.is_empty() {
                return Err("label name must not be empty".into());
            }
            let point = point_value(action, project, library)?;
            let kind = ops::parse_label_kind(opt_str(action, "kind").unwrap_or("local"))?;
            ops::add_label(project, &name, point, kind)
        }
        "add_junction" => {
            let point = point_value(action, project, library)?;
            ops::add_junction(project, point)
        }
        "add_nc" => {
            let point = point_value(action, project, library)?;
            ops::add_no_connect(project, point)
        }
        "add_zone" => {
            let net = opt_str(action, "net").unwrap_or("").to_string();
            let layers: Vec<String> = if let Some(spec) = opt_str(action, "layers") {
                spec.split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            } else if let Some(layer) = opt_str(action, "layer") {
                vec![layer.trim().to_string()]
            } else {
                return Err("missing layers (or layer)".into());
            };
            if layers.is_empty() {
                return Err("layers must not be empty".into());
            }
            let points = points_from_json(
                action
                    .get("points")
                    .or_else(|| action.get("polygon"))
                    .unwrap_or(&Value::Null),
            )?;
            let id = add_zone(
                project,
                &net,
                layers,
                opt_bool(action, "keepout")?.unwrap_or(false),
                opt_f64(action, "clearance_mm")?,
                points,
            )?;
            Ok(json!({"ok": true, "type": typ, "id": id}))
        }
        "set_outline" => {
            let (x0, y0, x1, y1) = if let Some(spec) = opt_str(action, "outline") {
                let vals: Vec<f64> = spec
                    .split(',')
                    .map(|s| s.trim().parse::<f64>())
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|_| "outline must be 'x0,y0,x1,y1' numbers".to_string())?;
                if vals.len() != 4 {
                    return Err("outline must contain 4 numbers".into());
                }
                (vals[0], vals[1], vals[2], vals[3])
            } else {
                (
                    opt_f64(action, "x0")?.ok_or("missing x0")?,
                    opt_f64(action, "y0")?.ok_or("missing y0")?,
                    opt_f64(action, "x1")?.ok_or("missing x1")?,
                    opt_f64(action, "y1")?.ok_or("missing y1")?,
                )
            };
            set_outline_rect(project, x0, y0, x1, y1)?;
            Ok(json!({"ok": true, "type": typ, "outline": project.board.outline}))
        }
        "set_layers" => {
            let n = action
                .get("layers")
                .and_then(|v| v.as_u64())
                .ok_or("missing layers (integer)")? as usize;
            set_copper_layers(project, n)?;
            Ok(json!({"ok": true, "type": typ, "layers": project.board.copper_count()}))
        }
        "add_track" => {
            let net = opt_str(action, "net").ok_or("missing net")?;
            let layer = opt_str(action, "layer").ok_or("missing layer")?;
            let points = points_from_json(action.get("points").unwrap_or(&Value::Null))?;
            let id = add_track(project, net, layer, opt_f64(action, "width")?, points)?;
            Ok(json!({"ok": true, "type": typ, "id": id}))
        }
        "add_via" => {
            let net = opt_str(action, "net").ok_or("missing net")?;
            let x = opt_f64(action, "x")?.ok_or("missing x")?;
            let y = opt_f64(action, "y")?.ok_or("missing y")?;
            let id = add_via(
                project,
                net,
                x,
                y,
                opt_f64(action, "diameter")?,
                opt_f64(action, "drill")?,
            )?;
            Ok(json!({"ok": true, "type": typ, "id": id}))
        }
        "remove_track" => {
            let id = opt_str(action, "id").ok_or("missing id")?;
            if !remove_track(project, id) {
                return Err(format!("track '{id}' not found"));
            }
            Ok(json!({"ok": true, "type": typ, "removed": id}))
        }
        "remove_via" => {
            let id = opt_str(action, "id").ok_or("missing id")?;
            if !remove_via(project, id) {
                return Err(format!("via '{id}' not found"));
            }
            Ok(json!({"ok": true, "type": typ, "removed": id}))
        }
        "set_netclass" => crate::netclass::set_netclass_from_value(project, action),
        "remove_netclass" => {
            let name = opt_str(action, "name").ok_or("missing name")?;
            crate::netclass::remove_netclass(project, name)
        }
        "update_rules" => {
            let mut rules = project.design_rules.clone();
            let mut changed = false;
            let fields: [(&str, &mut f64); 14] = [
                ("min_track_width", &mut rules.min_track_width),
                ("min_clearance", &mut rules.min_clearance),
                ("min_via_diameter", &mut rules.min_via_diameter),
                ("min_via_drill", &mut rules.min_via_drill),
                ("hole_clearance", &mut rules.hole_clearance),
                ("copper_edge_clearance", &mut rules.copper_edge_clearance),
                ("min_annular_ring", &mut rules.min_annular_ring),
                ("hole_to_board_edge", &mut rules.hole_to_board_edge),
                ("solder_mask_web_mm", &mut rules.solder_mask_web_mm),
                ("via_smd_clearance_mm", &mut rules.via_smd_clearance_mm),
                ("silk_pad_clearance_mm", &mut rules.silk_pad_clearance_mm),
                ("min_text_height", &mut rules.min_text_height),
                ("min_text_thickness", &mut rules.min_text_thickness),
                ("tht_opposite_side_clearance_mm", &mut rules.tht_opposite_side_clearance_mm),
            ];
            for (key, slot) in fields {
                if let Some(v) = opt_f64(action, key)? {
                    if !v.is_finite() || v < 0.0 {
                        return Err(format!("{key} must be a finite non-negative number"));
                    }
                    *slot = v;
                    changed = true;
                }
            }
            if let Some(v) = opt_bool(action, "allow_via_in_pad")? {
                if rules.allow_via_in_pad != v {
                    rules.allow_via_in_pad = v;
                    changed = true;
                }
            }
            if !changed {
                return Err("update_rules action needs at least one rule field".into());
            }
            project.design_rules = rules;
            Ok(json!({"ok": true, "type": typ, "design_rules": project.design_rules}))
        }
        "remove_wire" => {
            let id = opt_str(action, "id").ok_or("missing id")?;
            let before = project.schematic.wires.len();
            project.schematic.wires.retain(|w| w.id != id);
            if project.schematic.wires.len() == before {
                return Err(format!("wire '{id}' not found"));
            }
            Ok(json!({"ok": true, "type": typ, "removed": id}))
        }
        "remove_label" => {
            let id = opt_str(action, "id").ok_or("missing id")?;
            let before = project.schematic.labels.len();
            project.schematic.labels.retain(|l| l.id != id);
            if project.schematic.labels.len() == before {
                return Err(format!("label '{id}' not found"));
            }
            Ok(json!({"ok": true, "type": typ, "removed": id}))
        }
        "update_label" => {
            let id = opt_str(action, "id").ok_or("missing id")?;
            let name = opt_str(action, "name").ok_or("missing name")?.trim().to_string();
            if name.is_empty() {
                return Err("label name must not be empty".into());
            }
            let Some(l) = project.schematic.labels.iter_mut().find(|l| l.id == id) else {
                return Err(format!("label '{id}' not found"));
            };
            l.name = name.clone();
            Ok(json!({"ok": true, "type": typ, "id": id, "name": name}))
        }
        "remove_junction" => {
            let x = opt_f64(action, "x")?.ok_or("missing x")?;
            let y = opt_f64(action, "y")?.ok_or("missing y")?;
            let before = project.schematic.junctions.len();
            project
                .schematic
                .junctions
                .retain(|p| (p.x - x).abs() > 0.05 || (p.y - y).abs() > 0.05);
            if project.schematic.junctions.len() == before {
                return Err(format!("junction near ({x}, {y}) not found"));
            }
            Ok(json!({"ok": true, "type": typ}))
        }
        "remove_nc" => {
            let x = opt_f64(action, "x")?.ok_or("missing x")?;
            let y = opt_f64(action, "y")?.ok_or("missing y")?;
            let before = project.schematic.no_connects.len();
            project
                .schematic
                .no_connects
                .retain(|p| (p.x - x).abs() > 0.05 || (p.y - y).abs() > 0.05);
            if project.schematic.no_connects.len() == before {
                return Err(format!("no-connect near ({x}, {y}) not found"));
            }
            Ok(json!({"ok": true, "type": typ}))
        }
        "remove_symbol" => {
            let reference = opt_str(action, "reference").ok_or("missing reference")?;
            let Some(sym) = project
                .schematic
                .symbols
                .iter()
                .find(|s| s.reference == reference)
                .cloned()
            else {
                return Err(format!("symbol '{reference}' not found"));
            };
            // Cascade: labels and no-connect markers placed on this symbol's pins would
            // otherwise remain as floating labels after the symbol is removed.
            let pins: Vec<Point2> = library
                .get(&sym.part_id)
                .map(|part| {
                    part.symbol
                        .pin_world(&sym)
                        .into_iter()
                        .map(|p| Point2::new(p.x, p.y))
                        .collect()
                })
                .unwrap_or_default();
            let on_pin = |x: f64, y: f64| {
                pins.iter()
                    .any(|p| (p.x - x).abs() < 0.01 && (p.y - y).abs() < 0.01)
            };
            let labels_before = project.schematic.labels.len();
            project.schematic.labels.retain(|l| !on_pin(l.x, l.y));
            let removed_labels = labels_before - project.schematic.labels.len();
            project.schematic.no_connects.retain(|p| !on_pin(p.x, p.y));
            project.schematic.symbols.retain(|s| s.reference != reference);
            Ok(json!({
                "ok": true,
                "type": typ,
                "removed": reference,
                "removed_labels": removed_labels,
            }))
        }
        "remove_labels_at" => {
            let point = point_value(action, project, library)?;
            let before = project.schematic.labels.len();
            project
                .schematic
                .labels
                .retain(|l| (l.x - point.x).abs() > 0.01 || (l.y - point.y).abs() > 0.01);
            let removed = before - project.schematic.labels.len();
            if removed == 0 {
                return Err(format!(
                    "no net label near ({:.3}, {:.3})",
                    point.x, point.y
                ));
            }
            Ok(json!({"ok": true, "type": typ, "removed": removed}))
        }
        "set_footprint" => {
            let reference = opt_str(action, "reference").ok_or("missing reference")?;
            let footprint = opt_str(action, "footprint_id")
                .or_else(|| opt_str(action, "footprint"))
                .ok_or("missing footprint_id")?;
            let idx = project
                .schematic
                .symbols
                .iter()
                .position(|s| s.reference == reference)
                .ok_or_else(|| format!("symbol '{reference}' not found"))?;
            let part_id = project.schematic.symbols[idx].part_id.clone();
            let part = library
                .get(&part_id)
                .ok_or_else(|| format!("unknown library part '{part_id}'"))?;
            if part.footprint(footprint).is_none() {
                return Err(format!(
                    "part '{part_id}' has no footprint '{footprint}' (available: {})",
                    part.footprints
                        .iter()
                        .map(|f| f.id.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            project.schematic.symbols[idx].footprint_id = footprint.to_string();
            let synced = project
                .board
                .footprints
                .iter()
                .any(|f| f.reference == reference && !f.board_only);
            if synced {
                seda_cad::sync_board(project, library);
            }
            Ok(json!({
                "ok": true,
                "type": typ,
                "reference": reference,
                "footprint_id": footprint,
                "board_synced": synced,
            }))
        }
        "remove_zone" => {
            let id = opt_str(action, "id").ok_or("missing id")?;
            let before = project.board.zones.len();
            project.board.zones.retain(|z| z.id != id);
            if project.board.zones.len() == before {
                return Err(format!("zone '{id}' not found"));
            }
            Ok(json!({"ok": true, "type": typ, "removed": id}))
        }
        "move_footprints" => {
            let moves = action
                .get("moves")
                .and_then(|v| v.as_array())
                .ok_or("missing moves array")?;
            if moves.is_empty() {
                return Err("moves must not be empty".into());
            }
            // Validate references before mutating so a bad entry cannot leave a partial move.
            for mv in moves {
                let reference = mv
                    .get("reference")
                    .and_then(|v| v.as_str())
                    .ok_or("move entry missing reference")?;
                if !project
                    .board
                    .footprints
                    .iter()
                    .any(|f| f.reference == reference)
                {
                    return Err(format!("unknown footprint '{reference}'"));
                }
            }
            let mut moved: Vec<String> = Vec::new();
            for mv in moves {
                let reference = mv
                    .get("reference")
                    .and_then(|v| v.as_str())
                    .ok_or("move entry missing reference")?;
                let x = mv
                    .get("x")
                    .and_then(|v| v.as_f64());
                let y = mv
                    .get("y")
                    .and_then(|v| v.as_f64());
                let rotation = mv
                    .get("rotation")
                    .and_then(|v| v.as_f64());
                if x.map(|v| !v.is_finite()).unwrap_or(false)
                    || y.map(|v| !v.is_finite()).unwrap_or(false)
                    || rotation.map(|v| !v.is_finite()).unwrap_or(false)
                {
                    return Err("move x, y and rotation must be finite numbers".into());
                }
                let side = match mv.get("side").and_then(|v| v.as_str()) {
                    Some(s) if s.eq_ignore_ascii_case("top") => Some(Side::Top),
                    Some(s) if s.eq_ignore_ascii_case("bottom") || s.eq_ignore_ascii_case("back") => {
                        Some(Side::Bottom)
                    }
                    Some(other) => return Err(format!("unknown side '{other}' (top, bottom)")),
                    None => None,
                };
                let locked = match mv.get("locked") {
                    None | Some(Value::Null) => None,
                    Some(Value::Bool(b)) => Some(*b),
                    Some(_) => return Err("move locked must be a boolean".into()),
                };
                move_footprint(project, reference, x, y, rotation, side, locked)?;
                moved.push(reference.to_string());
            }
            Ok(json!({"ok": true, "type": typ, "moved": moved}))
        }
        "add_board_text" => {
            let text = opt_str(action, "text").ok_or("missing text")?;
            if text.trim().is_empty() {
                return Err("text must not be empty".into());
            }
            let x = opt_f64(action, "x")?.ok_or("missing x")?;
            let y = opt_f64(action, "y")?.ok_or("missing y")?;
            if !x.is_finite() || !y.is_finite() {
                return Err("x and y must be finite numbers".into());
            }
            let layer = opt_str(action, "layer");
            let size = match opt_f64(action, "size")? {
                Some(v) if !(v.is_finite() && v > 0.0) => {
                    return Err("size must be a positive finite number".into());
                }
                other => other,
            };
            let id = add_board_text(project, text, x, y, layer, size)?;
            Ok(json!({"ok": true, "type": typ, "id": id}))
        }
        "update_routing" => {
            const KEYS: [&str; 19] = [
                "grid_mm",
                "via_cost",
                "soft_penalty",
                "microvia_diameter",
                "microvia_drill",
                "route_passes",
                "attempts",
                "seed",
                "strategy",
                "objective",
                "via_pairs",
                "auto_neck_down",
                "auto_neck_down_all",
                "fine_retry",
                "microvias",
                "soft_pad_escape",
                "no_stitch_vias",
                "no_avoid_plane_voids",
                "skip_zone_nets",
            ];
            let has_key = action
                .as_object()
                .map(|o| KEYS.iter().any(|k| o.contains_key(*k)))
                .unwrap_or(false);
            if !has_key {
                return Err("update_routing action needs at least one routing field".into());
            }
            let mut routing = project.routing.clone();
            crate::serve::apply_routing_patch(&mut routing, action)?;
            project.routing = routing;
            Ok(json!({"ok": true, "type": typ, "routing": project.routing}))
        }
        "add_waiver" => {
            let check = opt_str(action, "check").unwrap_or("").trim().to_string();
            let contains = opt_str(action, "contains").unwrap_or("").trim().to_string();
            let reason = opt_str(action, "reason").unwrap_or("").trim().to_string();
            if check.is_empty() {
                return Err("check must not be empty (use '*' for any check)".into());
            }
            if contains.is_empty() {
                return Err("contains must not be empty".into());
            }
            let id = waiver_id(&check, &contains, &reason);
            if let Some(existing) = project.drc_waivers.iter_mut().find(|w| w.id == id) {
                existing.check = check.clone();
                existing.contains = contains.clone();
                existing.reason = reason.clone();
            } else {
                project.drc_waivers.push(seda_core::DrcWaiver {
                    id: id.clone(),
                    check,
                    contains,
                    reason,
                });
            }
            Ok(json!({"ok": true, "type": typ, "id": id, "waivers": project.drc_waivers}))
        }
        "remove_waiver" => {
            let id = opt_str(action, "id").ok_or("missing id")?;
            let before = project.drc_waivers.len();
            project.drc_waivers.retain(|w| w.id != id);
            if project.drc_waivers.len() == before {
                return Err(format!("DRC waiver '{id}' not found"));
            }
            Ok(json!({"ok": true, "type": typ, "removed": id, "waivers": project.drc_waivers}))
        }
        other => Err(format!("unknown action type '{other}'")),
    }
}

/// Apply a batch of 1..`MAX_ACTIONS` actions sequentially.
pub fn apply_edit_actions(
    project: &mut Project,
    library: &Library,
    actions: &[Value],
) -> Result<Vec<Value>, String> {
    if actions.is_empty() {
        return Err("actions must be a non-empty array".into());
    }
    if actions.len() > MAX_ACTIONS {
        return Err(format!(
            "too many actions ({}; max {MAX_ACTIONS})",
            actions.len()
        ));
    }
    let mut results = Vec::with_capacity(actions.len());
    for (i, action) in actions.iter().enumerate() {
        let res = apply_edit_action(project, library, action)
            .map_err(|e| format!("action[{i}]: {e}"))?;
        results.push(res);
    }
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schematic_and_zone_actions_apply_and_report_errors() {
        let lib = Library::builtin();
        let mut project = Project::new("actions");
        let actions = vec![
            json!({"type": "add_part", "part": "R_0603", "reference": "R1", "value": "10k", "x": 20, "y": 30}),
            json!({"type": "add_wire", "points": [[30, 30], [40, 30]]}),
            json!({"type": "add_label", "name": "VCC", "x": 35, "y": 30, "kind": "power"}),
            json!({"type": "add_junction", "x": 35, "y": 30}),
            json!({"type": "add_nc", "x": 20, "y": 30}),
            json!({"type": "set_outline", "x0": 0, "y0": 0, "x1": 80, "y1": 50}),
            json!({"type": "set_layers", "layers": 4}),
            json!({"type": "add_zone", "net": "VCC", "layer": "F.Cu", "clearance_mm": 0.25, "points": [[5, 5], [15, 5], [15, 15], [5, 15]]}),
        ];
        let res = apply_edit_actions(&mut project, &lib, &actions).unwrap();
        assert_eq!(res.len(), 8);
        assert_eq!(project.schematic.symbols.len(), 1);
        assert_eq!(project.schematic.symbols[0].reference, "R1");
        assert_eq!(project.schematic.symbols[0].value, "10k");
        assert_eq!(project.schematic.wires.len(), 1);
        assert_eq!(project.schematic.labels.len(), 1);
        assert_eq!(project.schematic.labels[0].name, "VCC");
        assert_eq!(project.schematic.junctions.len(), 1);
        assert_eq!(project.schematic.no_connects.len(), 1);
        assert_eq!(project.board.outline_bbox(), Some([0.0, 0.0, 80.0, 50.0]));
        assert_eq!(project.board.copper_count(), 4);
        assert_eq!(project.board.zones.len(), 1);
        assert_eq!(project.board.zones[0].net, "VCC");
        assert!(!project.board.zones[0].keepout);
        // Label placed at a symbol pin by reference.
        apply_edit_action(
            &mut project,
            &lib,
            &json!({"type": "add_label", "name": "N1", "at_pin": "R1.1", "kind": "local"}),
        )
        .unwrap();
        assert_eq!(project.schematic.labels.len(), 2);
        // Keepout zone via comma-separated layers and alias 'polygon'.
        apply_edit_action(
            &mut project,
            &lib,
            &json!({"type": "add_zone", "net": "", "layers": "F.Cu,In1.Cu", "keepout": true, "polygon": "5,5;10,5;10,10;5,10"}),
        )
        .unwrap();
        assert_eq!(project.board.zones.len(), 2);
        assert!(project.board.zones[1].keepout);
        assert_eq!(project.board.zones[1].layers, vec![0, 1]);
        // Netclass edit actions (set_netclass / remove_netclass) are whitelisted.
        apply_edit_action(
            &mut project,
            &lib,
            &json!({"type": "set_netclass", "name": "POWER", "width": 0.5, "clearance": 0.3, "nets": "VCC, +5V"}),
        )
        .unwrap();
        assert_eq!(project.netclass_for("VCC").name, "POWER");
        assert_eq!(project.netclass_for("VCC").width, 0.5);
        assert_eq!(project.netclass_for("VCC").nets, vec!["VCC".to_string(), "+5V".to_string()]);
        apply_edit_action(&mut project, &lib, &json!({"type": "remove_netclass", "name": "POWER"})).unwrap();
        assert_eq!(project.netclass_for("VCC").name, "Default");
        // Invalid part error includes action index and reason.
        let err = apply_edit_actions(
            &mut project,
            &lib,
            &[json!({"type": "add_part", "part": "NOPE"})],
        )
        .unwrap_err();
        assert!(err.contains("action[0]") && err.contains("unknown library part"), "{err}");
    }

    #[test]
    fn extended_actions_cover_schematic_zone_text_and_routing() {
        let lib = Library::builtin();
        let mut project = Project::new("extended");
        let actions = vec![
            json!({"type": "add_footprint", "part": "MountingHole_3.2mm", "reference": "H1", "x": 10, "y": 10}),
            json!({"type": "add_part", "part": "R_0603", "reference": "R1", "x": 20, "y": 30}),
            json!({"type": "add_wire", "points": [[30, 30], [40, 30]]}),
            json!({"type": "add_label", "name": "N1", "x": 35, "y": 30}),
            json!({"type": "add_junction", "x": 35, "y": 30}),
            json!({"type": "add_nc", "x": 20, "y": 30}),
            json!({"type": "add_zone", "net": "VCC", "layer": "F.Cu", "points": [[5, 5], [15, 5], [15, 15], [5, 15]]}),
            json!({"type": "add_board_text", "text": "REV A", "x": 5, "y": 5, "layer": "B.SilkS", "size": 1.2}),
            json!({"type": "move_footprints", "moves": [{"reference": "H1", "x": 25, "y": 35, "rotation": 90, "side": "top"}]}),
            json!({"type": "update_routing", "grid_mm": 0.2, "route_passes": 16, "objective": "vias", "auto_neck_down": true, "via_pairs": "F.Cu:In1.Cu"}),
        ];
        let res = apply_edit_actions(&mut project, &lib, &actions).unwrap();
        assert_eq!(res.len(), 10);
        let h1 = project.board.footprints.iter().find(|f| f.reference == "H1").unwrap();
        assert_eq!((h1.x, h1.y, h1.rotation), (25.0, 35.0, 90.0));
        assert_eq!(project.board.texts.len(), 1);
        assert_eq!(project.board.texts[0].text, "REV A");
        assert_eq!(project.board.texts[0].layer, "B.SilkS");
        assert_eq!(project.board.texts[0].size_mm, 1.2);
        let routing = &project.routing;
        assert_eq!(routing.grid_mm, Some(0.2));
        assert_eq!(routing.route_passes, Some(16));
        assert_eq!(routing.objective.as_deref(), Some("vias"));
        assert!(routing.auto_neck_down);
        assert_eq!(routing.via_pairs.as_deref(), Some("F.Cu:In1.Cu"));

        let wire_id = project.schematic.wires[0].id.clone();
        let label_id = project.schematic.labels[0].id.clone();
        let zone_id = project.board.zones[0].id.clone();
        apply_edit_action(
            &mut project,
            &lib,
            &json!({"type": "update_label", "id": label_id, "name": "N2"}),
        )
        .unwrap();
        assert_eq!(project.schematic.labels[0].name, "N2");
        apply_edit_action(&mut project, &lib, &json!({"type": "remove_wire", "id": wire_id})).unwrap();
        assert!(project.schematic.wires.is_empty());
        apply_edit_action(&mut project, &lib, &json!({"type": "remove_label", "id": label_id})).unwrap();
        assert!(project.schematic.labels.is_empty());
        apply_edit_action(&mut project, &lib, &json!({"type": "remove_junction", "x": 35, "y": 30})).unwrap();
        assert!(project.schematic.junctions.is_empty());
        apply_edit_action(&mut project, &lib, &json!({"type": "remove_nc", "x": 20, "y": 30})).unwrap();
        assert!(project.schematic.no_connects.is_empty());
        apply_edit_action(&mut project, &lib, &json!({"type": "remove_symbol", "reference": "R1"})).unwrap();
        assert!(project.schematic.symbols.is_empty());
        apply_edit_action(&mut project, &lib, &json!({"type": "remove_zone", "id": zone_id})).unwrap();
        assert!(project.board.zones.is_empty());

        let res = apply_edit_action(
            &mut project,
            &lib,
            &json!({"type": "update_rules", "silk_pad_clearance_mm": 0.15}),
        )
        .unwrap();
        assert_eq!(res["design_rules"]["silk_pad_clearance_mm"], 0.15, "{res}");
        let res = apply_edit_action(
            &mut project,
            &lib,
            &json!({"type": "update_rules", "allow_via_in_pad": true}),
        )
        .unwrap();
        assert_eq!(res["design_rules"]["allow_via_in_pad"], true, "{res}");
        let err = apply_edit_action(&mut project, &lib, &json!({"type": "update_routing"})).unwrap_err();
        assert!(err.contains("at least one routing field"), "{err}");
        let err = apply_edit_action(&mut project, &lib, &json!({"type": "update_routing", "grid_mm": 0})).unwrap_err();
        assert!(err.contains("grid_mm"), "{err}");
        let err = apply_edit_action(&mut project, &lib, &json!({"type": "add_board_text", "text": "  ", "x": 1, "y": 1})).unwrap_err();
        assert!(err.contains("must not be empty"), "{err}");
        let err = apply_edit_action(
            &mut project,
            &lib,
            &json!({"type": "move_footprints", "moves": [{"reference": "H1", "x": 1, "y": 1}, {"reference": "NOPE", "x": 2, "y": 2}]}),
        )
        .unwrap_err();
        assert!(err.contains("unknown footprint 'NOPE'"), "{err}");
        // The pre-validation keeps H1 at its previous position when a later move entry is bad.
        let h1 = project.board.footprints.iter().find(|f| f.reference == "H1").unwrap();
        assert_eq!((h1.x, h1.y), (25.0, 35.0));
    }

    #[test]
    fn set_model_action_validates_and_applies() {
        let lib = Library::builtin();
        let mut project = Project::new("modelact");
        apply_edit_action(
            &mut project,
            &lib,
            &json!({"type": "add_footprint", "part": "MountingHole_3.2mm", "reference": "H1", "x": 10, "y": 10}),
        )
        .unwrap();
        let res = apply_edit_action(
            &mut project,
            &lib,
            &json!({"type": "set_model", "reference": "H1", "model": "libs/3dmodels/h.step",
                    "offset": [0.1, -0.2, 0.3], "rotation": "0,0,90", "scale": [2, 1, 1]}),
        )
        .unwrap();
        assert_eq!(res["model"], "libs/3dmodels/h.step", "{res}");
        assert_eq!(res["offset"], json!([0.1, -0.2, 0.3]), "{res}");
        assert_eq!(res["rotation"], json!([0.0, 0.0, 90.0]), "{res}");
        assert_eq!(res["scale"], json!([2.0, 1.0, 1.0]), "{res}");
        let fp = project.board.footprints.iter().find(|f| f.reference == "H1").unwrap();
        assert_eq!(fp.model_scale, None);
        assert_eq!(fp.model_scale_xyz, Some([2.0, 1.0, 1.0]));
        let err = apply_edit_action(
            &mut project,
            &lib,
            &json!({"type": "set_model", "reference": "H1", "scale": [-1, 1, 1]}),
        )
        .unwrap_err();
        assert!(err.contains("positive"), "{err}");
        let err = apply_edit_action(
            &mut project,
            &lib,
            &json!({"type": "set_model", "reference": "H1", "clear": true, "offset": [1, 2, 3]}),
        )
        .unwrap_err();
        assert!(err.contains("clear"), "{err}");
        let res = apply_edit_action(
            &mut project,
            &lib,
            &json!({"type": "set_model", "reference": "H1", "clear": true}),
        )
        .unwrap();
        assert!(res["model"].is_null(), "{res}");
        assert_eq!(res["offset"], json!([0.0, 0.0, 0.0]), "{res}");
        assert_eq!(res["rotation"], json!([0.0, 0.0, 0.0]), "{res}");
        assert_eq!(res["scale"], json!([1.0, 1.0, 1.0]), "{res}");
    }

    #[test]
    fn improvement_actions_cascade_footprint_and_large_batches() {
        let lib = Library::builtin();
        let mut project = Project::new("improv");
        // remove_symbol removes labels + no-connects on the removed symbol's pins.
        apply_edit_action(&mut project, &lib, &json!({"type": "add_part", "part": "R_0603", "reference": "R1", "x": 20, "y": 30})).unwrap();
        apply_edit_action(&mut project, &lib, &json!({"type": "add_label", "name": "N1", "at_pin": "R1.1"})).unwrap();
        apply_edit_action(&mut project, &lib, &json!({"type": "add_nc", "at": "R1.2"})).unwrap();
        let res = apply_edit_action(&mut project, &lib, &json!({"type": "remove_symbol", "reference": "R1"})).unwrap();
        assert_eq!(res["removed_labels"], 1, "{res}");
        assert!(project.schematic.labels.is_empty());
        assert!(project.schematic.no_connects.is_empty());
        // set_footprint updates the symbol footprint.
        apply_edit_action(&mut project, &lib, &json!({"type": "add_part", "part": "R_0603", "reference": "R2", "x": 40, "y": 30})).unwrap();
        let fp_id = lib.get("R_0603").unwrap().footprints[0].id.clone();
        let res = apply_edit_action(&mut project, &lib, &json!({"type": "set_footprint", "reference": "R2", "footprint_id": fp_id})).unwrap();
        assert_eq!(res["footprint_id"], json!(fp_id), "{res}");
        assert!(apply_edit_action(&mut project, &lib, &json!({"type": "set_footprint", "reference": "R2", "footprint_id": "NOPE"})).is_err());
        // large action batches are accepted (limit raised well above 20).
        let batch: Vec<Value> = (0..40).map(|_| json!({"type": "update_rules", "min_clearance": 0.1})).collect();
        assert_eq!(apply_edit_actions(&mut project, &lib, &batch).unwrap().len(), 40);
        // library normalization drops unnamed SMD pads and normalizes layer to top.
        let mut part = lib.get("DFC_DRV8837DSGR").cloned().unwrap();
        Library::normalize_part(&mut part);
        for pad in &part.footprints[0].pads {
            assert!(!(pad.smd && pad.number.trim().is_empty()));
            if pad.smd { assert_eq!(pad.layer, seda_core::FootprintPadSide::Top); }
        }
    }
}
