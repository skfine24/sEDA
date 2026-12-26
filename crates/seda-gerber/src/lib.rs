//! Native RS-274X Gerber and Excellon drill export.
//!
//! No external tool is required. All layers share one coordinate frame shifted
//! so that every Gerber coordinate is non-negative (Y is flipped to Gerber's
//! Y-up convention).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

use serde::{Deserialize, Serialize};
use seda_cad::collect_pads;
use seda_core::{write_text_atomic, PadShape, Project, Side};
use seda_library::Library;

mod zone_fill;

/// Options for native Gerber export.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct GerberOptions {
    /// Scanline fill grid step in mm for copper zones (default 0.25).
    pub zone_step_mm: f64,
}

impl Default for GerberOptions {
    fn default() -> Self {
        Self { zone_step_mm: 0.25 }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GerberReport {
    pub ok: bool,
    pub out_dir: String,
    pub files: BTreeMap<String, String>,
    #[serde(default)]
    pub warnings: Vec<String>,
    #[serde(default)]
    pub drills: usize,
    #[serde(default)]
    pub copper_features: usize,
    /// Number of copper zone/layer fills emitted.
    #[serde(default)]
    pub zones_filled: usize,
    /// Number of scanline fill strokes/flashes emitted for zones.
    #[serde(default)]
    pub zone_features: usize,
    #[serde(default)]
    pub zone_step_mm: f64,
    #[serde(default)]
    pub coordinate_offset_mm: [f64; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Aperture {
    Circle(i64),
    Rect(i64, i64),
    Oval(i64, i64),
}

impl Aperture {
    fn mm_to_micro(v: f64) -> i64 {
        (v * 1_000_000.0).round() as i64
    }
    fn circle(d: f64) -> Self {
        Aperture::Circle(Self::mm_to_micro(d))
    }
    fn rect(w: f64, h: f64) -> Self {
        Aperture::Rect(Self::mm_to_micro(w), Self::mm_to_micro(h))
    }
    fn oval(w: f64, h: f64) -> Self {
        Aperture::Oval(Self::mm_to_micro(w), Self::mm_to_micro(h))
    }
    fn definition(&self) -> String {
        match self {
            Aperture::Circle(d) => format!("C,{:.6}", *d as f64 / 1_000_000.0),
            Aperture::Rect(w, h) => format!(
                "R,{:.6}X{:.6}",
                *w as f64 / 1_000_000.0,
                *h as f64 / 1_000_000.0
            ),
            Aperture::Oval(w, h) => format!(
                "O,{:.6}X{:.6}",
                *w as f64 / 1_000_000.0,
                *h as f64 / 1_000_000.0
            ),
        }
    }
}

#[derive(Debug, Clone)]
enum Op {
    Flash { ap: Aperture, x: f64, y: f64 },
    Line { ap: Aperture, x1: f64, y1: f64, x2: f64, y2: f64 },
}

#[derive(Debug, Default)]
struct Layer {
    ops: Vec<Op>,
}

impl Layer {
    fn flash(&mut self, ap: Aperture, x: f64, y: f64) {
        self.ops.push(Op::Flash { ap, x, y });
    }
    fn line(&mut self, ap: Aperture, x1: f64, y1: f64, x2: f64, y2: f64) {
        if (x1 - x2).abs() < 1e-9 && (y1 - y2).abs() < 1e-9 {
            return;
        }
        self.ops.push(Op::Line { ap, x1, y1, x2, y2 });
    }
}

#[derive(Debug, Clone, Copy)]
struct Transform {
    min_x: f64,
    max_y: f64,
    margin: f64,
}

impl Transform {
    fn xy(&self, x: f64, y: f64) -> (f64, f64) {
        (x - self.min_x + self.margin, self.max_y - y + self.margin)
    }
}

fn fmt_coord(mm: f64) -> String {
    format!("{}", (mm * 1_000_000.0).round() as i64)
}

fn render_gerber(layer: &Layer, t: Transform, file_function: &str) -> String {
    let mut aps: Vec<Aperture> = Vec::new();
    for op in &layer.ops {
        let ap = match op {
            Op::Flash { ap, .. } => *ap,
            Op::Line { ap, .. } => *ap,
        };
        if !aps.contains(&ap) {
            aps.push(ap);
        }
    }
    let code = |ap: &Aperture| -> usize {
        aps.iter().position(|a| a == ap).map(|i| i + 10).unwrap_or(10)
    };
    let mut s = String::new();
    let _ = writeln!(s, "G04 sEDA Gerber export*");
    let _ = writeln!(s, "%FSLAX46Y46*%");
    let _ = writeln!(s, "%MOMM*%");
    let _ = writeln!(s, "%LPD*%");
    let _ = writeln!(s, "%TF.GenerationSoftware,sEDA,{}*%", env!("CARGO_PKG_VERSION"));
    let _ = writeln!(s, "%TF.FileFunction,{}*%", file_function);
    for (i, ap) in aps.iter().enumerate() {
        let _ = writeln!(s, "%ADD{}{}*%", i + 10, ap.definition());
    }
    let _ = writeln!(s, "G01*");
    let mut current: Option<usize> = None;
    for op in &layer.ops {
        match *op {
            Op::Flash { ap, x, y } => {
                let c = code(&ap);
                if current != Some(c) {
                    let _ = writeln!(s, "D{c}*");
                    current = Some(c);
                }
                let (gx, gy) = t.xy(x, y);
                let _ = writeln!(s, "X{}Y{}D03*", fmt_coord(gx), fmt_coord(gy));
            }
            Op::Line { ap, x1, y1, x2, y2 } => {
                let c = code(&ap);
                if current != Some(c) {
                    let _ = writeln!(s, "D{c}*");
                    current = Some(c);
                }
                let (gx1, gy1) = t.xy(x1, y1);
                let (gx2, gy2) = t.xy(x2, y2);
                let _ = writeln!(s, "X{}Y{}D02*", fmt_coord(gx1), fmt_coord(gy1));
                let _ = writeln!(s, "X{}Y{}D01*", fmt_coord(gx2), fmt_coord(gy2));
            }
        }
    }
    let _ = writeln!(s, "M02*");
    s
}

// ---------------------------------------------------------------------------
// Minimal 5x7 dot-matrix stroke replacement for silkscreen text
// ---------------------------------------------------------------------------

fn glyph(ch: char) -> Option<[u8; 7]> {
    let c = ch.to_ascii_uppercase();
    let rows: [u8; 7] = match c {
        'A' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        'C' => [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110],
        'D' => [0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11110],
        'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        'G' => [0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01111],
        'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        'J' => [0b00111, 0b00010, 0b00010, 0b00010, 0b00010, 0b10010, 0b01100],
        'K' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001],
        'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
        'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        'N' => [0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001],
        'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'P' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
        'Q' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101],
        'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001],
        'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
        'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'V' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100],
        'W' => [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001],
        'X' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
        'Y' => [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100],
        'Z' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111],
        '0' => [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
        '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        '2' => [0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111],
        '3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
        '4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        '6' => [0b01110, 0b10000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110],
        '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
        '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        '9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00001, 0b01110],
        '-' => [0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000],
        '_' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b11111],
        '.' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b01100, 0b01100],
        '+' => [0b00000, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0b00000],
        '/' => [0b00001, 0b00010, 0b00010, 0b00100, 0b01000, 0b01000, 0b10000],
        ':' => [0b00000, 0b01100, 0b01100, 0b00000, 0b01100, 0b01100, 0b00000],
        ' ' => [0; 7],
        _ => return None,
    };
    Some(rows)
}

