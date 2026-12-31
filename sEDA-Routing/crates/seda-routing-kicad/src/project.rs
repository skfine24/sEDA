//! `.kicad_pro` netclass and design-rule loader (KiCad 9/10/11 tolerant).

use std::path::Path;

use serde_json::Value;
pub use seda_routing_core::glob_match;
use seda_routing_core::{DesignRules, NetClass};

#[derive(Debug, Clone)]
pub struct ProjectSettings {
    pub loaded: bool,
    pub netclasses: Vec<NetClass>,
    /// `(netclass, pattern)` pairs from `net_settings.netclass_patterns`.
    pub netclass_patterns: Vec<(String, String)>,
    /// Explicit `(net, netclass)` assignments from `net_settings.netclass_assignments`.
    pub netclass_assignments: Vec<(String, String)>,
    pub rules: DesignRules,
    pub warnings: Vec<String>,
}

fn num(value: Option<&Value>) -> Option<f64> {
    value.and_then(|v| v.as_f64().or_else(|| v.as_str()?.parse().ok()))
}

fn positive(value: Option<&Value>) -> Option<f64> {
    num(value).filter(|v| *v > 0.0)
}

pub fn default_netclass() -> NetClass {
    NetClass {
        name: "Default".into(),
        width: 0.2,
        clearance: 0.2,
        via_diameter: 0.6,
        via_drill: 0.3,
        nets: vec![],
    }
}

pub fn load_project_settings(pcb_path: &Path) -> ProjectSettings {
    let mut out = ProjectSettings {
        loaded: false,
        netclasses: vec![default_netclass()],
        netclass_patterns: Vec::new(),
        netclass_assignments: Vec::new(),
        rules: DesignRules::default(),
        warnings: Vec::new(),
    };
    let pro_path = pcb_path.with_extension("kicad_pro");
    if !pro_path.is_file() {
        out.warnings.push(format!(
            "kicad_pro not found for {}: using built-in default netclass/rules",
            pcb_path.display()
        ));
        return out;
    }
    let Ok(text) = std::fs::read_to_string(&pro_path) else {
        out.warnings.push(format!(
            "kicad_pro could not be read ({}): using built-in default netclass/rules",
            pro_path.display()
        ));
        return out;
    };
    // Tolerate a UTF-8 BOM written by Windows editors / PowerShell.
    let text = text.trim_start_matches('\u{feff}');
    let Ok(root) = serde_json::from_str::<Value>(text) else {
        out.warnings.push(format!(
            "kicad_pro parse failed ({}): using built-in default netclass/rules",
            pro_path.display()
        ));
        return out;
    };
    out.loaded = true;

    let classes = root
        .get("net_settings")
        .and_then(|n| n.get("classes"))
        .and_then(|c| c.as_array());
    if let Some(classes) = classes {
        let mut parsed = Vec::new();
        for c in classes {
            let name = c.get("name").and_then(|v| v.as_str()).unwrap_or("Default");
            let nets = c
                .get("nets")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|n| n.as_str().map(|s| s.to_string()))
                        .collect()
                })
                .unwrap_or_default();
            parsed.push(NetClass {
                name: name.to_string(),
                width: num(c.get("track_width")).unwrap_or(0.2),
                clearance: num(c.get("clearance")).unwrap_or(0.2),
                via_diameter: num(c.get("via_diameter")).unwrap_or(0.6),
                via_drill: num(c.get("via_drill")).unwrap_or(0.3),
                nets,
            });
        }
        if !parsed.is_empty() {
            out.netclasses = parsed;
        }
    }

    // KiCad 6+ stores netclass wildcard assignments under
    // net_settings.netclass_patterns and (optionally) explicit assignments in
    // net_settings.netclass_assignments.
    if let Some(patterns) = root
        .get("net_settings")
        .and_then(|n| n.get("netclass_patterns"))
        .and_then(|p| p.as_array())
    {
        for p in patterns {
            let class = p.get("netclass").and_then(|v| v.as_str());
            let pattern = p.get("pattern").and_then(|v| v.as_str());
            if let (Some(class), Some(pattern)) = (class, pattern) {
                out.netclass_patterns
                    .push((class.to_string(), pattern.to_string()));
            }
        }
    }
    if let Some(assignments) = root
        .get("net_settings")
        .and_then(|n| n.get("netclass_assignments"))
        .and_then(|a| a.as_object())
    {
        for (net, class) in assignments {
            if let Some(class) = class.as_str() {
                out.netclass_assignments
                    .push((net.clone(), class.to_string()));
            }
        }
    }

    // Design rules live under board.design_settings.rules in KiCad 6+.
    let rules = root
        .get("board")
        .and_then(|b| b.get("design_settings"))
        .and_then(|d| d.get("rules"))
        .or_else(|| root.get("rules"));
    if let Some(r) = rules {
        let d = &mut out.rules;
        if let Some(v) = positive(r.get("min_track_width")) {
            d.min_track_width = v;
        }
        if let Some(v) = positive(r.get("min_clearance")) {
            d.min_clearance = v;
        }
        if let Some(v) = positive(r.get("min_via_diameter")) {
            d.min_via_diameter = v;
        }
        if let Some(v) = positive(r.get("min_through_hole_diameter")) {
            d.min_via_drill = v;
        }
        if let Some(v) = positive(r.get("min_hole_clearance")) {
            d.hole_clearance = v;
        }
        if let Some(v) = positive(r.get("min_copper_edge_clearance")) {
            d.copper_edge_clearance = v;
        }
        if let Some(v) = positive(r.get("min_via_annular_width")) {
            d.min_annular_ring = v;
        }
    }
    out
}

