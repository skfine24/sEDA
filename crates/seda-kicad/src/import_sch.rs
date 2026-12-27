//! KiCad `.kicad_sch` importer (flat single-sheet subset).
//!
//! Converts a KiCad schematic into a schematic-only sEDA project plus synthetic
//! `PartDef`s for every `lib_symbols` entry (written by the CLI into `library/` as a
//! project-local overlay). Supported: lib symbols (unit 1 pins, body rectangle),
//! symbol instances with rotation and `mirror x|y|xy` variants, power symbols mapped to
//! power net labels, wires, junctions, local/global labels, no-connects and text.
//! Hierarchical sheets and buses are not supported (reported in warnings).

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::json;
use seda_core::{
    now_unix, LabelKind, NetLabel, PartDef, PinDef, PinType, Point2, Project, SchSymbol, SchText,
    SchWire,
};

use crate::import::{parse_sexpr, pt, pts_of, Sx};

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct KicadSchImportReport {
    pub sch_path: String,
    pub symbols: usize,
    pub power_symbols: usize,
    pub lib_symbols: usize,
    pub wires: usize,
    pub labels: usize,
    pub power_labels: usize,
    pub junctions: usize,
    pub no_connects: usize,
    pub texts: usize,
    #[serde(default)]
    pub warnings: Vec<String>,
}

pub struct KicadSchImport {
    pub project: Project,
    pub parts: Vec<PartDef>,
    pub report: KicadSchImportReport,
}

fn pin_type(name: &str) -> PinType {
    match name {
        "input" => PinType::Input,
        "output" => PinType::Output,
        "bidirectional" => PinType::Bidirectional,
        "tri_state" => PinType::TriState,
        "passive" => PinType::Passive,
        "free" => PinType::Free,
        "unspecified" => PinType::Unspecified,
        "power_in" => PinType::PowerIn,
        "power_out" => PinType::PowerOut,
        "open_collector" => PinType::OpenCollector,
        "open_emitter" => PinType::OpenEmitter,
        "no_connect" => PinType::NoConnect,
        _ => PinType::Passive,
    }
}

fn norm_deg(a: f64) -> f64 {
    let mut r = a % 360.0;
    if r < 0.0 {
        r += 360.0;
    }
    if (r - 360.0).abs() < 1e-9 || r.abs() < 1e-9 {
        0.0
    } else {
        r
    }
}

/// Parsed lib symbol before building the PartDef.
struct LibSymbol {
    id: String,
    name: String,
    description: String,
    ref_prefix: String,
    in_bom: bool,
    on_board: bool,
    is_power: bool,
    pins: Vec<PinDef>,
    body_rect: [f64; 4],
    units: u32,
}

fn parse_property_map(node: &Sx) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for prop in node.children("property") {
        if let (Some(k), Some(v)) = (prop.arg(0), prop.arg(1)) {
            map.entry(k.to_string()).or_insert_with(|| v.to_string());
        }
    }
    map
}

fn parse_pin(pin: &Sx) -> Option<PinDef> {
    // (pin electrical_type graphic_style (at x y angle) (length L) (name "..") (number ".."))
    let etype = pin.arg(0).unwrap_or("passive");
    let at = pin.child("at")?;
    let x = at.arg_f64(0)?;
    let y = at.arg_f64(1)?;
    let orientation = at.arg_f64(2).unwrap_or(0.0);
    let length = pin
        .child("length")
        .and_then(|l| l.arg_f64(0))
        .unwrap_or(2.54);
    let name = pin
        .child("name")
        .and_then(|n| n.arg(0))
        .unwrap_or("")
        .to_string();
    let name = if name == "~" { String::new() } else { name };
    let number = pin
        .child("number")
        .and_then(|n| n.arg(0))
        .unwrap_or("")
        .to_string();
    if number.is_empty() {
        return None;
    }
    Some(PinDef {
        number,
        name,
        electrical_type: pin_type(etype),
        x,
        y,
        length,
        orientation,
    })
}