/// Emit silkscreen text as small rectangular flashes (legible, manufacturable).
fn text_flashes(layer: &mut Layer, text: &str, start_x: f64, start_y: f64, size_mm: f64) {
    let cell = (size_mm / 7.0).max(0.08);
    let dot = (cell * 0.95).max(0.06);
    let advance = cell * 6.0;
    let mut x = start_x;
    for ch in text.chars() {
        if let Some(rows) = glyph(ch) {
            for (ry, row) in rows.iter().enumerate() {
                for cx in 0..5 {
                    if row & (1 << (4 - cx)) != 0 {
                        layer.flash(
                            Aperture::rect(dot, dot),
                            x + cx as f64 * cell,
                            start_y + ry as f64 * cell,
                        );
                    }
                }
            }
        }
        x += advance;
    }
}

struct Hole {
    x: f64,
    y: f64,
    diameter: f64,
    plated: bool,
}

fn swap_for_rotation(w: f64, h: f64, rotation: f64) -> (f64, f64) {
    let r = ((rotation % 180.0) + 180.0) % 180.0;
    if (75.0..=105.0).contains(&r) {
        (h, w)
    } else {
        (w, h)
    }
}

fn render_excellon(holes: &[Hole], t: Transform) -> String {
    let mut by_dia: BTreeMap<i64, Vec<(f64, f64)>> = BTreeMap::new();
    for h in holes {
        let key = (h.diameter * 1000.0).round() as i64;
        let (gx, gy) = t.xy(h.x, h.y);
        by_dia.entry(key).or_default().push((gx, gy));
    }
    let mut s = String::new();
    let _ = writeln!(s, "M48");
    let _ = writeln!(s, "; sEDA Excellon drill export");
    let _ = writeln!(s, "FMAT,2");
    let _ = writeln!(s, "METRIC");
    let _ = writeln!(s, "; FORMAT={{-:-/ absolute / metric / decimal}}");
    let tools: Vec<i64> = by_dia.keys().copied().collect();
    for (i, dia) in tools.iter().enumerate() {
        let _ = writeln!(s, "T{}C{:.3}", i + 1, *dia as f64 / 1000.0);
    }
    let _ = writeln!(s, "%");
    let _ = writeln!(s, "G90");
    let _ = writeln!(s, "G05");
    let _ = writeln!(s, "M71");
    for (i, dia) in tools.iter().enumerate() {
        let _ = writeln!(s, "T{}", i + 1);
        if let Some(coords) = by_dia.get(dia) {
            let mut seen: BTreeSet<(i64, i64)> = BTreeSet::new();
            for (x, y) in coords {
                let key = ((x * 1_000_000.0).round() as i64, (y * 1_000_000.0).round() as i64);
                if seen.insert(key) {
                    let _ = writeln!(s, "X{:.3}Y{:.3}", x, y);
                }
            }
        }
    }
    let _ = writeln!(s, "T0");
    let _ = writeln!(s, "M30");
    s
}

