//! Functional schematic blocks (build 63+, expanded in build 65).
//!
//! Symbols are classified into functional groups (Power, Controller, Interface, Sensors,
//! Indicators, Connectors, Other) using library metadata (category, tags, name, description),
//! reference prefixes and the extracted netlist. `auto_blocks` creates titled block frames and
//! arranges symbols into a tidy layout, keeping user-defined custom blocks; the layout moves
//! pin-attached labels / no-connect markers, junctions, wire vertices touching moved pins and
//! nearby free texts, and is committed only when the extracted netlist is unchanged.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde_json::{json, Value};
use seda_core::{LabelKind, Point2, PinType, Project, SchBlock, SchSymbol};
use seda_library::Library;

use crate::{extract_netlist, symbol_bbox_world};

pub const BLOCK_COLORS: [&str; 6] = ["#2f81f7", "#3fb950", "#d29922", "#a371f7", "#f778ba", "#39c5cf"];
pub const BLOCK_GROUPS: [&str; 7] = [
    "Power",
    "Controller",
    "Interface",
    "Sensors",
    "Indicators",
    "Connectors",
    "Other",
];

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
    let id_l = part.id.to_ascii_lowercase();
    let cat_l = part.category.to_ascii_lowercase();
    let tags: Vec<String> = part.tags.iter().map(|t| t.trim().to_ascii_lowercase()).collect();
    let text = format!(
        "{} {} {} {} {} {}",
        part.id,
        part.name,
        part.category,
        part.description,
        part.tags.join(" "),
        sym.value
    )
    .to_ascii_lowercase();
    let prefix = ref_prefix(reference);
    let tag_any = |needles: &[&str]| tags.iter().any(|t| needles.iter().any(|n| t == n));
    let text_any = |needles: &[&str]| contains_any(&text, needles);

    // 1. Power conversion / power path symbols and virtual power flags.
    if cat_l == "power"
        || cat_l == "fuse"
        || cat_l == "ferrite bead"
        || cat_l == "virtual"
        || tag_any(&["ldo", "regulator", "buck", "boost", "dc-dc", "dcdc"])
        || text_any(&[
            "regulator", "ams1117", "lm1117", "lm317", "lm780", "78l0", "7805", "79l0", "ldo",
            "buck", "boost", "dc-dc", "dcdc", "buck-boost", "tps5", "tps6", "mp1584", "lm2596",
            "voltage reference", "xc6206", "mcp1700",
        ])
    {
        return "Power";
    }

    // 2. Connectors, headers, terminals. A connector wired only to power nets belongs to Power.
    let is_connector = cat_l == "connector"
        || matches!(prefix.as_str(), "J" | "P" | "JP" | "CN" | "CON" | "X" | "XS" | "XP")
        || tag_any(&["connector", "header", "testpoint"])
        || text_any(&["connector", "header", "terminal", "jack", "plug", "socket", "usb"]);
    if is_connector {
        let nets = ctx.nets_of.get(reference);
        let all_power = nets.map(|n| !n.is_empty() && n.iter().all(|x| ctx.power_nets.contains(x))).unwrap_or(false);
        return if all_power { "Power" } else { "Connectors" };
    }

    // 3. LEDs and indicators.
    let is_led = cat_l == "led"
        || tag_any(&["led", "indicator"])
        || id_l.starts_with("led_")
        || id_l.contains("_led")
        || id_l.contains("led_")
        || text_any(&["led_"]);
    if is_led && !text_any(&["led driver"]) {
        return "Indicators";
    }

    // 4. Explicit microcontrollers / processors / FPGAs.
    let mcu_name = cat_l == "mcu"
        || tag_any(&["mcu", "microcontroller", "processor", "fpga"])
        || text_any(&[
            "microcontroller", " mcu", "processor", "fpga", "attiny", "atmega", "stm32", "esp32",
            "esp8266", "rp2040", "pic1", "pic16", "pic18", "nrf5", "samd", "dsp", "cpu",
        ]);
    if mcu_name {
        return "Controller";
    }

    // 5. Sensors (IMU, barometer, temperature, ...). Checked before the generic IO-pin rule so
    // multi-pin sensor ICs do not land in Controller.
    let is_sensor = cat_l == "sensor"
        || tag_any(&[
            "sensor", "imu", "barometer", "accelerometer", "gyroscope", "magnetometer",
            "proximity sensor", "temperature sensor", "humidity sensor",
        ])
        || text_any(&[
            "sensor", "bme280", "bmp280", "bmp580", "bmi270", "lsm6", "mpu60", "mpu9250",
            "icm20", "sht3", "sht4", "si7021", "htu21", "apds", "vl53", "as5600", "max3010",
            "accelerometer", "gyroscope", "magnetometer", "barometer", "thermocouple",
        ]);
    if is_sensor {
        return "Sensors";
    }

    // 6. Interface / communication / driver ICs and modules (RF, USB-UART, CAN, motor drivers).
    let is_interface = cat_l == "rf"
        || cat_l == "motor driver"
        || tag_any(&[
            "rf", "wifi", "wi-fi", "bluetooth", "lora", "nfc", "transceiver", "motor driver",
            "usb-uart", "ethernet", "rs485", "rs-485",
        ])
        || text_any(&[
            "transceiver", "wi-fi", "wifi module", "bluetooth", "lora", "nfc ", "usb-uart",
            "usb to uart", "usb bridge", "uart bridge", "ch340", "cp210", "ft232", "max3232",
            "max485", "rs-485", "rs485", "can transceiver", "mcp2515", "enc28j60", "w5500",
            "motor driver", "si24r1", "nrf24", "drv8837", "drv88", "tb6612", "a4988", "tmc2209",
        ]);
    if is_interface {
        return "Interface";
    }

    // 7. Generic controllers: parts with bidirectional/tristate pins or multi-pin ICs with IO
    // (op-amps, comparators, timers, current-sense amplifiers, glue logic).
    let pins = part.symbol.pin_world(sym);
    let has_bidir = pins
        .iter()
        .any(|p| matches!(p.electrical_type, PinType::Bidirectional | PinType::TriState));
    let has_io = pins
        .iter()
        .any(|p| matches!(p.electrical_type, PinType::Input | PinType::Output | PinType::Bidirectional | PinType::TriState));
    if has_bidir || (pins.len() >= 6 && has_io) {
        return "Controller";
    }
    "Other"
}

