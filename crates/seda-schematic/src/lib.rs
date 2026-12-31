//! Schematic connectivity extraction, ERC and SVG rendering.

pub mod blocks;

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::{Deserialize, Serialize};
use seda_core::{
    LabelKind, PartDef, PinType, PinWorld, Point2, Project, SchSymbol, Side,
};
use seda_library::Library;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PinRef {
    pub key: String,
    pub reference: String,
    pub pin: String,
    pub name: String,
    pub electrical_type: PinType,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetInfo {
    pub name: String,
    pub pins: Vec<PinRef>,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub named: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Netlist {
    pub nets: Vec<NetInfo>,
    /// `REF.pin` -> net name.
    pub pin_nets: BTreeMap<String, String>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

impl Netlist {
    pub fn net(&self, name: &str) -> Option<&NetInfo> {
        self.nets.iter().find(|n| n.name == name)
    }
    pub fn pin_net(&self, reference: &str, pin: &str) -> Option<&str> {
        self.pin_nets
            .get(&format!("{reference}.{pin}"))
            .map(|s| s.as_str())
    }
    pub fn find_net(&self, reference: &str, pin: &str) -> Option<&NetInfo> {
        let name = self.pin_net(reference, pin)?;
        self.net(name)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ErcViolation {
    pub code: String,
    /// `error` or `warning`.
    pub severity: String,
    pub message: String,
    #[serde(default)]
    pub refs: Vec<String>,
    #[serde(default)]
    pub points: Vec<Point2>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ErcReport {
    pub ok: bool,
    pub errors: usize,
    pub warnings: usize,
    pub violations: Vec<ErcViolation>,
}

#[derive(Debug, Clone)]
pub struct PlacedPin {
    pub symbol_id: String,
    pub reference: String,
    pub part_id: String,
    pub pin: PinWorld,
}

pub fn placed_pins(project: &Project, library: &Library) -> Vec<PlacedPin> {
    let mut out = Vec::new();
    for sym in &project.schematic.symbols {
        let Some(part) = library.get(&sym.part_id) else {
            continue;
        };
        for pin in part.symbol.pin_world(sym) {
            out.push(PlacedPin {
                symbol_id: sym.id.clone(),
                reference: sym.reference.clone(),
                part_id: sym.part_id.clone(),
                pin,
            });
        }
    }
    out
}

pub fn find_pin_position(project: &Project, library: &Library, spec: &str) -> Option<Point2> {
    let (reference, pin) = spec.rsplit_once('.')?;
    placed_pins(project, library)
        .into_iter()
        .find(|p| p.reference == reference && p.pin.number == pin)
        .map(|p| Point2::new(p.pin.x, p.pin.y))
}

struct Dsu {
    parent: Vec<usize>,
}

impl Dsu {
    fn new(n: usize) -> Self {
        Self {
            parent: (0..n).collect(),
        }
    }
    fn find(&mut self, x: usize) -> usize {
        if self.parent[x] != x {
            let p = self.parent[x];
            self.parent[x] = self.find(p);
        }
        self.parent[x]
    }
    fn union(&mut self, a: usize, b: usize) {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra != rb {
            self.parent[rb] = ra;
        }
    }
}

fn point_on_segment(p: Point2, a: Point2, b: Point2, tol: f64) -> bool {
    let ab = b.sub(a);
    let len2 = ab.x * ab.x + ab.y * ab.y;
    if len2 < 1e-12 {
        return (p.x - a.x).abs() <= tol && (p.y - a.y).abs() <= tol;
    }
    let t = ((p.x - a.x) * ab.x + (p.y - a.y) * ab.y) / len2;
    if t < -tol || t > 1.0 + tol {
        return false;
    }
    let t = t.clamp(0.0, 1.0);
    let proj = Point2::new(a.x + ab.x * t, a.y + ab.y * t);
    ((p.x - proj.x).powi(2) + (p.y - proj.y).powi(2)).sqrt() <= tol
}

struct RawLabel {
    name: String,
    kind: LabelKind,
    point: Point2,
    node: usize,
}

#[derive(Clone)]
struct CompLabel {
    name: String,
    kind: LabelKind,
    point: Point2,
}

struct ConnectedAnalysis {
    netlist: Netlist,
    erc: ErcReport,
}

fn analyze_connectivity(project: &Project, library: &Library) -> ConnectedAnalysis {
    let mut violations: Vec<ErcViolation> = Vec::new();
    let push_err = |code: &str, msg: String, refs: Vec<String>, points: Vec<Point2>, violations: &mut Vec<ErcViolation>| {
        violations.push(ErcViolation {
            code: code.into(),
            severity: "error".into(),
            message: msg,
            refs,
            points,
        });
    };

    // Collect all connection point coordinates.
    let mut coord_to_idx: HashMap<(i64, i64), usize> = HashMap::new();
    let mut points: Vec<Point2> = Vec::new();
    let mut intern = |p: Point2, points: &mut Vec<Point2>| -> usize {
        let key = p.q();
        if let Some(&idx) = coord_to_idx.get(&key) {
            return idx;
        }
        let idx = points.len();
        points.push(p);
        coord_to_idx.insert(key, idx);
        idx
    };

    for w in &project.schematic.wires {
        for p in &w.points {
            intern(*p, &mut points);
        }
    }
    let mut pin_records: Vec<(usize, PinRef, Point2)> = Vec::new();
    for sym in &project.schematic.symbols {
        let Some(part) = library.get(&sym.part_id) else {
            push_err(
                "unknown_part",
                format!("{} references unknown library part '{}'", sym.reference, sym.part_id),
                vec![sym.reference.clone()],
                vec![Point2::new(sym.x, sym.y)],
                &mut violations,
            );
            continue;
        };
        for pin in part.symbol.pin_world(sym) {
            let pt = Point2::new(pin.x, pin.y);
            let node = intern(pt, &mut points);
            let key = format!("{}.{}", sym.reference, pin.number);
            pin_records.push((
                node,
                PinRef {
                    key,
                    reference: sym.reference.clone(),
                    pin: pin.number.clone(),
                    name: pin.name.clone(),
                    electrical_type: pin.electrical_type,
                },
                pt,
            ));
        }
    }
    // Junctions and no-connect points are connection points too.
    for j in &project.schematic.junctions {
        intern(*j, &mut points);
    }
    let mut nc_nodes = BTreeSet::new();
    for nc in &project.schematic.no_connects {
        let idx = intern(*nc, &mut points);
        nc_nodes.insert(idx);
    }
    let mut raw_labels: Vec<RawLabel> = Vec::new();
    for label in &project.schematic.labels {
        let pt = Point2::new(label.x, label.y);
        let node = intern(pt, &mut points);
        raw_labels.push(RawLabel {
            name: label.name.clone(),
            kind: label.kind,
            point: pt,
            node,
        });
    }

    let point_count = points.len();
    // Label hubs are DSU nodes after the coordinate nodes.
    let mut label_hubs: BTreeMap<String, usize> = BTreeMap::new();
    for l in &raw_labels {
        label_hubs.entry(l.name.clone()).or_insert(0);
    }
    let label_names: Vec<String> = label_hubs.keys().cloned().collect();
    for (i, name) in label_names.iter().enumerate() {
        label_hubs.insert(name.clone(), point_count + i);
    }
    let mut dsu = Dsu::new(point_count + label_names.len());

    // Wire segments connect every collected point that lies on them.
    let mut on_wire = vec![false; point_count];
    for w in &project.schematic.wires {
        for seg in w.points.windows(2) {
            let a = seg[0];
            let b = seg[1];
            if (a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() < 1e-9 {
                continue;
            }
            let mut first: Option<usize> = None;
            for (idx, p) in points.iter().enumerate() {
                if point_on_segment(*p, a, b, 0.001) {
                    on_wire[idx] = true;
                    match first {
                        None => first = Some(idx),
                        Some(f) => dsu.union(f, idx),
                    }
                }
            }
        }
        // zero-length wire still marks its point as wire
        if w.points.len() == 1 {
            if let Some(&idx) = coord_to_idx.get(&w.points[0].q()) {
                on_wire[idx] = true;
            }
        }
    }
    // Same-name labels join through their hub.
    for l in &raw_labels {
        if let Some(&hub) = label_hubs.get(&l.name) {
            dsu.union(l.node, hub);
        }
    }

    // Group pins, labels and wire state by component root.
    struct Comp {
        pins: Vec<(PinRef, Point2)>,
        labels: Vec<CompLabel>,
        has_wire: bool,
    }
    let mut comps: HashMap<usize, Comp> = HashMap::new();
    for (node, pin, pt) in &pin_records {
        let root = dsu.find(*node);
        let c = comps.entry(root).or_insert_with(|| Comp {
            pins: Vec::new(),
            labels: Vec::new(),
            has_wire: false,
        });
        c.pins.push((pin.clone(), *pt));
    }
    for l in &raw_labels {
        let root = dsu.find(l.node);
        let c = comps.entry(root).or_insert_with(|| Comp {
            pins: Vec::new(),
            labels: Vec::new(),
            has_wire: false,
        });
        c.labels.push(CompLabel {
            name: l.name.clone(),
            kind: l.kind,
            point: l.point,
        });
        if l.node < on_wire.len() && on_wire[l.node] {
            c.has_wire = true;
        }
    }
    for (idx, &flag) in on_wire.iter().enumerate() {
        if flag {
            let root = dsu.find(idx);
            if let Some(c) = comps.get_mut(&root) {
                c.has_wire = true;
            }
        }
    }

    // Unconnected pin check: pins that share a component with only themselves and no label.
    for (node, pin, pt) in &pin_records {
        let root = dsu.find(*node);
        let comp = &comps[&root];
        let has_label = !comp.labels.is_empty();
        let nc = nc_nodes.contains(node);
        if pin.electrical_type == PinType::NoConnect {
            if comp.pins.len() > 1 || has_label {
                violations.push(ErcViolation {
                    code: "nc_pin_connected".into(),
                    severity: "warning".into(),
                    message: format!("{} is a no-connect pin but is connected", pin.key),
                    refs: vec![pin.reference.clone()],
                    points: vec![*pt],
                });
            }
            continue;
        }
        if comp.pins.len() <= 1 && !has_label && !nc {
            push_err(
                "unconnected_pin",
                format!("pin {} ({}) is not connected", pin.key, pin.name),
                vec![pin.reference.clone()],
                vec![*pt],
                &mut violations,
            );
        }
    }

    // Build nets.
    let mut nets: Vec<NetInfo> = Vec::new();
    let mut used_names: BTreeSet<String> = BTreeSet::new();
    let mut comp_list: Vec<Comp> = Vec::new();
    let mut comp_wire_flag: Vec<bool> = Vec::new();
    for (root, comp) in comps {
        let _ = root;
        comp_wire_flag.push(comp.has_wire);
        comp_list.push(comp);
    }

    for (ci, comp) in comp_list.iter().enumerate() {
        let has_wire = comp_wire_flag[ci];
        let mut distinct_names: BTreeSet<String> = BTreeSet::new();
        for l in &comp.labels {
            distinct_names.insert(l.name.clone());
        }
        if !comp.labels.is_empty() && comp.pins.is_empty() && !has_wire {
            let names: Vec<String> = distinct_names.iter().cloned().collect();
            violations.push(ErcViolation {
                code: "floating_label".into(),
                severity: "error".into(),
                message: format!("net label '{}' is not attached to a wire or pin", names.join(", ")),
                refs: vec![],
                points: comp.labels.iter().map(|l| l.point).collect(),
            });
            continue;
        }
        if comp.pins.is_empty() {
            continue;
        }
        if distinct_names.len() > 1 {
            violations.push(ErcViolation {
                code: "multiple_net_names".into(),
                severity: "warning".into(),
                message: format!(
                    "one electrical net carries multiple labels: {}",
                    distinct_names.iter().cloned().collect::<Vec<_>>().join(", ")
                ),
                refs: comp.pins.iter().map(|(p, _)| p.reference.clone()).collect(),
                points: vec![],
            });
        }
        let named = !comp.labels.is_empty();
        let mut pins: Vec<PinRef> = comp.pins.iter().map(|(p, _)| p.clone()).collect();
        pins.sort_by(|a, b| a.reference.cmp(&b.reference).then(a.pin.cmp(&b.pin)));
        let name = if named {
            // Priority: Power > Global > Local, then lexicographic.
            let priority = |k: LabelKind| match k {
                LabelKind::Power => 0,
                LabelKind::Global => 1,
                LabelKind::Local => 2,
            };
            let mut ls = comp.labels.clone();
            ls.sort_by(|a, b| priority(a.kind).cmp(&priority(b.kind)).then(a.name.cmp(&b.name)));
            ls[0].name.clone()
        } else if pins.len() >= 2 || has_wire {
            let p0 = &pins[0];
            let pname = if p0.name.is_empty() || p0.name == "~" {
                p0.pin.clone()
            } else {
                p0.name.clone()
            };
            format!("Net-({}-{})", p0.reference, pname)
        } else {
            continue;
        };
        let mut unique_name = name.clone();
        let mut suffix = 2;
        while used_names.contains(&unique_name) {
            unique_name = format!("{name}_{suffix}");
            suffix += 1;
        }
        used_names.insert(unique_name.clone());
        nets.push(NetInfo {
            name: unique_name,
            pins,
            labels: distinct_names.into_iter().collect(),
            named,
        });
    }
    nets.sort_by(|a, b| a.name.cmp(&b.name));

    let mut pin_nets = BTreeMap::new();
    for net in &nets {
        for p in &net.pins {
            pin_nets.insert(p.key.clone(), net.name.clone());
        }
    }

    // Net-level ERC.
    for net in &nets {
        if net.pins.len() == 1 {
            violations.push(ErcViolation {
                code: "single_pin_net".into(),
                severity: "warning".into(),
                message: format!(
                    "net '{}' has only one pin ({})",
                    net.name, net.pins[0].key
                ),
                refs: net.pins.iter().map(|p| p.reference.clone()).collect(),
                points: vec![],
            });
        }
        let outputs = net
            .pins
            .iter()
            .filter(|p| matches!(p.electrical_type, PinType::Output | PinType::TriState))
            .count();
        if outputs > 1 {
            violations.push(ErcViolation {
                code: "output_conflict".into(),
                severity: "error".into(),
                message: format!("net '{}' has {outputs} output pins driving it", net.name),
                refs: net
                    .pins
                    .iter()
                    .filter(|p| matches!(p.electrical_type, PinType::Output | PinType::TriState))
                    .map(|p| p.key.clone())
                    .collect(),
                points: vec![],
            });
        }
        let power_outs = net
            .pins
            .iter()
            .filter(|p| p.electrical_type == PinType::PowerOut)
            .count();
        if power_outs > 1 {
            violations.push(ErcViolation {
                code: "output_conflict".into(),
                severity: "error".into(),
                message: format!("net '{}' has {power_outs} power outputs driving it", net.name),
                refs: net
                    .pins
                    .iter()
                    .filter(|p| p.electrical_type == PinType::PowerOut)
                    .map(|p| p.key.clone())
                    .collect(),
                points: vec![],
            });
        }
        let has_power_in = net.pins.iter().any(|p| p.electrical_type == PinType::PowerIn);
        if has_power_in && power_outs == 0 {
            violations.push(ErcViolation {
                code: "power_not_driven".into(),
                severity: "error".into(),
                message: format!(
                    "net '{}' has power_in pins but no power_out source (add a regulator output or PWR_FLAG)",
                    net.name
                ),
                refs: net
                    .pins
                    .iter()
                    .filter(|p| p.electrical_type == PinType::PowerIn)
                    .map(|p| p.key.clone())
                    .collect(),
                points: vec![],
            });
        }
    }

    // Schematic symbol-level ERC.
    let mut seen_refs: BTreeMap<String, usize> = BTreeMap::new();
    for sym in &project.schematic.symbols {
        if sym.reference.trim().is_empty() || sym.reference.contains('?') {
            push_err(
                "unannotated_reference",
                format!("symbol of part '{}' has no annotated reference", sym.part_id),
                vec![sym.reference.clone()],
                vec![Point2::new(sym.x, sym.y)],
                &mut violations,
            );
        }
        *seen_refs.entry(sym.reference.clone()).or_insert(0) += 1;
        let Some(part) = library.get(&sym.part_id) else {
            continue;
        };
        if part.on_board {
            match symbol_footprint(sym, part) {
                None => push_err(
                    "missing_footprint",
                    format!("{} ({}) has no footprint assignment", sym.reference, part.id),
                    vec![sym.reference.clone()],
                    vec![Point2::new(sym.x, sym.y)],
                    &mut violations,
                ),
                Some(fp) => {
                    let pad_nums: BTreeSet<&str> = fp.pads.iter().map(|p| p.number.as_str()).collect();
                    let mut bad = Vec::new();
                    for pin in &part.symbol.pins {
                        let mapped = fp.pads_for_pin(&pin.number);
                        if mapped.is_empty() || mapped.iter().any(|m| !pad_nums.contains(m.as_str())) {
                            bad.push(pin.number.clone());
                        }
                    }
                    if !bad.is_empty() {
                        push_err(
                            "pin_pad_mismatch",
                            format!(
                                "{} footprint '{}' has no matching pad for pin(s): {}",
                                sym.reference,
                                fp.id,
                                bad.join(", ")
                            ),
                            vec![sym.reference.clone()],
                            vec![Point2::new(sym.x, sym.y)],
                            &mut violations,
                        );
                    }
                }
            }
        }
    }
    for (r, count) in seen_refs {
        if count > 1 {
            push_err(
                "duplicate_reference",
                format!("reference '{}' is used {count} times", r),
                vec![r.clone()],
                vec![],
                &mut violations,
            );
        }
    }

    violations.sort_by(|a, b| {
        a.severity
            .cmp(&b.severity)
            .then(a.code.cmp(&b.code))
            .then(a.message.cmp(&b.message))
    });
    let errs = violations.iter().filter(|v| v.severity == "error").count();
    let warns = violations.len() - errs;
    let erc = ErcReport {
        ok: errs == 0,
        errors: errs,
        warnings: warns,
        violations,
    };
    let mut warnings = Vec::new();
    if !library.warnings.is_empty() {
        warnings.extend(library.warnings.clone());
    }
    let netlist = Netlist {
        nets,
        pin_nets,
        warnings,
    };
    ConnectedAnalysis { netlist, erc }
}

pub fn symbol_footprint<'a>(
    sym: &SchSymbol,
    part: &'a PartDef,
) -> Option<&'a seda_core::FootprintDef> {
    part.footprint(&sym.footprint_id)
}

pub fn extract_netlist(project: &Project, library: &Library) -> Netlist {
    analyze_connectivity(project, library).netlist
}

pub fn run_erc(project: &Project, library: &Library) -> ErcReport {
    analyze_connectivity(project, library).erc
}

// ---------------------------------------------------------------------------
// SVG renderer (small, dependency-free)
// ---------------------------------------------------------------------------

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn render_schematic_svg(project: &Project, library: &Library) -> String {
    let mut minx = f64::INFINITY;
    let mut miny = f64::INFINITY;
    let mut maxx = f64::NEG_INFINITY;
    let mut maxy = f64::NEG_INFINITY;
    let mut grow = |p: Point2| {
        minx = minx.min(p.x);
        miny = miny.min(p.y);
        maxx = maxx.max(p.x);
        maxy = maxy.max(p.y);
    };
    for w in &project.schematic.wires {
        for p in &w.points {
            grow(*p);
        }
    }
    for l in &project.schematic.labels {
        grow(Point2::new(l.x, l.y));
    }
    for sym in &project.schematic.symbols {
        grow(Point2::new(sym.x - 12.0, sym.y - 12.0));
        grow(Point2::new(sym.x + 12.0, sym.y + 12.0));
    }
    for b in &project.schematic.blocks {
        grow(Point2::new(b.x - 1.5, b.y - 7.0));
        grow(Point2::new(b.x + b.w.max(1.0) + 1.5, b.y + b.h.max(1.0) + 1.5));
    }
    if !minx.is_finite() {
        minx = 0.0;
        miny = 0.0;
        maxx = 100.0;
        maxy = 80.0;
    }
    let margin = 10.0;
    let (vx, vy, vw, vh) = (minx - margin, miny - margin, (maxx - minx) + margin * 2.0, (maxy - miny) + margin * 2.0);
    let scale = 4.0; // px per mm via viewBox units
    let mut s = String::new();
    s.push_str(&format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{:.0}\" height=\"{:.0}\" viewBox=\"{} {} {} {}\" style=\"background:#fafafa\">\n",
        (vw * scale).max(400.0),
        (vh * scale).max(300.0),
        vx,
        vy,
        vw,
        vh
    ));
    s.push_str("<g stroke-linecap=\"round\" stroke-linejoin=\"round\">\n");
    // Functional block frames (drawn under wires and symbols).
    for (bi, b) in project.schematic.blocks.iter().enumerate() {
        let color = b
            .color
            .as_deref()
            .filter(|c| c.starts_with('#') && c.len() == 7)
            .map(|c| c.to_string())
            .unwrap_or_else(|| blocks::palette_color(bi).to_string());
        let label = if b.name.trim().is_empty() { "Block" } else { b.name.trim() };
        let tab_w = (2.8 + label.chars().count() as f64 * 1.08).clamp(8.0, (b.w.max(8.0) - 1.0).max(8.0));
        s.push_str(&format!(
            "<rect x=\"{:.3}\" y=\"{:.3}\" width=\"{:.3}\" height=\"{:.3}\" rx=\"1.6\" fill=\"{}\" fill-opacity=\"0.06\" stroke=\"{}\" stroke-width=\"0.35\" stroke-dasharray=\"1.6 0.9\"/>\n",
            b.x,
            b.y,
            b.w.max(1.0),
            b.h.max(1.0),
            color,
            color
        ));
        s.push_str(&format!(
            "<rect x=\"{:.3}\" y=\"{:.3}\" width=\"{:.3}\" height=\"3.6\" rx=\"0.7\" fill=\"{}\"/>\n",
            b.x + 0.4,
            b.y - 4.2,
            tab_w,
            color
        ));
        s.push_str(&format!(
            "<text x=\"{:.3}\" y=\"{:.3}\" font-family=\"'Segoe UI',sans-serif\" font-size=\"1.9\" font-weight=\"bold\" fill=\"#ffffff\">{}</text>\n",
            b.x + 1.4,
            b.y - 1.55,
            xml_escape(label)
        ));
    }
    // Wires
    for w in &project.schematic.wires {
        if w.points.len() < 2 {
            continue;
        }
        let pts: Vec<String> = w
            .points
            .iter()
            .map(|p| format!("{:.3},{:.3}", p.x, p.y))
            .collect();
        s.push_str(&format!(
            "<polyline points=\"{}\" fill=\"none\" stroke=\"#0a7d32\" stroke-width=\"0.42\"/>\n",
            pts.join(" ")
        ));
    }
    // Junctions
    for j in &project.schematic.junctions {
        s.push_str(&format!(
            "<circle cx=\"{:.3}\" cy=\"{:.3}\" r=\"0.7\" fill=\"#0a7d32\"/>\n",
            j.x, j.y
        ));
    }
    for nc in &project.schematic.no_connects {
        s.push_str(&format!(
            "<path d=\"M{:.3} {:.3} l1.2 1.2 M{:.3} {:.3} l1.2 -1.2\" stroke=\"#1f4bd8\" stroke-width=\"0.22\"/>\n",
            nc.x - 0.6,
            nc.y - 0.6,
            nc.x - 0.6,
            nc.y + 0.6
        ));
    }
    // Symbols
    for sym in &project.schematic.symbols {
        let Some(part) = library.get(&sym.part_id) else {
            continue;
        };
        let br = part.symbol.body_rect;
        // Body rect is in library coordinates (Y up); convert corners to sheet coords.
        let corners = [
            (br[0], br[1]),
            (br[2], br[1]),
            (br[2], br[3]),
            (br[0], br[3]),
        ];
        let wp: Vec<Point2> = corners
            .iter()
            .map(|(x, y)| {
                seda_core::symbol_local_to_sheet(*x, *y, sym.rotation)
                    .add(Point2::new(sym.x, sym.y))
            })
            .collect();
        let pts: Vec<String> = wp.iter().map(|p| format!("{:.3},{:.3}", p.x, p.y)).collect();
        let fill = if sym.dnp { "#f3e8e8" } else { "#fff6e8" };
        s.push_str(&format!(
            "<polygon points=\"{}\" fill=\"{}\" stroke=\"#8a2b18\" stroke-width=\"0.36\"/>\n",
            pts.join(" "),
            fill
        ));
        for pin in part.symbol.pins.iter() {
            let end = seda_core::symbol_local_to_sheet(pin.x, pin.y, sym.rotation)
                .add(Point2::new(sym.x, sym.y));
            let toward = pin.toward_body_world_delta(sym.rotation).add(end);
            let dx = toward.x - end.x;
            let dy = toward.y - end.y;
            let stub_len = (dx * dx + dy * dy).sqrt();
            let (ux, uy) = if stub_len > 1e-9 {
                (dx / stub_len, dy / stub_len)
            } else {
                (1.0, 0.0)
            };
            s.push_str(&format!(
                "<line x1=\"{:.3}\" y1=\"{:.3}\" x2=\"{:.3}\" y2=\"{:.3}\" stroke=\"#8a2b18\" stroke-width=\"0.3\"/>\n",
                end.x, end.y, toward.x, toward.y
            ));
            s.push_str(&format!(
                "<circle cx=\"{:.3}\" cy=\"{:.3}\" r=\"0.32\" fill=\"#8a2b18\"/>\n",
                end.x, end.y
            ));
            if !pin.number.is_empty() {
                let mid = Point2::new((end.x + toward.x) / 2.0, (end.y + toward.y) / 2.0);
                let (nx, ny, anchor) = if ux.abs() >= uy.abs() {
                    (mid.x, mid.y - 0.34, "middle")
                } else {
                    (mid.x + 0.35, mid.y, "start")
                };
                s.push_str(&format!(
                    "<text x=\"{:.3}\" y=\"{:.3}\" font-family=\"monospace\" font-size=\"1.15\" fill=\"#2b2f36\" text-anchor=\"{}\" dominant-baseline=\"middle\" paint-order=\"stroke\" stroke=\"#fafafa\" stroke-width=\"0.45\" stroke-linejoin=\"round\">{}</text>\n",
                    nx,
                    ny,
                    anchor,
                    xml_escape(&pin.number)
                ));
            }
            if !pin.name.is_empty() && pin.name != "~" && pin.name != pin.number {
                let inside = Point2::new(toward.x + ux * 0.55, toward.y + uy * 0.55);
                let (tx, ty, anchor) = if ux.abs() >= uy.abs() {
                    (
                        inside.x + if ux >= 0.0 { 0.12 } else { -0.12 },
                        inside.y,
                        if ux >= 0.0 { "start" } else { "end" },
                    )
                } else {
                    (
                        inside.x,
                        inside.y + if uy >= 0.0 { 0.18 } else { -0.18 },
                        "middle",
                    )
                };
                s.push_str(&format!(
                    "<text x=\"{:.3}\" y=\"{:.3}\" font-family=\"monospace\" font-size=\"1.05\" fill=\"#465160\" text-anchor=\"{}\" dominant-baseline=\"middle\" paint-order=\"stroke\" stroke=\"#fff6e8\" stroke-width=\"0.4\" stroke-linejoin=\"round\">{}</text>\n",
                    tx,
                    ty,
                    anchor,
                    xml_escape(&pin.name)
                ));
            }
        }
        s.push_str(&format!(
            "<text x=\"{:.3}\" y=\"{:.3}\" font-family=\"monospace\" font-size=\"1.8\" font-weight=\"bold\" fill=\"#111\" text-anchor=\"middle\" paint-order=\"stroke\" stroke=\"#fafafa\" stroke-width=\"0.55\" stroke-linejoin=\"round\">{}</text>\n",
            sym.x,
            sym.y - br[3].abs() - 1.0,
            xml_escape(&sym.reference)
        ));
        s.push_str(&format!(
            "<text x=\"{:.3}\" y=\"{:.3}\" font-family=\"monospace\" font-size=\"1.35\" fill=\"#26303b\" text-anchor=\"middle\" paint-order=\"stroke\" stroke=\"#fff6e8\" stroke-width=\"0.45\" stroke-linejoin=\"round\">{}</text>\n",
            sym.x,
            sym.y + 0.4,
            xml_escape(&sym.value)
        ));
    }
    // Labels
    for l in &project.schematic.labels {
        let (color, marker) = match l.kind {
            LabelKind::Power => ("#b00020", "P"),
            LabelKind::Global => ("#7a3db8", "G"),
            LabelKind::Local => ("#1f4bd8", "L"),
        };
        let text = format!("[{}] {}", marker, l.name);
        let font_size = 1.3;
        let w = text.chars().count() as f64 * font_size * 0.62 + 0.55;
        let h = font_size + 0.55;
        let bx = l.x + 0.55;
        let by = l.y - h + 0.25;
        s.push_str(&format!(
            "<circle cx=\"{:.3}\" cy=\"{:.3}\" r=\"0.38\" fill=\"{}\"/>\n",
            l.x, l.y, color
        ));
        s.push_str(&format!(
            "<rect x=\"{:.3}\" y=\"{:.3}\" width=\"{:.3}\" height=\"{:.3}\" rx=\"0.32\" fill=\"#ffffff\" fill-opacity=\"0.9\" stroke=\"{}\" stroke-width=\"0.12\"/>\n",
            bx, by, w, h, color
        ));
        s.push_str(&format!(
            "<text x=\"{:.3}\" y=\"{:.3}\" font-family=\"monospace\" font-size=\"{:.2}\" fill=\"{}\" dominant-baseline=\"middle\">{}</text>\n",
            bx + 0.28,
            by + h / 2.0,
            font_size,
            color,
            xml_escape(&text)
        ));
    }
    for t in &project.schematic.texts {
        s.push_str(&format!(
            "<text x=\"{:.3}\" y=\"{:.3}\" font-family=\"monospace\" font-size=\"1.3\" fill=\"#2b2f36\">{}</text>\n",
            t.x,
            t.y,
            xml_escape(&t.text)
        ));
    }
    s.push_str("</g>\n</svg>\n");
    s
}

/// Convenience for GUI/API state.
pub fn symbol_bbox_world(sym: &SchSymbol, part: &PartDef) -> [f64; 4] {
    let br = part.symbol.body_rect;
    let pts = [
        (br[0], br[1]),
        (br[2], br[1]),
        (br[2], br[3]),
        (br[0], br[3]),
    ];
    let mut b = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    for (x, y) in pts {
        let w = seda_core::symbol_local_to_sheet(x, y, sym.rotation)
            .add(Point2::new(sym.x, sym.y));
        b[0] = b[0].min(w.x);
        b[1] = b[1].min(w.y);
        b[2] = b[2].max(w.x);
        b[3] = b[3].max(w.y);
    }
    b
}

/// Helper for side display/import.
pub fn side_from_str(s: &str) -> Side {
    if s.eq_ignore_ascii_case("bottom") || s.eq_ignore_ascii_case("back") {
        Side::Bottom
    } else {
        Side::Top
    }
}
