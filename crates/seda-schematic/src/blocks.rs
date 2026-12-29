//! Functional schematic blocks (build 63+).
//!
//! Symbols are classified into functional groups (Power, Controller, Indicators, Connectors,
//! Other) using the library part metadata and the extracted netlist. `auto_blocks` creates
//! titled block frames and, when the schematic has no free wires, arranges the symbols (and
//! the pin labels / no-connect markers attached to them) into a tidy block layout.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde_json::{json, Value};
use seda_core::{LabelKind, Point2, PinType, Project, SchBlock};
use seda_library::Library;

use crate::{extract_netlist, symbol_bbox_world};

pub const BLOCK_COLORS: [&str; 6] = ["#2f81f7", "#3fb950", "#d29922", "#a371f7", "#f778ba", "#39c5cf"];
pub const BLOCK_GROUPS: [&str; 5] = ["Power", "Controller", "Indicators", "Connectors", "Other"];

pub fn palette_color(index: usize) -> &'static str {
    BLOCK_COLORS[index % BLOCK_COLORS.len()]
}

fn ref_sort_key(r: &str) -> (String, u64, String) {
    let idx = r.find(|c: char| c.is_ascii_digit()).unwrap_or(r.len());
    let (prefix, digits) = r.split_at(idx);
    let n = digits
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .parse::<u64>()
        .unwrap_or(0);
    (prefix.to_string(), n, digits.to_string())
}

fn ref_prefix(r: &str) -> String {
    r.chars().take_while(|c| c.is_ascii_alphabetic()).collect::<String>().to_ascii_uppercase()
}

fn contains_any(hay: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| hay.contains(n))
}

fn is_power_name(name: &str) -> bool {
    let u = name.trim().to_ascii_uppercase();
    if u.is_empty() {
        return false;
    }
    matches!(u.as_str(), "GND" | "AGND" | "DGND" | "VSS" | "VCC" | "VDD" | "VIN" | "VBAT" | "VUSB" | "VPP")
        || matches!(u.as_str(), "5V" | "3V3" | "3.3V" | "12V" | "24V" | "+5V" | "+3V3" | "+3.3V" | "+12V")
        || u.starts_with("VCC")
        || u.starts_with("VDD")
        || u.ends_with("GND")
        || u.ends_with("_VCC")
        || u.ends_with("_VDD")
}

struct NetContext {
    nets_of: HashMap<String, BTreeSet<String>>,
    power_nets: BTreeSet<String>,
}

fn net_context(project: &Project, library: &Library) -> NetContext {
    let netlist = extract_netlist(project, library);
    let mut nets_of: HashMap<String, BTreeSet<String>> = HashMap::new();
    let mut power_nets: BTreeSet<String> = BTreeSet::new();
    for l in &project.schematic.labels {
        if l.kind == LabelKind::Power {
            power_nets.insert(l.name.trim().to_string());
        }
    }
    for net in &netlist.nets {
        let name = net.name.trim();
        if name.is_empty() {
            continue;
        }
        if is_power_name(name) {
            power_nets.insert(name.to_string());
        }
        for p in &net.pins {
            if p.reference.starts_with('#') {
                continue;
            }
            nets_of.entry(p.reference.clone()).or_default().insert(name.to_string());
        }
    }
    NetContext { nets_of, power_nets }
}