fn accumulate_pins(node: &Sx, pins: &mut Vec<PinDef>, graphics_bb: &mut Option<[f64; 4]>, only_style1: bool, style0: &mut Vec<PinDef>) {
    for c in node.list_items().iter().skip(1) {
        let Some(head) = c.head() else { continue };
        if head == "pin" {
            if let Some(p) = parse_pin(c) {
                if only_style1 {
                    pins.push(p);
                } else {
                    style0.push(p);
                }
            }
        } else if head == "symbol" {
            // Sub-symbol name like "R_0_1": unit_style suffix.
            let sub = c.arg(0).unwrap_or("");
            let mut parts = sub.rsplit('_');
            let style: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(1);
            let unit: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
            let want_style = if only_style1 { style == 1 } else { style == 0 };
            if (unit == 0 || unit == 1) && want_style {
                accumulate_pins(c, pins, graphics_bb, only_style1, style0);
            }
        } else if head == "rectangle" {
            if let (Some(a), Some(b)) = (pt(c, "start"), pt(c, "end")) {
                for (x, y) in [(a.x, a.y), (b.x, b.y)] {
                    match graphics_bb {
                        Some(r) => {
                            r[0] = r[0].min(x);
                            r[1] = r[1].min(y);
                            r[2] = r[2].max(x);
                            r[3] = r[3].max(y);
                        }
                        None => *graphics_bb = Some([x, y, x, y]),
                    }
                }
            }
        } else if head == "polyline" {
            for p in pts_of(c) {
                match graphics_bb {
                    Some(r) => {
                        r[0] = r[0].min(p.x);
                        r[1] = r[1].min(p.y);
                        r[2] = r[2].max(p.x);
                        r[3] = r[3].max(p.y);
                    }
                    None => *graphics_bb = Some([p.x, p.y, p.x, p.y]),
                }
            }
        } else if head == "circle" {
            if let (Some(center), Some(end)) = (pt(c, "center"), pt(c, "end")) {
                let r = ((end.x - center.x).powi(2) + (end.y - center.y).powi(2)).sqrt();
                let bb = [center.x - r, center.y - r, center.x + r, center.y + r];
                match graphics_bb {
                    Some(r0) => {
                        r0[0] = r0[0].min(bb[0]);
                        r0[1] = r0[1].min(bb[1]);
                        r0[2] = r0[2].max(bb[2]);
                        r0[3] = r0[3].max(bb[3]);
                    }
                    None => *graphics_bb = Some(bb),
                }
            }
        }
    }
}

fn parse_lib_symbol(node: &Sx, warnings: &mut Vec<String>) -> Option<LibSymbol> {
    let id = node.arg(0)?.to_string();
    if id.is_empty() {
        return None;
    }
    let props = parse_property_map(node);
    let flag = |key: &str, default: bool| -> bool {
        node.child(key)
            .and_then(|n| n.arg(0))
            .map(|v| v == "yes")
            .unwrap_or(default)
    };
    let is_power = node.child("power").is_some();
    let in_bom = flag("in_bom", true) && !is_power;
    let on_board = flag("on_board", true) && !is_power;
    let mut bb: Option<[f64; 4]> = None;
    let mut pins_style1 = Vec::new();
    let mut style0 = Vec::new();
    // Only style 1 (normal body style) pins for unit 0 and unit 1; fall back to style 0
    // (some symbols such as PWR_FLAG define pins only in their style-0 sub-symbol).
    accumulate_pins(node, &mut pins_style1, &mut bb, true, &mut style0);
    let mut unused = Vec::new();
    accumulate_pins(node, &mut unused, &mut bb, false, &mut style0);
    let mut pins = pins_style1;
    if pins.is_empty() {
        pins = style0;
    }
    // Multi-unit detection: any sub-symbol with unit > 1.
    let mut max_unit = 1u32;
    for sub in node.children("symbol") {
        if let Some(subname) = sub.arg(0) {
            let mut parts = subname.rsplit('_');
            let _style = parts.next();
            if let Some(unit) = parts.next().and_then(|s| s.parse::<u32>().ok()) {
                max_unit = max_unit.max(unit);
            }
        }
    }
    if max_unit > 1 {
        warnings.push(format!(
            "multi-unit symbol '{id}' ({max_unit} units) imported with unit 1 pins only"
        ));
    }
    let mut rect = bb.unwrap_or_else(|| {
        // Derive from unit-0 pins (orientation points toward the body).
        let mut r: [f64; 4] = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
        let mut any = false;
        for p in &pins {
            let ang = p.orientation.to_radians();
            let bx = p.x + ang.cos() * p.length;
            let by = p.y + ang.sin() * p.length;
            for (x, y) in [(p.x, p.y), (bx, by)] {
                r[0] = r[0].min(x);
                r[1] = r[1].min(y);
                r[2] = r[2].max(x);
                r[3] = r[3].max(y);
                any = true;
            }
        }
        if any {
            r
        } else {
            [-5.08, -5.08, 5.08, 5.08]
        }
    });
    // Ensure a useful minimum body size for symbols without graphics.
    if (rect[2] - rect[0]).abs() < 0.2 || (rect[3] - rect[1]).abs() < 0.2 {
        rect = [-3.81, -2.54, 3.81, 2.54];
    }
    let name = props
        .get("Value")
        .cloned()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| id.rsplit(':').next().unwrap_or(&id).to_string());
    let ref_prefix = props
        .get("Reference")
        .cloned()
        .unwrap_or_else(|| "U".into());
    Some(LibSymbol {
        id,
        name,
        description: props.get("Description").cloned().unwrap_or_default(),
        ref_prefix,
        in_bom,
        on_board,
        is_power,
        pins,
        body_rect: rect,
        units: 1,
    })
}

