//! Netclass management (shared by CLI `board netclass`, MCP `seda_board_netclass` and AI edit
//! actions `set_netclass` / `remove_netclass`).

use std::collections::BTreeSet;

use serde_json::{json, Value};
use seda_core::{NetClass, Project};

fn parse_list(value: Option<&Value>, label: &str) -> Result<Option<Vec<String>>, String> {
    let Some(v) = value else {
        return Ok(None);
    };
    if v.is_null() {
        return Ok(None);
    }
    let raw: Vec<String> = if let Some(s) = v.as_str() {
        s.split(',').map(|x| x.trim().to_string()).collect()
    } else if let Some(arr) = v.as_array() {
        let mut out = Vec::with_capacity(arr.len());
        for item in arr {
            let s = item
                .as_str()
                .ok_or_else(|| format!("{label} entries must be strings"))?
                .trim()
                .to_string();
            out.push(s);
        }
        out
    } else {
        return Err(format!("{label} must be an array or comma-separated string"));
    };
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut out = Vec::new();
    for n in raw {
        if n.is_empty() {
            continue;
        }
        if seen.insert(n.clone()) {
            out.push(n);
        }
    }
    Ok(Some(out))
}

/// Create/update a netclass. Nets are reassigned exclusively: assigning a net to this class
/// removes it from every other class. Wildcard `patterns` (`*`, `?`, `[a-z]`) are matched in
/// class order after explicit `nets` assignments. Omitted fields keep their current values (new classes
/// start from `NetClass::default()` values).
pub fn set_netclass(
    project: &mut Project,
    name: &str,
    width: Option<f64>,
    clearance: Option<f64>,
    via_diameter: Option<f64>,
    via_drill: Option<f64>,
    nets: Option<Vec<String>>,
    patterns: Option<Vec<String>>,
    max_length_mm: Option<f64>,
    max_skew_mm: Option<f64>,
    impedance_ohm: Option<f64>,
    impedance_tolerance_pct: Option<f64>,
    max_current_a: Option<f64>,
) -> Result<Value, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("netclass name must not be empty".into());
    }
    for (label, value) in [
        ("width", width),
        ("clearance", clearance),
        ("via_diameter", via_diameter),
        ("via_drill", via_drill),
        ("max_length_mm", max_length_mm),
        ("max_skew_mm", max_skew_mm),
        ("impedance_ohm", impedance_ohm),
        ("impedance_tolerance_pct", impedance_tolerance_pct),
        ("max_current_a", max_current_a),
    ] {
        if let Some(v) = value {
            if !v.is_finite() || v <= 0.0 {
                return Err(format!("{label} must be a positive finite number"));
            }
        }
    }
    if let Some(list) = &nets {
        for other in project.netclasses.iter_mut() {
            if other.name != name {
                other.nets.retain(|n| !list.contains(n));
            }
        }
    }
    let class = if let Some(idx) = project.netclasses.iter().position(|c| c.name == name) {
        let c = &mut project.netclasses[idx];
        if let Some(v) = width {
            c.width = v;
        }
        if let Some(v) = clearance {
            c.clearance = v;
        }
        if let Some(v) = via_diameter {
            c.via_diameter = v;
        }
        if let Some(v) = via_drill {
            c.via_drill = v;
        }
        if let Some(v) = max_length_mm {
            c.max_length_mm = Some(v);
        }
        if let Some(v) = max_skew_mm {
            c.max_skew_mm = Some(v);
        }
        if let Some(v) = impedance_ohm {
            c.impedance_ohm = Some(v);
        }
        if let Some(v) = impedance_tolerance_pct {
            c.impedance_tolerance_pct = Some(v);
        }
        if let Some(v) = max_current_a {
            c.max_current_a = Some(v);
        }
        if let Some(list) = nets {
            c.nets = list;
        }
        if let Some(list) = patterns {
            c.patterns = list;
        }
        c.clone()
    } else {
        let mut c = NetClass {
            name: name.to_string(),
            ..NetClass::default()
        };
        if let Some(v) = width {
            c.width = v;
        }
        if let Some(v) = clearance {
            c.clearance = v;
        }
        if let Some(v) = via_diameter {
            c.via_diameter = v;
        }
        if let Some(v) = via_drill {
            c.via_drill = v;
        }
        if let Some(v) = max_length_mm {
            c.max_length_mm = Some(v);
        }
        if let Some(v) = max_skew_mm {
            c.max_skew_mm = Some(v);
        }
        if let Some(v) = impedance_ohm {
            c.impedance_ohm = Some(v);
        }
        if let Some(v) = impedance_tolerance_pct {
            c.impedance_tolerance_pct = Some(v);
        }
        if let Some(v) = max_current_a {
            c.max_current_a = Some(v);
        }
        if let Some(list) = nets {
            c.nets = list;
        }
        if let Some(list) = patterns {
            c.patterns = list;
        }
        project.netclasses.push(c.clone());
        c
    };
    Ok(json!({"ok": true, "netclass": class, "netclasses": project.netclasses}))
}

/// Remove a netclass by name (the Default netclass cannot be removed; nets fall back to
/// Default automatically).
pub fn remove_netclass(project: &mut Project, name: &str) -> Result<Value, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("netclass name must not be empty".into());
    }
    if name == "Default" {
        return Err("the Default netclass cannot be removed".into());
    }
    let before = project.netclasses.len();
    project.netclasses.retain(|c| c.name != name);
    if project.netclasses.len() == before {
        return Err(format!("netclass '{name}' not found"));
    }
    Ok(json!({"ok": true, "removed": name, "netclasses": project.netclasses}))
}