/// Functional group for a single symbol (base classification, before passive redistribution).
fn base_group(project: &Project, library: &Library, ctx: &NetContext, reference: &str) -> &'static str {
    let Some(sym) = project.schematic.symbols.iter().find(|s| s.reference == reference) else {
        return "Other";
    };
    let Some(part) = library.get(&sym.part_id) else {
        return "Other";
    };
    let text = format!(
        "{} {} {} {} {}",
        part.id, part.name, part.category, part.description, sym.value
    )
    .to_ascii_lowercase();
    let prefix = ref_prefix(reference);

    // 1. Voltage regulators / power conversion.
    if contains_any(
        &text,
        &[
            "regulator", "ams1117", "lm1117", "lm317", "lm780", "78l0", "7805", "79l0", "ldo",
            "buck", "boost", "dc-dc", "dcdc", "buck-boost", "tps5", "tps6", "mp1584", "lm2596",
            "voltage reference",
        ],
    ) {
        return "Power";
    }

    // 2. Connectors, headers, terminals. A connector wired only to power nets belongs to Power.
    let is_connector = matches!(prefix.as_str(), "J" | "P" | "CN" | "CON" | "X" | "XS" | "XP")
        || contains_any(&text, &["connector", "header", "terminal", "jack", "plug", "socket", "usb"]);
    if is_connector {
        let nets = ctx.nets_of.get(reference);
        let all_power = nets.map(|n| !n.is_empty() && n.iter().all(|x| ctx.power_nets.contains(x))).unwrap_or(false);
        return if all_power { "Power" } else { "Connectors" };
    }

    // 3. LEDs and indicators.
    let id_l = part.id.to_ascii_lowercase();
    let cat_l = part.category.to_ascii_lowercase();
    let is_led = cat_l.contains("led")
        || id_l.starts_with("led_")
        || id_l.contains("_led")
        || id_l.contains("led_")
        || text.contains("led_");
    if is_led && !text.contains("led driver") {
        return "Indicators";
    }

    // 4. Controllers: parts with bidirectional/tristate pins, multi-pin ICs, known MCU families.
    let pins = part.symbol.pin_world(sym);
    let has_bidir = pins
        .iter()
        .any(|p| matches!(p.electrical_type, PinType::Bidirectional | PinType::TriState));
    let has_io = pins
        .iter()
        .any(|p| matches!(p.electrical_type, PinType::Input | PinType::Output | PinType::Bidirectional | PinType::TriState));
    let mcu_name = contains_any(
        &text,
        &[
            "microcontroller", " mcu", "processor", "fpga", "attiny", "atmega", "stm32", "esp32",
            "esp8266", "rp2040", "pic1", "pic16", "pic18", "nrf5", "samd", "dsp", "cpu",
        ],
    );
    if has_bidir || mcu_name || (pins.len() >= 6 && has_io) {
        return "Controller";
    }
    "Other"
}

/// Classify every schematic symbol into functional groups (ordered Power, Controller,
/// Indicators, Connectors, Other). Passives are attached to the block they serve.
pub fn classify(project: &Project, library: &Library) -> Vec<(String, Vec<String>)> {
    let ctx = net_context(project, library);
    let mut base: HashMap<String, &'static str> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    for sym in &project.schematic.symbols {
        // Power-flag style symbols (#FLG1, ...) belong to the Power block.
        let group = if sym.reference.starts_with('#') {
            "Power"
        } else {
            base_group(project, library, &ctx, &sym.reference)
        };
        order.push(sym.reference.clone());
        base.insert(sym.reference.clone(), group);
    }
    // Nets touched by symbols of each functional group.
    let mut group_nets: HashMap<&'static str, BTreeSet<String>> = HashMap::new();
    for (reference, group) in &base {
        if let Some(nets) = ctx.nets_of.get(reference) {
            group_nets.entry(*group).or_default().extend(nets.iter().cloned());
        }
    }
    let mut groups: BTreeMap<&'static str, Vec<String>> = BTreeMap::new();
    for reference in &order {
        let mut group = base.get(reference).copied().unwrap_or("Other");
        if group == "Other" {
            let all_nets: Vec<String> = ctx
                .nets_of
                .get(reference)
                .map(|n| n.iter().cloned().collect())
                .unwrap_or_default();
            let signal_nets: Vec<String> = all_nets
                .iter()
                .filter(|x| !ctx.power_nets.contains(*x))
                .cloned()
                .collect();
            let shares = |target: &str| {
                signal_nets
                    .iter()
                    .any(|n| group_nets.get(target).map(|s| s.contains(n)).unwrap_or(false))
            };
            // Passives (series resistors, decoupling caps, ...) join the block they serve.
            if !signal_nets.is_empty() {
                if shares("Controller") {
                    group = "Controller";
                } else if shares("Indicators") {
                    group = "Indicators";
                } else if shares("Power") {
                    group = "Power";
                }
            }
            if group == "Other"
                && !all_nets.is_empty()
                && all_nets.iter().all(|n| ctx.power_nets.contains(n))
            {
                group = "Power";
            }
        }
        groups.entry(group).or_default().push(reference.clone());
    }
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    for name in BLOCK_GROUPS {
        if let Some(mut refs) = groups.remove(name) {
            refs.sort_by(|a, b| ref_sort_key(a).cmp(&ref_sort_key(b)));
            out.push((name.to_string(), refs));
        }
    }
    out
}

