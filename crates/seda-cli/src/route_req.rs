//! Build an sEDA-Routing `requirements.json` from sEDA netclasses.
//!
//! sEDA-Routing reads `.kicad_pro` netclasses, but does not resolve KiCad `netclass_patterns`
//! (and ignores some class details). sEDA resolves its own explicit nets + wildcard
//! patterns + `max_length_mm` / `max_skew_mm` and passes explicit per-net overrides,
//! length groups and diff-pair specs so the router sees the same rules as sEDA DRC.

use std::collections::BTreeSet;

use serde_json::{json, Value};
use seda_cad::pad_net_map;
use seda_core::{Project, NetClass};
use seda_library::Library;
use seda_schematic::extract_netlist;

fn norm_net(net: &str) -> Option<String> {
    let n = net.trim();
    if n.is_empty() || n.starts_with("unconnected-") {
        None
    } else {
        Some(n.to_string())
    }
}

/// All copper/electrical net names known to the project (schematic + pads + board objects).
pub fn project_net_names(project: &Project, library: &Library) -> Vec<String> {
    let mut nets: BTreeSet<String> = BTreeSet::new();
    for n in &extract_netlist(project, library).nets {
        if let Some(name) = norm_net(&n.name) {
            nets.insert(name);
        }
    }
    for net in pad_net_map(project, library).values() {
        if let Some(name) = norm_net(net) {
            nets.insert(name);
        }
    }
    for t in &project.board.tracks {
        if let Some(name) = norm_net(&t.net) {
            nets.insert(name);
        }
    }
    for v in &project.board.vias {
        if let Some(name) = norm_net(&v.net) {
            nets.insert(name);
        }
    }
    for z in &project.board.zones {
        if !z.keepout {
            if let Some(name) = norm_net(&z.net) {
                nets.insert(name);
            }
        }
    }
    nets.into_iter().collect()
}

fn pair_partner(net: &str) -> Option<String> {
    if let Some(base) = net.strip_suffix("_P") {
        Some(format!("{base}_N"))
    } else if let Some(base) = net.strip_suffix("_DP") {
        Some(format!("{base}_DM"))
    } else if let Some(base) = net.strip_suffix('+') {
        Some(format!("{base}-"))
    } else {
        None
    }
}