/// Apply a `set_netclass`-shaped JSON object (`name`, optional `width`, `clearance`,
/// `via_diameter`, `via_drill`, `nets`).
pub fn set_netclass_from_value(project: &mut Project, action: &Value) -> Result<Value, String> {
    let name = action
        .get("name")
        .and_then(|v| v.as_str())
        .ok_or("missing netclass name")?;
    let num = |key: &str| -> Result<Option<f64>, String> {
        match action.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => v
                .as_f64()
                .map(Some)
                .ok_or_else(|| format!("'{key}' must be a number")),
        }
    };
    let nets = parse_list(action.get("nets"), "nets")?;
    let patterns = parse_list(action.get("patterns"), "patterns")?;
    let max_length = num("max_length_mm")?;
    let max_skew = num("max_skew_mm")?;
    let impedance = num("impedance_ohm")?;
    let impedance_tol = num("impedance_tolerance_pct")?;
    let max_current = num("max_current_a")?;
    set_netclass(
        project,
        name,
        num("width")?,
        num("clearance")?,
        num("via_diameter")?,
        num("via_drill")?,
        nets,
        patterns,
        max_length,
        max_skew,
        impedance,
        impedance_tol,
        max_current,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn netclass_assignment_is_exclusive_and_validated() {
        let mut p = Project::new("nc");
        let res = set_netclass_from_value(
            &mut p,
            &json!({"name": "POWER", "width": 0.5, "clearance": 0.3, "via_diameter": 1.0, "via_drill": 0.5, "nets": ["VCC", "GND", " VCC "]}),
        )
        .unwrap();
        assert_eq!(res["netclass"]["name"], "POWER");
        assert_eq!(res["netclass"]["nets"], json!(["VCC", "GND"]));
        assert_eq!(p.netclass_for("VCC").name, "POWER");
        assert_eq!(p.netclass_for("VCC").width, 0.5);
        assert_eq!(p.netclass_for("OTHER").name, "Default");
        // Reassigning GND to SIGNAL removes it from POWER.
        set_netclass(&mut p, "SIGNAL", None, None, None, None, Some(vec!["GND".into(), "SIG1".into()]), None, None, None, None, None, None).unwrap();
        assert_eq!(p.netclass_for("GND").name, "SIGNAL");
        let power = p.netclasses.iter().find(|c| c.name == "POWER").unwrap();
        assert_eq!(power.nets, vec!["VCC".to_string()]);
        // Strings with commas work and dedupe.
        set_netclass_from_value(&mut p, &json!({"name": "POWER", "nets": "VCC, +5V, VCC"})).unwrap();
        let power = p.netclasses.iter().find(|c| c.name == "POWER").unwrap();
        assert_eq!(power.nets, vec!["VCC".to_string(), "+5V".to_string()]);
        // Wildcard patterns: explicit nets win over patterns; first matching class wins.
        set_netclass_from_value(
            &mut p,
            &json!({"name": "USB", "clearance": 0.15, "patterns": ["USB_*", "CC[12]"]}),
        )
        .unwrap();
        assert_eq!(p.netclass_for("USB_DP").name, "USB");
        assert_eq!(p.netclass_for("CC1").name, "USB");
        assert_eq!(p.netclass_for("CC3").name, "Default");
        assert_eq!(p.netclass_for("VCC").name, "POWER");
        assert_eq!(
            p.netclass_for("USB_DP").patterns,
            vec!["USB_*".to_string(), "CC[12]".to_string()]
        );
        // Length and skew limits are validated and stored on the class.
        set_netclass_from_value(
            &mut p,
            &json!({"name": "USB", "patterns": ["USB_*"], "max_length_mm": 40.0, "max_skew_mm": 0.5}),
        )
        .unwrap();
        assert_eq!(p.netclass_for("USB_DP").max_length_mm, Some(40.0));
        assert_eq!(p.netclass_for("USB_DP").max_skew_mm, Some(0.5));
        assert!(set_netclass(&mut p, "BAD", None, None, None, None, None, None, Some(0.0), None, None, None, None).is_err());
        set_netclass_from_value(
            &mut p,
            &json!({"name": "USB", "impedance_ohm": 50.0, "impedance_tolerance_pct": 10.0}),
        )
        .unwrap();
        assert_eq!(p.netclass_for("USB_DP").impedance_ohm, Some(50.0));
        assert_eq!(p.netclass_for("USB_DP").impedance_tolerance_pct, Some(10.0));
        set_netclass_from_value(
            &mut p,
            &json!({"name": "POWER", "max_current_a": 1.5}),
        )
        .unwrap();
        assert_eq!(p.netclass_for("VCC").max_current_a, Some(1.5));
        assert!(set_netclass_from_value(&mut p, &json!({"name": "POWER", "max_current_a": 0.0})).is_err());
        assert!(set_netclass(&mut p, "BAD", None, None, None, None, None, None, None, None, Some(0.0), None, None).is_err());
        // Invalid dimensions and reserved removal are rejected.
        assert!(set_netclass(&mut p, "BAD", Some(0.0), None, None, None, None, None, None, None, None, None, None).is_err());
        assert!(set_netclass(&mut p, "BAD", None, Some(-0.1), None, None, None, None, None, None, None, None, None).is_err());
        assert!(remove_netclass(&mut p, "Default").is_err());
        assert!(remove_netclass(&mut p, "NOPE").is_err());
        let res = remove_netclass(&mut p, "POWER").unwrap();
        assert_eq!(res["removed"], "POWER");
        assert_eq!(p.netclass_for("VCC").name, "Default");
    }
}