fn symbol_bbox(project: &Project, library: &Library, reference: &str) -> Option<[f64; 4]> {
    let sym = project.schematic.symbols.iter().find(|s| s.reference == reference)?;
    let part = library.get(&sym.part_id)?;
    let b = symbol_bbox_world(sym, part);
    Some([b[0], b[1], b[2], b[3]])
}

fn pin_attached_markers(
    project: &Project,
    old_positions: &HashMap<String, Vec<Point2>>,
) -> (Vec<(usize, String, f64, f64)>, Vec<(usize, String, f64, f64)>) {
    let tol = 0.06;
    let mut labels = Vec::new();
    for (i, l) in project.schematic.labels.iter().enumerate() {
        'outer: for sym in &project.schematic.symbols {
            let Some(pins) = old_positions.get(&sym.reference) else { continue };
            for p in pins {
                if (l.x - p.x).abs() <= tol && (l.y - p.y).abs() <= tol {
                    labels.push((i, sym.reference.clone(), 0.0, 0.0));
                    break 'outer;
                }
            }
        }
    }
    let mut ncs = Vec::new();
    for (i, nc) in project.schematic.no_connects.iter().enumerate() {
        'outer: for sym in &project.schematic.symbols {
            let Some(pins) = old_positions.get(&sym.reference) else { continue };
            for p in pins {
                if (nc.x - p.x).abs() <= tol && (nc.y - p.y).abs() <= tol {
                    ncs.push((i, sym.reference.clone(), 0.0, 0.0));
                    break 'outer;
                }
            }
        }
    }
    (labels, ncs)
}