fn pair_skew_limit(project: &Project, p_net: &str, n_net: &str) -> Option<f64> {
    let cp = project.netclass_for(p_net);
    let cn = project.netclass_for(n_net);
    match (cp.max_skew_mm, cn.max_skew_mm) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

/// Build the sEDA-Routing requirements JSON object for a project.
///
/// - `overrides`: every project net gets explicit width/clearance/via values from its
///   resolved sEDA netclass (explicit assignment first, then wildcard patterns, then Default).
/// - `length_groups`: one group per netclass with `max_length_mm`.
/// - `diff_pairs`: explicit pairs (`_P/_N`, `_DP/_DM`, `+/-`) whose netclass sets
///   `max_skew_mm`; automatic `_P/_N` detection is disabled to avoid crystal false positives.
/// - `skip_zone_nets`: preserved true (sEDA's existing sEDA-Routing default).
pub fn build_routing_requirements(project: &Project, library: &Library) -> (Value, Value) {
    let nets = project_net_names(project, library);
    let mut overrides: Vec<Value> = Vec::with_capacity(nets.len());
    let mut class_nets: std::collections::BTreeMap<String, Vec<String>> = std::collections::BTreeMap::new();
    for net in &nets {
        let nc: &NetClass = project.netclass_for(net);
        overrides.push(json!({
            "net": net,
            "width_mm": nc.width,
            "clearance_mm": nc.clearance,
            "via_diameter_mm": nc.via_diameter,
            "via_drill_mm": nc.via_drill,
        }));
        class_nets.entry(nc.name.clone()).or_default().push(net.clone());
    }
    let net_set: BTreeSet<&String> = nets.iter().collect();
    let mut diff_pairs: Vec<Value> = Vec::new();
    for net in &nets {
        let Some(partner) = pair_partner(net) else { continue };
        if !net_set.contains(&partner) {
            continue;
        }
        let Some(limit) = pair_skew_limit(project, net, &partner) else { continue };
        let name = net
            .strip_suffix("_P")
            .or_else(|| net.strip_suffix("_DP"))
            .unwrap_or(net.as_str())
            .trim_end_matches('+')
            .to_string();
        diff_pairs.push(json!({
            "name": name,
            "p_net": net,
            "n_net": partner,
            "max_skew_mm": limit,
        }));
    }
    let mut length_groups: Vec<Value> = Vec::new();
    for c in &project.netclasses {
        let Some(max_len) = c.max_length_mm else { continue };
        let Some(list) = class_nets.get(&c.name) else { continue };
        let group_nets: Vec<&String> = list
            .iter()
            .filter(|n| project.netclass_for(n).name == c.name)
            .collect();
        if group_nets.is_empty() {
            continue;
        }
        length_groups.push(json!({
            "name": format!("netclass:{}", c.name),
            "nets": group_nets,
            "max_length_mm": max_len,
        }));
    }
    let req = json!({
        "overrides": overrides,
        "length_groups": length_groups,
        "diff_pairs": diff_pairs,
        "auto_diff_pairs": false,
        "skip_zone_nets": true,
    });
    let summary = json!({
        "overrides": overrides.len(),
        "length_groups": length_groups.len(),
        "diff_pairs": diff_pairs.len(),
        "auto_diff_pairs": false,
    });
    (req, summary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use seda_core::{Point2, Project, Track};

    fn project_with_tracks() -> Project {
        let mut project = Project::new("route-req");
        for (i, net) in ["USB_DP", "USB_DM", "VBAT_RAW", "GND", "XTAL_P", "XTAL_N"].iter().enumerate() {
            project.board.tracks.push(Track {
                id: format!("t{i}"),
                net: net.to_string(),
                layer: 0,
                width: 0.2,
                points: vec![Point2::new(0.0, i as f64), Point2::new(5.0, i as f64)],
                locked: false,
            });
        }
        project
    }

    #[test]
    fn requirements_resolve_wildcards_length_groups_and_explicit_pairs() {
        let mut project = project_with_tracks();
        let lib = Library::builtin();
        project.netclasses.push(NetClass {
            name: "USB".into(),
            clearance: 0.15,
            width: 0.2,
            via_diameter: 0.45,
            via_drill: 0.25,
            nets: Vec::new(),
            patterns: vec!["USB_*".into()],
            max_length_mm: None,
            max_skew_mm: Some(0.5),
            impedance_ohm: None,
            impedance_tolerance_pct: None,
            max_current_a: None,
        });
        project.netclasses.push(NetClass {
            name: "Battery".into(),
            clearance: 0.15,
            width: 1.0,
            via_diameter: 0.8,
            via_drill: 0.4,
            nets: vec!["VBAT_RAW".into()],
            patterns: Vec::new(),
            max_length_mm: Some(25.0),
            max_skew_mm: None,
            impedance_ohm: None,
            impedance_tolerance_pct: None,
            max_current_a: None,
        });
        let (req, summary) = build_routing_requirements(&project, &lib);
        assert_eq!(summary["overrides"], 6);
        assert_eq!(summary["length_groups"], 1);
        assert_eq!(summary["diff_pairs"], 1);
        assert_eq!(req["auto_diff_pairs"], false);
        assert_eq!(req["skip_zone_nets"], true);
        let ov = req["overrides"].as_array().unwrap();
        let usb_dp = ov.iter().find(|o| o["net"] == "USB_DP").unwrap();
        assert_eq!(usb_dp["clearance_mm"], 0.15);
        assert_eq!(usb_dp["via_diameter_mm"], 0.45);
        assert_eq!(usb_dp["via_drill_mm"], 0.25);
        let battery = ov.iter().find(|o| o["net"] == "VBAT_RAW").unwrap();
        assert_eq!(battery["width_mm"], 1.0);
        assert_eq!(battery["clearance_mm"], 0.15);
        let gnd = ov.iter().find(|o| o["net"] == "GND").unwrap();
        assert_eq!(gnd["width_mm"], 0.25);
        // USB pair carries max_skew; crystal pair has no configured skew and is not emitted.
        let pairs = req["diff_pairs"].as_array().unwrap();
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0]["p_net"], "USB_DP");
        assert_eq!(pairs[0]["n_net"], "USB_DM");
        assert_eq!(pairs[0]["max_skew_mm"], 0.5);
        let groups = req["length_groups"].as_array().unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0]["name"], "netclass:Battery");
        assert_eq!(groups[0]["nets"], json!(["VBAT_RAW"]));
        assert_eq!(groups[0]["max_length_mm"], 25.0);
    }
}