fn classify_excluding(project: &Project, library: &Library, excluded: &BTreeSet<String>) -> Vec<(String, Vec<String>)> {
    let ctx = net_context(project, library);
    let mut base: HashMap<String, &'static str> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    for sym in &project.schematic.symbols {
        if excluded.contains(&sym.reference) {
            continue;
        }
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
            // Passives (series resistors, decoupling caps, ESD arrays, switches, crystals, ...)
            // join the block they serve when they share a signal net with it.
            if !signal_nets.is_empty() {
                if shares("Controller") {
                    group = "Controller";
                } else if shares("Interface") {
                    group = "Interface";
                } else if shares("Sensors") {
                    group = "Sensors";
                } else if shares("Indicators") {
                    group = "Indicators";
                } else if shares("Connectors") {
                    group = "Connectors";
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

/// Classify every schematic symbol into functional groups (ordered Power, Controller,
/// Interface, Sensors, Indicators, Connectors, Other). Passives are attached to the block
/// they serve.
pub fn classify(project: &Project, library: &Library) -> Vec<(String, Vec<String>)> {
    classify_excluding(project, library, &BTreeSet::new())
}

fn symbol_bbox(project: &Project, library: &Library, reference: &str) -> Option<[f64; 4]> {
    let sym = project.schematic.symbols.iter().find(|s| s.reference == reference)?;
    let part = library.get(&sym.part_id)?;
    let b = symbol_bbox_world(sym, part);
    Some([b[0], b[1], b[2], b[3]])
}

fn slug(s: &str) -> String {
    s.to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '-' })
        .collect()
}

struct BlockPlan {
    id: String,
    name: String,
    refs: Vec<String>,
    custom: bool,
    color: Option<String>,
}

fn preserved_custom_blocks(project: &Project, reset_custom: bool, warnings: &mut Vec<String>) -> Vec<SchBlock> {
    if reset_custom {
        return Vec::new();
    }
    let existing: BTreeSet<&str> = project.schematic.symbols.iter().map(|s| s.reference.as_str()).collect();
    let mut out = Vec::new();
    for b in &project.schematic.blocks {
        if !b.custom {
            continue;
        }
        let mut refs: Vec<String> = Vec::new();
        for r in &b.symbols {
            if existing.contains(r.as_str()) && !refs.contains(r) {
                refs.push(r.clone());
            }
        }
        if refs.is_empty() {
            warnings.push(format!("custom block '{}' has no matching symbols and was dropped", b.name));
            continue;
        }
        refs.sort_by(|a, b| ref_sort_key(a).cmp(&ref_sort_key(b)));
        let mut nb = b.clone();
        if nb.name.trim().is_empty() {
            nb.name = "Custom".to_string();
        }
        if nb.id.trim().is_empty() {
            nb.id = format!("blk-{}", slug(&nb.name));
        }
        nb.symbols = refs;
        out.push(nb);
    }
    out
}

/// Build the ordered block plans: preserved user-defined custom blocks first (in their existing
/// order), then automatically classified groups for the remaining symbols. When a custom block
/// has the same name as an automatic group (for example a user-curated `Power` block), the
/// automatic members of that group are merged into the custom block.
fn plan_blocks(project: &Project, library: &Library, reset_custom: bool, warnings: &mut Vec<String>) -> Vec<BlockPlan> {
    let custom = preserved_custom_blocks(project, reset_custom, warnings);
    let mut excluded: BTreeSet<String> = BTreeSet::new();
    let mut plans: Vec<BlockPlan> = Vec::new();
    for b in custom {
        for r in &b.symbols {
            excluded.insert(r.clone());
        }
        plans.push(BlockPlan {
            id: b.id.clone(),
            name: b.name.clone(),
            refs: b.symbols.clone(),
            custom: true,
            color: b.color.clone(),
        });
    }
    for (name, refs) in classify_excluding(project, library, &excluded) {
        if let Some(existing) = plans.iter_mut().find(|p| p.name.eq_ignore_ascii_case(&name)) {
            for r in refs {
                if !existing.refs.contains(&r) {
                    existing.refs.push(r);
                }
            }
            existing.refs.sort_by(|a, b| ref_sort_key(a).cmp(&ref_sort_key(b)));
        } else {
            let color_index = plans.len();
            plans.push(BlockPlan {
                id: format!("blk-{}", name.to_ascii_lowercase()),
                name,
                refs,
                custom: false,
                color: Some(palette_color(color_index).to_string()),
            });
        }
    }
    plans
}

/// Frame the current symbol positions (no layout). Used by `--no-layout` and as the safe
/// fallback when a wire-aware layout cannot preserve the netlist.
fn frame_blocks(project: &Project, library: &Library, plans: &[BlockPlan]) -> Vec<SchBlock> {
    let margin = 5.0;
    let mut blocks = Vec::new();
    for (bi, plan) in plans.iter().enumerate() {
        let refs: Vec<String> = plan
            .refs
            .iter()
            .filter(|r| project.schematic.symbols.iter().any(|s| &s.reference == *r))
            .cloned()
            .collect();
        if refs.is_empty() {
            continue;
        }
        let mut minx = f64::INFINITY;
        let mut miny = f64::INFINITY;
        let mut maxx = f64::NEG_INFINITY;
        let mut maxy = f64::NEG_INFINITY;
        for reference in &refs {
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
        let mut sorted_refs = refs;
        sorted_refs.sort_by(|a, b| ref_sort_key(a).cmp(&ref_sort_key(b)));
        let color = plan
            .color
            .clone()
            .or_else(|| Some(palette_color(bi).to_string()));
        blocks.push(SchBlock {
            id: if plan.id.is_empty() { format!("blk-{}", slug(&plan.name)) } else { plan.id.clone() },
            name: plan.name.clone(),
            x: minx - margin,
            y: miny - margin,
            w: (maxx - minx) + margin * 2.0,
            h: (maxy - miny) + margin * 2.0,
            color,
            symbols: sorted_refs,
            custom: plan.custom,
        });
    }
    blocks
}

fn tol_eq(a: f64, b: f64) -> bool {
    (a - b).abs() <= 0.06
}

fn point_near(a: &Point2, b: &Point2) -> bool {
    tol_eq(a.x, b.x) && tol_eq(a.y, b.y)
}

fn segment_t(p: &Point2, a: &Point2, b: &Point2) -> f64 {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let len2 = dx * dx + dy * dy;
    if len2 <= 1e-12 {
        0.0
    } else {
        ((p.x - a.x) * dx + (p.y - a.y) * dy) / len2
    }
}

fn point_on_segment_interior(p: &Point2, a: &Point2, b: &Point2) -> bool {
    let t = segment_t(p, a, b);
    if t <= 0.0 || t >= 1.0 {
        return false;
    }
    let qx = a.x + t * (b.x - a.x);
    let qy = a.y + t * (b.y - a.y);
    tol_eq(p.x, qx) && tol_eq(p.y, qy)
}

fn find_move(moves: &[(Point2, (f64, f64))], x: f64, y: f64) -> Option<(f64, f64)> {
    moves
        .iter()
        .find(|(p, _)| tol_eq(p.x, x) && tol_eq(p.y, y))
        .map(|(_, d)| *d)
}

fn collect_old_pins(project: &Project, library: &Library) -> HashMap<String, Vec<Point2>> {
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
    old_pins
}

/// Move symbols into the block grid, carrying pin-attached labels / no-connect markers /
/// junctions, wire vertices touching moved pins (splitting wire segments at pins on the
/// segment interior) and near free texts. Returns `(blocks, moved_symbols, moved_texts)`.
fn apply_layout(project: &mut Project, library: &Library, plans: &[BlockPlan]) -> (Vec<SchBlock>, usize, usize) {
    let cell_w = 46.0_f64;
    let cell_h = 40.0_f64;
    let pad_x = 10.0_f64;
    let pad_y = 8.0_f64;
    let gap = 14.0_f64;
    let max_row = 250.0_f64;

    let old_pins = collect_old_pins(project, library);
    let old_symbols: Vec<SchSymbol> = project.schematic.symbols.clone();
    let old_xy: HashMap<String, (f64, f64)> = old_symbols
        .iter()
        .map(|s| (s.reference.clone(), (s.x, s.y)))
        .collect();

    let mut blocks: Vec<SchBlock> = Vec::new();
    let mut deltas: HashMap<String, (f64, f64)> = HashMap::new();
    let (mut cursor_x, mut cursor_y, mut row_h) = (15.0_f64, 15.0_f64, 0.0_f64);
    for (bi, plan) in plans.iter().enumerate() {
        let refs: Vec<String> = plan
            .refs
            .iter()
            .filter(|r| old_xy.contains_key(*r))
            .cloned()
            .collect();
        if refs.is_empty() {
            continue;
        }
        let mut sorted_refs = refs;
        sorted_refs.sort_by(|a, b| ref_sort_key(a).cmp(&ref_sort_key(b)));
        let n = sorted_refs.len();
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
        for (i, reference) in sorted_refs.iter().enumerate() {
            let col = i % cols;
            let row = i / cols;
            let cx = bx + pad_x + col as f64 * cell_w + cell_w / 2.0;
            let cy = by + pad_y + row as f64 * cell_h + cell_h / 2.0;
            if let Some((ox, oy)) = old_xy.get(reference) {
                deltas.insert(reference.clone(), (cx - ox, cy - oy));
            }
        }
        let color = plan
            .color
            .clone()
            .or_else(|| Some(palette_color(bi).to_string()));
        blocks.push(SchBlock {
            id: if plan.id.is_empty() { format!("blk-{}", slug(&plan.name)) } else { plan.id.clone() },
            name: plan.name.clone(),
            x: bx,
            y: by,
            w,
            h,
            color,
            symbols: sorted_refs,
            custom: plan.custom,
        });
    }

    // Every moved pin contributes an old connection point -> symbol delta mapping.
    let mut pin_moves: Vec<(Point2, (f64, f64))> = Vec::new();
    for sym in &old_symbols {
        if let Some(delta) = deltas.get(&sym.reference) {
            if let Some(pins) = old_pins.get(&sym.reference) {
                for p in pins {
                    pin_moves.push((*p, *delta));
                }
            }
        }
    }

    // Labels, junctions and no-connect markers at moved pins follow the symbol.
    for l in &mut project.schematic.labels {
        if let Some((dx, dy)) = find_move(&pin_moves, l.x, l.y) {
            l.x += dx;
            l.y += dy;
        }
    }
    for j in &mut project.schematic.junctions {
        if let Some((dx, dy)) = find_move(&pin_moves, j.x, j.y) {
            j.x += dx;
            j.y += dy;
        }
    }
    for nc in &mut project.schematic.no_connects {
        if let Some((dx, dy)) = find_move(&pin_moves, nc.x, nc.y) {
            nc.x += dx;
            nc.y += dy;
        }
    }

    // Wires: split segments where a moved pin sits on the segment interior, then move every
    // wire vertex that coincides with a moved pin by that pin's delta. Wires between pins of
    // different symbols stretch between their new pin positions; wires with intermediate
    // vertices keep those vertices in place.
    for w in &mut project.schematic.wires {
        let orig = w.points.clone();
        if orig.is_empty() {
            continue;
        }
        let mut pts: Vec<Point2> = vec![orig[0]];
        for seg in orig.windows(2) {
            let a = seg[0];
            let b = seg[1];
            let mut inserts: Vec<(f64, Point2)> = Vec::new();
            for (mp, _) in &pin_moves {
                if point_near(mp, &a) || point_near(mp, &b) {
                    continue;
                }
                if point_on_segment_interior(mp, &a, &b)
                    && !inserts.iter().any(|(_, q)| point_near(q, mp))
                {
                    inserts.push((segment_t(mp, &a, &b), *mp));
                }
            }
            inserts.sort_by(|x, y| x.0.partial_cmp(&y.0).unwrap_or(std::cmp::Ordering::Equal));
            for (_, q) in inserts {
                pts.push(q);
            }
            pts.push(b);
        }
        // Drop zero-length segments created by coincident pins.
        let mut cleaned: Vec<Point2> = Vec::with_capacity(pts.len());
        for p in pts {
            if cleaned.last().map(|q| point_near(q, &p)).unwrap_or(false) {
                continue;
            }
            cleaned.push(p);
        }
        for p in &mut cleaned {
            if let Some((dx, dy)) = find_move(&pin_moves, p.x, p.y) {
                p.x += dx;
                p.y += dy;
            }
        }
        w.points = cleaned;
    }

    // Free-standing texts follow their nearest symbol (within 40 mm) so notes stay with the
    // circuit they describe.
    let mut moved_texts = 0usize;
    for t in &mut project.schematic.texts {
        let mut best: Option<(f64, &str)> = None;
        for sym in &old_symbols {
            let d = ((sym.x - t.x).powi(2) + (sym.y - t.y).powi(2)).sqrt();
            if d <= 40.0 && best.map(|(bd, _)| d < bd).unwrap_or(true) {
                best = Some((d, sym.reference.as_str()));
            }
        }
        if let Some((_, reference)) = best {
            if let Some((dx, dy)) = deltas.get(reference) {
                t.x += dx;
                t.y += dy;
                moved_texts += 1;
            }
        }
    }

    // Finally move the symbols themselves.
    let mut moved_symbols = 0usize;
    for sym in &mut project.schematic.symbols {
        if let Some((dx, dy)) = deltas.get(&sym.reference) {
            sym.x += dx;
            sym.y += dy;
            moved_symbols += 1;
        }
    }
    (blocks, moved_symbols, moved_texts)
}

fn netlist_signature(project: &Project, library: &Library) -> Vec<(String, Vec<(String, String)>)> {
    let netlist = extract_netlist(project, library);
    let mut out: Vec<(String, Vec<(String, String)>)> = netlist
        .nets
        .iter()
        .map(|n| {
            let mut pins: Vec<(String, String)> = n
                .pins
                .iter()
                .map(|p| (p.reference.clone(), p.pin.clone()))
                .collect();
            pins.sort();
            (n.name.clone(), pins)
        })
        .collect();
    out.sort();
    out
}

/// Classify symbols into functional blocks and optionally arrange the schematic into a tidy
/// block layout (keeps custom blocks; see `auto_blocks_with`).
pub fn auto_blocks(project: &mut Project, library: &Library, layout: bool) -> Value {
    auto_blocks_with(project, library, layout, false)
}

/// Classify symbols into functional blocks and optionally arrange the schematic into a tidy
/// block layout.
///
/// User-defined blocks (`custom: true`, created with [`add_block`]) are preserved and laid out
/// with the automatic groups; pass `reset_custom = true` to discard them and rebuild every
/// block from the classifier. Layout also handles schematics with free wires: symbols and the
/// schematic elements attached to them move together, and the move is committed only when the
/// extracted netlist is unchanged (otherwise the original placement is restored and the blocks
/// frame it, with a warning).
pub fn auto_blocks_with(project: &mut Project, library: &Library, layout: bool, reset_custom: bool) -> Value {
    let mut warnings: Vec<String> = Vec::new();
    let plans = plan_blocks(project, library, reset_custom, &mut warnings);
    let preserved_custom_blocks = plans.iter().filter(|p| p.custom).count();

    if !layout {
        let blocks = frame_blocks(project, library, &plans);
        project.schematic.blocks = blocks.clone();
        return json!({
            "ok": true,
            "blocks": blocks,
            "block_count": blocks.len(),
            "layout_applied": false,
            "moved_symbols": 0,
            "moved_texts": 0,
            "preserved_custom_blocks": preserved_custom_blocks,
            "reset_custom": reset_custom,
            "warnings": warnings,
        });
    }

    let before_schematic = project.schematic.clone();
    let before_sig = netlist_signature(project, library);
    let (blocks, moved_symbols, moved_texts) = apply_layout(project, library, &plans);
    let after_sig = netlist_signature(project, library);
    let mut layout_applied = true;
    let mut out_blocks = blocks;
    let mut out_moved = moved_symbols;
    let mut out_texts = moved_texts;
    if before_sig != after_sig {
        project.schematic = before_schematic;
        out_blocks = frame_blocks(project, library, &plans);
        out_moved = 0;
        out_texts = 0;
        layout_applied = false;
        warnings.push(
            "layout reverted: moving symbols with the existing wires would change the netlist; blocks frame the existing placement".into(),
        );
    }
    project.schematic.blocks = out_blocks.clone();
    json!({
        "ok": true,
        "blocks": out_blocks,
        "block_count": out_blocks.len(),
        "layout_applied": layout_applied,
        "moved_symbols": out_moved,
        "moved_texts": out_texts,
        "preserved_custom_blocks": preserved_custom_blocks,
        "reset_custom": reset_custom,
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
        id: format!("blk-{}", slug(name)),
        name: name.to_string(),
        x: minx - margin,
        y: miny - margin,
        w: (maxx - minx) + margin * 2.0,
        h: (maxy - miny) + margin * 2.0,
        color: Some(color.map(|c| c.trim().to_string()).filter(|c| !c.is_empty()).unwrap_or_else(|| palette_color(project.schematic.blocks.len()).to_string())),
        symbols: canonical,
        custom: true,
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
    use seda_core::{NetLabel, Project, SchSymbol, SchText, SchWire};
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

    fn pin_of(project: &Project, lib: &Library, reference: &str, pin: &str) -> Point2 {
        let sym = project.schematic.symbols.iter().find(|s| s.reference == reference).unwrap().clone();
        let part = lib.get(&sym.part_id).unwrap();
        let p = part.symbol.pin_world(&sym).into_iter().find(|p| p.number == pin).unwrap();
        Point2::new(p.x, p.y)
    }

    fn net_sig(project: &Project, lib: &Library) -> Vec<(String, Vec<(String, String)>)> {
        let nl = extract_netlist(project, lib);
        let mut out: Vec<(String, Vec<(String, String)>)> = nl
            .nets
            .iter()
            .map(|n| {
                let mut pins: Vec<(String, String)> = n
                    .pins
                    .iter()
                    .map(|p| (p.reference.clone(), p.pin.clone()))
                    .collect();
                pins.sort();
                (n.name.clone(), pins)
            })
            .collect();
        out.sort();
        out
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
    fn classify_uses_library_category_and_tags_for_sensors_interface_and_controller() {
        let lib = Library::builtin();
        let mut p = Project::new("tags");
        add_sym(&mut p, &lib, "DES_BMI270", "U1", "BMI270", 20.0, 20.0);
        add_sym(&mut p, &lib, "DES_Si24R1", "U2", "Si24R1", 60.0, 20.0);
        add_sym(&mut p, &lib, "LM358DR", "U3", "LM358", 100.0, 20.0);
        add_sym(&mut p, &lib, "TactileSwitch_6x6_THT", "SW1", "SW", 140.0, 20.0);
        let map: BTreeMap<String, Vec<String>> = classify(&p, &lib).into_iter().collect();
        assert_eq!(map.get("Sensors"), Some(&vec!["U1".to_string()]), "{map:?}");
        assert_eq!(map.get("Interface"), Some(&vec!["U2".to_string()]), "{map:?}");
        assert_eq!(map.get("Controller"), Some(&vec!["U3".to_string()]), "{map:?}");
        assert_eq!(map.get("Other"), Some(&vec!["SW1".to_string()]), "{map:?}");
    }

    #[test]
    fn auto_blocks_layout_preserves_netlist_and_moves_attached_labels() {
        let lib = Library::builtin();
        let mut p = blinky_like(&lib);
        let before_sig = net_sig(&p, &lib);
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
        assert_eq!(before_sig, net_sig(&p, &lib), "netlist must survive the layout");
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
    fn auto_blocks_without_layout_keeps_positions_and_frames() {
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
    }

    #[test]
    fn auto_blocks_preserves_custom_blocks_until_reset() {
        let lib = Library::builtin();
        let mut p = blinky_like(&lib);
        add_block(&mut p, &lib, "Audio", &["D1".into(), "R1".into()], Some("#ff00aa")).unwrap();
        let report = auto_blocks(&mut p, &lib, true);
        assert_eq!(report["layout_applied"], true, "{report}");
        assert_eq!(report["preserved_custom_blocks"], 1, "{report}");
        let names: Vec<&str> = p.schematic.blocks.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, vec!["Audio", "Power", "Controller"], "{names:?}");
        let audio = &p.schematic.blocks[0];
        assert!(audio.custom);
        assert_eq!(audio.symbols, vec!["D1", "R1"]);
        assert_eq!(audio.color.as_deref(), Some("#ff00aa"));
        // Every symbol belongs to exactly one block and lies inside it.
        let mut all_refs: Vec<&String> = Vec::new();
        for b in &p.schematic.blocks {
            all_refs.extend(b.symbols.iter());
            for r in &b.symbols {
                let s = p.schematic.symbols.iter().find(|s| &s.reference == r).unwrap();
                assert!(s.x > b.x && s.x < b.x + b.w && s.y > b.y && s.y < b.y + b.h, "{r} outside {}", b.name);
            }
        }
        all_refs.sort();
        let unique: BTreeSet<&String> = all_refs.iter().copied().collect();
        assert_eq!(all_refs.len(), unique.len(), "symbol assigned to two blocks");
        assert_eq!(all_refs.len(), 9);
        for (i, a) in p.schematic.blocks.iter().enumerate() {
            for b in p.schematic.blocks.iter().skip(i + 1) {
                let overlap = a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
                assert!(!overlap, "blocks overlap: {} / {}", a.name, b.name);
            }
        }
        // reset discards custom groups and rebuilds automatic blocks
        let report = auto_blocks_with(&mut p, &lib, true, true);
        assert_eq!(report["preserved_custom_blocks"], 0, "{report}");
        assert_eq!(report["reset_custom"], true, "{report}");
        let names: Vec<&str> = p.schematic.blocks.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, vec!["Power", "Controller", "Indicators"]);
        assert!(p.schematic.blocks.iter().all(|b| !b.custom));
    }

    #[test]
    fn auto_blocks_layout_with_wires_moves_wire_vertices_and_texts() {
        let lib = Library::builtin();
        let mut p = blinky_like(&lib);
        // Direct wire from U2.5 (BUTTON) to D1.2 (LED) with a bend vertex: the endpoints live on
        // pins of two symbols that move by different deltas, so the wire must stretch.
        let pu = pin_of(&p, &lib, "U2", "5");
        let pd = pin_of(&p, &lib, "D1", "2");
        p.schematic.wires.push(SchWire {
            id: "w1".into(),
            points: vec![pu, Point2::new(pu.x + 8.0, pu.y + 6.0), pd],
        });
        // Free text near U2 must move with U2.
        let u2_old = p.schematic.symbols.iter().find(|s| s.reference == "U2").unwrap().clone();
        let tx = u2_old.x + 4.0;
        let ty = u2_old.y - 14.0;
        p.schematic.texts.push(SchText { id: "t1".into(), text: "MCU note".into(), x: tx, y: ty, rotation: 0.0 });
        let before_sig = net_sig(&p, &lib);
        let report = auto_blocks(&mut p, &lib, true);
        assert_eq!(report["layout_applied"], true, "{report}");
        assert_eq!(report["moved_texts"], 1, "{report}");
        assert!(report["warnings"].as_array().unwrap().is_empty(), "{report}");
        assert_eq!(before_sig, net_sig(&p, &lib), "wire-aware layout must preserve the netlist");
        // wire endpoints sit on the moved pins
        let pu2 = pin_of(&p, &lib, "U2", "5");
        let pd2 = pin_of(&p, &lib, "D1", "2");
        let w = &p.schematic.wires[0];
        assert!(point_near(&w.points[0], &pu2), "wire start off pin: {:?} vs {:?}", w.points[0], pu2);
        assert!(point_near(w.points.last().unwrap(), &pd2), "wire end off pin: {:?} vs {:?}", w.points.last(), pd2);
        // text moved with U2 by the same delta
        let u2_new = p.schematic.symbols.iter().find(|s| s.reference == "U2").unwrap();
        let t = &p.schematic.texts[0];
        assert!((t.x - (tx + u2_new.x - u2_old.x)).abs() < 0.01, "text x did not follow U2");
        assert!((t.y - (ty + u2_new.y - u2_old.y)).abs() < 0.01, "text y did not follow U2");
    }

    #[test]
    fn auto_blocks_with_unsafe_wires_falls_back_to_framing() {
        let lib = Library::builtin();
        let mut p = Project::new("wirefail");
        add_sym(&mut p, &lib, "ATtiny85-20SU", "U2", "ATtiny85", 50.0, 50.0);
        add_sym(&mut p, &lib, "C_0603", "C1", "1uF", 10.0, 10.0);
        add_sym(&mut p, &lib, "C_0603", "C2", "1uF", 10.0, 30.0);
        let u8 = pin_of(&p, &lib, "U2", "8");
        let c1 = pin_of(&p, &lib, "C1", "1");
        let c2 = pin_of(&p, &lib, "C2", "1");
        p.schematic.wires.push(SchWire { id: "w1".into(), points: vec![u8, c1] });
        // A branch wire touching the main wire only at its unmarked interior point: moving the
        // main wire endpoints separates it, so the layout must be reverted.
        let mid = Point2::new((u8.x + c1.x) / 2.0, (u8.y + c1.y) / 2.0);
        p.schematic.wires.push(SchWire { id: "w2".into(), points: vec![mid, c2] });
        let before_sig = net_sig(&p, &lib);
        let pos: Vec<(String, f64, f64)> = p.schematic.symbols.iter().map(|s| (s.reference.clone(), s.x, s.y)).collect();
        let report = auto_blocks(&mut p, &lib, true);
        assert_eq!(report["layout_applied"], false, "{report}");
        assert_eq!(report["moved_symbols"], 0, "{report}");
        assert!(report["warnings"][0].as_str().unwrap().contains("netlist"), "{report}");
        assert_eq!(before_sig, net_sig(&p, &lib), "fallback must leave the schematic unchanged");
        for (r, x, y) in &pos {
            let s = p.schematic.symbols.iter().find(|s| &s.reference == r).unwrap();
            assert!((s.x - x).abs() < 1e-9 && (s.y - y).abs() < 1e-9, "{r} moved after fallback");
        }
        assert!(!p.schematic.blocks.is_empty(), "frames the existing placement");
        for b in &p.schematic.blocks {
            for r in &b.symbols {
                let s = p.schematic.symbols.iter().find(|s| &s.reference == r).unwrap();
                assert!(s.x > b.x && s.x < b.x + b.w && s.y > b.y && s.y < b.y + b.h, "{r} outside {}", b.name);
            }
        }
    }

    #[test]
    fn manual_add_remove_clear_blocks() {
        let lib = Library::builtin();
        let mut p = blinky_like(&lib);
        let r = add_block(&mut p, &lib, "Power", &["U1".into(), "C1".into(), "C2".into(), "u1".into()], None).unwrap();
        assert_eq!(r["block"]["symbols"], serde_json::json!(["C1", "C2", "U1"]));
        assert_eq!(r["block"]["custom"], true);
        assert!(r["block"]["color"].as_str().unwrap().starts_with('#'));
        let b = &p.schematic.blocks[0];
        assert!(b.w > 20.0 && b.h > 20.0);
        assert!(b.custom);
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

/// Non-mutating block diagram preview: functional blocks (custom blocks first, then
/// automatic classification) plus aggregated inter-block net connections. Used by the
/// editor's Block Diagram tab; unlike [`auto_blocks`] it never moves symbols or writes blocks.
pub fn block_diagram(project: &Project, library: &Library) -> Value {
    let mut warnings = Vec::new();
    let plans = plan_blocks(project, library, false, &mut warnings);
    let existing: BTreeSet<&str> = project.schematic.symbols.iter().map(|s| s.reference.as_str()).collect();
    let mut blocks_json: Vec<Value> = Vec::new();
    let mut ref_to_block: HashMap<String, String> = HashMap::new();
    for (i, plan) in plans.iter().enumerate() {
        let refs: Vec<String> = plan
            .refs
            .iter()
            .filter(|r| existing.contains(r.as_str()))
            .cloned()
            .collect();
        if refs.is_empty() {
            continue;
        }
        let color = plan.color.clone().unwrap_or_else(|| palette_color(i).to_string());
        for r in &refs {
            ref_to_block.insert(r.clone(), plan.name.clone());
        }
        blocks_json.push(json!({
            "id": if plan.id.is_empty() { format!("blk-{}", slug(&plan.name)) } else { plan.id.clone() },
            "name": plan.name,
            "color": color,
            "custom": plan.custom,
            "symbols": refs,
            "count": refs.len(),
        }));
    }
    let mut unassigned: Vec<String> = project
        .schematic
        .symbols
        .iter()
        .map(|s| s.reference.clone())
        .filter(|r| !ref_to_block.contains_key(r))
        .collect();
    unassigned.sort_by(|a, b| ref_sort_key(a).cmp(&ref_sort_key(b)));
    let netlist = extract_netlist(project, library);
    let mut edge_map: BTreeMap<(String, String), BTreeSet<String>> = BTreeMap::new();
    for net in &netlist.nets {
        if net.name.trim().is_empty() {
            continue;
        }
        let mut bset: BTreeSet<String> = BTreeSet::new();
        for pin in &net.pins {
            if let Some(blk) = ref_to_block.get(&pin.reference) {
                bset.insert(blk.clone());
            }
        }
        if bset.len() < 2 {
            continue;
        }
        let names: Vec<String> = bset.into_iter().collect();
        for i in 0..names.len() {
            for j in (i + 1)..names.len() {
                let (a, b) = if names[i] <= names[j] {
                    (names[i].clone(), names[j].clone())
                } else {
                    (names[j].clone(), names[i].clone())
                };
                edge_map.entry((a, b)).or_default().insert(net.name.clone());
            }
        }
    }
    let connections: Vec<Value> = edge_map
        .into_iter()
        .map(|((a, b), nets)| {
            let nets: Vec<String> = nets.into_iter().collect();
            json!({"from": a, "to": b, "nets": nets, "count": nets.len()})
        })
        .collect();
    let block_count = blocks_json.len();
    let connection_count = connections.len();
    json!({
        "ok": true,
        "blocks": blocks_json,
        "connections": connections,
        "unassigned": unassigned,
        "warnings": warnings,
        "stats": {
            "blocks": block_count,
            "connections": connection_count,
            "symbols": project.schematic.symbols.len(),
        },
    })
}