/// Classify symbols into functional blocks and optionally arrange the schematic into a tidy
/// block layout. Layout is skipped (with a warning) when the schematic contains free wires,
/// because moving symbols would detach the wires; blocks then frame the existing placement.
pub fn auto_blocks(project: &mut Project, library: &Library, layout: bool) -> Value {
    let groups = classify(project, library);
    let mut warnings: Vec<String> = Vec::new();
    let has_wires = !project.schematic.wires.is_empty();
    let do_layout = layout && !has_wires;
    if layout && has_wires {
        warnings.push(
            "schematic has wires: symbols were not moved; blocks frame the existing placement".into(),
        );
    }
    // Old pin positions + attached labels/no-connects (moved together with their symbol).
    let mut old_pins: HashMap<String, Vec<Point2>> = HashMap::new();
    for sym in &project.schematic.symbols {
        let mut pts = Vec::new();
        if let Some(part) = library.get(&sym.part_id) {
            for p in part.symbol.pin_world(sym) {
                pts.push(Point2::new(p.x, p.y));
            }
        }
        old_pins.insert(sym.reference.clone(), pts);
    }
    let (labels, ncs) = pin_attached_markers(project, &old_pins);
    let old_xy: HashMap<String, (f64, f64)> = project
        .schematic
        .symbols
        .iter()
        .map(|s| (s.reference.clone(), (s.x, s.y)))
        .collect();

    let mut blocks: Vec<SchBlock> = Vec::new();
    let mut moved_symbols = 0usize;
    if do_layout {
        let cell_w = 46.0_f64;
        let cell_h = 40.0_f64;
        let pad_x = 10.0_f64;
        let pad_y = 8.0_f64;
        let gap = 14.0_f64;
        let max_row = 250.0_f64;
        let (mut cursor_x, mut cursor_y, mut row_h) = (15.0_f64, 15.0_f64, 0.0_f64);
        let mut deltas: HashMap<String, (f64, f64)> = HashMap::new();
        for (bi, (name, refs)) in groups.iter().enumerate() {
            let n = refs.len().max(1);
            let cols = n.min(3);
            let rows = (n + cols - 1) / cols;
            let w = cols as f64 * cell_w + 2.0 * pad_x;
            let h = rows as f64 * cell_h + 2.0 * pad_y;
            if cursor_x > 15.0 && cursor_x + w > max_row {
                cursor_x = 15.0;
                cursor_y += row_h + gap;
                row_h = 0.0;
            }
            let bx = cursor_x;
            let by = cursor_y;
            cursor_x += w + gap;
            row_h = row_h.max(h);
            for (i, reference) in refs.iter().enumerate() {
                let col = i % cols;
                let row = i / cols;
                let cx = bx + pad_x + col as f64 * cell_w + cell_w / 2.0;
                let cy = by + pad_y + row as f64 * cell_h + cell_h / 2.0;
                if let Some(sym) = project.schematic.symbols.iter_mut().find(|s| &s.reference == reference) {
                    let (ox, oy) = old_xy.get(reference).copied().unwrap_or((sym.x, sym.y));
                    deltas.insert(reference.clone(), (cx - ox, cy - oy));
                    sym.x = cx;
                    sym.y = cy;
                    moved_symbols += 1;
                }
            }
            let mut sorted_refs = refs.clone();
            sorted_refs.sort_by(|a, b| ref_sort_key(a).cmp(&ref_sort_key(b)));
            blocks.push(SchBlock {
                id: format!("blk-{}", name.to_ascii_lowercase()),
                name: name.clone(),
                x: bx,
                y: by,
                w,
                h,
                color: Some(palette_color(bi).to_string()),
                symbols: sorted_refs,
            });
        }
        for (idx, reference, _, _) in &labels {
            if let Some((dx, dy)) = deltas.get(reference) {
                project.schematic.labels[*idx].x += dx;
                project.schematic.labels[*idx].y += dy;
            }
        }
        for (idx, reference, _, _) in &ncs {
            if let Some((dx, dy)) = deltas.get(reference) {
                project.schematic.no_connects[*idx].x += dx;
                project.schematic.no_connects[*idx].y += dy;
            }
        }
    } else {
        for (bi, (name, refs)) in groups.iter().enumerate() {
            let mut minx = f64::INFINITY;
            let mut miny = f64::INFINITY;
            let mut maxx = f64::NEG_INFINITY;
            let mut maxy = f64::NEG_INFINITY;
            for reference in refs {
                if let Some(b) = symbol_bbox(project, library, reference) {
                    minx = minx.min(b[0]);
                    miny = miny.min(b[1]);
                    maxx = maxx.max(b[2]);
                    maxy = maxy.max(b[3]);
                }
            }
            if !minx.is_finite() {
                continue;
            }
            let margin = 5.0;
            let mut sorted_refs = refs.clone();
            sorted_refs.sort_by(|a, b| ref_sort_key(a).cmp(&ref_sort_key(b)));
            blocks.push(SchBlock {
                id: format!("blk-{}", name.to_ascii_lowercase()),
                name: name.clone(),
                x: minx - margin,
                y: miny - margin,
                w: (maxx - minx) + margin * 2.0,
                h: (maxy - miny) + margin * 2.0,
                color: Some(palette_color(bi).to_string()),
                symbols: sorted_refs,
            });
        }
    }
    project.schematic.blocks = blocks.clone();
    json!({
        "ok": true,
        "blocks": blocks,
        "block_count": blocks.len(),
        "layout_applied": do_layout,
        "moved_symbols": moved_symbols,
        "warnings": warnings,
    })
}

/// Add a manual block around existing symbols (reference designators matched case-insensitively).
pub fn add_block(
    project: &mut Project,
    library: &Library,
    name: &str,
    refs: &[String],
    color: Option<&str>,
) -> Result<Value, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("block name must not be empty".into());
    }
    if project.schematic.blocks.iter().any(|b| b.name.eq_ignore_ascii_case(name)) {
        return Err(format!("block '{name}' already exists"));
    }
    if refs.is_empty() {
        return Err("at least one symbol reference is required".into());
    }
    let mut canonical: Vec<String> = Vec::new();
    for r in refs {
        let want = r.trim();
        if want.is_empty() {
            continue;
        }
        let Some(sym) = project.schematic.symbols.iter().find(|s| s.reference.eq_ignore_ascii_case(want)) else {
            return Err(format!("symbol '{want}' not found in the schematic"));
        };
        if !canonical.contains(&sym.reference) {
            canonical.push(sym.reference.clone());
        }
    }
    if canonical.is_empty() {
        return Err("at least one symbol reference is required".into());
    }
    canonical.sort_by(|a, b| ref_sort_key(a).cmp(&ref_sort_key(b)));
    let mut minx = f64::INFINITY;
    let mut miny = f64::INFINITY;
    let mut maxx = f64::NEG_INFINITY;
    let mut maxy = f64::NEG_INFINITY;
    for reference in &canonical {
        if let Some(b) = symbol_bbox(project, library, reference) {
            minx = minx.min(b[0]);
            miny = miny.min(b[1]);
            maxx = maxx.max(b[2]);
            maxy = maxy.max(b[3]);
        }
    }
    if !minx.is_finite() {
        return Err("selected symbols have no geometry in the library".into());
    }
    let margin = 6.0;
    let block = SchBlock {
        id: format!("blk-{}", name.to_ascii_lowercase().replace(|c: char| !c.is_ascii_alphanumeric() && c != '-', "-")),
        name: name.to_string(),
        x: minx - margin,
        y: miny - margin,
        w: (maxx - minx) + margin * 2.0,
        h: (maxy - miny) + margin * 2.0,
        color: Some(color.map(|c| c.trim().to_string()).filter(|c| !c.is_empty()).unwrap_or_else(|| palette_color(project.schematic.blocks.len()).to_string())),
        symbols: canonical,
    };
    project.schematic.blocks.push(block.clone());
    Ok(json!({"ok": true, "block": block, "blocks": project.schematic.blocks}))
}

