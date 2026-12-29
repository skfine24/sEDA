//! KiCad `.kicad_pcb` (+ sibling `.kicad_pro`) importer.
//!
//! Converts a KiCad board into a board-only sEDA project: footprints (pads, courtyards,
//! reference/value, 3D model path), tracks (including arcs approximated as polylines),
//! vias, zones/keepouts (outlines only; copper pours are refilled by KiCad), board-edge
//! outline/cutouts and silkscreen text. Pad nets are stored directly on the pads because
//! there is no schematic import yet. Netclasses, wildcard netclass patterns and design
//! rules are read from the sibling `.kicad_pro` when present.
//!
//! Unsupported constructs (custom-pad exact primitives, footprint graphics/silkscreen,
//! non-edge graphic lines, oval drills) are reported in `report.warnings`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use seda_core::{
    default_copper_layers, now_unix, BoardDoc, BoardFootprint, BoardPad, BoardText, CopperLayer,
    DesignRules, NetClass, PadShape, Point2, Project, Side, Track, Via, ViaKind, Zone,
};
use seda_core::{polygon_area, polygon_bbox};

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct KicadImportReport {
    pub pcb_path: String,
    #[serde(default)]
    pub pro_path: Option<String>,
    pub copper_layers: usize,
    pub footprints: usize,
    pub pads: usize,
    pub tracks: usize,
    pub vias: usize,
    pub zones: usize,
    pub texts: usize,
    pub nets: usize,
    pub outline_points: usize,
    pub cutouts: usize,
    #[serde(default)]
    pub warnings: Vec<String>,
}

pub struct KicadImport {
    pub project: Project,
    pub report: KicadImportReport,
}

// ---------------------------------------------------------------------------
// Minimal S-expression reader
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum Sx {
    Atom(String),
    Str(String),
    List(Vec<Sx>),
}

impl Sx {
    pub(crate) fn head(&self) -> Option<&str> {
        match self {
            Sx::List(v) => match v.first()? {
                Sx::Atom(s) | Sx::Str(s) => Some(s.as_str()),
                _ => None,
            },
            _ => None,
        }
    }
    pub(crate) fn arg(&self, i: usize) -> Option<&str> {
        match self {
            Sx::List(v) => match v.get(i + 1)? {
                Sx::Atom(s) | Sx::Str(s) => Some(s.as_str()),
                _ => None,
            },
            _ => None,
        }
    }
    pub(crate) fn arg_f64(&self, i: usize) -> Option<f64> {
        self.arg(i).and_then(|s| s.parse::<f64>().ok())
    }
    pub(crate) fn args(&self) -> &[Sx] {
        match self {
            Sx::List(v) if !v.is_empty() => &v[1..],
            _ => &[],
        }
    }
    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            Sx::Atom(s) | Sx::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }
    /// First direct child list with the given head keyword.
    pub(crate) fn child(&self, key: &str) -> Option<&Sx> {
        match self {
            Sx::List(v) => v
                .iter()
                .skip(1)
                .find(|c| matches!(c, Sx::List(_)) && c.head() == Some(key)),
            _ => None,
        }
    }
    pub(crate) fn children<'a>(&'a self, key: &'a str) -> impl Iterator<Item = &'a Sx> + 'a {
        let slice: &[Sx] = match self {
            Sx::List(v) if !v.is_empty() => &v[1..],
            _ => &[],
        };
        slice
            .iter()
            .filter(move |c| matches!(c, Sx::List(_)) && c.head() == Some(key))
    }
    pub(crate) fn list_items(&self) -> &[Sx] {
        match self {
            Sx::List(v) => v,
            _ => &[],
        }
    }
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            bytes: text.as_bytes(),
            pos: 0,
        }
    }
    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() {
            let c = self.bytes[self.pos];
            if c.is_ascii_whitespace() {
                self.pos += 1;
            } else {
                break;
            }
        }
    }
    fn parse(&mut self) -> Result<Sx, String> {
        self.skip_ws();
        if self.pos >= self.bytes.len() {
            return Err("unexpected end of s-expression".into());
        }
        match self.bytes[self.pos] {
            b'(' => {
                self.pos += 1;
                let mut items = Vec::new();
                loop {
                    self.skip_ws();
                    if self.pos >= self.bytes.len() {
                        return Err("unterminated '(' in s-expression".into());
                    }
                    if self.bytes[self.pos] == b')' {
                        self.pos += 1;
                        return Ok(Sx::List(items));
                    }
                    items.push(self.parse()?);
                }
            }
            b')' => Err(format!("unexpected ')' at byte {}", self.pos)),
            b'"' => {
                self.pos += 1;
                let mut out = String::new();
                while self.pos < self.bytes.len() {
                    let c = self.bytes[self.pos];
                    self.pos += 1;
                    match c {
                        b'"' => return Ok(Sx::Str(out)),
                        b'\\' => {
                            if self.pos >= self.bytes.len() {
                                break;
                            }
                            let e = self.bytes[self.pos];
                            self.pos += 1;
                            match e {
                                b'n' => out.push('\n'),
                                b't' => out.push('\t'),
                                b'r' => out.push('\r'),
                                other => out.push(other as char),
                            }
                        }
                        other => {
                            // Preserve UTF-8: decode one char from the remaining bytes.
                            if other < 0x80 {
                                out.push(other as char);
                            } else {
                                let start = self.pos - 1;
                                let width = utf8_width(other);
                                let end = (start + width).min(self.bytes.len());
                                out.push_str(&String::from_utf8_lossy(&self.bytes[start..end]));
                                self.pos = end;
                            }
                        }
                    }
                }
                Err("unterminated string in s-expression".into())
            }
            _ => {
                let start = self.pos;
                while self.pos < self.bytes.len() {
                    let c = self.bytes[self.pos];
                    if c.is_ascii_whitespace() || c == b'(' || c == b')' || c == b'"' {
                        break;
                    }
                    self.pos += 1;
                }
                Ok(Sx::Atom(
                    String::from_utf8_lossy(&self.bytes[start..self.pos]).to_string(),
                ))
            }
        }
    }
}