/// Apply a KiCad mirror mode to pin coordinates/orientations and body rect.
fn mirror_lib(sym: &LibSymbol, mode: &str) -> LibSymbol {
    let mx = mode.contains('x');
    let my = mode.contains('y');
    let fx = |x: f64| if my { -x } else { x };
    let fy = |y: f64| if mx { -y } else { y };
    let fo = |o: f64| -> f64 {
        let mut a = o;
        if mx {
            a = -a;
        }
        if my {
            a = 180.0 - a;
        }
        norm_deg(a)
    };
    let b = sym.body_rect;
    let xs = [fx(b[0]), fx(b[2])];
    let ys = [fy(b[1]), fy(b[3])];
    let rect = [
        xs[0].min(xs[1]),
        ys[0].min(ys[1]),
        xs[0].max(xs[1]),
        ys[0].max(ys[1]),
    ];
    LibSymbol {
        id: sym.id.clone(),
        name: sym.name.clone(),
        description: sym.description.clone(),
        ref_prefix: sym.ref_prefix.clone(),
        in_bom: sym.in_bom,
        on_board: sym.on_board,
        is_power: sym.is_power,
        pins: sym
            .pins
            .iter()
            .map(|p| PinDef {
                number: p.number.clone(),
                name: p.name.clone(),
                electrical_type: p.electrical_type,
                x: fx(p.x),
                y: fy(p.y),
                length: p.length,
                orientation: fo(p.orientation),
            })
            .collect(),
        body_rect: rect,
        units: sym.units,
    }
}

fn part_from_lib(id: &str, sym: &LibSymbol) -> Result<PartDef, String> {
    let value = json!({
        "schema": "seda-part/1",
        "id": id,
        "name": sym.name,
        "category": "Imported",
        "description": sym.description,
        "ref_prefix": sym.ref_prefix,
        "in_bom": sym.in_bom,
        "on_board": sym.on_board,
        "tags": ["kicad-import"],
        "symbol": {
            "body_rect": sym.body_rect,
            "units": sym.units,
            "pins": sym.pins,
        },
        "footprints": []
    });
    serde_json::from_value::<PartDef>(value).map_err(|e| format!("failed to build part '{id}': {e}"))
}

/// World position of a library pin endpoint for a symbol instance.
fn pin_world(_sym: &LibSymbol, sx: f64, sy: f64, rot: f64, pin: &PinDef) -> Point2 {
    let r = seda_core::rotate_ccw(Point2::new(pin.x, -pin.y), rot);
    Point2::new(sx + r.x, sy + r.y)
}