/// Remove a block by name (symbols keep their positions).
pub fn remove_block(project: &mut Project, name: &str) -> Result<Value, String> {
    let name = name.trim();
    let before = project.schematic.blocks.len();
    project.schematic.blocks.retain(|b| !b.name.eq_ignore_ascii_case(name));
    if project.schematic.blocks.len() == before {
        return Err(format!("block '{name}' not found"));
    }
    Ok(json!({"ok": true, "removed": name, "blocks": project.schematic.blocks}))
}

/// Remove every block frame (symbols keep their positions).
pub fn clear_blocks(project: &mut Project) -> Value {
    let removed = project.schematic.blocks.len();
    project.schematic.blocks.clear();
    json!({"ok": true, "removed": removed, "blocks": []})
}

#[cfg(test)]
mod tests {
    use super::*;
    use seda_core::{NetLabel, Project, SchSymbol};
    use seda_library::Library;

    fn add_sym(project: &mut Project, lib: &Library, part: &str, reference: &str, value: &str, x: f64, y: f64) {
        project.schematic.symbols.push(SchSymbol {
            id: format!("id-{reference}"),
            part_id: part.into(),
            reference: reference.into(),
            value: value.into(),
            footprint_id: String::new(),
            x,
            y,
            rotation: 0.0,
            unit: 1,
            dnp: false,
            locked: false,
        });
        let _ = lib;
    }

    fn label_at_pin(project: &mut Project, lib: &Library, reference: &str, pin: &str, net: &str, kind: LabelKind) {
        let sym = project.schematic.symbols.iter().find(|s| s.reference == reference).unwrap().clone();
        let part = lib.get(&sym.part_id).unwrap();
        let p = part.symbol.pin_world(&sym).into_iter().find(|p| p.number == pin).unwrap();
        project.schematic.labels.push(NetLabel {
            id: format!("l-{reference}-{pin}-{net}"),
            name: net.into(),
            x: p.x,
            y: p.y,
            rotation: 0.0,
            kind,
        });
    }