/// Resolve `netclass_assignments` + `netclass_patterns` to populate the
/// `NetClass.nets` lists used by the rule compiler. Explicit assignments win;
/// otherwise the first matching pattern wins; unmatched nets stay Default.
pub fn apply_netclass_patterns(
    netclasses: &mut [NetClass],
    net_names: &[String],
    patterns: &[(String, String)],
    assignments: &[(String, String)],
    warnings: &mut Vec<String>,
) {
    let known: Vec<String> = netclasses.iter().map(|n| n.name.clone()).collect();
    let mut warning_classes = std::collections::BTreeSet::new();
    for (class, _) in patterns {
        if !known.contains(class) && warning_classes.insert(class.clone()) {
            warnings.push(format!(
                "kicad_pro netclass pattern references unknown netclass '{class}'"
            ));
        }
    }
    for (class, _) in assignments {
        if !known.contains(class) && warning_classes.insert(class.clone()) {
            warnings.push(format!(
                "kicad_pro netclass assignment references unknown netclass '{class}'"
            ));
        }
    }
    let mut matched: Vec<(String, String)> = Vec::new();
    for net in net_names {
        let assigned = assignments
            .iter()
            .find(|(n, _)| n == net)
            .map(|(_, c)| c.clone());
        let class = assigned.or_else(|| {
            patterns
                .iter()
                .find(|(_, pat)| glob_match(pat, net))
                .map(|(c, _)| c.clone())
        });
        if let Some(class) = class {
            if known.contains(&class) {
                matched.push((net.clone(), class));
            }
        }
    }
    for (net, class) in matched {
        if let Some(nc) = netclasses.iter_mut().find(|n| n.name == class) {
            if !nc.nets.contains(&net) {
                nc.nets.push(net);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glob_matches_ranges_and_wildcards() {
        assert!(glob_match("M[1-4]B", "M3B"));
        assert!(!glob_match("M[1-4]B", "M5B"));
        assert!(glob_match("/*USB_*", "/USB_DP"));
        assert!(glob_match("USB_DP*", "USB_DP_C"));
        assert!(glob_match("VBAT_RAW", "VBAT_RAW"));
        assert!(!glob_match("VBAT_RAW", "VBAT_F"));
    }

    #[test]
    fn patterns_assign_netclasses_in_order() {
        let mut classes = vec![
            NetClass { name: "Default".into(), width: 0.15, clearance: 0.12, via_diameter: 0.45, via_drill: 0.25, nets: vec![] },
            NetClass { name: "Battery".into(), width: 1.0, clearance: 0.15, via_diameter: 0.8, via_drill: 0.4, nets: vec![] },
            NetClass { name: "USB".into(), width: 0.2, clearance: 0.15, via_diameter: 0.45, via_drill: 0.25, nets: vec![] },
        ];
        let nets: Vec<String> = ["VBAT_RAW", "USB_DP_C", "SIG1"].iter().map(|s| s.to_string()).collect();
        let patterns = vec![
            ("USB".into(), "USB_DP*".into()),
            ("Battery".into(), "VBAT_RAW".into()),
        ];
        let mut warnings = Vec::new();
        apply_netclass_patterns(&mut classes, &nets, &patterns, &[], &mut warnings);
        assert!(classes[1].nets.contains(&"VBAT_RAW".to_string()));
        assert!(classes[2].nets.contains(&"USB_DP_C".to_string()));
        assert!(classes[0].nets.is_empty());
        assert!(warnings.is_empty());
    }
}