/// Parse a flat KiCad `.kicad_sch` into a schematic-only project and part library overlay.
pub fn parse_kicad_sch(text: &str, name: &str) -> Result<KicadSchImport, String> {
    let root = parse_sexpr(text)?;
    if root.head() != Some("kicad_sch") {
        return Err("not a KiCad schematic file (root must be `kicad_sch`)".into());
    }
    let mut warnings: Vec<String> = Vec::new();
    let mut project = Project::new(name);
    project.schematic = Default::default();
    // Take the schematic title block revision when present.
    if let Some(tb) = root.child("title_block") {
        if let Some(rev) = tb.child("rev").and_then(|r| r.arg(0)) {
            if !rev.is_empty() {
                project.revision = rev.to_string();
            }
        }
        if let Some(title) = tb.child("title").and_then(|r| r.arg(0)) {
            if !title.is_empty() {
                project.name = name.to_string();
                project.notes.push(format!("Imported KiCad schematic title: {title}"));
            }
        }
    }
    if root.children("sheet").next().is_some() {
        warnings.push("hierarchical sheets are not supported; sheet instances were ignored".into());
    }
    if root.children("bus").next().is_some() {
        warnings.push("bus objects are not supported and were ignored".into());
    }

    // 1. lib_symbols definitions.
    let mut lib_symbols: BTreeMap<String, LibSymbol> = BTreeMap::new();
    if let Some(ls) = root.child("lib_symbols") {
        for sym in ls.children("symbol") {
            if let Some(parsed) = parse_lib_symbol(sym, &mut warnings) {
                lib_symbols.insert(parsed.id.clone(), parsed);
            }
        }
    }
    // Power symbols become net labels, except power-output driver symbols such as
    // PWR_FLAG which stay as real (non-BOM, non-board) symbols so they drive their net.
    let is_power_driver = |ls: &LibSymbol| -> bool {
        ls.is_power && ls.pins.iter().any(|p| p.electrical_type == PinType::PowerOut)
    };
    let mut parts: BTreeMap<String, PartDef> = BTreeMap::new();
    for (id, ls) in &lib_symbols {
        if ls.is_power && !is_power_driver(ls) {
            continue;
        }
        parts.insert(id.clone(), part_from_lib(id, ls)?);
    }

    // 2. Symbol instances, power symbols -> power labels.
    let mut power_symbols = 0usize;
    let mut power_labels = 0usize;
    let mut symbol_count = 0usize;
    let mut skipped_unknown = 0usize;
    for inst in root.children("symbol") {
        let Some(lib_id) = inst.child("lib_id").and_then(|l| l.arg(0)) else {
            continue;
        };
        let Some(ls) = lib_symbols.get(lib_id) else {
            skipped_unknown += 1;
            warnings.push(format!("symbol instance references unknown lib_id '{lib_id}' (skipped)"));
            continue;
        };
        let at = inst.child("at");
        let sx = at.and_then(|a| a.arg_f64(0)).unwrap_or(0.0);
        let sy = at.and_then(|a| a.arg_f64(1)).unwrap_or(0.0);
        let rot = at.and_then(|a| a.arg_f64(2)).unwrap_or(0.0);
        let mirror = inst.child("mirror").and_then(|m| m.arg(0));
        let props = parse_property_map(inst);
        let reference = props.get("Reference").cloned().unwrap_or_default();
        let value = props.get("Value").cloned().unwrap_or_default();
        let unit = inst.child("unit").and_then(|u| u.arg_f64(0)).unwrap_or(1.0) as u32;
        let dnp = inst
            .child("dnp")
            .and_then(|d| d.arg(0))
            .map(|v| v == "yes")
            .unwrap_or(false);
        // Instances can override in_bom.
        let inst_in_bom = inst
            .child("in_bom")
            .and_then(|d| d.arg(0))
            .map(|v| v != "no");

        let driver_flag = is_power_driver(ls);
        if (ls.is_power && !driver_flag) || (reference.starts_with('#') && !driver_flag) {
            power_symbols += 1;
            let power_sym = match mirror {
                Some(m) if !m.is_empty() => mirror_lib(ls, m),
                _ => mirror_lib(ls, ""),
            };
            let net_name = if value.is_empty() {
                ls.name.clone()
            } else {
                value.clone()
            };
            let mut placed = false;
            for pin in &power_sym.pins {
                let w = pin_world(&power_sym, sx, sy, rot, pin);
                project.schematic.labels.push(NetLabel {
                    id: format!("pwrlbl-{}", project.schematic.labels.len() + 1),
                    name: net_name.clone(),
                    x: w.x,
                    y: w.y,
                    rotation: rot,
                    kind: LabelKind::Power,
                });
                power_labels += 1;
                placed = true;
            }
            if !placed {
                // Fallback: place at symbol origin.
                project.schematic.labels.push(NetLabel {
                    id: format!("pwrlbl-{}", project.schematic.labels.len() + 1),
                    name: net_name,
                    x: sx,
                    y: sy,
                    rotation: rot,
                    kind: LabelKind::Power,
                });
                power_labels += 1;
            }
            continue;
        }
        if unit > 1 {
            warnings.push(format!(
                "symbol {reference} ({lib_id}): multi-unit instance unit {unit} skipped (unit 1 only supported)"
            ));
            continue;
        }
        if reference.is_empty() {
            warnings.push(format!("symbol with lib_id '{lib_id}' has no Reference property (skipped)"));
            continue;
        }
        // Mirror instances get a dedicated variant part.
        let part_id = match mirror {
            Some(m) if !m.is_empty() => {
                let variant_id = format!("{lib_id}#m{}", m.replace(' ', ""));
                if !parts.contains_key(&variant_id) {
                    let mirrored = mirror_lib(ls, m);
                    parts.insert(variant_id.clone(), part_from_lib(&variant_id, &mirrored)?);
                }
                variant_id
            }
            _ => lib_id.to_string(),
        };
        if let Some(in_bom) = inst_in_bom {
            if let Some(part) = parts.get_mut(&part_id) {
                // Only propagate instance-level BOM exclusion when consistent; mark part out of BOM.
                if !in_bom {
                    part.in_bom = false;
                }
            }
        }
        project.schematic.symbols.push(SchSymbol {
            id: format!("kicad-sym-{}", symbol_count + 1),
            part_id,
            reference,
            value,
            footprint_id: props.get("Footprint").cloned().unwrap_or_default(),
            x: sx,
            y: sy,
            rotation: rot,
            unit: 1,
            dnp,
            locked: false,
        });
        symbol_count += 1;
    }

    // Synthesize placeholder footprints (pads for every symbol pin) for the KiCad
    // Footprint properties so ERC/BOM/schematic export have a resolvable assignment.
    // These are references only; the PCB must be imported separately from `.kicad_pcb`.
    for sym in &project.schematic.symbols {
        let Some(part) = parts.get_mut(&sym.part_id) else {
            continue;
        };
        let fp_id = sym.footprint_id.trim();
        if fp_id.is_empty() || part.footprints.iter().any(|f| f.id == fp_id) {
            continue;
        }
        let pads: Vec<serde_json::Value> = part
            .symbol
            .pins
            .iter()
            .enumerate()
            .map(|(i, p)| {
                json!({
                    "number": p.number,
                    "name": p.name,
                    "x": i as f64 * 1.0,
                    "y": 0.0,
                    "width": 0.5,
                    "height": 0.5,
                    "shape": "rect",
                    "smd": true,
                    "drill_mm": 0.0,
                    "plated": true,
                    "layer": "top",
                    "rotation": 0.0
                })
            })
            .collect();
        let is_first = part.footprints.is_empty();
        let pkg = fp_id.rsplit(':').next().unwrap_or(fp_id).to_string();
        let fp = serde_json::from_value::<seda_core::FootprintDef>(json!({
            "id": fp_id,
            "package": pkg,
            "description": "Imported KiCad footprint reference (schematic-only import; placeholder pads)",
            "default": is_first,
            "pads": pads,
            "courtyard": [],
            "pin_map": {},
            "height_mm": 0.0,
            "placeholder": true
        }))
        .map_err(|e| format!("failed to build placeholder footprint '{fp_id}': {e}"))?;
        part.footprints.push(fp);
        if part.default_footprint.is_none() {
            part.default_footprint = Some(fp_id.to_string());
        }
    }

    // 3. Wires, junctions, no-connects, labels, text.
    let mut wire_count = 0usize;
    for w in root.children("wire") {
        if let Some(pts_node) = w.child("pts") {
            let mut pts = Vec::new();
            for c in pts_node.list_items().iter().skip(1) {
                if c.head() == Some("xy") {
                    if let (Some(x), Some(y)) = (c.arg_f64(0), c.arg_f64(1)) {
                        pts.push(Point2::new(x, y));
                    }
                }
            }
            if pts.len() >= 2 {
                project.schematic.wires.push(SchWire {
                    id: format!("kicad-wire-{}", wire_count),
                    points: pts,
                });
                wire_count += 1;
            }
        }
    }
    let mut junction_count = 0usize;
    for j in root.children("junction") {
        if let Some(a) = j.child("at") {
            if let (Some(x), Some(y)) = (a.arg_f64(0), a.arg_f64(1)) {
                project.schematic.junctions.push(Point2::new(x, y));
                junction_count += 1;
            }
        }
    }
    let mut nc_count = 0usize;
    for nc in root.children("no_connect") {
        if let Some(a) = nc.child("at") {
            if let (Some(x), Some(y)) = (a.arg_f64(0), a.arg_f64(1)) {
                project.schematic.no_connects.push(Point2::new(x, y));
                nc_count += 1;
            }
        }
    }
    let mut label_count = 0usize;
    let label_kinds: [(&str, LabelKind); 3] = [
        ("label", LabelKind::Local),
        ("global_label", LabelKind::Global),
        ("hierarchical_label", LabelKind::Global),
    ];
    for (key, kind) in label_kinds {
        for l in root.children(key) {
            let Some(name) = l.arg(0) else { continue };
            let Some(a) = l.child("at") else { continue };
            let (Some(x), Some(y)) = (a.arg_f64(0), a.arg_f64(1)) else {
                continue;
            };
            let rotation = a.arg_f64(2).unwrap_or(0.0);
            if key == "hierarchical_label" {
                warnings.push(format!(
                    "hierarchical label '{name}' imported as a global label"
                ));
            }
            project.schematic.labels.push(NetLabel {
                id: format!("kicad-lbl-{}", label_count + 1),
                name: name.to_string(),
                x,
                y,
                rotation,
                kind,
            });
            label_count += 1;
        }
    }
    let mut text_count = 0usize;
    for t in root.children("text") {
        let Some(text) = t.arg(0) else { continue };
        let Some(a) = t.child("at") else { continue };
        let (Some(x), Some(y)) = (a.arg_f64(0), a.arg_f64(1)) else {
            continue;
        };
        let rotation = a.arg_f64(2).unwrap_or(0.0);
        project.schematic.texts.push(SchText {
            id: format!("kicad-text-{}", text_count + 1),
            text: text.to_string(),
            x,
            y,
            rotation,
        });
        text_count += 1;
    }
    if skipped_unknown > 0 {
        warnings.retain(|w| !w.starts_with("symbol instance references unknown lib_id") || skipped_unknown == 0);
    }
    project.notes.push(format!(
        "Imported schematic from KiCad on {} (flat single-sheet subset; {symbol_count} symbols, {power_labels} power label(s) from {power_symbols} power symbol(s), {wire_count} wire(s), {label_count} label(s)).",
        now_unix()
    ));
    let report = KicadSchImportReport {
        sch_path: String::new(),
        symbols: symbol_count,
        power_symbols,
        lib_symbols: lib_symbols.len(),
        wires: wire_count,
        labels: label_count,
        power_labels,
        junctions: junction_count,
        no_connects: nc_count,
        texts: text_count,
        warnings,
    };
    Ok(KicadSchImport {
        project,
        parts: parts.into_values().collect(),
        report,
    })
}

/// Import a KiCad `.kicad_sch` file into a schematic-only project + part overlay.
pub fn import_kicad_sch(path: &Path, name: &str) -> Result<KicadSchImport, String> {
    if !path.is_file() {
        return Err(format!("KiCad schematic file not found: {}", path.display()));
    }
    let text = seda_core::read_text_bom(path)?;
    let mut import = parse_kicad_sch(&text, name)?;
    import.report.sch_path = path.to_string_lossy().to_string();
    Ok(import)
}