    fn blinky_like(lib: &Library) -> Project {
        let mut p = Project::new("blk");
        add_sym(&mut p, lib, "Conn_01x02", "J1", "5V input", 20.0, 30.0);
        add_sym(&mut p, lib, "AMS1117-3.3", "U1", "3.3V", 60.0, 30.0);
        add_sym(&mut p, lib, "C_0603", "C1", "1uF", 45.0, 50.0);
        add_sym(&mut p, lib, "C_0603", "C2", "1uF", 80.0, 50.0);
        add_sym(&mut p, lib, "ATtiny85-20SU", "U2", "ATtiny85", 110.0, 35.0);
        add_sym(&mut p, lib, "R_0603", "R1", "1k", 140.0, 30.0);
        add_sym(&mut p, lib, "LED_0603", "D1", "Green", 155.0, 30.0);
        add_sym(&mut p, lib, "PWR_FLAG", "#FLG1", "Power Flag", 70.0, 12.0);
        add_sym(&mut p, lib, "PWR_FLAG", "#FLG2", "Power Flag", 85.0, 12.0);
        // power nets
        label_at_pin(&mut p, lib, "J1", "1", "VIN", LabelKind::Power);
        label_at_pin(&mut p, lib, "U1", "3", "VIN", LabelKind::Power);
        label_at_pin(&mut p, lib, "C1", "1", "VIN", LabelKind::Power);
        label_at_pin(&mut p, lib, "J1", "2", "GND", LabelKind::Power);
        label_at_pin(&mut p, lib, "C1", "2", "GND", LabelKind::Power);
        label_at_pin(&mut p, lib, "C2", "2", "GND", LabelKind::Power);
        label_at_pin(&mut p, lib, "U1", "1", "GND", LabelKind::Power);
        label_at_pin(&mut p, lib, "U2", "4", "GND", LabelKind::Power);
        label_at_pin(&mut p, lib, "D1", "1", "GND", LabelKind::Power);
        label_at_pin(&mut p, lib, "U1", "2", "VCC", LabelKind::Power);
        label_at_pin(&mut p, lib, "C2", "1", "VCC", LabelKind::Power);
        label_at_pin(&mut p, lib, "U2", "8", "VCC", LabelKind::Power);
        // LED chain: VCC -> R1 -> LED net -> D1 -> GND
        label_at_pin(&mut p, lib, "R1", "1", "VCC", LabelKind::Power);
        label_at_pin(&mut p, lib, "R1", "2", "LED", LabelKind::Local);
        label_at_pin(&mut p, lib, "D1", "2", "LED", LabelKind::Local);
        // MCU signal: PB0 (pin 5) -> BUTTON
        label_at_pin(&mut p, lib, "U2", "5", "BUTTON", LabelKind::Local);
        // power flags sit on GND / VCC (they join the Power block and move with the layout)
        label_at_pin(&mut p, lib, "#FLG1", "1", "GND", LabelKind::Power);
        label_at_pin(&mut p, lib, "#FLG2", "1", "VCC", LabelKind::Power);
        p
    }

    #[test]
    fn classify_blinky_like_board_into_functional_groups() {
        let lib = Library::builtin();
        let p = blinky_like(&lib);
        let groups = classify(&p, &lib);
        let map: BTreeMap<String, Vec<String>> = groups.into_iter().collect();
        assert_eq!(
            map.get("Power").cloned().unwrap_or_default(),
            vec!["#FLG1", "#FLG2", "C1", "C2", "J1", "U1"]
        );
        assert_eq!(map.get("Controller").cloned().unwrap_or_default(), vec!["U2"]);
        assert_eq!(map.get("Indicators").cloned().unwrap_or_default(), vec!["D1", "R1"]);
        assert!(!map.contains_key("Connectors"), "power-only connector joins Power: {map:?}");
    }

    #[test]
    fn auto_blocks_layout_preserves_netlist_and_moves_attached_labels() {
        let lib = Library::builtin();
        let mut p = blinky_like(&lib);
        let before = extract_netlist(&p, &lib);
        let before_sig: Vec<(String, Vec<(String, String)>)> = before
            .nets
            .iter()
            .map(|n| (n.name.clone(), n.pins.iter().map(|x| (x.reference.clone(), x.pin.clone())).collect()))
            .collect();
        let old_u2 = p.schematic.symbols.iter().find(|s| s.reference == "U2").unwrap().x;
        let old_label = p.schematic.labels.iter().find(|l| l.name == "LED").unwrap().clone();
        let report = auto_blocks(&mut p, &lib, true);
        assert_eq!(report["layout_applied"], true, "{report}");
        assert_eq!(report["moved_symbols"], 9, "{report}");
        let blocks = &p.schematic.blocks;
        assert_eq!(blocks.len(), 3, "{blocks:?}");
        assert_eq!(blocks[0].name, "Power");
        assert_eq!(blocks[0].symbols, vec!["#FLG1", "#FLG2", "C1", "C2", "J1", "U1"]);
        assert_eq!(blocks[1].name, "Controller");
        assert_eq!(blocks[2].name, "Indicators");
        let u2 = p.schematic.symbols.iter().find(|s| s.reference == "U2").unwrap();
        assert!((u2.x - old_u2).abs() > 1.0, "U2 should have been moved");
        // labels followed their symbols; the netlist is unchanged
        let moved_label = p.schematic.labels.iter().find(|l| l.name == "LED").unwrap();
        assert!((moved_label.x - old_label.x).abs() > 0.01 || (moved_label.y - old_label.y).abs() > 0.01);
        let after = extract_netlist(&p, &lib);
        let after_sig: Vec<(String, Vec<(String, String)>)> = after
            .nets
            .iter()
            .map(|n| (n.name.clone(), n.pins.iter().map(|x| (x.reference.clone(), x.pin.clone())).collect()))
            .collect();
        assert_eq!(before_sig, after_sig, "netlist must survive the layout");
        // Every symbol center lies inside its block; blocks do not overlap.
        for b in blocks {
            assert!(b.w > 30.0 && b.h > 20.0, "block too small: {b:?}");
            for r in &b.symbols {
                let s = p.schematic.symbols.iter().find(|s| &s.reference == r).unwrap();
                assert!(s.x > b.x && s.x < b.x + b.w && s.y > b.y && s.y < b.y + b.h, "{r} outside {}", b.name);
            }
        }
        for (i, a) in blocks.iter().enumerate() {
            for b in blocks.iter().skip(i + 1) {
                let overlap = a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
                assert!(!overlap, "blocks overlap: {} / {}", a.name, b.name);
            }
        }
    }