fn utf8_width(b: u8) -> usize {
    if b >= 0xF0 {
        4
    } else if b >= 0xE0 {
        3
    } else if b >= 0xC0 {
        2
    } else {
        1
    }
}

pub(crate) fn parse_sexpr(text: &str) -> Result<Sx, String> {
    let mut p = Parser::new(text);
    let sx = p.parse()?;
    p.skip_ws();
    if p.pos != p.bytes.len() {
        return Err(format!(
            "trailing data after s-expression at byte {}",
            p.pos
        ));
    }
    Ok(sx)
}

// ---------------------------------------------------------------------------
// Geometry helpers
// ---------------------------------------------------------------------------

pub(crate) fn pt(node: &Sx, key: &str) -> Option<Point2> {
    let n = node.child(key)?;
    Some(Point2::new(n.arg_f64(0)?, n.arg_f64(1)?))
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

/// Append points along a KiCad `(arc (start) (mid) (end))` (or legacy angle arc).
fn arc_polyline(start: Point2, mid: Option<Point2>, end: Point2, angle_deg: Option<f64>) -> Vec<Point2> {
    if let Some(m) = mid {
        // Circumcenter of start, mid, end.
        let ax = start.x;
        let ay = start.y;
        let bx = m.x;
        let by = m.y;
        let cx = end.x;
        let cy = end.y;
        let d = 2.0 * (ax * (by - cy) + bx * (cy - ay) + cx * (ay - by));
        if d.abs() < 1e-12 {
            return vec![start, end];
        }
        let ux = ((ax * ax + ay * ay) * (by - cy)
            + (bx * bx + by * by) * (cy - ay)
            + (cx * cx + cy * cy) * (ay - by))
            / d;
        let uy = ((ax * ax + ay * ay) * (cx - bx)
            + (bx * bx + by * by) * (ax - cx)
            + (cx * cx + cy * cy) * (bx - ax))
            / d;
        let r = ((ax - ux).powi(2) + (ay - uy).powi(2)).sqrt();
        let a0 = (ay - uy).atan2(ax - ux);
        let a1 = (by - uy).atan2(bx - ux);
        let a2 = (cy - uy).atan2(cx - ux);
        let two_pi = std::f64::consts::TAU;
        let norm = |mut a: f64, from: f64| {
            while a < from {
                a += two_pi;
            }
            while a >= from + two_pi {
                a -= two_pi;
            }
            a
        };
        let mid_from_start = norm(a1 - a0, 0.0);
        let mut end_from_start = norm(a2 - a0, 0.0);
        if mid_from_start > end_from_start {
            // Arc runs the other way (through mid is clockwise).
            end_from_start = -(two_pi - end_from_start);
        }
        let steps = ((end_from_start.abs() / (two_pi / 24.0)).ceil() as usize).clamp(4, 32);
        let mut pts = Vec::with_capacity(steps + 1);
        for i in 0..=steps {
            let a = a0 + end_from_start * (i as f64 / steps as f64);
            pts.push(Point2::new(ux + r * a.cos(), uy + r * a.sin()));
        }
        pts[0] = start;
        pts[steps] = end;
        return pts;
    }
    if let Some(ang) = angle_deg {
        // Legacy: arc starts at `start`, center is `start` rotated? KiCad legacy arcs use
        // (start=center?) semantics; without mid it is ambiguous. Approximate as chord.
        let _ = ang;
    }
    vec![start, end]
}

pub(crate) fn pts_of(node: &Sx) -> Vec<Point2> {
    let mut out = Vec::new();
    if let Some(pts) = node.child("pts") {
        for c in pts.list_items() {
            if c.head() == Some("xy") {
                if let (Some(x), Some(y)) = (c.arg_f64(0), c.arg_f64(1)) {
                    out.push(Point2::new(x, y));
                }
            }
        }
    }
    out
}

fn chain_segments(segments: &[(Point2, Point2)]) -> Vec<Vec<Point2>> {
    // Quantize endpoints to 0.001 mm so identical KiCad coordinates chain reliably.
    let key = |p: Point2| ((p.x * 1000.0).round() as i64, (p.y * 1000.0).round() as i64);
    let mut edges: Vec<(Point2, Point2, bool)> = segments
        .iter()
        .filter(|(a, b)| (a.x - b.x).abs() > 1e-9 || (a.y - b.y).abs() > 1e-9)
        .map(|(a, b)| (*a, *b, false))
        .collect();
    let mut loops = Vec::new();
    for start_idx in 0..edges.len() {
        if edges[start_idx].2 {
            continue;
        }
        let mut poly = vec![edges[start_idx].0];
        let mut current = edges[start_idx].0;
        edges[start_idx].2 = true;
        let mut cursor = edges[start_idx].1;
        poly.push(cursor);
        let mut guard = 0;
        loop {
            guard += 1;
            if guard > edges.len() + 2 {
                break;
            }
            if key(cursor) == key(poly[0]) {
                break;
            }
            let Some(next) = edges
                .iter()
                .position(|(a, b, used)| !*used && (key(*a) == key(cursor) || key(*b) == key(cursor)))
            else {
                break;
            };
            edges[next].2 = true;
            let (a, b, _) = edges[next];
            let next_pt = if key(a) == key(cursor) { b } else { a };
            cursor = next_pt;
            poly.push(cursor);
        }
        let _ = &mut current;
        if poly.len() >= 4 && key(*poly.last().unwrap()) == key(poly[0]) {
            poly.pop();
        }
        if poly.len() >= 3 {
            loops.push(poly);
        }
    }
    loops
}

// ---------------------------------------------------------------------------
// Board import
// ---------------------------------------------------------------------------

fn layer_index(board_layers: &[CopperLayer], name: &str) -> Option<usize> {
    board_layers.iter().find(|l| l.name == name).map(|l| l.stack_index)
}

fn net_name_of(node: &Sx, table: &BTreeMap<usize, String>) -> String {
    let Some(n) = node.child("net") else {
        return String::new();
    };
    let args = n.args();
    match args {
        [] => String::new(),
        [one] => {
            if let Ok(id) = one.as_str().unwrap_or("").parse::<usize>() {
                table.get(&id).cloned().unwrap_or_default()
            } else {
                one.as_str().unwrap_or("").to_string()
            }
        }
        [_, two, ..] => {
            let s = two.as_str().unwrap_or("").trim().to_string();
            s
        }
    }
}

/// Parse a `.kicad_pcb` text into a board-only [`Project`].
pub fn parse_kicad_pcb(text: &str, name: &str) -> Result<(Project, KicadImportReport), String> {
    let root = parse_sexpr(text)?;
    if root.head() != Some("kicad_pcb") {
        return Err("not a KiCad PCB file (root must be `kicad_pcb`)".into());
    }
    let mut warnings: Vec<String> = Vec::new();
    let mut project = Project::new(name);
    project.revision = "imported".into();

    // Copper layers from `(layers ...)` in stack order.
    let mut copper_names: Vec<String> = Vec::new();
    if let Some(layers) = root.child("layers") {
        for entry in layers.list_items() {
            if entry.head() == Some("layers") {
                continue;
            }
            let items = entry.list_items();
            if items.len() < 3 {
                continue;
            }
            // (id "Name" type ...)
            let lname = match items.get(1) {
                Some(Sx::Str(s)) | Some(Sx::Atom(s)) => s.clone(),
                _ => continue,
            };
            let ltype = items.get(2).and_then(|s| s.as_str()).unwrap_or("");
            if lname.ends_with(".Cu")
                && lname != "*.Cu"
                && matches!(ltype, "signal" | "power" | "mixed" | "jumper")
            {
                copper_names.push(lname);
            }
        }
    }
    let count = copper_names.len();
    if count < 2 || count > 16 {
        return Err(format!(
            "unsupported copper layer count {count} in KiCad board (expected 2..16)"
        ));
    }
    // Put F.Cu first and B.Cu last if KiCad ordered them by layer id.
    let mut ordered: Vec<String> = Vec::with_capacity(count);
    if let Some(f) = copper_names.iter().find(|n| n.as_str() == "F.Cu") {
        ordered.push(f.clone());
    }
    for n in &copper_names {
        if n != "F.Cu" && n != "B.Cu" {
            ordered.push(n.clone());
        }
    }
    if let Some(b) = copper_names.iter().find(|n| n.as_str() == "B.Cu") {
        ordered.push(b.clone());
    }
    let mut copper_layers = default_copper_layers(ordered.len());
    for (i, l) in copper_layers.iter_mut().enumerate() {
        l.name = ordered[i].clone();
        l.stack_index = i;
    }
    // Stackup thicknesses and dielectric gaps.
    let mut dielectrics: Vec<seda_core::DielectricLayer> = Vec::new();
    if let Some(setup) = root.child("setup") {
        if let Some(stackup) = setup.child("stackup") {
            let mut current_copper: Option<usize> = None;
            for l in stackup.children("layer") {
                if let Some(lname) = l.arg(0) {
                    if let Some(cl) = copper_layers.iter_mut().find(|c| c.name == lname) {
                        if let Some(th) = l.child("thickness").and_then(|t| t.arg_f64(0)) {
                            cl.thickness_mm = th;
                        }
                        current_copper = Some(cl.stack_index);
                        continue;
                    }
                    if lname.starts_with("dielectric") {
                        if let Some(upper) = current_copper {
                            let th = l
                                .child("thickness")
                                .and_then(|t| t.arg_f64(0))
                                .unwrap_or(0.2);
                            let er = l
                                .child("epsilon_r")
                                .and_then(|t| t.arg_f64(0))
                                .unwrap_or(4.5);
                            let material = l
                                .child("material")
                                .and_then(|m| m.arg(0))
                                .unwrap_or("FR4")
                                .to_string();
                            if let Some(last) = dielectrics.last_mut() {
                                if last.after_layer == upper {
                                    let total = last.thickness_mm + th;
                                    if total > 0.0 {
                                        last.epsilon_r =
                                            (last.epsilon_r * last.thickness_mm + er * th) / total;
                                    }
                                    last.thickness_mm = total;
                                    if last.material.is_empty() {
                                        last.material = material;
                                    }
                                    continue;
                                }
                            }
                            dielectrics.push(seda_core::DielectricLayer {
                                after_layer: upper,
                                thickness_mm: th,
                                epsilon_r: er,
                                material,
                            });
                        }
                    }
                }
            }
        }
    }
    let thickness_mm = root
        .child("general")
        .and_then(|g| g.child("thickness"))
        .and_then(|t| t.arg_f64(0))
        .unwrap_or(1.6);

    // Optional net table (`(net 1 "GND")`); KiCad 10 stores net names inline instead.
    let mut net_table: BTreeMap<usize, String> = BTreeMap::new();
    for n in root.children("net") {
        if let (Some(id), Some(name)) = (n.arg_f64(0), n.arg(1)) {
            net_table.insert(id as usize, name.to_string());
        }
    }

    // Board edge graphics -> outline/cutouts.
    let mut edge_segments: Vec<(Point2, Point2)> = Vec::new();
    let mut edge_polys: Vec<Vec<Point2>> = Vec::new();
    let mut skipped_graphics = 0usize;
    for child in root.list_items().iter().skip(1) {
        let Some(head) = child.head() else { continue };
        let layer = child.arg(1).or_else(|| child.child("layer").and_then(|l| l.arg(0)));
        let layer = layer.unwrap_or("");
        // Top-level layer is a direct child list `(layer "Edge.Cuts")`.
        let layer = child
            .child("layer")
            .and_then(|l| l.arg(0))
            .unwrap_or(layer);
        let is_edge = layer == "Edge.Cuts";
        match head {
            "gr_line" => {
                if let (Some(a), Some(b)) = (pt(child, "start"), pt(child, "end")) {
                    if is_edge {
                        edge_segments.push((a, b));
                    } else {
                        skipped_graphics += 1;
                    }
                }
            }
            "gr_rect" => {
                if let (Some(a), Some(b)) = (pt(child, "start"), pt(child, "end")) {
                    if is_edge {
                        edge_segments.push((a, Point2::new(b.x, a.y)));
                        edge_segments.push((Point2::new(b.x, a.y), b));
                        edge_segments.push((b, Point2::new(a.x, b.y)));
                        edge_segments.push((Point2::new(a.x, b.y), a));
                    } else {
                        skipped_graphics += 1;
                    }
                }
            }
            "gr_poly" => {
                let pts = pts_of(child);
                if is_edge && pts.len() >= 3 {
                    edge_polys.push(pts);
                } else if !is_edge {
                    skipped_graphics += 1;
                }
            }
            "gr_arc" => {
                if let (Some(a), Some(b)) = (pt(child, "start"), pt(child, "end")) {
                    let mid = pt(child, "mid");
                    let ang = child.child("angle").and_then(|n| n.arg_f64(0));
                    let poly = arc_polyline(a, mid, b, ang);
                    if is_edge {
                        for w in poly.windows(2) {
                            edge_segments.push((w[0], w[1]));
                        }
                    } else {
                        skipped_graphics += 1;
                    }
                }
            }
            "gr_circle" => {
                if is_edge {
                    warnings.push("gr_circle on Edge.Cuts is not supported as an outline cutout".into());
                } else {
                    skipped_graphics += 1;
                }
            }
            "gr_text" => {}
            _ => {}
        }
    }
    let mut loops = chain_segments(&edge_segments);
    loops.extend(edge_polys);
    loops.sort_by(|a, b| {
        polygon_area(b)
            .abs()
            .partial_cmp(&polygon_area(a).abs())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut board = BoardDoc {
        thickness_mm,
        dielectrics,
        copper_layers,
        ..BoardDoc::default()
    };
    if let Some(first) = loops.first() {
        board.outline = first.clone();
        board.cutouts = loops[1..].to_vec();
    } else {
        warnings.push("no closed Edge.Cuts outline found in KiCad board".into());
    }
    let count_layers = board.copper_layers.len();

    // Footprints.
    let mut pad_count = 0usize;
    let mut custom_pad_count = 0usize;
    let mut skipped_aperture_pads = 0usize;
    let mut skipped_fp_graphics = 0usize;
    let mut used_refs: BTreeSet<String> = BTreeSet::new();
    for fp_node in root
        .list_items()
        .iter()
        .skip(1)
        .filter(|c| matches!(c.head(), Some("footprint") | Some("module")))
    {
        let lib_id = fp_node.arg(0).unwrap_or("").to_string();
        let fp_layer = fp_node
            .child("layer")
            .and_then(|l| l.arg(0))
            .unwrap_or("F.Cu")
            .to_string();
        let side = if fp_layer == "B.Cu" { Side::Bottom } else { Side::Top };
        let (fx, fy, frot) = match fp_node.child("at") {
            Some(at) => (
                at.arg_f64(0).unwrap_or(0.0),
                at.arg_f64(1).unwrap_or(0.0),
                at.arg_f64(2).unwrap_or(0.0),
            ),
            None => (0.0, 0.0, 0.0),
        };
        let locked = fp_node
            .child("locked")
            .map(|l| l.arg(0).map(|a| a != "no").unwrap_or(true))
            .unwrap_or(false);
        let mut reference = String::new();
        let mut value = String::new();
        let mut mpn = String::new();
        let mut silk_ref = true;
        for prop in fp_node.children("property") {
            let key = prop.arg(0).unwrap_or("");
            let val = prop.arg(1).unwrap_or("").to_string();
            match key {
                "Reference" => {
                    reference = val;
                    let hidden = prop
                        .child("hide")
                        .map(|h| h.arg(0).map(|a| a == "yes").unwrap_or(true))
                        .unwrap_or(false);
                    let on_silk = prop
                        .child("layer")
                        .and_then(|l| l.arg(0))
                        .map(|l| l.contains("Silk"))
                        .unwrap_or(false);
                    silk_ref = !hidden && on_silk;
                }
                "Value" => value = val,
                "MPN" | "Manufacturer_Part_Number" | "Manufacturer Part Number" => mpn = val,
                _ => {}
            }
        }
        for ft in fp_node.children("fp_text") {
            match ft.arg(0) {
                Some("reference") if reference.is_empty() => {
                    reference = ft.arg(1).unwrap_or("").to_string()
                }
                Some("value") if value.is_empty() => value = ft.arg(1).unwrap_or("").to_string(),
                _ => {}
            }
        }
        if reference.is_empty() {
            reference = format!("REF{}", used_refs.len() + 1);
            warnings.push(format!("footprint '{lib_id}' missing reference; renamed to {reference}"));
        }
        if !used_refs.insert(reference.clone()) {
            let mut n = 2;
            while used_refs.contains(&format!("{reference}_{n}")) {
                n += 1;
            }
            let new_ref = format!("{reference}_{n}");
            warnings.push(format!("duplicate footprint reference {reference}; renamed to {new_ref}"));
            used_refs.insert(new_ref.clone());
            reference = new_ref;
        }
        let mut model_path: Option<String> = None;
        let mut model_scale: Option<f64> = None;
        if let Some(m) = fp_node.child("model") {
            if let Some(p) = m.arg(0) {
                if !p.is_empty() {
                    model_path = Some(p.to_string());
                }
            }
            if let Some(scale) = m.child("scale").and_then(|s| s.child("xyz")) {
                if let (Some(x), Some(y), Some(z)) = (scale.arg_f64(0), scale.arg_f64(1), scale.arg_f64(2)) {
                    if (x - 1.0).abs() > 1e-9 || (y - 1.0).abs() > 1e-9 || (z - 1.0).abs() > 1e-9 {
                        model_scale = Some(x);
                    }
                }
            }
        }
        // Courtyard: bounding box of CrtYd graphics in local coordinates.
        let mut cy_bb: Option<[f64; 4]> = None;
        let add_cy = |bb: &mut Option<[f64; 4]>, x: f64, y: f64| match bb {
            Some(b) => {
                b[0] = b[0].min(x);
                b[1] = b[1].min(y);
                b[2] = b[2].max(x);
                b[3] = b[3].max(y);
            }
            None => *bb = Some([x, y, x, y]),
        };
        for g in fp_node.list_items().iter().skip(1) {
            let Some(head) = g.head() else { continue };
            if !matches!(head, "fp_line" | "fp_rect" | "fp_poly" | "fp_circle" | "fp_arc") {
                continue;
            }
            let glayer = g.child("layer").and_then(|l| l.arg(0)).unwrap_or("");
            if glayer == "F.CrtYd" || glayer == "B.CrtYd" {
                match head {
                    "fp_line" => {
                        if let (Some(a), Some(b)) = (pt(g, "start"), pt(g, "end")) {
                            add_cy(&mut cy_bb, a.x, a.y);
                            add_cy(&mut cy_bb, b.x, b.y);
                        }
                    }
                    "fp_rect" => {
                        if let (Some(a), Some(b)) = (pt(g, "start"), pt(g, "end")) {
                            add_cy(&mut cy_bb, a.x, a.y);
                            add_cy(&mut cy_bb, b.x, b.y);
                        }
                    }
                    "fp_poly" => {
                        for p in pts_of(g) {
                            add_cy(&mut cy_bb, p.x, p.y);
                        }
                    }
                    "fp_circle" => {
                        if let (Some(c), Some(e)) = (pt(g, "center"), pt(g, "end")) {
                            let r = ((e.x - c.x).powi(2) + (e.y - c.y).powi(2)).sqrt();
                            add_cy(&mut cy_bb, c.x - r, c.y - r);
                            add_cy(&mut cy_bb, c.x + r, c.y + r);
                        }
                    }
                    "fp_arc" => {
                        if let (Some(a), Some(b)) = (pt(g, "start"), pt(g, "end")) {
                            add_cy(&mut cy_bb, a.x, a.y);
                            add_cy(&mut cy_bb, b.x, b.y);
                        }
                    }
                    _ => {}
                }
            } else {
                skipped_fp_graphics += 1;
            }
        }

        // Pads.
        let mut pads: Vec<BoardPad> = Vec::new();
        for pad_node in fp_node.children("pad") {
            let number = pad_node.arg(0).unwrap_or("").to_string();
            let kind = pad_node.arg(1).unwrap_or("smd");
            let shape_name = pad_node.arg(2).unwrap_or("rect");
            let (px, py, pangle, psize) = match pad_node.child("at") {
                Some(at) => (
                    at.arg_f64(0).unwrap_or(0.0),
                    at.arg_f64(1).unwrap_or(0.0),
                    at.arg_f64(2).unwrap_or(0.0),
                    pad_node.child("size"),
                ),
                None => continue,
            };
            let (mut w, mut h) = match psize {
                Some(s) => (s.arg_f64(0).unwrap_or(0.0), s.arg_f64(1).unwrap_or(0.0)),
                None => continue,
            };
            let smd = kind == "smd" || kind == "connect";
            let plated = kind == "thru_hole" || kind == "smd" || kind == "connect";
            let mut drill_mm = 0.0;
            if let Some(d) = pad_node.child("drill") {
                let dargs: Vec<&str> = d.args().iter().filter_map(|a| a.as_str()).collect();
                if dargs.first() == Some(&"oval") {
                    drill_mm = dargs
                        .get(1)
                        .and_then(|s| s.parse::<f64>().ok())
                        .unwrap_or(0.0);
                    warnings.push(format!(
                        "{reference}.{number}: oval drill imported as round {drill_mm} mm"
                    ));
                } else if let Some(v) = d.arg_f64(0) {
                    drill_mm = v;
                }
            }
            // Copper layers for this pad. Pads whose `(layers ...)` list has no copper
            // (stencil/mask apertures, e.g. paste-only pads on QFN thermal pads) are skipped.
            let mut layers: Vec<usize> = Vec::new();
            let mut layer_tokens: Vec<String> = Vec::new();
            if let Some(ln) = pad_node.child("layers") {
                for l in ln.args() {
                    if let Some(name) = l.as_str() {
                        layer_tokens.push(name.to_string());
                    }
                }
            }
            if kind == "np_thru_hole" {
                layers.clear();
            } else if smd {
                for tok in &layer_tokens {
                    match tok.as_str() {
                        "F.Cu" => layers.push(0),
                        "B.Cu" => layers.push(count_layers - 1),
                        "*.Cu" => layers.extend(0..count_layers),
                        other => {
                            if let Some(idx) = layer_index(&board.copper_layers, other) {
                                layers.push(idx);
                            }
                        }
                    }
                }
                if layers.is_empty() {
                    skipped_aperture_pads += 1;
                    continue;
                }
            } else {
                layers.extend(0..count_layers);
            }
            layers.sort_unstable();
            layers.dedup();
            let mut shape = match shape_name {
                "circle" => PadShape::Circle,
                "oval" => PadShape::Oval,
                "roundrect" => PadShape::RoundRect,
                "custom" => PadShape::Rect,
                _ => PadShape::Rect,
            };
            let mut pad_x = px;
            let mut pad_y = py;
            if shape_name == "custom" {
                custom_pad_count += 1;
                // Approximate the custom pad by the bounding box of anchor + primitives.
                let mut bb: Option<[f64; 4]> = Some([-w / 2.0, -h / 2.0, w / 2.0, h / 2.0]);
                let add_bb = |b: &mut Option<[f64; 4]>, x: f64, y: f64| match b {
                    Some(r) => {
                        r[0] = r[0].min(x);
                        r[1] = r[1].min(y);
                        r[2] = r[2].max(x);
                        r[3] = r[3].max(y);
                    }
                    None => *b = Some([x, y, x, y]),
                };
                if let Some(prims) = pad_node.child("primitives") {
                    for prim in prims.list_items().iter().skip(1) {
                        match prim.head() {
                            Some("gr_poly") => {
                                for p in pts_of(prim) {
                                    add_bb(&mut bb, p.x, p.y);
                                }
                            }
                            Some("gr_line") => {
                                if let (Some(a), Some(b)) = (pt(prim, "start"), pt(prim, "end")) {
                                    add_bb(&mut bb, a.x, a.y);
                                    add_bb(&mut bb, b.x, b.y);
                                }
                            }
                            Some("gr_rect") => {
                                if let (Some(a), Some(b)) = (pt(prim, "start"), pt(prim, "end")) {
                                    add_bb(&mut bb, a.x, a.y);
                                    add_bb(&mut bb, b.x, b.y);
                                }
                            }
                            Some("gr_circle") => {
                                if let (Some(c), Some(e)) = (pt(prim, "center"), pt(prim, "end")) {
                                    let r = ((e.x - c.x).powi(2) + (e.y - c.y).powi(2)).sqrt();
                                    add_bb(&mut bb, c.x - r, c.y - r);
                                    add_bb(&mut bb, c.x + r, c.y + r);
                                }
                            }
                            _ => {}
                        }
                    }
                }
                if let Some(b) = bb {
                    w = (b[2] - b[0]).max(w);
                    h = (b[3] - b[1]).max(h);
                    pad_x += (b[0] + b[2]) / 2.0;
                    pad_y += (b[1] + b[3]) / 2.0;
                }
                // Custom pads keep their anchor rotation; shape becomes a plain rectangle.
                shape = PadShape::Rect;
                let _ = shape;
            }
            let net = net_name_of(pad_node, &net_table);
            let roundrect_ratio = if shape == PadShape::RoundRect {
                pad_node
                    .child("roundrect_rratio")
                    .and_then(|r| r.arg_f64(0))
                    .map(|v| v.clamp(0.0, 0.5))
                    .or(Some(0.25))
            } else {
                None
            };
            pads.push(BoardPad {
                number,
                name: String::new(),
                x: pad_x,
                y: pad_y,
                width: w,
                height: h,
                shape,
                smd,
                drill_mm,
                plated,
                layers,
                // KiCad stores the absolute pad angle; sEDA stores pad rotation relative to
                // the footprint (world rotation = footprint rotation + pad rotation).
                rotation: norm_deg(pangle - frot),
                net: if net.is_empty() { None } else { Some(net) },
                roundrect_ratio,
            });
            pad_count += 1;
        }
        let courtyard = match cy_bb {
            Some(b) => vec![
                Point2::new(b[0], b[1]),
                Point2::new(b[2], b[1]),
                Point2::new(b[2], b[3]),
                Point2::new(b[0], b[3]),
            ],
            // No CrtYd graphics in the source footprint: keep the courtyard empty so
            // KiCad courtyard checks behave as before.
            None => Vec::new(),
        };
        board.footprints.push(BoardFootprint {
            id: seda_core::stable_id(&format!("kicad-fp:{reference}")),
            reference,
            value,
            part_id: String::new(),
            footprint_id: lib_id.clone(),
            package: lib_id,
            mpn,
            x: fx,
            y: fy,
            rotation: frot,
            side,
            locked,
            pads,
            courtyard,
            pin_map: BTreeMap::new(),
            height_mm: 0.0,
            model: model_path,
            model_scale,
            silk_ref,
            board_only: true,
        });
    }

    // Tracks (segments + arcs).
    let mut track_idx = 0usize;
    let mut track_count = 0usize;
    for child in root
        .list_items()
        .iter()
        .skip(1)
        .filter(|c| matches!(c.head(), Some("segment") | Some("arc")))
    {
        let head = child.head().unwrap_or("");
        let layer_name = child
            .child("layer")
            .and_then(|l| l.arg(0))
            .unwrap_or("F.Cu");
        let Some(layer) = layer_index(&board.copper_layers, layer_name) else {
            warnings.push(format!("track {track_idx}: unknown layer '{layer_name}' skipped"));
            track_idx += 1;
            continue;
        };
        let width = child.child("width").and_then(|w| w.arg_f64(0)).unwrap_or(0.2);
        let net = net_name_of(child, &net_table);
        let points: Vec<Point2> = if head == "segment" {
            match (pt(child, "start"), pt(child, "end")) {
                (Some(a), Some(b)) => vec![a, b],
                _ => {
                    track_idx += 1;
                    continue;
                }
            }
        } else {
            let (Some(a), Some(b)) = (pt(child, "start"), pt(child, "end")) else {
                track_idx += 1;
                continue;
            };
            let mid = pt(child, "mid");
            let ang = child.child("angle").and_then(|n| n.arg_f64(0));
            arc_polyline(a, mid, b, ang)
        };
        board.tracks.push(Track {
            id: format!("kicad-trk-{}", track_idx),
            net,
            layer,
            width,
            points,
            locked: false,
        });
        track_idx += 1;
        track_count += 1;
    }

    // Vias.
    let mut via_count = 0usize;
    for (i, v) in root
        .list_items()
        .iter()
        .skip(1)
        .filter(|c| c.head() == Some("via"))
        .enumerate()
    {
        let (Some(x), Some(y)) = (
            v.child("at").and_then(|a| a.arg_f64(0)),
            v.child("at").and_then(|a| a.arg_f64(1)),
        ) else {
            continue;
        };
        let diameter = v.child("size").and_then(|s| s.arg_f64(0)).unwrap_or(0.8);
        let drill = v.child("drill").and_then(|s| s.arg_f64(0)).unwrap_or(0.4);
        let net = net_name_of(v, &net_table);
        let mut span: Vec<usize> = Vec::new();
        if let Some(layers) = v.child("layers") {
            let names: Vec<&str> = layers.args().iter().filter_map(|a| a.as_str()).collect();
            let idxs: Vec<usize> = names
                .iter()
                .filter_map(|n| layer_index(&board.copper_layers, n))
                .collect();
            if !(idxs.len() == 2 && idxs[0] == 0 && idxs[1] == count_layers - 1) {
                if let (Some(a), Some(b)) = (idxs.first(), idxs.last()) {
                    span = (*a..=*b).collect();
                }
            }
        }
        let full = span.len() == count_layers
            && span.first() == Some(&0)
            && span.last() == Some(&(count_layers.saturating_sub(1)));
        let inner = !span.is_empty()
            && span.first().copied().unwrap_or(0) > 0
            && span.last().copied().unwrap_or(0) + 1 < count_layers;
        let kind = match v.arg(0) {
            Some("micro") => ViaKind::Micro,
            Some("blind") => {
                if inner {
                    ViaKind::Buried
                } else {
                    ViaKind::Blind
                }
            }
            Some("buried") => ViaKind::Buried,
            _ if !span.is_empty() && !full => {
                if inner {
                    ViaKind::Buried
                } else {
                    ViaKind::Blind
                }
            }
            _ => ViaKind::Through,
        };
        board.vias.push(Via {
            id: format!("kicad-via-{i}"),
            net,
            x,
            y,
            diameter,
            drill,
            layers: span,
            locked: false,
            kind,
        });
        via_count += 1;
    }

    // Zones (outlines only; KiCad fills pours).
    let mut zone_count = 0usize;
    for z in root
        .list_items()
        .iter()
        .skip(1)
        .filter(|c| c.head() == Some("zone"))
    {
        let poly = z.child("polygon").map(pts_of).unwrap_or_default();
        if poly.len() < 3 {
            warnings.push("zone without polygon outline skipped".into());
            continue;
        }
        let mut zlayers: Vec<usize> = Vec::new();
        if let Some(l) = z.child("layer").and_then(|l| l.arg(0)) {
            if let Some(idx) = layer_index(&board.copper_layers, l) {
                zlayers.push(idx);
            }
        }
        if let Some(ls) = z.child("layers") {
            for l in ls.args() {
                if let Some(name) = l.as_str() {
                    if let Some(idx) = layer_index(&board.copper_layers, name) {
                        zlayers.push(idx);
                    }
                }
            }
        }
        zlayers.sort_unstable();
        zlayers.dedup();
        if zlayers.is_empty() {
            warnings.push(format!("zone {} has no copper layer; skipped", z.arg(0).unwrap_or("")));
            continue;
        }
        let keepout = z.child("keepout").is_some();
        let net = net_name_of(z, &net_table);
        let clearance = z
            .child("connect_pads")
            .and_then(|c| c.child("clearance"))
            .and_then(|c| c.arg_f64(0))
            .unwrap_or(0.5);
        board.zones.push(Zone {
            id: format!("kicad-zone-{zone_count}"),
            net: if keepout { String::new() } else { net },
            layers: zlayers,
            keepout,
            clearance_mm: clearance,
            polygon: poly,
        });
        zone_count += 1;
    }

    // Top-level silkscreen text.
    let mut text_count = 0usize;
    for (i, t) in root
        .list_items()
        .iter()
        .skip(1)
        .filter(|c| c.head() == Some("gr_text"))
        .enumerate()
    {
        let Some(text) = t.arg(0) else { continue };
        let (Some(x), Some(y)) = (
            t.child("at").and_then(|a| a.arg_f64(0)),
            t.child("at").and_then(|a| a.arg_f64(1)),
        ) else {
            continue;
        };
        let rotation = t.child("at").and_then(|a| a.arg_f64(2)).unwrap_or(0.0);
        let mut layer = t
            .child("layer")
            .and_then(|l| l.arg(0))
            .unwrap_or("F.SilkS")
            .to_string();
        if layer == "F.Silkscreen" {
            layer = "F.SilkS".into();
        } else if layer == "B.Silkscreen" {
            layer = "B.SilkS".into();
        }
        let font = t
            .child("effects")
            .and_then(|e| e.child("font"));
        let size_mm = font
            .and_then(|f| f.child("size"))
            .and_then(|s| s.arg_f64(0))
            .unwrap_or(1.0);
        let thickness_mm = font
            .and_then(|f| f.child("thickness"))
            .and_then(|s| s.arg_f64(0))
            .unwrap_or(0.15);
        board.texts.push(BoardText {
            id: format!("kicad-text-{i}"),
            text: text.to_string(),
            x,
            y,
            rotation,
            size_mm,
            thickness_mm,
            layer,
        });
        text_count += 1;
    }

    // Net statistics.
    let mut nets: BTreeSet<String> = BTreeSet::new();
    for fp in &board.footprints {
        for p in &fp.pads {
            if let Some(n) = &p.net {
                if !n.is_empty() {
                    nets.insert(n.clone());
                }
            }
        }
    }
    for t in &board.tracks {
        if !t.net.is_empty() {
            nets.insert(t.net.clone());
        }
    }
    for v in &board.vias {
        if !v.net.is_empty() {
            nets.insert(v.net.clone());
        }
    }
    for z in &board.zones {
        if !z.net.is_empty() {
            nets.insert(z.net.clone());
        }
    }

    if skipped_aperture_pads > 0 {
        warnings.push(format!(
            "{skipped_aperture_pads} paste/mask-only pad aperture(s) (no copper layers) skipped"
        ));
    }
    if custom_pad_count > 0 {
        warnings.push(format!(
            "{custom_pad_count} custom pad(s) approximated as rectangular bounding boxes"
        ));
    }
    if skipped_graphics > 0 {
        warnings.push(format!(
            "{skipped_graphics} non-edge board graphic(s) (gr_line/gr_poly/gr_arc/gr_circle) are not imported"
        ));
    }
    if skipped_fp_graphics > 0 {
        warnings.push(format!(
            "{skipped_fp_graphics} footprint graphic primitive(s) (silk/fab/courtyard shapes) are not imported; courtyards use their bounding boxes"
        ));
    }
    if zone_count > 0 {
        warnings.push(format!(
            "{zone_count} zone outline(s) imported unfilled; refill zones in KiCad after export"
        ));
    }

    project.board = board;
    project.notes.push(format!(
        "Imported board-only project from KiCad PCB on {} (no schematic import yet; pads carry explicit nets).",
        now_unix()
    ));

    let report = KicadImportReport {
        pcb_path: String::new(),
        pro_path: None,
        copper_layers: count_layers,
        footprints: project.board.footprints.len(),
        pads: pad_count,
        tracks: track_count,
        vias: via_count,
        zones: zone_count,
        texts: text_count,
        nets: nets.len(),
        outline_points: project.board.outline.len(),
        cutouts: project.board.cutouts.len(),
        warnings,
    };
    Ok((project, report))
}

// ---------------------------------------------------------------------------
// Project rules (.kicad_pro) import
// ---------------------------------------------------------------------------

/// Import netclasses, netclass patterns/assignments and design rules from KiCad `.kicad_pro`.
pub fn apply_kicad_pro(project: &mut Project, pro_text: &str, report: &mut KicadImportReport) {
    let value: serde_json::Value = match serde_json::from_str(pro_text) {
        Ok(v) => v,
        Err(e) => {
            report
                .warnings
                .push(format!("sibling .kicad_pro is not valid JSON ({e}); keeping default rules"));
            return;
        }
    };
    // Design rules.
    if let Some(rules) = value
        .get("board")
        .and_then(|b| b.get("design_settings"))
        .and_then(|d| d.get("rules"))
    {
        let mut r = DesignRules::default();
        let num = |key: &str| rules.get(key).and_then(|v| v.as_f64());
        if let Some(v) = num("min_track_width") {
            r.min_track_width = v;
        }
        if let Some(v) = num("min_clearance") {
            r.min_clearance = v;
        }
        if let Some(v) = num("min_via_diameter") {
            r.min_via_diameter = v;
        }
        if let Some(v) = num("min_through_hole_diameter") {
            r.min_via_drill = v;
        }
        if let Some(v) = num("min_hole_clearance") {
            r.hole_clearance = v;
        }
        if let Some(v) = num("min_copper_edge_clearance") {
            r.copper_edge_clearance = v;
        }
        if let Some(v) = num("min_via_annular_width") {
            r.min_annular_ring = v;
        }
        if let Some(v) = num("min_text_height") {
            r.min_text_height = v;
        }
        if let Some(v) = num("min_text_thickness") {
            r.min_text_thickness = v;
        }
        if let Some(v) = num("solder_mask_min_width") {
            r.solder_mask_web_mm = v;
        }
        // KiCad has separate hole-to-hole and hole-to-copper clearances; sEDA's
        // `hole_clearance` drives both, so keep the stricter value when importing.
        if let Some(v) = num("min_hole_to_hole") {
            r.hole_clearance = r.hole_clearance.max(v);
        }
        project.design_rules = r;
    }
    // Netclasses.
    let Some(ns) = value.get("net_settings") else {
        return;
    };
    let mut classes: Vec<NetClass> = Vec::new();
    if let Some(arr) = ns.get("classes").and_then(|c| c.as_array()) {
        for c in arr {
            let Some(name) = c.get("name").and_then(|n| n.as_str()) else {
                continue;
            };
            let mut nc = NetClass {
                name: name.to_string(),
                ..NetClass::default()
            };
            if let Some(v) = c.get("track_width").and_then(|v| v.as_f64()) {
                nc.width = v;
            }
            if let Some(v) = c.get("clearance").and_then(|v| v.as_f64()) {
                nc.clearance = v;
            }
            if let Some(v) = c.get("via_diameter").and_then(|v| v.as_f64()) {
                nc.via_diameter = v;
            }
            if let Some(v) = c.get("via_drill").and_then(|v| v.as_f64()) {
                nc.via_drill = v;
            }
            // Legacy KiCad 6/7 style per-class net lists.
            if let Some(nets) = c.get("nets").and_then(|n| n.as_array()) {
                for n in nets {
                    if let Some(s) = n.as_str() {
                        if !s.is_empty() {
                            nc.nets.push(s.to_string());
                        }
                    }
                }
            }
            classes.push(nc);
        }
    }
    // Explicit assignments: map net -> class name.
    if let Some(assign) = ns.get("netclass_assignments").and_then(|a| a.as_object()) {
        for (net, class_val) in assign {
            let Some(class_name) = class_val.as_str() else {
                continue;
            };
            if let Some(c) = classes.iter_mut().find(|c| c.name == class_name) {
                if !c.nets.contains(net) {
                    c.nets.push(net.clone());
                }
            } else {
                let mut c = NetClass {
                    name: class_name.to_string(),
                    ..NetClass::default()
                };
                c.nets.push(net.clone());
                classes.push(c);
            }
        }
    }
    // Wildcard patterns.
    if let Some(arr) = ns.get("netclass_patterns").and_then(|p| p.as_array()) {
        for p in arr {
            let (Some(class_name), Some(pattern)) = (
                p.get("netclass").and_then(|v| v.as_str()),
                p.get("pattern").and_then(|v| v.as_str()),
            ) else {
                continue;
            };
            if pattern.is_empty() {
                continue;
            }
            if let Some(c) = classes.iter_mut().find(|c| c.name == class_name) {
                if !c.patterns.contains(&pattern.to_string()) {
                    c.patterns.push(pattern.to_string());
                }
            } else {
                let mut c = NetClass {
                    name: class_name.to_string(),
                    ..NetClass::default()
                };
                c.patterns.push(pattern.to_string());
                classes.push(c);
            }
        }
    }
    if classes.is_empty() {
        return;
    }
    if !classes.iter().any(|c| c.name == "Default") {
        classes.insert(0, NetClass::default());
    }
    project.netclasses = classes;
}

/// Import a KiCad `.kicad_pcb` file (and optional sibling `.kicad_pro`).
pub fn import_kicad_pcb(
    pcb_path: &Path,
    pro_path: Option<&Path>,
    name: &str,
) -> Result<KicadImport, String> {
    if !pcb_path.is_file() {
        return Err(format!("KiCad PCB file not found: {}", pcb_path.display()));
    }
    let text = seda_core::read_text_bom(pcb_path)?;
    let (mut project, mut report) = parse_kicad_pcb(&text, name)?;
    report.pcb_path = pcb_path.to_string_lossy().to_string();
    if let Some(pro) = pro_path {
        if pro.is_file() {
            let pro_text = seda_core::read_text_bom(pro)?;
            apply_kicad_pro(&mut project, &pro_text, &mut report);
            report.pro_path = Some(pro.to_string_lossy().to_string());
        }
    }
    Ok(KicadImport { project, report })
}

/// Find the sibling `.kicad_pro` for a `.kicad_pcb` path, if it exists.
pub fn sibling_pro_path(pcb_path: &Path) -> Option<std::path::PathBuf> {
    let pro = pcb_path.with_extension("kicad_pro");
    if pro.is_file() {
        Some(pro)
    } else {
        None
    }
}

/// Board outline/cutout summary helper used by tests.
pub fn outline_summary(points: &[Point2]) -> Option<[f64; 4]> {
    polygon_bbox(points)
}