/// Export Gerber/Excellon files into `out_dir` with default options.
pub fn export_gerber(project: &Project, library: &Library, out_dir: &Path) -> Result<GerberReport, String> {
    export_gerber_with_options(project, library, out_dir, &GerberOptions::default())
}

/// Export Gerber/Excellon files into `out_dir`.
pub fn export_gerber_with_options(
    project: &Project,
    library: &Library,
    out_dir: &Path,
    opts: &GerberOptions,
) -> Result<GerberReport, String> {
    if !(opts.zone_step_mm.is_finite() && (0.05..=2.0).contains(&opts.zone_step_mm)) {
        return Err("zone_step_mm must be between 0.05 and 2.0 mm".into());
    }
    std::fs::create_dir_all(out_dir).map_err(|e| format!("cannot create {}: {e}", out_dir.display()))?;
    let board = &project.board;
    let count = board.copper_count();
    let copper_names = board.copper_names();
    let pads = collect_pads(project, library);
    let bb = board.bbox().unwrap_or([0.0, 0.0, 60.0, 40.0]);
    let margin = 1.0;
    let t = Transform {
        min_x: bb[0],
        max_y: bb[3],
        margin,
    };

    let mut report = GerberReport {
        ok: true,
        out_dir: out_dir.to_string_lossy().to_string(),
        files: BTreeMap::new(),
        warnings: Vec::new(),
        drills: 0,
        copper_features: 0,
        zones_filled: 0,
        zone_features: 0,
        zone_step_mm: opts.zone_step_mm,
        coordinate_offset_mm: [margin, margin],
    };

    // Layer names
    let copper_file = |stack: usize| -> String {
        if stack == 0 {
            "F_Cu.gtl".into()
        } else if stack + 1 == count {
            "B_Cu.gbl".into()
        } else {
            format!("In{}_Cu.g{}", stack, stack)
        }
    };

    // Copper layers
    let mut copper_layers: Vec<Layer> = (0..count).map(|_| Layer::default()).collect();
    for p in &pads {
        for &l in &p.layers {
            if l >= count {
                continue;
            }
            let (w, h) = swap_for_rotation(p.width, p.height, p.rotation);
            let ap = if p.is_circle {
                Aperture::circle(w.min(h))
            } else {
                match board
                    .footprints
                    .iter()
                    .find(|f| f.reference == p.reference)
                    .and_then(|f| f.pads.iter().find(|pd| pd.number == p.number))
                    .map(|pd| pd.shape)
                    .unwrap_or(PadShape::Rect)
                {
                    PadShape::Oval => Aperture::oval(w, h),
                    PadShape::RoundRect => Aperture::oval(w, h),
                    _ => Aperture::rect(w, h),
                }
            };
            copper_layers[l].flash(ap, p.center.x, p.center.y);
            report.copper_features += 1;
        }
    }
    for v in &board.vias {
        for l in v.layer_span(count) {
            if l < count {
                copper_layers[l].flash(Aperture::circle(v.diameter), v.x, v.y);
                report.copper_features += 1;
            }
        }
    }
    for tr in &board.tracks {
        if tr.layer >= count {
            continue;
        }
        let ap = Aperture::circle(tr.width);
        for (a, b) in tr.segments() {
            copper_layers[tr.layer].line(ap, a.x, a.y, b.x, b.y);
            report.copper_features += 1;
        }
    }
    // Copper zones: scanline solid-connection fill per zone/layer.
    let mut copper_zone_count = 0usize;
    let mut filled_layer_count = 0usize;
    for z in &board.zones {
        if z.keepout {
            continue;
        }
        copper_zone_count += 1;
        let layers: Vec<usize> = if z.layers.is_empty() {
            (0..count).collect()
        } else {
            z.layers.clone()
        };
        for l in layers {
            if l >= count {
                continue;
            }
            match zone_fill::zone_fill_runs(project, library, &pads, l, z, opts.zone_step_mm) {
                Ok(runs) => {
                    if runs.is_empty() {
                        continue;
                    }
                    let ap = Aperture::rect(opts.zone_step_mm, opts.zone_step_mm);
                    for (y, x0, x1) in runs {
                        if (x1 - x0).abs() < 1e-9 {
                            copper_layers[l].flash(ap, x0, y);
                        } else {
                            copper_layers[l].line(ap, x0, y, x1, y);
                        }
                        report.zone_features += 1;
                        report.copper_features += 1;
                    }
                    report.zones_filled += 1;
                    filled_layer_count += 1;
                }
                Err(e) => {
                    report.warnings.push(format!("zone '{}' layer {} skipped: {e}", z.id, l));
                }
            }
        }
    }
    if copper_zone_count > 0 {
        if filled_layer_count > 0 {
            report.warnings.push(format!(
                "{} copper zone(s) filled on {} layer(s) with scanline approximation (step {:.3} mm, solid connection, no thermal relief); keepouts and other-net clearances respected",
                copper_zone_count, filled_layer_count, opts.zone_step_mm
            ));
        } else {
            report.warnings.push(format!(
                "{} copper zone(s) present but no fill was emitted (empty polygons or fill skipped)",
                copper_zone_count
            ));
        }
    }
    for (l, layer) in copper_layers.iter().enumerate() {
        let file = copper_file(l);
        let function = if l == 0 {
            "Copper,L1,Top".to_string()
        } else if l + 1 == count {
            format!("Copper,L{},Bot", l + 1)
        } else {
            format!("Copper,L{},Inr", l + 1)
        };
        let text = render_gerber(layer, t, &function);
        let path = out_dir.join(&file);
        write_text_atomic(&path, &text)?;
        report.files.insert(format!("copper_{l}"), path.to_string_lossy().to_string());
    }

    // Outline
    let mut edge = Layer::default();
    let edge_ap = Aperture::circle(0.1);
    if board.outline.len() >= 3 {
        for i in 0..board.outline.len() {
            let a = board.outline[i];
            let b = board.outline[(i + 1) % board.outline.len()];
            edge.line(edge_ap, a.x, a.y, b.x, b.y);
        }
    }
    for cut in &board.cutouts {
        if cut.len() >= 3 {
            for i in 0..cut.len() {
                let a = cut[i];
                let b = cut[(i + 1) % cut.len()];
                edge.line(edge_ap, a.x, a.y, b.x, b.y);
            }
        }
    }
    let path = out_dir.join("Edge_Cuts.gm1");
    write_text_atomic(&path, &render_gerber(&edge, t, "Profile,NP"))?;
    report.files.insert("edge_cuts".into(), path.to_string_lossy().to_string());

    // Solder mask (top/bottom) — pads + vias not exposed; mask expansion 0.05 mm
    let mask_exp = 0.05;
    for (side_idx, side_name, mask_file, file_key) in [
        (0usize, "Top", "F_Mask.gts", "mask_top"),
        (count - 1, "Bot", "B_Mask.gbs", "mask_bottom"),
    ] {
        let mut layer = Layer::default();
        for p in &pads {
            if !p.layers.contains(&side_idx) {
                continue;
            }
            let (pw, ph) = swap_for_rotation(p.width, p.height, p.rotation);
            let w = pw + 2.0 * mask_exp;
            let h = ph + 2.0 * mask_exp;
            let ap = if p.is_circle {
                Aperture::circle(p.radius * 2.0 + 2.0 * mask_exp)
            } else {
                Aperture::rect(w, h)
            };
            layer.flash(ap, p.center.x, p.center.y);
        }
        let path = out_dir.join(mask_file);
        write_text_atomic(&path, &render_gerber(&layer, t, &format!("Soldermask,{side_name}")))?;
        report.files.insert(file_key.into(), path.to_string_lossy().to_string());
    }

    // Paste (SMD pads only)
    for (side_idx, side_name, paste_file, file_key) in [
        (0usize, "Top", "F_Paste.gtp", "paste_top"),
        (count - 1, "Bot", "B_Paste.gbp", "paste_bottom"),
    ] {
        let mut layer = Layer::default();
        for p in &pads {
            if !p.smd || !p.layers.contains(&side_idx) {
                continue;
            }
            let (pw, ph) = swap_for_rotation(p.width, p.height, p.rotation);
            let ap = if p.is_circle {
                Aperture::circle(p.radius * 2.0)
            } else {
                Aperture::rect(pw, ph)
            };
            layer.flash(ap, p.center.x, p.center.y);
        }
        let path = out_dir.join(paste_file);
        write_text_atomic(&path, &render_gerber(&layer, t, &format!("Paste,{side_name}")))?;
        report.files.insert(file_key.into(), path.to_string_lossy().to_string());
    }

    // Silkscreen
    for (is_top, silk_file, file_key, file_function) in [
        (true, "F_Silkscreen.gto", "silk_top", "Legend,Top"),
        (false, "B_Silkscreen.gbo", "silk_bottom", "Legend,Bot"),
    ] {
        let mut layer = Layer::default();
        for fp in &board.footprints {
            if !fp.silk_ref || (fp.side == Side::Top) != is_top {
                continue;
            }
            let bb_fp = seda_core::polygon_bbox(&fp.courtyard).unwrap_or([-2.0, -2.0, 2.0, 2.0]);
            let local = seda_core::Point2::new(bb_fp[0], bb_fp[1] - 1.1);
            let wp = fp.world_point(local);
            text_flashes(&mut layer, &fp.reference, wp.x, wp.y, 0.9);
        }
        for t in &board.texts {
            let top = t.layer == "F.SilkS";
            if top != is_top {
                continue;
            }
            text_flashes(&mut layer, &t.text, t.x, t.y - t.size_mm, t.size_mm);
        }
        let path = out_dir.join(silk_file);
        write_text_atomic(&path, &render_gerber(&layer, t, file_function))?;
        report.files.insert(file_key.into(), path.to_string_lossy().to_string());
    }

    // Drill holes
    let mut holes: Vec<Hole> = Vec::new();
    for p in &pads {
        if !p.smd && p.drill_mm > 0.0 {
            holes.push(Hole {
                x: p.center.x,
                y: p.center.y,
                diameter: p.drill_mm,
                plated: p.plated,
            });
        }
    }
    for v in &board.vias {
        holes.push(Hole {
            x: v.x,
            y: v.y,
            diameter: v.drill,
            plated: true,
        });
    }
    report.drills = holes.len();
    let pth: Vec<Hole> = holes
        .iter()
        .filter(|h| h.plated)
        .map(|h| Hole {
            x: h.x,
            y: h.y,
            diameter: h.diameter,
            plated: true,
        })
        .collect();
    let npth: Vec<Hole> = holes
        .iter()
        .filter(|h| !h.plated)
        .map(|h| Hole {
            x: h.x,
            y: h.y,
            diameter: h.diameter,
            plated: false,
        })
        .collect();
    if !pth.is_empty() {
        let path = out_dir.join("PTH.drl");
        write_text_atomic(&path, &render_excellon(&pth, t))?;
        report.files.insert("drill_pth".into(), path.to_string_lossy().to_string());
    }
    if !npth.is_empty() {
        let path = out_dir.join("NPTH.drl");
        write_text_atomic(&path, &render_excellon(&npth, t))?;
        report.files.insert("drill_npth".into(), path.to_string_lossy().to_string());
    } else {
        // Emit an explicit empty NPTH file for fab houses expecting both.
        let path = out_dir.join("NPTH.drl");
        write_text_atomic(&path, "M48\n; sEDA Excellon drill export\nFMAT,2\nMETRIC\n%\nM30\n")?;
        report.files.insert("drill_npth".into(), path.to_string_lossy().to_string());
    }
    let _ = copper_names;
    Ok(report)
}