    #[test]
    fn auto_blocks_without_layout_or_with_wires_keeps_positions() {
        let lib = Library::builtin();
        let mut p = blinky_like(&lib);
        let pos: Vec<(String, f64, f64)> = p.schematic.symbols.iter().map(|s| (s.reference.clone(), s.x, s.y)).collect();
        let report = auto_blocks(&mut p, &lib, false);
        assert_eq!(report["layout_applied"], false);
        assert_eq!(report["moved_symbols"], 0);
        for (r, x, y) in &pos {
            let s = p.schematic.symbols.iter().find(|s| &s.reference == r).unwrap();
            assert!((s.x - x).abs() < 1e-9 && (s.y - y).abs() < 1e-9);
        }
        // frames enclose the symbols
        for b in &p.schematic.blocks {
            for r in &b.symbols {
                let s = p.schematic.symbols.iter().find(|s| &s.reference == r).unwrap();
                assert!(s.x > b.x && s.x < b.x + b.w && s.y > b.y && s.y < b.y + b.h, "{r} outside {}", b.name);
            }
        }
        // wires present -> layout requested is skipped with a warning
        p.schematic.wires.push(seda_core::SchWire {
            id: "w1".into(),
            points: vec![Point2::new(0.0, 0.0), Point2::new(5.0, 0.0)],
        });
        p.schematic.blocks.clear();
        let report = auto_blocks(&mut p, &lib, true);
        assert_eq!(report["layout_applied"], false);
        assert!(report["warnings"][0].as_str().unwrap().contains("wires"), "{report}");
        assert_eq!(report["moved_symbols"], 0);
        for (r, x, y) in &pos {
            let s = p.schematic.symbols.iter().find(|s| &s.reference == r).unwrap();
            assert!((s.x - x).abs() < 1e-9 && (s.y - y).abs() < 1e-9);
        }
    }

    #[test]
    fn manual_add_remove_clear_blocks() {
        let lib = Library::builtin();
        let mut p = blinky_like(&lib);
        let r = add_block(&mut p, &lib, "Power", &["U1".into(), "C1".into(), "C2".into(), "u1".into()], None).unwrap();
        assert_eq!(r["block"]["symbols"], serde_json::json!(["C1", "C2", "U1"]));
        assert!(r["block"]["color"].as_str().unwrap().starts_with('#'));
        let b = &p.schematic.blocks[0];
        assert!(b.w > 20.0 && b.h > 20.0);
        assert!(add_block(&mut p, &lib, "power", &["U1".into()], None).is_err(), "duplicate name");
        assert!(add_block(&mut p, &lib, "X", &["NOPE".into()], None).is_err(), "unknown ref");
        assert!(add_block(&mut p, &lib, "X", &[], None).is_err());
        add_block(&mut p, &lib, "LED", &["D1".into(), "R1".into()], Some("#ff00aa")).unwrap();
        assert_eq!(p.schematic.blocks.len(), 2);
        assert_eq!(p.schematic.blocks[1].color.as_deref(), Some("#ff00aa"));
        let r = remove_block(&mut p, "power").unwrap();
        assert_eq!(r["blocks"].as_array().unwrap().len(), 1);
        assert!(remove_block(&mut p, "power").is_err());
        let r = clear_blocks(&mut p);
        assert_eq!(r["removed"], 1);
        assert!(p.schematic.blocks.is_empty());
    }
}
