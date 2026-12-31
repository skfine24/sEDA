//! Schematic netlist export/compare (KiCad 9/10/11 `kicad-cli`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use seda_routing_core::Board;

use crate::kicad_cli::discover_kicad_cli;
use crate::sexpr::SExpr;
use crate::KicadError;

#[derive(Debug, Clone, Default)]
pub struct Netlist {
    /// normalized net name -> set of `REF.PIN`
    pub nets: BTreeMap<String, BTreeSet<String>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NetlistComparison {
    pub checked: bool,
    pub ok: bool,
    pub schematic_nets: usize,
    pub pcb_nets: usize,
    pub missing_in_pcb: Vec<String>,
    pub extra_in_pcb: Vec<String>,
    pub pin_mismatches: Vec<String>,
    pub notes: Vec<String>,
}

pub fn normalize_net_name(name: &str) -> String {
    let trimmed = name.trim();
    let stripped = trimmed.strip_prefix('/').unwrap_or(trimmed);
    stripped.to_string()
}

pub fn parse_netlist_text(text: &str) -> Result<Netlist, KicadError> {
    let root = SExpr::parse(text)?;
    let mut nets: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let net_lists = root
        .get("nets")
        .map(|n| n.get_all("net").collect::<Vec<_>>())
        .unwrap_or_default();
    let candidates: Vec<&SExpr> = if net_lists.is_empty() {
        root.get_all("net").collect()
    } else {
        net_lists
    };
    for net in candidates {
        let name = net
            .get("name")
            .and_then(|n| n.atom_at(1))
            .or_else(|| net.atom_at(1))
            .unwrap_or("");
        let key = normalize_net_name(name);
        if key.is_empty() {
            continue;
        }
        let entry = nets.entry(key).or_default();
        for node in net.get_all("node") {
            let r = node.get("ref").and_then(|r| r.atom_at(1));
            let p = node.get("pin").and_then(|p| p.atom_at(1));
            if let (Some(r), Some(p)) = (r, p) {
                entry.insert(format!("{r}.{p}"));
            }
        }
    }
    Ok(Netlist { nets })
}

pub fn board_net_map(board: &Board) -> BTreeMap<String, BTreeSet<String>> {
    let mut map: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for pad in &board.pads {
        if pad.net.is_empty() {
            continue;
        }
        map.entry(normalize_net_name(&pad.net))
            .or_default()
            .insert(format!("{}.{}", pad.reference, pad.number));
    }
    map
}

pub fn compare_netlist(netlist: &Netlist, board: &Board) -> NetlistComparison {
    let pcb = board_net_map(board);
    let mut out = NetlistComparison {
        checked: true,
        ok: true,
        schematic_nets: netlist.nets.len(),
        pcb_nets: pcb.len(),
        ..Default::default()
    };
    // Mounting holes / board-only mechanical footprints intentionally tied to a
    // net (usually GND) on the PCB are reported as notes, not mismatches.
    let benign_refs: BTreeSet<String> = board
        .footprints
        .iter()
        .filter(|f| {
            let lib = f.lib_id.to_lowercase();
            lib.contains("mountinghole")
                || f.attributes.iter().any(|a| a == "board_only")
        })
        .map(|f| f.reference.clone())
        .collect();
    let is_benign_pin = |pin: &str| -> bool {
        pin.split_once('.')
            .map(|(r, _)| benign_refs.contains(r))
            .unwrap_or(false)
    };
    let mut ignored_nc = 0usize;
    let mut benign_extra: Vec<String> = Vec::new();
    for (name, sch_pins) in &netlist.nets {
        match pcb.get(name) {
            None => {
                if name.starts_with("unconnected-") {
                    ignored_nc += 1;
                } else if !sch_pins.is_empty() {
                    out.missing_in_pcb.push(name.clone());
                }
            }
            Some(pcb_pins) => {
                let missing: Vec<&String> = sch_pins.difference(pcb_pins).collect();
                let extra_all: Vec<&String> = pcb_pins.difference(sch_pins).collect();
                let extra: Vec<&String> = extra_all
                    .iter()
                    .copied()
                    .filter(|p| !is_benign_pin(p))
                    .collect();
                for p in extra_all.iter().filter(|p| is_benign_pin(p)) {
                    benign_extra.push(format!("{name}: {p}"));
                }
                if !missing.is_empty() || !extra.is_empty() {
                    out.pin_mismatches.push(format!(
                        "{}: missing on PCB [{}], extra on PCB [{}]",
                        name,
                        missing.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", "),
                        extra.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
                    ));
                }
            }
        }
    }
    for (name, pins) in &pcb {
        if name.starts_with("unconnected-") || netlist.nets.contains_key(name) {
            continue;
        }
        if !pins.is_empty() && pins.iter().all(|p| is_benign_pin(p)) {
            benign_extra.push(format!("{name} (mounting/board-only pads only)"));
        } else {
            out.extra_in_pcb.push(name.clone());
        }
    }
    if ignored_nc > 0 {
        out.notes.push(format!(
            "{ignored_nc} schematic unconnected-* no-connect net(s) ignored"
        ));
    }
    if !benign_extra.is_empty() {
        benign_extra.sort();
        out.notes.push(format!(
            "benign PCB-only mounting/board-only pad connection(s) ignored: {}",
            benign_extra.join(", ")
        ));
    }
    out.ok = out.missing_in_pcb.is_empty()
        && out.extra_in_pcb.is_empty()
        && out.pin_mismatches.is_empty();
    out
}

/// Export the schematic netlist via kicad-cli and compare it with the board.
pub fn export_and_compare_netlist(
    schematic: &Path,
    board: &Board,
) -> Result<NetlistComparison, String> {
    let cli = discover_kicad_cli().ok_or_else(|| {
        "kicad-cli not found (set KICAD_CLI or install KiCad 9/10/11)".to_string()
    })?;
    let tmp_dir = std::env::temp_dir().join("seda-routing");
    std::fs::create_dir_all(&tmp_dir).map_err(|e| e.to_string())?;
    let stamp = std::process::id();
    let out = tmp_dir.join(format!("netlist-{stamp}.net"));
    cli.export_netlist(schematic, &out)?;
    let text = std::fs::read_to_string(&out).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&out);
    let netlist = parse_netlist_text(&text).map_err(|e| e.to_string())?;
    Ok(compare_netlist(&netlist, board))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_kicad_sexpr_netlist() {
        let text = r#"(export (version "E")
          (nets
            (net (code "1") (name "/GND") (node (ref "R1") (pin "1")) (node (ref "C1") (pin "2")))
            (net (code "2") (name "VCC") (node (ref "R1") (pin "2")))
          ))"#;
        let n = parse_netlist_text(text).unwrap();
        assert_eq!(n.nets.len(), 2);
        assert!(n.nets["GND"].contains("C1.2"));
        assert_eq!(normalize_net_name("/GND"), "GND");
    }
}
