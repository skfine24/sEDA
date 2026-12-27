//! Shared typed edit-action executor used by AI edit proposals, CLI `apply-actions`, the Web
//! HTTP `apply_actions` command and MCP `seda_apply_actions`.
//!
//! Actions are validated/applied against a `Project` in memory; callers decide whether to save.
//! No action can read or write arbitrary files.

use serde_json::{json, Value};
use seda_cad::{
    add_board_footprint, add_track, add_via, move_footprint, remove_footprint, remove_track,
    remove_via, set_footprint_fields,
};
use seda_core::{Project, Side};
use seda_library::Library;

use crate::ops;
use crate::serve::points_from_json;

pub const MAX_ACTIONS: usize = 20;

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
        "update_rules" => {
            let mut rules = project.design_rules.clone();
            let mut changed = false;
            let fields: [(&str, &mut f64); 8] = [
                ("min_track_width", &mut rules.min_track_width),
                ("min_clearance", &mut rules.min_clearance),
                ("min_via_diameter", &mut rules.min_via_diameter),
                ("min_via_drill", &mut rules.min_via_drill),
                ("hole_clearance", &mut rules.hole_clearance),
                ("copper_edge_clearance", &mut rules.copper_edge_clearance),
                ("min_annular_ring", &mut rules.min_annular_ring),
                ("hole_to_board_edge", &mut rules.hole_to_board_edge),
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
            if !changed {
                return Err("update_rules action needs at least one rule field".into());
            }
            project.design_rules = rules;
            Ok(json!({"ok": true, "type": typ, "design_rules": project.design_rules}))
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
