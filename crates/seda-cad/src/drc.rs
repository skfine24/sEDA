//! Native cross-platform PCB DRC: geometry, clearance, connectivity and board edge.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use seda_core::{
    dist, point_in_polygon, point_polygon_distance, point_seg_distance, polygon_area,
    polygon_bbox, polygon_polygon_distance, rotate_ccw, seg_polygon_distance, seg_seg_distance,
    segments_intersect, Side, Point2, Project,
};
use seda_library::Library;

use crate::{collect_pads, pad_net_map, zone_fill_runs};

fn board_edge_segments(board: &seda_core::BoardDoc) -> Vec<(Point2, Point2)> {
    let mut segs: Vec<(Point2, Point2)> = Vec::new();
    let mut push_poly = |poly: &[Point2]| {
        if poly.len() >= 2 {
            for i in 0..poly.len() {
                segs.push((poly[i], poly[(i + 1) % poly.len()]));
            }
        }
    };
    push_poly(&board.outline);
    for cut in &board.cutouts {
        push_poly(cut);
    }
    segs
}

fn point_edge_distance(p: Point2, edges: &[(Point2, Point2)]) -> f64 {
    edges
        .iter()
        .map(|(a, b)| point_seg_distance(p, *a, *b))
        .fold(f64::INFINITY, f64::min)
}

fn segment_edge_distance(a: Point2, b: Point2, edges: &[(Point2, Point2)]) -> f64 {
    edges
        .iter()
        .map(|(c, d)| seg_seg_distance(a, b, *c, *d))
        .fold(f64::INFINITY, f64::min)
}

fn polygon_edge_distance(poly: &[Point2], edges: &[(Point2, Point2)]) -> f64 {
    let mut best = f64::INFINITY;
    for i in 0..poly.len() {
        let a = poly[i];
        let b = poly[(i + 1) % poly.len()];
        best = best.min(segment_edge_distance(a, b, edges));
    }
    best
}

/// Scanline fill step used by the native DRC zone audit (matches the Gerber default).
const DRC_ZONE_STEP_MM: f64 = 0.25;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DrcCheck {
    pub name: String,
    pub ok: bool,
    pub detail: String,
    #[serde(default)]
    pub items: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DrcWaivedItem {
    pub check: String,
    pub item: String,
    pub waiver_id: String,
    #[serde(default)]
    pub reason: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DrcReport {
    pub ok: bool,
    pub errors: usize,
    pub checks: Vec<DrcCheck>,
    #[serde(default)]
    pub warnings: Vec<String>,
    /// Violations suppressed by matching `project.drc_waivers` entries (audit trail).
    #[serde(default)]
    pub waived: Vec<DrcWaivedItem>,
    #[serde(default)]
    pub waived_count: usize,
}

#[derive(Debug, Clone)]
enum Shape {
    Segment { a: Point2, b: Point2, r: f64 },
    Circle { c: Point2, r: f64 },
    Poly { pts: Vec<Point2> },
}

#[derive(Debug, Clone)]
struct Item {
    net_key: String,
    net: String,
    layers: BTreeSet<usize>,
    shape: Shape,
    label: String,
    is_pad: bool,
}

fn shape_overlaps_polygon(shape: &Shape, poly: &[Point2]) -> bool {
    if poly.len() < 3 {
        return false;
    }
    match shape {
        Shape::Segment { a, b, .. } => {
            point_in_polygon(*a, poly)
                || point_in_polygon(*b, poly)
                || seg_polygon_distance(*a, *b, poly) <= 1e-6
        }
        Shape::Circle { c, r } => {
            point_in_polygon(*c, poly) || point_polygon_distance(*c, poly) <= *r + 1e-6
        }
        Shape::Poly { pts } => {
            pts.iter().any(|p| point_in_polygon(*p, poly))
                || polygon_polygon_distance(pts, poly) <= 1e-6
        }
    }
}

fn shape_distance(a: &Shape, b: &Shape) -> f64 {
    match (a, b) {
        (
            Shape::Segment { a: a0, b: a1, r: r1 },
            Shape::Segment { a: b0, b: b1, r: r2 },
        ) => seg_seg_distance(*a0, *a1, *b0, *b1) - r1 - r2,
        (Shape::Segment { a: a0, b: a1, r }, Shape::Circle { c, r: cr }) => {
            point_seg_distance(*c, *a0, *a1) - r - cr
        }
        (Shape::Circle { c, r: cr }, Shape::Segment { a: b0, b: b1, r }) => {
            point_seg_distance(*c, *b0, *b1) - r - cr
        }
        (Shape::Segment { a: a0, b: a1, r }, Shape::Poly { pts }) => {
            seg_polygon_distance(*a0, *a1, pts) - r
        }
        (Shape::Poly { pts }, Shape::Segment { a: b0, b: b1, r }) => {
            seg_polygon_distance(*b0, *b1, pts) - r
        }
        (Shape::Circle { c: c1, r: r1 }, Shape::Circle { c: c2, r: r2 }) => {
            dist(*c1, *c2) - r1 - r2
        }
        (Shape::Circle { c, r }, Shape::Poly { pts }) => point_polygon_distance(*c, pts) - r,
        (Shape::Poly { pts }, Shape::Circle { c, r }) => point_polygon_distance(*c, pts) - r,
        (Shape::Poly { pts: p1 }, Shape::Poly { pts: p2 }) => polygon_polygon_distance(p1, p2),
    }
}

fn build_items(project: &Project, library: &Library) -> Vec<Item> {
    let copper_count = project.board.copper_count();
    let pads = collect_pads(project, library);
    let mut items: Vec<Item> = Vec::new();
    for p in &pads {
        let net_key = if p.net.is_empty() {
            format!("__nc_pad_{}_{}", p.reference, p.number)
        } else {
            p.net.clone()
        };
        let shape = if p.is_circle {
            Shape::Circle {
                c: p.center,
                r: p.radius,
            }
        } else {
            Shape::Poly {
                pts: p.polygon.clone(),
            }
        };
        items.push(Item {
            net_key,
            net: p.net.clone(),
            layers: p.layer_mask(),
            shape,
            label: format!("pad {}.{}", p.reference, p.number),
            is_pad: true,
        });
    }
    for (ti, t) in project.board.tracks.iter().enumerate() {
        let net_key = if t.net.is_empty() {
            format!("__nc_track_{ti}")
        } else {
            t.net.clone()
        };
        for (si, (a, b)) in t.segments().into_iter().enumerate() {
            items.push(Item {
                net_key: net_key.clone(),
                net: t.net.clone(),
                layers: [t.layer].into_iter().collect(),
                shape: Shape::Segment {
                    a,
                    b,
                    r: t.width / 2.0,
                },
                label: format!("track {} seg {} (net {})", t.id, si, t.net),
                is_pad: false,
            });
        }
    }
    for (vi, v) in project.board.vias.iter().enumerate() {
        let net_key = if v.net.is_empty() {
            format!("__nc_via_{vi}")
        } else {
            v.net.clone()
        };
        items.push(Item {
            net_key,
            net: v.net.clone(),
            layers: v.layer_span(copper_count).into_iter().collect(),
            shape: Shape::Circle {
                c: Point2::new(v.x, v.y),
                r: v.diameter / 2.0,
            },
            label: format!("via {} (net {})", v.id, v.net),
            is_pad: false,
        });
    }
    items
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

fn layer_intersects(a: &Item, b: &Item) -> bool {
    a.layers.iter().any(|l| b.layers.contains(l))
}

#[derive(Debug, Clone)]
struct ZoneFillLayer {
    zone_net: String,
    layer: usize,
    step_mm: f64,
    runs: Vec<(f64, f64, f64)>,
    run_region: Vec<usize>,
    region_count: usize,
    clearance_mm: f64,
    zone_polygon: Vec<Point2>,
}

fn shape_bbox(shape: &Shape) -> [f64; 4] {
    match shape {
        Shape::Circle { c, r } => [c.x - r, c.y - r, c.x + r, c.y + r],
        Shape::Segment { a, b, r } => [
            a.x.min(b.x) - r,
            a.y.min(b.y) - r,
            a.x.max(b.x) + r,
            a.y.max(b.y) + r,
        ],
        Shape::Poly { pts } => {
            let mut bb = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
            for p in pts {
                bb[0] = bb[0].min(p.x);
                bb[1] = bb[1].min(p.y);
                bb[2] = bb[2].max(p.x);
                bb[3] = bb[3].max(p.y);
            }
            bb
        }
    }
}

fn bbox_intersects(a: [f64; 4], b: [f64; 4], gap: f64) -> bool {
    a[0] <= b[2] + gap && b[0] <= a[2] + gap && a[1] <= b[3] + gap && b[1] <= a[3] + gap
}

/// Group scanline fill runs of one zone/layer into connected pour regions. Each run is a
/// filled strip `[x0-step/2, x1+step/2] x [y-step/2, y+step/2]`; runs on adjacent rows are
/// connected when their x intervals overlap within one step (touching filled cells).
fn zone_fill_regions(runs: &[(f64, f64, f64)], step: f64) -> (Vec<usize>, usize) {
    if runs.is_empty() {
        return (Vec::new(), 0);
    }
    let mut dsu = Dsu::new(runs.len());
    let mut row_start = 0usize;
    while row_start < runs.len() {
        let y = runs[row_start].0;
        let mut row_end = row_start + 1;
        while row_end < runs.len() && (runs[row_end].0 - y).abs() < 1e-9 {
            row_end += 1;
        }
        if row_start > 0 {
            let mut prev_start = row_start - 1;
            while prev_start > 0
                && (runs[prev_start - 1].0 - runs[prev_start].0).abs() < 1e-9
            {
                prev_start -= 1;
            }
            for i in row_start..row_end {
                let (yi, ax0, ax1) = runs[i];
                for j in prev_start..row_start {
                    let (yj, bx0, bx1) = runs[j];
                    if (yi - yj).abs() <= step * 1.5 + 1e-9
                        && ax0 <= bx1 + step + 1e-9
                        && bx0 <= ax1 + step + 1e-9
                    {
                        dsu.union(i, j);
                    }
                }
            }
        }
        row_start = row_end;
    }
    let mut roots: BTreeMap<usize, usize> = BTreeMap::new();
    let mut out = Vec::with_capacity(runs.len());
    for i in 0..runs.len() {
        let r = dsu.find(i);
        let next = roots.len();
        let region = *roots.entry(r).or_insert(next);
        out.push(region);
    }
    (out, roots.len())
}

/// Pour regions of a zone/layer whose filled strips touch the given copper shape.
fn fill_regions_touching(shape: &Shape, fill: &ZoneFillLayer) -> BTreeSet<usize> {
    let mut out = BTreeSet::new();
    let sbb = shape_bbox(shape);
    let half = fill.step_mm / 2.0;
    for (i, &(y, x0, x1)) in fill.runs.iter().enumerate() {
        let rbb = [x0 - half, y - half, x1 + half, y + half];
        if !bbox_intersects(sbb, rbb, 0.02) {
            continue;
        }
        let rect = vec![
            Point2::new(x0 - half, y - half),
            Point2::new(x1 + half, y - half),
            Point2::new(x1 + half, y + half),
            Point2::new(x0 - half, y + half),
        ];
        if shape_distance(shape, &Shape::Poly { pts: rect }) <= 0.02 {
            out.insert(fill.run_region[i]);
        }
    }
    out
}

/// Minimal 5x7 dot-matrix glyph used by the native silkscreen renderers/Gerber export
/// (same shapes as `seda-gerber::text_flashes` and the STEP image exporter).
fn silk_glyph(ch: char) -> Option<[u8; 7]> {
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

/// Ink rectangles (world-space polygons) for a 5x7 bitmap text line centred at `center`.
fn silk_text_ink_shapes(
    text: &str,
    center: Point2,
    size_mm: f64,
    rot_deg: f64,
    mirror_x: bool,
) -> Vec<Shape> {
    let size = if size_mm.is_finite() && size_mm > 0.05 {
        size_mm
    } else {
        1.0
    };
    let cell = (size / 7.0).max(0.05);
    let box_h = 7.0 * cell;
    let n = text.chars().count().max(1) as f64;
    let total_w = (n * 6.0 - 1.0) * cell;
    let mut out = Vec::new();
    for (ci, ch) in text.chars().enumerate() {
        let Some(rows) = silk_glyph(ch) else { continue };
        for (ry, row) in rows.iter().enumerate() {
            let mut col = 0usize;
            while col < 5 {
                if row & (1 << (4 - col)) == 0 {
                    col += 1;
                    continue;
                }
                let start = col;
                while col < 5 && row & (1 << (4 - col)) != 0 {
                    col += 1;
                }
                let end = col;
                let lx0 = (ci as f64 * 6.0 + start as f64) * cell - total_w / 2.0;
                let lx1 = (ci as f64 * 6.0 + end as f64) * cell - total_w / 2.0;
                let (sx0, sx1) = if mirror_x { (-lx1, -lx0) } else { (lx0, lx1) };
                let ly0 = ry as f64 * cell - box_h / 2.0;
                let ly1 = (ry as f64 + 1.0) * cell - box_h / 2.0;
                let pts = [(sx0, ly0), (sx1, ly0), (sx1, ly1), (sx0, ly1)]
                    .iter()
                    .map(|(lx, ly)| rotate_ccw(Point2::new(*lx, *ly), rot_deg).add(center))
                    .collect();
                out.push(Shape::Poly { pts });
            }
        }
    }
    out
}

struct SilkTextItem {
    label: String,
    text: String,
    layer: String,
    top: bool,
    center: Point2,
    size_mm: f64,
    thickness_mm: f64,
    rotation: f64,
    mirror_x: bool,
}

/// World-space reference label pose matching the KiCad/STEP/Gerber silk export:
/// local `(0, courtyard_min_y - 0.8)` rotated with the footprint.
fn silk_ref_pose(fp: &seda_core::BoardFootprint) -> (Point2, f64) {
    let cy_bb = polygon_bbox(&fp.courtyard).unwrap_or_else(|| {
        let mut bb: Option<[f64; 4]> = None;
        for p in &fp.pads {
            let x0 = p.x - p.width / 2.0;
            let x1 = p.x + p.width / 2.0;
            let y0 = p.y - p.height / 2.0;
            let y1 = p.y + p.height / 2.0;
            bb = Some(match bb {
                Some([a, b, c, d]) => [a.min(x0), b.min(y0), c.max(x1), d.max(y1)],
                None => [x0, y0, x1, y1],
            });
        }
        bb.unwrap_or([-2.0, -2.0, 2.0, 2.0])
    });
    let ref_y = cy_bb[1] - 0.8;
    let anchor = rotate_ccw(Point2::new(0.0, ref_y), fp.rotation)
        .add(Point2::new(fp.x, fp.y));
    (anchor, fp.rotation)
}

/// Collect board silkscreen texts and visible footprint reference labels.
fn silk_text_items(project: &Project) -> Vec<SilkTextItem> {
    let board = &project.board;
    let mut items = Vec::new();
    for t in &board.texts {
        if t.text.trim().is_empty() {
            continue;
        }
        let (top, layer) = match t.layer.as_str() {
            "F.SilkS" | "F.Silkscreen" => (true, t.layer.clone()),
            "B.SilkS" | "B.Silkscreen" => (false, t.layer.clone()),
            _ => continue,
        };
        let size = if t.size_mm.is_finite() && t.size_mm > 0.05 {
            t.size_mm
        } else {
            1.0
        };
        let cell = (size / 7.0).max(0.05);
        let box_h = 7.0 * cell;
        let center = Point2::new(t.x, t.y - box_h / 2.0);
        items.push(SilkTextItem {
            label: format!("text '{}' (id {})", t.text, t.id),
            text: t.text.clone(),
            layer,
            top,
            center,
            size_mm: t.size_mm,
            thickness_mm: t.thickness_mm,
            rotation: t.rotation,
            mirror_x: !top,
        });
    }
    for fp in &board.footprints {
        if !fp.silk_ref || fp.reference.trim().is_empty() {
            continue;
        }
        let top = fp.side == Side::Top;
        let layer = if top { "F.SilkS" } else { "B.SilkS" }.to_string();
        let size = 0.9_f64;
        let cell = (size / 7.0).max(0.05);
        let box_h = 7.0 * cell;
        let (anchor, rotation) = silk_ref_pose(fp);
        items.push(SilkTextItem {
            label: format!("reference {}", fp.reference),
            text: fp.reference.clone(),
            layer,
            top,
            center: Point2::new(anchor.x, anchor.y - box_h / 2.0),
            size_mm: size,
            thickness_mm: 0.15,
            rotation,
            mirror_x: !top,
        });
    }
    items
}

fn drc_pad_shape(p: &crate::PadCopper) -> Shape {
    if p.is_circle {
        Shape::Circle {
            c: p.center,
            r: p.radius,
        }
    } else {
        Shape::Poly {
            pts: p.polygon.clone(),
        }
    }
}

/// Temperature rise used by the native IPC-2221 track current-capacity check.
const DRC_CURRENT_TEMP_RISE_C: f64 = 10.0;

/// IPC-2221 conductor current capacity (A) for a track width/thickness in mm at a given rise.
fn ipc2221_capacity_a(width_mm: f64, thickness_mm: f64, external: bool, temp_rise_c: f64) -> f64 {
    let area_mil2 = (width_mm / 0.0254) * (thickness_mm / 0.0254);
    if !area_mil2.is_finite() || area_mil2 <= 0.0 || temp_rise_c <= 0.0 {
        return 0.0;
    }
    let k = if external { 0.048 } else { 0.024 };
    k * temp_rise_c.powf(0.44) * area_mil2.powf(0.725)
}

pub fn run_drc(project: &Project, library: &Library) -> DrcReport {
    let mut checks: Vec<DrcCheck> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let board = &project.board;
    let outline = &board.outline;

    // 1. Outline (closed simple polygon, cutouts inside outline and non-degenerate)
    {
        let mut items: Vec<String> = Vec::new();
        let mut ok = outline.len() >= 3 && polygon_area(outline) > 0.5;
        let base_detail = if ok {
            format!(
                "board outline: {} vertices, area {:.1} mm^2",
                outline.len(),
                polygon_area(outline)
            )
        } else {
            "board outline is missing or degenerate (needs >= 3 non-collinear points)".into()
        };
        if outline.len() >= 3 {
            let n = outline.len();
            for i in 0..n {
                let a = outline[i];
                let b = outline[(i + 1) % n];
                for j in (i + 1)..n {
                    if j == (i + 1) % n || i == (j + 1) % n {
                        continue; // adjacent edges share a vertex
                    }
                    let c = outline[j];
                    let d = outline[(j + 1) % n];
                    if segments_intersect(a, b, c, d) {
                        items.push(format!("outline edge {} intersects edge {}", i, j));
                    }
                }
            }
            for (i, cut) in board.cutouts.iter().enumerate() {
                if cut.len() < 3 || polygon_area(cut) <= 0.01 {
                    items.push(format!("cutout #{i} is degenerate"));
                    continue;
                }
                if cut.iter().any(|p| !point_in_polygon(*p, outline)) {
                    items.push(format!("cutout #{i} extends outside the board outline"));
                }
            }
        }
        if !items.is_empty() {
            ok = false;
        }
        let detail = if !ok && items.is_empty() {
            base_detail
        } else if !items.is_empty() {
            format!("{} outline issue(s): {}", items.len(), items.join("; "))
        } else {
            base_detail
        };
        checks.push(DrcCheck {
            name: "outline".into(),
            ok,
            detail,
            items,
        });
    }

    // 2. Footprints inside outline: copper pads must stay inside the board outline.
    // A courtyard-only overhang (edge-mounted connector/switch) is allowed and emitted
    // as a warning instead of a hard violation.
    {
        let mut items = Vec::new();
        let mut overhang_warnings = 0usize;
        if outline.len() >= 3 {
            let outline_edges: Vec<(Point2, Point2)> = (0..outline.len())
                .map(|i| (outline[i], outline[(i + 1) % outline.len()]))
                .collect();
            let inside_outline = |p: Point2| {
                point_in_polygon(p, outline) || point_edge_distance(p, &outline_edges) <= 0.01
            };
            for fp in &board.footprints {
                let outside_pads: Vec<String> = fp
                    .pads
                    .iter()
                    .filter(|pad| {
                        fp.pad_world_polygon(pad)
                            .iter()
                            .any(|p| !inside_outline(*p))
                    })
                    .map(|pad| {
                        if pad.number.trim().is_empty() {
                            "unnamed".to_string()
                        } else {
                            pad.number.clone()
                        }
                    })
                    .collect();
                let cy = fp.courtyard_world();
                let courtyard_outside =
                    cy.len() >= 3 && cy.iter().any(|p| !inside_outline(*p));
                if !outside_pads.is_empty() {
                    items.push(format!(
                        "footprint {} pad(s) {} extend outside the board outline",
                        fp.reference,
                        outside_pads.join(", ")
                    ));
                } else if courtyard_outside {
                    overhang_warnings += 1;
                    warnings.push(format!(
                        "footprint {} courtyard extends outside the board outline (pads inside; allowed edge overhang)",
                        fp.reference
                    ));
                }
            }
        }
        let ok = items.is_empty();
        checks.push(DrcCheck {
            name: "footprints_inside_outline".into(),
            ok,
            detail: if outline.len() < 3 {
                "skipped (no outline)".into()
            } else if ok {
                format!(
                    "{} footprint(s) inside outline ({} courtyard edge overhang(s) allowed)",
                    board.footprints.len(),
                    overhang_warnings
                )
            } else {
                format!("{} footprint(s) with pads outside outline", items.len())
            },
            items,
        });
    }

    // 2b. Schematic <-> board parity (missing/extra/stale footprints)
    {
        let mut items: Vec<String> = Vec::new();
        let mut board_by_ref: BTreeMap<&str, &seda_core::BoardFootprint> = BTreeMap::new();
        let mut seen_board: BTreeSet<&str> = BTreeSet::new();
        for fp in &board.footprints {
            if !seen_board.insert(fp.reference.as_str()) {
                items.push(format!("duplicate board footprint reference '{}'", fp.reference));
            }
            board_by_ref.insert(fp.reference.as_str(), fp);
        }
        let mut expected_refs: BTreeSet<String> = BTreeSet::new();
        let mut synced = 0usize;
        for sym in &project.schematic.symbols {
            let Some(part) = library.get(&sym.part_id) else {
                items.push(format!(
                    "symbol {}: unknown library part '{}'",
                    sym.reference, sym.part_id
                ));
                continue;
            };
            if !part.on_board {
                continue;
            }
            if !expected_refs.insert(sym.reference.clone()) {
                items.push(format!(
                    "duplicate schematic symbol reference '{}'",
                    sym.reference
                ));
                continue;
            }
            let default_fp = part
                .default_footprint()
                .map(|f| f.id.clone())
                .unwrap_or_default();
            let want_fp = if sym.footprint_id.trim().is_empty() {
                default_fp
            } else {
                sym.footprint_id.clone()
            };
            let Some(fp) = board_by_ref.get(sym.reference.as_str()) else {
                items.push(format!(
                    "{}: missing on board (run `board sync`)",
                    sym.reference
                ));
                continue;
            };
            if fp.board_only {
                items.push(format!(
                    "{}: board has a board-only footprint with the same reference",
                    sym.reference
                ));
                continue;
            }
            let mut matched = true;
            if fp.part_id != part.id {
                items.push(format!(
                    "{}: board part '{}' differs from schematic '{}' (run `board sync`)",
                    sym.reference, fp.part_id, part.id
                ));
                matched = false;
            }
            if fp.footprint_id != want_fp {
                items.push(format!(
                    "{}: board footprint '{}' differs from schematic '{}' (run `board sync`)",
                    sym.reference, fp.footprint_id, want_fp
                ));
                matched = false;
            }
            if fp.value != sym.value {
                items.push(format!(
                    "{}: board value '{}' differs from schematic '{}' (run `board sync`)",
                    sym.reference, fp.value, sym.value
                ));
                matched = false;
            }
            if matched {
                synced += 1;
            }
        }
        for fp in &board.footprints {
            if !fp.board_only && !expected_refs.contains(&fp.reference) {
                items.push(format!(
                    "footprint {}: on board but not in schematic (board-only flag not set)",
                    fp.reference
                ));
            }
        }
        let ok = items.is_empty();
        checks.push(DrcCheck {
            name: "schematic_parity".into(),
            ok,
            detail: if ok {
                format!("{synced} schematic symbol(s) match board footprints")
            } else {
                format!("{} schematic/board parity issue(s)", items.len())
            },
            items,
        });
    }

    // 3. Courtyard overlap
    {
        let mut items = Vec::new();
        let fps = &board.footprints;
        for i in 0..fps.len() {
            for j in (i + 1)..fps.len() {
                if fps[i].side != fps[j].side {
                    continue;
                }
                let a = fps[i].courtyard_world();
                let b = fps[j].courtyard_world();
                if a.len() < 3 || b.len() < 3 {
                    continue;
                }
                if polygon_polygon_distance(&a, &b) <= 1e-6 {
                    items.push(format!(
                        "courtyards overlap: {} and {}",
                        fps[i].reference, fps[j].reference
                    ));
                }
            }
        }
        let ok = items.is_empty();
        checks.push(DrcCheck {
            name: "courtyard_overlap".into(),
            ok,
            detail: if ok {
                format!("{} footprint courtyard(s) do not overlap", fps.len())
            } else {
                format!("{} courtyard overlap(s)", items.len())
            },
            items,
        });
    }

    // 3b. Optional THT lead clearance to footprints on the opposite board side.
    {
        let rule = project.design_rules.tht_opposite_side_clearance_mm;
        let mut items = Vec::new();
        let mut tht_count = 0usize;
        if rule > 0.0 {
            let pad_nets = pad_net_map(project, library);
            for fp in &board.footprints {
                for pad in &fp.pads {
                    if pad.smd || pad.drill_mm <= 0.0 {
                        continue;
                    }
                    tht_count += 1;
                    let c = fp.pad_world_center(pad);
                    let r = pad.drill_mm / 2.0;
                    for other in &board.footprints {
                        if std::ptr::eq(fp, other) || fp.side == other.side {
                            continue;
                        }
                        let poly = other.courtyard_world();
                        if poly.len() < 3 {
                            continue;
                        }
                        let d = if point_in_polygon(c, &poly) {
                            0.0
                        } else {
                            point_polygon_distance(c, &poly)
                        };
                        if d + 1e-9 < r + rule {
                            let net = pad_nets
                                .get(&(fp.reference.clone(), pad.number.clone()))
                                .cloned()
                                .unwrap_or_default();
                            items.push(format!(
                                "THT lead {}.{} (net {}) drill {:.2} is {:.2} mm from opposite-side {} courtyard (min {:.2} mm)",
                                fp.reference,
                                pad.number,
                                net,
                                pad.drill_mm,
                                (d - r).max(0.0),
                                other.reference,
                                rule
                            ));
                        }
                    }
                }
            }
        }
        let ok = items.is_empty();
        checks.push(DrcCheck {
            name: "tht_opposite_side_clearance".into(),
            ok,
            detail: if rule <= 0.0 {
                "disabled (tht_opposite_side_clearance_mm = 0)".into()
            } else if ok {
                format!("{tht_count} plated THT lead(s) clear of opposite-side courtyards")
            } else {
                format!("{} THT lead opposite-side clearance violation(s)", items.len())
            },
            items,
        });
    }

    // 4. Track width
    {
        let mut items = Vec::new();
        let mut narrow_warn = Vec::new();
        for t in &board.tracks {
            if t.width + 1e-9 < project.design_rules.min_track_width {
                items.push(format!(
                    "track {} (net {}) width {:.3} mm < minimum {:.3} mm",
                    t.id, t.net, t.width, project.design_rules.min_track_width
                ));
            } else {
                let nc = project.netclass_for(&t.net);
                if t.width + 1e-9 < nc.width {
                    narrow_warn.push(format!(
                        "track {} (net {}) width {:.3} mm is narrower than netclass '{}' width {:.3} mm (neck-down)",
                        t.id, t.net, t.width, nc.name, nc.width
                    ));
                }
            }
        }
        warnings.extend(narrow_warn);
        let ok = items.is_empty();
        checks.push(DrcCheck {
            name: "track_width".into(),
            ok,
            detail: if ok {
                format!("{} track(s) meet minimum width {:.3} mm", board.tracks.len(), project.design_rules.min_track_width)
            } else {
                format!("{} track(s) below minimum width", items.len())
            },
            items,
        });
    }

    // 5. Via geometry
    {
        let mut items = Vec::new();
        for v in &board.vias {
            let is_micro = matches!(v.kind, seda_core::ViaKind::Micro);
            // Microvias are laser-drilled adjacent-layer vias: size is governed by
            // stackup/supplier microvia rules, not the through-via netclass minimum.
            if !is_micro && v.diameter + 1e-9 < project.design_rules.min_via_diameter {
                items.push(format!(
                    "via {} diameter {:.3} mm < minimum {:.3} mm",
                    v.id, v.diameter, project.design_rules.min_via_diameter
                ));
            }
            if !is_micro && v.drill + 1e-9 < project.design_rules.min_via_drill {
                items.push(format!(
                    "via {} drill {:.3} mm < minimum {:.3} mm",
                    v.id, v.drill, project.design_rules.min_via_drill
                ));
            }
            if is_micro && v.layer_span(board.copper_count()).len() != 2 {
                items.push(format!(
                    "microvia {} spans {} layer(s); expected exactly two adjacent layers",
                    v.id,
                    v.layer_span(board.copper_count()).len()
                ));
            }
            let ring = (v.diameter - v.drill) / 2.0;
            if ring + 1e-9 < project.design_rules.min_annular_ring {
                items.push(format!(
                    "via {} annular ring {:.3} mm < minimum {:.3} mm",
                    v.id, ring, project.design_rules.min_annular_ring
                ));
            }
            if v.x < 0.0 || v.y < 0.0 {
                // Coordinates can legitimately be negative only if outline is; handled by edge check.
            }
        }
        let ok = items.is_empty();
        checks.push(DrcCheck {
            name: "via_size".into(),
            ok,
            detail: if ok {
                format!("{} via(s) meet size and annular-ring rules", board.vias.len())
            } else {
                format!("{} via violation(s)", items.len())
            },
            items,
        });
    }

    // 4b. Via-in-pad: open via drill holes inside SMD pad copper wick solder during reflow.
    {
        let pads = collect_pads(project, library);
        let mut items_vip: Vec<String> = Vec::new();
        let copper_count = board.copper_count();
        for v in &board.vias {
            let vc = Point2::new(v.x, v.y);
            let hr = v.drill / 2.0;
            let v_layers = v.layer_span(copper_count);
            for p in &pads {
                if !p.smd || p.drill_mm > 0.0 {
                    continue;
                }
                if !p.layers.iter().any(|l| v_layers.contains(l)) {
                    continue;
                }
                let gap = if p.is_circle {
                    dist(vc, p.center) - p.radius
                } else {
                    point_polygon_distance(vc, &p.polygon)
                };
                if gap + 1e-6 < hr {
                    items_vip.push(format!(
                        "via_in_pad: via of net {} at ({:.3}, {:.3}) drill {:.3} overlaps SMD pad {}.{} (net {})",
                        v.net, v.x, v.y, v.drill, p.reference, p.number, p.net
                    ));
                }
            }
        }
        let allow = project.design_rules.allow_via_in_pad;
        let ok = allow || items_vip.is_empty();
        checks.push(DrcCheck {
            name: "via_in_pad".into(),
            ok,
            detail: if ok {
                if allow && !items_vip.is_empty() {
                    format!(
                        "{} via hole(s) in SMD pads allowed (filled/capped via process)",
                        items_vip.len()
                    )
                } else {
                    format!("{} via(s) clear of SMD pad copper", board.vias.len())
                }
            } else {
                format!(
                    "{} via hole(s) overlap SMD pad copper (solder wicking risk)",
                    items_vip.len()
                )
            },
            items: if allow { Vec::new() } else { items_vip },
        });
    }

    // 4c. Via copper to SMD pad copper clearance (opt-in solder-wicking risk check).
    {
        let mut items: Vec<String> = Vec::new();
        let rule = project.design_rules.via_smd_clearance_mm;
        if rule > 0.0 {
            let pads = collect_pads(project, library);
            let copper_count = board.copper_count();
            for v in &board.vias {
                let vc = Point2::new(v.x, v.y);
                let vr = v.diameter / 2.0;
                let v_layers = v.layer_span(copper_count);
                for p in &pads {
                    if !p.smd || p.drill_mm > 0.0 {
                        continue;
                    }
                    if !p.layers.iter().any(|l| v_layers.contains(l)) {
                        continue;
                    }
                    let center_gap = if p.is_circle {
                        dist(vc, p.center) - p.radius
                    } else {
                        point_polygon_distance(vc, &p.polygon)
                    };
                    let gap = center_gap - vr;
                    if gap < rule - 1e-6 {
                        items.push(format!(
                            "via {} (net {}) at ({:.3}, {:.3}) copper clearance {:.3} mm < required {:.3} mm to SMD pad {}.{} (net {})",
                            v.id,
                            if v.net.is_empty() { "<no net>" } else { &v.net },
                            v.x,
                            v.y,
                            gap.max(0.0),
                            rule,
                            p.reference,
                            p.number,
                            if p.net.is_empty() { "<no net>" } else { &p.net },
                        ));
                    }
                }
            }
        }
        let ok = items.is_empty();
        checks.push(DrcCheck {
            name: "via_smd_clearance".into(),
            ok,
            detail: if rule <= 0.0 {
                "disabled (via_smd_clearance_mm = 0)".into()
            } else if ok {
                format!(
                    "{} via(s) respect via-to-SMD-pad clearance {:.3} mm",
                    board.vias.len(),
                    rule
                )
            } else {
                format!("{} via-to-SMD-pad clearance violation(s)", items.len())
            },
            items,
        });
    }

    // 4d. Silkscreen text legibility (minimum height/thickness from design rules).
    {
        let silk_items = silk_text_items(project);
        let min_h = project.design_rules.min_text_height;
        let min_t = project.design_rules.min_text_thickness;
        let mut items: Vec<String> = Vec::new();
        for s in &silk_items {
            let size_bad = !s.size_mm.is_finite() || s.size_mm + 1e-9 < min_h;
            let thick_bad = !s.thickness_mm.is_finite() || s.thickness_mm + 1e-9 < min_t;
            if size_bad || thick_bad {
                items.push(format!(
                    "silkscreen {} on {}: height {:.3} mm (min {:.3}), thickness {:.3} mm (min {:.3})",
                    s.label, s.layer, s.size_mm, min_h, s.thickness_mm, min_t
                ));
            }
        }
        let ok = items.is_empty();
        checks.push(DrcCheck {
            name: "silkscreen_text".into(),
            ok,
            detail: if ok {
                format!(
                    "{} silkscreen text(s) meet minimum height/thickness ({:.2}/{:.2} mm)",
                    silk_items.len(),
                    min_h,
                    min_t
                )
            } else {
                format!("{} silkscreen text violation(s)", items.len())
            },
            items,
        });
    }

    // 4e. Silkscreen ink to exposed pad clearance (opt-in silk_pad_clearance_mm > 0).
    {
        let rule = project.design_rules.silk_pad_clearance_mm;
        let mut items: Vec<String> = Vec::new();
        let silk_items = if rule > 0.0 {
            silk_text_items(project)
        } else {
            Vec::new()
        };
        if rule > 0.0 {
            let pads = collect_pads(project, library);
            let copper_count = board.copper_count();
            let top_idx = 0usize;
            let bot_idx = copper_count.saturating_sub(1);
            // [top side pads, bottom side pads]
            let mut side_pads: [Vec<(String, [f64; 4], Shape)>; 2] = [Vec::new(), Vec::new()];
            for p in &pads {
                let shape = drc_pad_shape(p);
                let bb = shape_bbox(&shape);
                let label = format!(
                    "pad {}.{} (net {})",
                    p.reference,
                    p.number,
                    if p.net.is_empty() { "<no net>" } else { &p.net }
                );
                if p.layers.contains(&top_idx) {
                    side_pads[0].push((label.clone(), bb, shape.clone()));
                }
                if bot_idx != top_idx && p.layers.contains(&bot_idx) {
                    side_pads[1].push((label, bb, shape));
                }
            }
            let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
            for s in &silk_items {
                let side_idx = if s.top { 0 } else { 1 };
                if side_pads[side_idx].is_empty() {
                    continue;
                }
                let ink = silk_text_ink_shapes(&s.text, s.center, s.size_mm, s.rotation, s.mirror_x);
                for shape in &ink {
                    let sbb = shape_bbox(shape);
                    for (pad_label, pbb, pshape) in &side_pads[side_idx] {
                        if !bbox_intersects(sbb, *pbb, rule) {
                            continue;
                        }
                        let gap = shape_distance(shape, pshape).max(0.0);
                        if gap + 1e-9 < rule {
                            let key = (s.label.clone(), pad_label.clone());
                            if seen.insert(key) {
                                items.push(format!(
                                    "silkscreen {} on {} clearance {:.3} mm < required {:.3} mm to {}",
                                    s.label, s.layer, gap, rule, pad_label
                                ));
                            }
                        }
                    }
                }
            }
        }
        let ok = items.is_empty();
        checks.push(DrcCheck {
            name: "silkscreen_over_pad".into(),
            ok,
            detail: if rule <= 0.0 {
                "disabled (silk_pad_clearance_mm = 0)".into()
            } else if ok {
                format!(
                    "{} silkscreen text(s) clear of exposed pads by {:.3} mm",
                    silk_items.len(),
                    rule
                )
            } else {
                format!("{} silkscreen-to-pad clearance violation(s)", items.len())
            },
            items,
        });
    }

    // 5a. Pad annular ring (plated through-hole pads)
    {
        let mut items_out: Vec<String> = Vec::new();
        let pads = collect_pads(project, library);
        let mut plated_count = 0usize;
        let rule = project.design_rules.min_annular_ring;
        for p in &pads {
            if p.smd || !p.plated || p.drill_mm <= 0.0 {
                continue;
            }
            plated_count += 1;
            let ring = (p.width.min(p.height) - p.drill_mm) / 2.0;
            if ring + 1e-9 < rule {
                items_out.push(format!(
                    "pad {}.{} (net {}): annular ring {:.3} mm < minimum {:.3} mm (pad {:.2}x{:.2} mm, drill {:.2} mm)",
                    p.reference,
                    p.number,
                    p.net,
                    ring.max(0.0),
                    rule,
                    p.width,
                    p.height,
                    p.drill_mm
                ));
            }
        }
        let ok = items_out.is_empty();
        checks.push(DrcCheck {
            name: "pad_annular_ring".into(),
            ok,
            detail: if ok {
                format!(
                    "{plated_count} plated through-hole pad(s) meet annular-ring {:.3} mm",
                    rule
                )
            } else {
                format!("{} pad annular-ring violation(s)", items_out.len())
            },
            items: items_out,
        });
    }

    // Build geometric items once for clearance/connectivity/edge.
    let items = build_items(project, library);

    // 5b. Zone fill audit: run the same scanline fill engine as native Gerber export.
    let mut zone_fills: Vec<ZoneFillLayer> = Vec::new();
    {
        let mut items_out: Vec<String> = Vec::new();
        let pads = collect_pads(project, library);
        let copper_count = board.copper_count();
        let mut zone_count = 0usize;
        let mut filled_layers = 0usize;
        let mut region_total = 0usize;
        let mut run_total = 0usize;
        for z in &board.zones {
            if z.keepout {
                continue;
            }
            zone_count += 1;
            if z.polygon.len() < 3 {
                items_out.push(format!("zone '{}': polygon has fewer than 3 points", z.id));
                continue;
            }
            let layers: Vec<usize> = if z.layers.is_empty() {
                (0..copper_count).collect()
            } else {
                z.layers.clone()
            };
            if layers.is_empty() {
                items_out.push(format!("zone '{}': no copper layer assigned", z.id));
                continue;
            }
            for l in layers {
                if l >= copper_count {
                    items_out.push(format!(
                        "zone '{}': layer index {l} is outside the {copper_count}-layer stack",
                        z.id
                    ));
                    continue;
                }
                let layer_name = board.layer_name(l).unwrap_or("?").to_string();
                match zone_fill_runs(project, library, &pads, l, z, DRC_ZONE_STEP_MM) {
                    Ok(runs) => {
                        if runs.is_empty() {
                            items_out.push(format!(
                                "zone '{}' on {layer_name}: no copper fill possible (blocked by clearance/keepout/outline, or smaller than {:.2} mm fill step)",
                                z.id, DRC_ZONE_STEP_MM
                            ));
                            continue;
                        }
                        let (run_region, region_count) = zone_fill_regions(&runs, DRC_ZONE_STEP_MM);
                        filled_layers += 1;
                        region_total += region_count;
                        run_total += runs.len();
                        zone_fills.push(ZoneFillLayer {
                            zone_net: z.net.clone(),
                            layer: l,
                            step_mm: DRC_ZONE_STEP_MM,
                            runs,
                            run_region,
                            region_count,
                            clearance_mm: z.clearance_mm,
                            zone_polygon: z.polygon.clone(),
                        });
                    }
                    Err(e) => {
                        items_out.push(format!(
                            "zone '{}' on {layer_name}: fill audit failed: {e}",
                            z.id
                        ));
                    }
                }
            }
        }
        let ok = items_out.is_empty();
        checks.push(DrcCheck {
            name: "zone_fill".into(),
            ok,
            detail: if zone_count == 0 {
                "no copper zones defined".into()
            } else if ok {
                format!(
                    "{zone_count} copper zone(s), {filled_layers} filled layer(s), {region_total} pour region(s), {run_total} scanline run(s) at {:.2} mm step",
                    DRC_ZONE_STEP_MM
                )
            } else {
                format!(
                    "{} zone fill issue(s) across {zone_count} copper zone(s)",
                    items_out.len()
                )
            },
            items: items_out,
        });
    }

    // 6. Copper clearance
    {
        let mut violations: Vec<String> = Vec::new();
        let n = items.len();
        for i in 0..n {
            for j in (i + 1)..n {
                let a = &items[i];
                let b = &items[j];
                if a.net_key == b.net_key || !layer_intersects(a, b) {
                    continue;
                }
                let ca = project.netclass_for(&a.net).clearance;
                let cb = project.netclass_for(&b.net).clearance;
                let required = ca
                    .max(cb)
                    .max(project.design_rules.min_clearance);
                let d = shape_distance(&a.shape, &b.shape);
                if d + 1e-6 < required {
                    violations.push(format!(
                        "{} <-> {}: clearance {:.3} mm < required {:.3} mm",
                        a.label, b.label, d.max(0.0), required
                    ));
                }
            }
        }
        let ok = violations.is_empty();
        checks.push(DrcCheck {
            name: "clearance".into(),
            ok,
            detail: if ok {
                format!("{} copper primitive(s) meet clearance rules", n)
            } else {
                format!("{} clearance violation(s)", violations.len())
            },
            items: violations,
        });
    }

    // 7. Connectivity (multi-pad nets, tracks/vias/pads and copper zone fill regions)
    {
        let mut items_out = Vec::new();
        let mut by_net: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (i, it) in items.iter().enumerate() {
            if !it.net.is_empty() {
                by_net.entry(it.net.clone()).or_default().push(i);
            }
        }
        let pad_nets = pad_net_map(project, library);
        let mut pads_by_net: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
        for ((rf, pad), net) in &pad_nets {
            pads_by_net
                .entry(net.clone())
                .or_default()
                .push((rf.clone(), pad.clone()));
        }
        let mut checked_nets = 0usize;
        for (net, pad_list) in &pads_by_net {
            if pad_list.len() < 2 {
                continue;
            }
            checked_nets += 1;
            let Some(idx_list) = by_net.get(net) else {
                items_out.push(format!("net '{net}': {} pad(s) have no copper", pad_list.len()));
                continue;
            };
            // One extra DSU node per connected pour region of the zone fills on this net.
            let mut fills_for_net: Vec<usize> = Vec::new();
            let mut region_node: BTreeMap<(usize, usize), usize> = BTreeMap::new();
            let mut pseudo_count = 0usize;
            for (fi, fill) in zone_fills.iter().enumerate() {
                if fill.zone_net != *net {
                    continue;
                }
                fills_for_net.push(fi);
                for r in 0..fill.region_count {
                    region_node.insert((fi, r), idx_list.len() + pseudo_count);
                    pseudo_count += 1;
                }
            }
            // Restrict DSU to this net's item indices plus zone-fill region nodes.
            let mut dsu = Dsu::new(idx_list.len() + pseudo_count);
            for a in 0..idx_list.len() {
                for b in (a + 1)..idx_list.len() {
                    let ia = &items[idx_list[a]];
                    let ib = &items[idx_list[b]];
                    if !layer_intersects(ia, ib) {
                        continue;
                    }
                    if shape_distance(&ia.shape, &ib.shape) <= 0.01 {
                        dsu.union(a, b);
                    }
                }
            }
            // Union same-net copper items with every filled pour region they touch.
            for (pos, &item_idx) in idx_list.iter().enumerate() {
                let item = &items[item_idx];
                for &fi in &fills_for_net {
                    let fill = &zone_fills[fi];
                    if !item.layers.contains(&fill.layer) {
                        continue;
                    }
                    for r in fill_regions_touching(&item.shape, fill) {
                        if let Some(&node) = region_node.get(&(fi, r)) {
                            dsu.union(pos, node);
                        }
                    }
                }
            }
            // Pad indices in this net.
            let pad_positions: Vec<(usize, String, String)> = idx_list
                .iter()
                .enumerate()
                .filter_map(|(pos, &i)| {
                    if items[i].is_pad {
                        let fp_label = items[i].label.clone();
                        let reference = fp_label
                            .strip_prefix("pad ")
                            .and_then(|s| s.split_once('.'))
                            .map(|(r, _)| r.to_string())
                            .unwrap_or_default();
                        let number = fp_label
                            .strip_prefix("pad ")
                            .and_then(|s| s.split_once('.'))
                            .map(|(_, n)| n.to_string())
                            .unwrap_or_default();
                        Some((pos, reference, number))
                    } else {
                        None
                    }
                })
                .collect();
            if pad_positions.is_empty() {
                continue;
            }
            let mut roots: BTreeMap<usize, Vec<String>> = BTreeMap::new();
            for (pos, rf, num) in &pad_positions {
                let r = dsu.find(*pos);
                roots.entry(r).or_default().push(format!("{rf}.{num}"));
            }
            if roots.len() > 1 {
                let groups: Vec<String> = roots
                    .into_values()
                    .map(|mut v| {
                        v.sort();
                        v.join(",")
                    })
                    .collect();
                items_out.push(format!("net '{net}': disconnected pad groups [{}]", groups.join(" | ")));
            }
        }
        let ok = items_out.is_empty();
        checks.push(DrcCheck {
            name: "connectivity".into(),
            ok,
            detail: if ok {
                if zone_fills.is_empty() {
                    format!("{checked_nets} multi-pad net(s) connected by copper")
                } else {
                    format!(
                        "{checked_nets} multi-pad net(s) connected (tracks/vias/pads + {} zone fill layer(s))",
                        zone_fills.len()
                    )
                }
            } else {
                format!(
                    "{} net(s) not fully connected by tracks/vias/zone fills",
                    items_out.len()
                )
            },
            items: items_out,
        });
    }

    // 7a. Isolated copper: zone fill regions with no same-net pad/track/via contact.
    {
        let mut items_out: Vec<String> = Vec::new();
        let mut region_total = 0usize;
        let mut attached_total = 0usize;
        let mut tiny_ignored = 0usize;
        let mut net_zone_layers = 0usize;
        // Scanline fill (0.25 mm grid) produces tiny single/few-cell pockets in dense areas that
        // KiCad island-removal cleans up; only flag islands at or above this area.
        const ISOLATED_COPPER_MIN_AREA_MM2: f64 = 1.0;
        for fill in &zone_fills {
            if fill.zone_net.trim().is_empty() {
                continue; // unassigned (graphic) copper zones are not net pours
            }
            net_zone_layers += 1;
            let net_items: Vec<&Item> = items
                .iter()
                .filter(|it| it.net == fill.zone_net && it.layers.contains(&fill.layer))
                .collect();
            for r in 0..fill.region_count {
                region_total += 1;
                let touches = net_items
                    .iter()
                    .any(|it| fill_regions_touching(&it.shape, fill).contains(&r));
                if touches {
                    attached_total += 1;
                    continue;
                }
                let mut run_count = 0usize;
                let mut sample: Option<(f64, f64)> = None;
                for (ri, &(y, x0, _x1)) in fill.runs.iter().enumerate() {
                    if fill.run_region.get(ri).copied() == Some(r) {
                        run_count += 1;
                        if sample.is_none() {
                            sample = Some((x0, y));
                        }
                    }
                }
                let area = run_count as f64 * fill.step_mm * fill.step_mm;
                if area < ISOLATED_COPPER_MIN_AREA_MM2 {
                    tiny_ignored += 1;
                    continue;
                }
                let layer_name = board.layer_name(fill.layer).unwrap_or("?");
                let loc = sample
                    .map(|(x, y)| format!(" near ({x:.2}, {y:.2})"))
                    .unwrap_or_default();
                items_out.push(format!(
                    "zone '{}' on {} region {} is isolated copper island (approx {:.2} mm^2, no same-net pad/track/via contact){}",
                    fill.zone_net, layer_name, r, area, loc
                ));
            }
        }
        let ok = items_out.is_empty();
        checks.push(DrcCheck {
            name: "isolated_copper".into(),
            ok,
            detail: if net_zone_layers == 0 {
                if zone_fills.is_empty() {
                    "no copper zones defined".into()
                } else {
                    "no net-assigned copper zone fills (unassigned zones skipped)".into()
                }
            } else if ok {
                format!(
                    "{region_total} zone fill region(s) on {} net-assigned layer(s) all connect to same-net copper",
                    net_zone_layers
                )
            } else {
                format!(
                    "{} isolated copper island(s) >= {:.1} mm^2 among {region_total} zone fill region(s) ({} connected, {} tiny fill pocket(s) ignored)",
                    items_out.len(),
                    ISOLATED_COPPER_MIN_AREA_MM2,
                    attached_total,
                    tiny_ignored
                )
            },
            items: items_out,
        });
    }

    // 7a2. Starved thermal: same-net plated THT pads on a zone layer must have >= 2 of the
    // four thermal-relief spokes connected to the pour (zone fill models cross spokes).
    {
        let mut items_out: Vec<String> = Vec::new();
        let pads = collect_pads(project, library);
        let mut checked = 0usize;
        let mut seen: BTreeSet<(String, String, usize)> = BTreeSet::new();
        for fill in &zone_fills {
            if fill.zone_net.trim().is_empty() {
                continue;
            }
            let half = fill.step_mm / 2.0;
            let covered = |pt: Point2| -> bool {
                fill.runs.iter().any(|(ry, x0, x1)| {
                    (pt.y - *ry).abs() <= half + 1e-6
                        && pt.x >= *x0 - half - 1e-6
                        && pt.x <= *x1 + half + 1e-6
                })
            };
            for p in &pads {
                if p.net != fill.zone_net
                    || p.smd
                    || !p.plated
                    || p.drill_mm <= 0.0
                    || !p.layers.contains(&fill.layer)
                {
                    continue;
                }
                if !point_in_polygon(p.center, &fill.zone_polygon) {
                    continue;
                }
                if !seen.insert((p.reference.clone(), p.number.clone(), fill.layer)) {
                    continue;
                }
                checked += 1;
                let rot = p.rotation.to_radians();
                let hx = (rot.cos().abs() * p.width + rot.sin().abs() * p.height) / 2.0;
                let hy = (rot.sin().abs() * p.width + rot.cos().abs() * p.height) / 2.0;
                let clr = fill
                    .clearance_mm
                    .max(project.netclass_for(&p.net).clearance);
                let dx = hx + clr * 0.5;
                let dy = hy + clr * 0.5;
                let c = p.center;
                let dirs = [
                    ("+X", covered(Point2::new(c.x + dx, c.y))),
                    ("-X", covered(Point2::new(c.x - dx, c.y))),
                    ("+Y", covered(Point2::new(c.x, c.y + dy))),
                    ("-Y", covered(Point2::new(c.x, c.y - dy))),
                ];
                let count = dirs.iter().filter(|(_, ok)| *ok).count();
                if count < 2 {
                    let connected: Vec<&str> = dirs
                        .iter()
                        .filter(|(_, ok)| *ok)
                        .map(|(name, _)| *name)
                        .collect();
                    let layer_name = board.layer_name(fill.layer).unwrap_or("?");
                    items_out.push(format!(
                        "pad {}.{} (net {}) on {} has {count} thermal spoke(s) connected ({}); at least 2 required",
                        p.reference,
                        p.number,
                        p.net,
                        layer_name,
                        if connected.is_empty() { "none".to_string() } else { connected.join(",") }
                    ));
                }
            }
        }
        let ok = items_out.is_empty();
        checks.push(DrcCheck {
            name: "starved_thermal".into(),
            ok,
            detail: if checked == 0 {
                "no same-net plated through-hole pads inside zone fills".into()
            } else if ok {
                format!("{checked} plated THT pad thermal connection(s) have >= 2 connected spokes")
            } else {
                format!("{} starved thermal pad connection(s) among {checked} checked", items_out.len())
            },
            items: items_out,
        });
    }

    // 7a3. Reference-plane continuity: outer-layer tracks whose adjacent inner plane has fill
    // must not pass over a wide plane void (>= ~0.5 mm around the segment midpoint).
    {
        let mut items_out: Vec<String> = Vec::new();
        let mut voids_total = 0usize;
        let copper_count = board.copper_count();
        let inner_planes: BTreeSet<usize> = zone_fills
            .iter()
            .filter(|f| !f.zone_net.trim().is_empty())
            .map(|f| f.layer)
            .filter(|l| *l > 0 && *l + 1 < copper_count)
            // A dedicated reference plane carries no routed track segments on that layer.
            // Mixed layers (pour + routed signals, e.g. a GND pour sharing In1 with crossovers)
            // are not treated as reference planes, so pour voids carved by those signals do not
            // raise reference-plane void findings.
            .filter(|l| !board.tracks.iter().any(|t| t.layer == *l))
            .collect();
        let mut checked_segments = 0usize;
        if copper_count >= 4 && !inner_planes.is_empty() {
            let coverage = |layer: usize, pt: Point2| -> bool {
                zone_fills.iter().any(|f| {
                    if f.layer != layer || f.zone_net.trim().is_empty() {
                        return false;
                    }
                    let half = f.step_mm / 2.0;
                    f.runs.iter().any(|(ry, x0, x1)| {
                        (pt.y - *ry).abs() <= half + 1e-6
                            && pt.x >= *x0 - half - 1e-6
                            && pt.x <= *x1 + half + 1e-6
                    })
                })
            };
            for t in &board.tracks {
                if t.net.trim().is_empty() {
                    continue;
                }
                let ref_layer = if t.layer == 0 {
                    Some(1)
                } else if t.layer + 1 == copper_count {
                    Some(copper_count - 2)
                } else {
                    None
                };
                let Some(ref_layer) = ref_layer else { continue };
                if !inner_planes.contains(&ref_layer) {
                    continue;
                }
                for (a, b) in t.segments() {
                    checked_segments += 1;
                    let mid = Point2::new((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
                    // Consider the midpoint referenced only if the plane is solid within
                    // ~0.25 mm (avoids flagging narrow clearance holes around vias).
                    let probes = [
                        mid,
                        Point2::new(mid.x + 0.25, mid.y),
                        Point2::new(mid.x - 0.25, mid.y),
                        Point2::new(mid.x, mid.y + 0.25),
                        Point2::new(mid.x, mid.y - 0.25),
                    ];
                    if probes.iter().any(|p| coverage(ref_layer, *p)) {
                        continue;
                    }
                    voids_total += 1;
                    let layer_name = board.layer_name(t.layer).unwrap_or("?");
                    let ref_name = board.layer_name(ref_layer).unwrap_or("?");
                    items_out.push(format!(
                        "track {} (net {}) on {} crosses a reference-plane void on {} near ({:.2}, {:.2})",
                        t.id, t.net, layer_name, ref_name, mid.x, mid.y
                    ));
                }
            }
        }
        let ok = items_out.is_empty();
        checks.push(DrcCheck {
            name: "reference_plane".into(),
            ok,
            detail: if copper_count < 4 {
                "no inner reference-plane fills (2-layer stackup)".into()
            } else if inner_planes.is_empty() {
                "no dedicated inner reference-plane fills (inner pours absent or shared with routed tracks)".into()
            } else if ok {
                format!("{checked_segments} outer-layer track segment(s) have continuous reference plane beneath")
            } else {
                format!(
                    "{voids_total} outer-layer track segment(s) cross reference-plane voids ({checked_segments} checked)"
                )
            },
            items: items_out,
        });
    }

    // 7a4. Controlled impedance: estimate Z0 from track widths, copper thickness, dielectric
    // stackup (Er/height) and nearest inner reference-plane layers.
    {
        let mut items_out: Vec<String> = Vec::new();
        let mut checked_nets = 0usize;
        let mut checked_groups = 0usize;
        let copper_count = board.copper_count();
        let plane_layers: BTreeSet<usize> = zone_fills
            .iter()
            .filter(|f| !f.zone_net.trim().is_empty())
            .map(|f| f.layer)
            .collect();
        let mut configured = 0usize;
        for nc in &project.netclasses {
            if nc.impedance_ohm.is_some() {
                configured += 1;
            }
        }
        if configured > 0 {
            // Collect unique (net, layer, width) tracks for nets with impedance targets.
            let mut widths: BTreeMap<(String, usize, i64), f64> = BTreeMap::new();
            for t in &board.tracks {
                if t.net.trim().is_empty() {
                    continue;
                }
                let Some(target) = project.netclass_for(&t.net).impedance_ohm else {
                    continue;
                };
                let _ = target;
                let key = (t.net.clone(), t.layer, (t.width * 10000.0).round() as i64);
                widths.entry(key).or_insert(t.width);
            }
            let mut seen_nets: BTreeSet<String> = BTreeSet::new();
            for ((net, layer, _), width) in &widths {
                if !seen_nets.insert(net.clone()) {
                    // counted per net below; still checked per width/layer
                }
                let nc = project.netclass_for(net);
                let Some(target) = nc.impedance_ohm else { continue };
                let tol = nc.impedance_tolerance_pct.unwrap_or(10.0).max(0.1);
                if board.dielectrics.is_empty() {
                    let msg = format!(
                        "net {net} requires {target:.1} ohm but the board has no dielectric stackup (thickness/epsilon_r)"
                    );
                    if !items_out.contains(&msg) {
                        items_out.push(msg);
                    }
                    continue;
                }
                let t = board
                    .copper_layers
                    .iter()
                    .find(|l| l.stack_index == *layer)
                    .map(|l| l.thickness_mm)
                    .unwrap_or(0.035);
                // Nearest plane layer above and below this signal layer.
                let above = plane_layers.iter().filter(|p| **p < *layer).next_back().copied();
                let below = plane_layers.iter().find(|p| **p > *layer).copied();
                let layer_name = board.layer_name(*layer).unwrap_or("?");
                let outer = *layer == 0 || *layer + 1 == copper_count;
                let est: Option<f64> = if !outer {
                    match (above, below) {
                        (Some(pa), Some(pb)) => {
                            let mut total = 0.0;
                            let mut er_sum = 0.0;
                            for d in &board.dielectrics {
                                if d.after_layer >= pa && d.after_layer < pb {
                                    total += d.thickness_mm;
                                    er_sum += d.thickness_mm * d.epsilon_r;
                                }
                            }
                            if total > 0.0 {
                                let er = er_sum / total;
                                checked_groups += 1;
                                crate::stripline_z0(*width, t, total, er)
                            } else {
                                None
                            }
                        }
                        (Some(pa), None) => {
                            let h: f64 = board
                                .dielectrics
                                .iter()
                                .filter(|d| d.after_layer >= pa && d.after_layer < *layer)
                                .map(|d| d.thickness_mm)
                                .sum();
                            let er_w: f64 = board
                                .dielectrics
                                .iter()
                                .filter(|d| d.after_layer >= pa && d.after_layer < *layer)
                                .map(|d| d.thickness_mm * d.epsilon_r)
                                .sum();
                            if h > 0.0 {
                                checked_groups += 1;
                                crate::microstrip_z0(*width, t, h, er_w / h)
                            } else {
                                None
                            }
                        }
                        (None, Some(pb)) => {
                            let h: f64 = board
                                .dielectrics
                                .iter()
                                .filter(|d| d.after_layer >= *layer && d.after_layer < pb)
                                .map(|d| d.thickness_mm)
                                .sum();
                            let er_w: f64 = board
                                .dielectrics
                                .iter()
                                .filter(|d| d.after_layer >= *layer && d.after_layer < pb)
                                .map(|d| d.thickness_mm * d.epsilon_r)
                                .sum();
                            if h > 0.0 {
                                checked_groups += 1;
                                crate::microstrip_z0(*width, t, h, er_w / h)
                            } else {
                                None
                            }
                        }
                        (None, None) => None,
                    }
                } else {
                    let plane = below.or(above);
                    match plane {
                        Some(p) => {
                            let lo = (*layer).min(p);
                            let hi = (*layer).max(p);
                            let h: f64 = board
                                .dielectrics
                                .iter()
                                .filter(|d| d.after_layer >= lo && d.after_layer < hi)
                                .map(|d| d.thickness_mm)
                                .sum();
                            let er_w: f64 = board
                                .dielectrics
                                .iter()
                                .filter(|d| d.after_layer >= lo && d.after_layer < hi)
                                .map(|d| d.thickness_mm * d.epsilon_r)
                                .sum();
                            if h > 0.0 {
                                checked_groups += 1;
                                crate::microstrip_z0(*width, t, h, er_w / h)
                            } else {
                                None
                            }
                        }
                        None => None,
                    }
                };
                let Some(z0) = est else {
                    items_out.push(format!(
                        "net {net} on {layer_name} width {width:.3} mm: cannot estimate Z0 (no dielectric data or no reference-plane layer)"
                    ));
                    continue;
                };
                let dev_pct = (z0 - target).abs() / target * 100.0;
                if dev_pct > tol + 1e-6 {
                    items_out.push(format!(
                        "net {net} on {layer_name} width {width:.3} mm: estimated Z0 {z0:.1} ohm vs target {target:.1} ohm +/-{tol:.1}% (deviation {dev_pct:.1}%)"
                    ));
                }
            }
            checked_nets = seen_nets.len();
        }
        let ok = items_out.is_empty();
        checks.push(DrcCheck {
            name: "impedance".into(),
            ok,
            detail: if configured == 0 {
                "no impedance_ohm limits configured".into()
            } else if ok {
                format!(
                    "{checked_nets} impedance-controlled net(s), {checked_groups} width/layer group(s) within tolerance"
                )
            } else {
                format!(
                    "{} impedance finding(s) across {checked_nets} net(s) / {checked_groups} estimated group(s)",
                    items_out.len()
                )
            },
            items: items_out,
        });
    }

    // 7b. Dangling track endpoints (stub detection)
    {
        let mut items_out: Vec<String> = Vec::new();
        let pads = collect_pads(project, library);
        let copper_count = board.copper_count();
        for t in &board.tracks {
            if t.net.trim().is_empty() {
                continue; // graphic copper without a net is not checked
            }
            let segs = t.segments();
            if segs.is_empty() {
                continue;
            }
            let start = segs[0].0;
            let end = segs[segs.len() - 1].1;
            if dist(start, end) <= 1e-6 {
                continue; // closed loop
            }
            let endpoints = [(start, 0usize), (end, segs.len() - 1)];
            for (p, adj_idx) in endpoints {
                let mut connected = false;
                // Same-net pads on this layer.
                for pad in &pads {
                    if pad.net != t.net || !pad.layers.contains(&t.layer) {
                        continue;
                    }
                    let touch = if pad.is_circle {
                        dist(p, pad.center) <= pad.radius + t.width / 2.0 + 0.02
                    } else if pad.polygon.len() >= 3 {
                        point_polygon_distance(p, &pad.polygon) <= t.width / 2.0 + 0.02
                    } else {
                        false
                    };
                    if touch {
                        connected = true;
                        break;
                    }
                }
                // Same-net vias spanning this layer.
                if !connected {
                    for v in &board.vias {
                        if v.net != t.net || !v.layer_span(copper_count).contains(&t.layer) {
                            continue;
                        }
                        if dist(p, Point2::new(v.x, v.y))
                            <= v.diameter / 2.0 + t.width / 2.0 + 0.02
                        {
                            connected = true;
                            break;
                        }
                    }
                }
                // Other track segments (other tracks, or non-adjacent own segments).
                if !connected {
                    'seg_scan: for u in &board.tracks {
                        if u.net != t.net || u.layer != t.layer {
                            continue;
                        }
                        for (si, (a, b)) in u.segments().iter().enumerate() {
                            if u.id == t.id && si == adj_idx {
                                continue;
                            }
                            if point_seg_distance(p, *a, *b)
                                <= (t.width + u.width) / 2.0 + 0.02
                            {
                                connected = true;
                                break 'seg_scan;
                            }
                        }
                    }
                }
                // Same-net zone fill on this layer.
                if !connected {
                    let half = DRC_ZONE_STEP_MM / 2.0;
                    for fill in &zone_fills {
                        if fill.zone_net != t.net || fill.layer != t.layer {
                            continue;
                        }
                        if fill.runs.iter().any(|(y, x0, x1)| {
                            (p.y - *y).abs() <= half + 0.02
                                && p.x >= x0 - half - 0.02
                                && p.x <= x1 + half + 0.02
                        }) {
                            connected = true;
                            break;
                        }
                    }
                }
                if !connected {
                    let layer_name = board.layer_name(t.layer).unwrap_or("?");
                    items_out.push(format!(
                        "track {} (net {}) endpoint ({:.3}, {:.3}) on {} is dangling (not connected to a pad, via, track or zone fill)",
                        t.id, t.net, p.x, p.y, layer_name
                    ));
                }
            }
        }
        let ok = items_out.is_empty();
        checks.push(DrcCheck {
            name: "dangling_tracks".into(),
            ok,
            detail: if ok {
                format!("{} track(s) have no dangling endpoints", board.tracks.len())
            } else {
                format!("{} dangling track endpoint(s)", items_out.len())
            },
            items: items_out,
        });
    }

    // 8. Keepout zones: no copper primitive may overlap a keepout polygon on its layers.
    {
        let mut items_out: Vec<String> = Vec::new();
        let keepouts: Vec<&seda_core::Zone> = board.zones.iter().filter(|z| z.keepout).collect();
        for z in &keepouts {
            let layers: BTreeSet<usize> = if z.layers.is_empty() {
                (0..board.copper_count()).collect()
            } else {
                z.layers.iter().copied().collect()
            };
            for it in &items {
                if it.layers.is_empty() || !it.layers.iter().any(|l| layers.contains(l)) {
                    continue;
                }
                if shape_overlaps_polygon(&it.shape, &z.polygon) {
                    items_out.push(format!("{} overlaps keepout zone '{}'", it.label, z.id));
                }
            }
        }
        let ok = items_out.is_empty();
        checks.push(DrcCheck {
            name: "keepout".into(),
            ok,
            detail: if keepouts.is_empty() {
                "no keepout zones defined".into()
            } else if ok {
                format!("{} keepout zone(s) clear of copper", keepouts.len())
            } else {
                format!("{} copper item(s) overlap keepout zones", items_out.len())
            },
            items: items_out,
        });
    }

    // 9. Drill hole clearance (PTH/NPTH pad holes and via holes vs copper + each other)
    {
        struct Hole {
            x: f64,
            y: f64,
            r: f64,
            net_key: String,
            plated: bool,
            own_label: String,
            label: String,
        }
        let pads = collect_pads(project, library);
        let mut holes: Vec<Hole> = Vec::new();
        for (vi, v) in board.vias.iter().enumerate() {
            let net_key = if v.net.is_empty() {
                format!("__nc_via_{vi}")
            } else {
                v.net.clone()
            };
            holes.push(Hole {
                x: v.x,
                y: v.y,
                r: v.drill / 2.0,
                net_key,
                plated: true,
                own_label: format!("via {} (net {})", v.id, v.net),
                label: format!("via hole {}", v.id),
            });
        }
        for p in &pads {
            if p.smd || p.drill_mm <= 0.0 {
                continue;
            }
            let net_key = if !p.plated {
                format!("__npth_{}_{}", p.reference, p.number)
            } else if p.net.is_empty() {
                format!("__nc_pad_{}_{}", p.reference, p.number)
            } else {
                p.net.clone()
            };
            holes.push(Hole {
                x: p.center.x,
                y: p.center.y,
                r: p.drill_mm / 2.0,
                net_key,
                plated: p.plated,
                own_label: format!("pad {}.{}", p.reference, p.number),
                label: format!("hole {}.{}", p.reference, p.number),
            });
        }
        let mut items_out: Vec<String> = Vec::new();
        let hole_req = project.design_rules.hole_clearance;
        for h in &holes {
            let circle = Shape::Circle {
                c: Point2::new(h.x, h.y),
                r: h.r,
            };
            for it in &items {
                if it.layers.is_empty() {
                    continue;
                }
                if it.label == h.own_label {
                    continue;
                }
                if h.plated && it.net_key == h.net_key {
                    // Same-net copper may legitimately merge into the pad/via copper.
                    continue;
                }
                let d = shape_distance(&circle, &it.shape);
                if d + 1e-6 < hole_req {
                    items_out.push(format!(
                        "{} <-> {}: hole-to-copper {:.3} mm < required {:.3} mm",
                        h.label,
                        it.label,
                        d.max(0.0),
                        hole_req
                    ));
                }
            }
        }
        // Hole-to-hole spacing.
        for i in 0..holes.len() {
            for j in (i + 1)..holes.len() {
                let a = &holes[i];
                let b = &holes[j];
                let d = dist(Point2::new(a.x, a.y), Point2::new(b.x, b.y)) - a.r - b.r;
                if d + 1e-6 < hole_req {
                    items_out.push(format!(
                        "{} <-> {}: hole-to-hole {:.3} mm < required {:.3} mm",
                        a.label,
                        b.label,
                        d.max(0.0),
                        hole_req
                    ));
                }
            }
        }
        let ok = items_out.is_empty();
        checks.push(DrcCheck {
            name: "hole_clearance".into(),
            ok,
            detail: if ok {
                format!("{} drill hole(s) respect hole clearance {:.3} mm", holes.len(), hole_req)
            } else {
                format!("{} hole clearance violation(s)", items_out.len())
            },
            items: items_out,
        });
    }

    // 10. Board edge clearance for copper (pads, tracks, vias; outline + cutouts)
    {
        let mut items_out: Vec<String> = Vec::new();
        let pads = collect_pads(project, library);
        let copper_pad_count = pads.iter().filter(|p| !p.layers.is_empty()).count();
        let edge_req = project.design_rules.copper_edge_clearance;
        if outline.len() >= 3 {
            let edges = board_edge_segments(board);
            let outline_edges: Vec<(Point2, Point2)> = (0..outline.len())
                .map(|i| (outline[i], outline[(i + 1) % outline.len()]))
                .collect();
            let edge_dist = |p: Point2| point_edge_distance(p, &edges);
            let outline_dist = |p: Point2| point_edge_distance(p, &outline_edges);
            let inside_outline = |p: Point2| {
                point_in_polygon(p, outline) || outline_dist(p) <= 0.01
            };
            let in_cutout = |p: Point2| {
                board
                    .cutouts
                    .iter()
                    .any(|c| c.len() >= 3 && point_in_polygon(p, c))
            };
            for t in &board.tracks {
                let segs = t.segments();
                let mut outside = false;
                let mut flagged = false;
                for (a, b) in &segs {
                    if !inside_outline(*a) || !inside_outline(*b) {
                        if outline_dist(*a) > 0.01 || outline_dist(*b) > 0.01 {
                            outside = true;
                        }
                    }
                    let mid = Point2::new((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
                    if in_cutout(*a) || in_cutout(mid) || in_cutout(*b) {
                        outside = true;
                    }
                    if !flagged {
                        let d = segment_edge_distance(*a, *b, &edges) - t.width / 2.0;
                        if d + 1e-6 < edge_req {
                            items_out.push(format!(
                                "track {} (net {}) copper-to-edge {:.3} mm < required {:.3} mm",
                                t.id,
                                t.net,
                                d.max(0.0),
                                edge_req
                            ));
                            flagged = true;
                        }
                    }
                }
                if outside {
                    items_out.push(format!(
                        "track {} (net {}) lies outside the board outline or inside a cutout",
                        t.id, t.net
                    ));
                }
            }
            {
                for v in &board.vias {
                    let c = Point2::new(v.x, v.y);
                    if !inside_outline(c) || in_cutout(c) {
                        items_out.push(format!(
                            "via {} (net {}) lies outside the board outline or inside a cutout",
                            v.id, v.net
                        ));
                        continue;
                    }
                    let d = edge_dist(c) - v.diameter / 2.0;
                    if d + 1e-6 < edge_req {
                        items_out.push(format!(
                            "via {} (net {}) copper-to-edge {:.3} mm < required {:.3} mm",
                            v.id,
                            v.net,
                            d.max(0.0),
                            edge_req
                        ));
                    }
                }
            }
            {
                for p in &pads {
                    if p.layers.is_empty() {
                        continue;
                    }
                    let label = format!("pad {}.{}", p.reference, p.number);
                    let inside;
                    let d;
                    if p.is_circle {
                        inside = inside_outline(p.center) && !in_cutout(p.center);
                        d = edge_dist(p.center) - p.radius;
                    } else if p.polygon.len() >= 3 {
                        inside = p.polygon.iter().all(|q| inside_outline(*q))
                            && !p.polygon.iter().any(|q| in_cutout(*q));
                        d = polygon_edge_distance(&p.polygon, &edges);
                    } else {
                        continue;
                    }
                    if !inside {
                        items_out.push(format!(
                            "{label} (net {}) lies outside the board outline or inside a cutout",
                            p.net
                        ));
                    } else if d + 1e-6 < edge_req {
                        items_out.push(format!(
                            "{label} (net {}) copper-to-edge {:.3} mm < required {:.3} mm",
                            p.net,
                            d.max(0.0),
                            edge_req
                        ));
                    }
                }
            }
        }
        let ok = items_out.is_empty();
        checks.push(DrcCheck {
            name: "board_edge_clearance".into(),
            ok,
            detail: if outline.len() < 3 {
                "skipped (no outline)".into()
            } else if ok {
                format!(
                    "{copper_pad_count} copper pad(s), {} track(s), {} via(s) respect copper-to-edge {:.2} mm (outline + cutouts)",
                    board.tracks.len(),
                    board.vias.len(),
                    edge_req
                )
            } else {
                format!("{} board-edge violation(s)", items_out.len())
            },
            items: items_out,
        });
    }

    // 10b. Drill hole edge clearance (PTH/NPTH pad holes and via holes vs outline + cutouts)
    {
        let mut items_out: Vec<String> = Vec::new();
        let pads = collect_pads(project, library);
        let rule = project.design_rules.hole_to_board_edge;
        let mut hole_count = 0usize;
        if outline.len() >= 3 {
            let edges = board_edge_segments(board);
            let outline_edges: Vec<(Point2, Point2)> = (0..outline.len())
                .map(|i| (outline[i], outline[(i + 1) % outline.len()]))
                .collect();
            let edge_dist = |p: Point2| point_edge_distance(p, &edges);
            let outline_dist = |p: Point2| point_edge_distance(p, &outline_edges);
            let inside_outline = |p: Point2| {
                point_in_polygon(p, outline) || outline_dist(p) <= 0.01
            };
            let in_cutout = |p: Point2| {
                board
                    .cutouts
                    .iter()
                    .any(|c| c.len() >= 3 && point_in_polygon(p, c))
            };
            let mut holes: Vec<(String, Point2, f64)> = Vec::new();
            for v in &board.vias {
                holes.push((
                    format!("via {} (net {})", v.id, v.net),
                    Point2::new(v.x, v.y),
                    v.drill / 2.0,
                ));
            }
            for p in &pads {
                if p.smd || p.drill_mm <= 0.0 {
                    continue;
                }
                let label = if p.number.trim().is_empty() {
                    format!("hole {}", p.reference)
                } else {
                    format!("hole {}.{}", p.reference, p.number)
                };
                holes.push((label, p.center, p.drill_mm / 2.0));
            }
            hole_count = holes.len();
            for (label, center, radius) in &holes {
                if !inside_outline(*center) || in_cutout(*center) {
                    items_out.push(format!(
                        "{label} lies outside the board outline or inside a cutout"
                    ));
                    continue;
                }
                let d = edge_dist(*center) - *radius;
                if d + 1e-6 < rule {
                    items_out.push(format!(
                        "{label}: hole-to-edge {:.3} mm < required {:.3} mm",
                        d.max(0.0),
                        rule
                    ));
                }
            }
        }
        let ok = items_out.is_empty();
        checks.push(DrcCheck {
            name: "hole_to_board_edge".into(),
            ok,
            detail: if outline.len() < 3 {
                "skipped (no outline)".into()
            } else if ok {
                format!("{hole_count} drill hole(s) respect hole-to-edge {:.2} mm (outline + cutouts)", rule)
            } else {
                format!("{} hole edge violation(s)", items_out.len())
            },
            items: items_out,
        });
    }

    // 11. Net length limits (netclass `max_length_mm`) and differential-pair skew
    //     (`max_skew_mm` on `_P`/`_N` or `+`/`-` pairs).
    {
        let mut lengths: BTreeMap<String, f64> = BTreeMap::new();
        for t in &board.tracks {
            if t.net.is_empty() {
                continue;
            }
            let len: f64 = t.segments().iter().map(|(a, b)| dist(*a, *b)).sum();
            *lengths.entry(t.net.clone()).or_insert(0.0) += len;
        }
        let pads = collect_pads(project, library);
        let mut copper_nets: BTreeSet<String> = lengths.keys().cloned().collect();
        for p in &pads {
            if !p.net.is_empty() && !p.layers.is_empty() {
                copper_nets.insert(p.net.clone());
            }
        }
        for v in &board.vias {
            if !v.net.is_empty() {
                copper_nets.insert(v.net.clone());
            }
        }

        let mut items_out: Vec<String> = Vec::new();
        let mut limited_classes = 0usize;
        for c in &project.netclasses {
            let Some(limit) = c.max_length_mm else { continue };
            limited_classes += 1;
            let mut nets: Vec<&String> = lengths
                .keys()
                .filter(|n| project.netclass_for(n).name == c.name)
                .collect();
            nets.sort();
            for net in nets {
                let len = lengths.get(net).copied().unwrap_or(0.0);
                if len > limit + 1e-6 {
                    items_out.push(format!(
                        "net {net} routed length {len:.3} mm exceeds netclass '{}' max_length_mm {limit:.3} mm",
                        c.name
                    ));
                }
            }
        }
        let ok = items_out.is_empty();
        checks.push(DrcCheck {
            name: "net_length".into(),
            ok,
            detail: if limited_classes == 0 {
                format!(
                    "no max_length_mm limits configured ({} routed net(s) measured from track segments)",
                    lengths.len()
                )
            } else if ok {
                format!(
                    "{} routed net(s) within {} class max_length_mm limit(s) ({} net(s) with track length)",
                    lengths.len(),
                    limited_classes,
                    lengths.len()
                )
            } else {
                format!("{} net length violation(s)", items_out.len())
            },
            items: items_out,
        });

        // Differential pairs by conventional suffixes.
        let mut pairs: Vec<(String, String)> = Vec::new();
        for net in &copper_nets {
            let partner = if let Some(base) = net.strip_suffix("_P") {
                Some(format!("{base}_N"))
            } else if let Some(base) = net.strip_suffix("_DP") {
                Some(format!("{base}_DM"))
            } else if let Some(base) = net.strip_suffix('+') {
                Some(format!("{base}-"))
            } else {
                None
            };
            if let Some(pn) = partner {
                if copper_nets.contains(&pn) {
                    pairs.push((net.clone(), pn));
                }
            }
        }
        pairs.sort();
        let mut pair_items: Vec<String> = Vec::new();
        let mut checked = 0usize;
        let mut max_skew = 0.0f64;
        for (pnet, nnet) in &pairs {
            let cp = project.netclass_for(pnet);
            let cn = project.netclass_for(nnet);
            let limit = match (cp.max_skew_mm, cn.max_skew_mm) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (Some(a), None) => Some(a),
                (None, Some(b)) => Some(b),
                (None, None) => None,
            };
            let Some(limit) = limit else { continue };
            checked += 1;
            let lp = lengths.get(pnet).copied().unwrap_or(0.0);
            let ln = lengths.get(nnet).copied().unwrap_or(0.0);
            let skew = (lp - ln).abs();
            max_skew = max_skew.max(skew);
            if skew > limit + 1e-6 {
                pair_items.push(format!(
                    "pair {pnet}/{nnet}: routed length skew {skew:.3} mm exceeds max_skew_mm {limit:.3} mm ({pnet} {lp:.3} mm, {nnet} {ln:.3} mm)"
                ));
            }
        }
        let ok = pair_items.is_empty();
        checks.push(DrcCheck {
            name: "diff_pair".into(),
            ok,
            detail: if checked == 0 {
                format!(
                    "no max_skew_mm limits configured ({} candidate pair(s) detected by `_P/_N`, `_DP/_DM` or `+/-` names)",
                    pairs.len()
                )
            } else if ok {
                format!(
                    "{checked} of {} candidate pair(s) checked against max_skew_mm; max skew {max_skew:.3} mm",
                    pairs.len()
                )
            } else {
                format!("{} diff-pair skew violation(s)", pair_items.len())
            },
            items: pair_items,
        });
    }

    // 11b. Track current capacity (netclass `max_current_a`, IPC-2221 at 10 C rise).
    {
        let mut items: Vec<String> = Vec::new();
        let mut checked = 0usize;
        let copper_count = board.copper_count();
        for t in &board.tracks {
            if t.net.trim().is_empty() {
                continue;
            }
            let Some(limit) = project.netclass_for(&t.net).max_current_a else {
                continue;
            };
            checked += 1;
            let layer_idx = t.layer.min(copper_count.saturating_sub(1));
            let external = layer_idx == 0 || layer_idx + 1 == copper_count;
            let thickness = board
                .copper_layers
                .iter()
                .find(|l| l.stack_index == layer_idx)
                .map(|l| l.thickness_mm)
                .filter(|v| v.is_finite() && *v > 0.0)
                .unwrap_or(0.035);
            let capacity =
                ipc2221_capacity_a(t.width, thickness, external, DRC_CURRENT_TEMP_RISE_C);
            if capacity + 1e-9 < limit {
                let layer_name = board.layer_name(layer_idx).unwrap_or("?");
                items.push(format!(
                    "track {} (net {}) on {} width {:.3} mm: IPC-2221 capacity {:.2} A < required max_current_a {:.2} A ({} layer, {:.3} mm Cu, dT {:.0} C)",
                    t.id,
                    t.net,
                    layer_name,
                    t.width,
                    capacity,
                    limit,
                    if external { "external" } else { "internal" },
                    thickness,
                    DRC_CURRENT_TEMP_RISE_C
                ));
            }
        }
        let ok = items.is_empty();
        checks.push(DrcCheck {
            name: "track_current_capacity".into(),
            ok,
            detail: if checked == 0 {
                "no max_current_a limits configured".into()
            } else if ok {
                format!(
                    "{checked} track(s) meet netclass max_current_a limits (IPC-2221, dT {:.0} C)",
                    DRC_CURRENT_TEMP_RISE_C
                )
            } else {
                format!("{} track current-capacity violation(s)", items.len())
            },
            items,
        });
    }

    // 12. Solder-mask web between different-net pads on the same outer side.
    {
        let mut items_out: Vec<String> = Vec::new();
        let rule = project.design_rules.solder_mask_web_mm;
        if rule > 0.0 {
            let pads = collect_pads(project, library);
            let top = 0usize;
            let bottom = project.board.copper_count().saturating_sub(1);
            let shapes: Vec<Shape> = pads
                .iter()
                .map(|p| {
                    if p.is_circle {
                        Shape::Circle {
                            c: p.center,
                            r: p.radius,
                        }
                    } else {
                        Shape::Poly {
                            pts: p.polygon.clone(),
                        }
                    }
                })
                .collect();
            let bboxes: Vec<[f64; 4]> = shapes.iter().map(shape_bbox).collect();
            let n = pads.len();
            for i in 0..n {
                let a = &pads[i];
                if a.layers.is_empty() || a.polygon.len() < 3 && !a.is_circle {
                    continue;
                }
                for j in (i + 1)..n {
                    let b = &pads[j];
                    if b.layers.is_empty() {
                        continue;
                    }
                    // Only pads with mask openings (copper pads) on a shared outer side.
                    let shared_side = (a.layers.contains(&top) && b.layers.contains(&top))
                        || (a.layers.contains(&bottom) && b.layers.contains(&bottom));
                    if !shared_side {
                        continue;
                    }
                    if a.net == b.net {
                        continue;
                    }
                    if !bbox_intersects(bboxes[i], bboxes[j], rule + 0.01) {
                        continue;
                    }
                    let gap = shape_distance(&shapes[i], &shapes[j]);
                    if gap < rule - 1e-6 {
                        items_out.push(format!(
                            "pads {}.{} (net {}) and {}.{} (net {}): solder-mask web {:.3} mm < required {:.3} mm",
                            a.reference,
                            a.number,
                            if a.net.is_empty() { "<no net>" } else { &a.net },
                            b.reference,
                            b.number,
                            if b.net.is_empty() { "<no net>" } else { &b.net },
                            gap.max(0.0),
                            rule
                        ));
                    }
                }
            }
        }
        let ok = items_out.is_empty();
        checks.push(DrcCheck {
            name: "solder_mask_web".into(),
            ok,
            detail: if rule <= 0.0 {
                "disabled (solder_mask_web_mm = 0)".into()
            } else if ok {
                format!("different-net outer pads respect solder-mask web {rule:.3} mm")
            } else {
                format!("{} solder-mask web violation(s)", items_out.len())
            },
            items: items_out,
        });
    }

    // Apply audited DRC waivers: matching items are removed from checks, recorded in
    // `waived`, and a check whose items are all waived becomes passing.
    let mut waived: Vec<DrcWaivedItem> = Vec::new();
    if !project.drc_waivers.is_empty() {
        for check in &mut checks {
            if check.items.is_empty() {
                continue;
            }
            let before = check.items.len();
            let mut kept: Vec<String> = Vec::with_capacity(before);
            for item in check.items.drain(..) {
                let matched = project.drc_waivers.iter().find(|w| {
                    (w.check == "*" || w.check == check.name)
                        && (w.contains.is_empty() || item.contains(&w.contains))
                });
                match matched {
                    Some(w) => waived.push(DrcWaivedItem {
                        check: check.name.clone(),
                        item,
                        waiver_id: w.id.clone(),
                        reason: w.reason.clone(),
                    }),
                    None => kept.push(item),
                }
            }
            let removed = before - kept.len();
            check.items = kept;
            if removed > 0 {
                if check.items.is_empty() {
                    check.ok = true;
                }
                check.detail = format!("{} ({removed} item(s) waived)", check.detail);
            }
        }
    }
    let waived_count = waived.len();
    let errors = checks.iter().filter(|c| !c.ok).count();
    DrcReport {
        ok: errors == 0,
        errors,
        checks,
        warnings,
        waived,
        waived_count,
    }
}

/// Auto-clean silkscreen references: hide (`silk_ref = false`) the reference text of every
/// footprint whose rendered text ink comes within `clearance_mm` of exposed pad copper on the
/// same board side. The reference stays in BOM/CPL and on the Fab layer; returns the list of
/// hidden references.
pub fn auto_hide_overlapping_silk_refs(
    project: &mut Project,
    library: &Library,
    clearance_mm: f64,
) -> Vec<String> {
    let pads = collect_pads(project, library);
    let clearance = clearance_mm.max(0.0);
    let bottom_layer = project.board.copper_count().saturating_sub(1);
    let mut hidden: Vec<String> = Vec::new();
    for fp in &mut project.board.footprints {
        // Board-only footprints (e.g. mounting holes H1..H4) also print reference text, so
        // they are included in the cleanup as well.
        if !fp.silk_ref || fp.reference.trim().is_empty() {
            continue;
        }
        let (anchor, rotation) = silk_ref_pose(fp);
        // Match the DRC silkscreen model: the reference text box is vertically centred half a
        // text height above the anchor point.
        let size = 0.9_f64;
        let box_h = 7.0 * (size / 7.0).max(0.05);
        let ink = silk_text_ink_shapes(
            &fp.reference,
            Point2::new(anchor.x, anchor.y - box_h / 2.0),
            size,
            rotation,
            fp.side == seda_core::Side::Bottom,
        );
        if ink.is_empty() {
            continue;
        }
        let mut overlaps = false;
        for pad in &pads {
            let on_side = (fp.side == seda_core::Side::Top && pad.layers.contains(&0))
                || (fp.side == seda_core::Side::Bottom && pad.layers.contains(&bottom_layer));
            if !on_side {
                continue;
            }
            let pad_shape = if pad.is_circle {
                Shape::Circle { c: pad.center, r: pad.radius }
            } else if pad.polygon.len() >= 3 {
                Shape::Poly { pts: pad.polygon.clone() }
            } else {
                continue;
            };
            if ink.iter().any(|s| shape_distance(s, &pad_shape) <= clearance) {
                overlaps = true;
                break;
            }
        }
        if overlaps {
            fp.silk_ref = false;
            hidden.push(fp.reference.clone());
        }
    }
    hidden
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zone_fill_regions_splits_and_joins_runs() {
        let runs = vec![
            (0.0, 0.0, 2.0),
            (0.25, 0.0, 2.0),
            (0.25, 5.0, 6.0),
            (0.5, 0.0, 1.0),
            (0.5, 5.0, 6.0),
            (0.75, 10.0, 11.0),
        ];
        let (regions, count) = zone_fill_regions(&runs, 0.25);
        assert_eq!(count, 3);
        assert_eq!(regions[0], regions[1]);
        assert_eq!(regions[1], regions[3]);
        assert_eq!(regions[2], regions[4]);
        assert_ne!(regions[0], regions[2], "same-row runs separated by a blocked gap stay separate");
        assert_ne!(regions[0], regions[5], "a far row does not connect");
    }

    #[test]
    fn via_in_pad_rule_accepts_filled_capped_via_process() {
        let lib = Library::builtin();
        let mut project = Project::new("vip");
        crate::set_outline_rect(&mut project, 0.0, 0.0, 40.0, 30.0).unwrap();
        crate::add_board_footprint(
            &mut project,
            &lib,
            "R_0603",
            Some("R1"),
            10.0,
            10.0,
            0.0,
            None,
            false,
        )
        .unwrap();
        let pads = collect_pads(&project, &lib);
        let pad = pads.iter().find(|p| p.smd && p.layers.contains(&0)).unwrap();
        crate::add_via(
            &mut project,
            "VCC",
            pad.center.x,
            pad.center.y,
            Some(0.8),
            Some(0.4),
        )
        .unwrap();
        let report = run_drc(&project, &lib);
        let check = report
            .checks
            .iter()
            .find(|c| c.name == "via_in_pad")
            .unwrap();
        assert!(!check.ok, "{check:?}");
        assert!(!check.items.is_empty());

        project.design_rules.allow_via_in_pad = true;
        let report = run_drc(&project, &lib);
        let check = report
            .checks
            .iter()
            .find(|c| c.name == "via_in_pad")
            .unwrap();
        assert!(check.ok, "{check:?}");
        assert!(check.items.is_empty());
        assert!(
            check.detail.contains("allowed (filled/capped via process)"),
            "{}",
            check.detail
        );
    }

    #[test]
    fn track_current_capacity_uses_ipc2221_and_netclass_limit() {
        // IPC-2221 sanity: 1 mm wide, 1 oz (0.035 mm) external at 10 C rise is ~2.4 A;
        // internal layers have half the external coefficient (~1.2 A).
        let ext = ipc2221_capacity_a(1.0, 0.035, true, 10.0);
        let int = ipc2221_capacity_a(1.0, 0.035, false, 10.0);
        assert!((ext - 2.39).abs() < 0.05, "external capacity {ext}");
        assert!((int - 1.195).abs() < 0.03, "internal capacity {int}");
        assert!(ipc2221_capacity_a(2.0, 0.035, true, 10.0) > ext * 1.6);

        let lib = Library::builtin();
        let mut project = Project::new("current");
        crate::set_outline_rect(&mut project, 0.0, 0.0, 40.0, 30.0).unwrap();
        let mut nc = seda_core::NetClass::default();
        nc.name = "POWER".into();
        nc.nets = vec!["VCC".into()];
        nc.max_current_a = Some(2.0);
        project.netclasses.push(nc);
        project.board.tracks.push(seda_core::Track {
            id: "t1".into(),
            net: "VCC".into(),
            layer: 0,
            width: 0.2,
            points: vec![Point2::new(5.0, 10.0), Point2::new(15.0, 10.0)],
            locked: false,
        });
        let report = run_drc(&project, &lib);
        let check = report
            .checks
            .iter()
            .find(|c| c.name == "track_current_capacity")
            .unwrap();
        assert!(!check.ok, "{check:?}");
        assert!(
            check.items[0].contains("IPC-2221 capacity") && check.items[0].contains("max_current_a 2.00 A"),
            "{:?}",
            check.items
        );
        project.board.tracks[0].width = 2.0;
        let report = run_drc(&project, &lib);
        let check = report
            .checks
            .iter()
            .find(|c| c.name == "track_current_capacity")
            .unwrap();
        assert!(check.ok, "{:?}", check.items);
    }

    #[test]
    fn silkscreen_checks_detect_small_text_and_pad_overlap() {
        let lib = Library::builtin();
        let mut project = Project::new("silk");
        crate::set_outline_rect(&mut project, 0.0, 0.0, 40.0, 30.0).unwrap();
        crate::add_board_footprint(
            &mut project,
            &lib,
            "R_0603",
            Some("R1"),
            10.0,
            10.0,
            0.0,
            None,
            false,
        )
        .unwrap();
        crate::add_board_text(&mut project, "X", 30.0, 25.0, Some("F.SilkS"), Some(0.4)).unwrap();
        let report = run_drc(&project, &lib);
        let text_check = report
            .checks
            .iter()
            .find(|c| c.name == "silkscreen_text")
            .unwrap();
        assert!(!text_check.ok, "{text_check:?}");
        assert!(
            text_check.items.iter().any(|i| i.contains("height 0.400")),
            "{:?}",
            text_check.items
        );
        let over = report
            .checks
            .iter()
            .find(|c| c.name == "silkscreen_over_pad")
            .unwrap();
        assert!(over.ok, "disabled by default: {over:?}");
        assert!(over.detail.contains("disabled"), "{}", over.detail);

        // Enable the opt-in rule and place text directly on the R_0603 pads.
        project.design_rules.silk_pad_clearance_mm = 0.2;
        crate::add_board_text(&mut project, "A", 10.0, 11.0, Some("F.SilkS"), Some(1.0)).unwrap();
        let report = run_drc(&project, &lib);
        let over = report
            .checks
            .iter()
            .find(|c| c.name == "silkscreen_over_pad")
            .unwrap();
        assert!(!over.ok, "{over:?}");
        assert!(
            over.items
                .iter()
                .any(|i| i.contains("silkscreen text 'A'") && i.contains("pad R1.")),
            "{:?}",
            over.items
        );

        // Bottom-side silk must not be checked against top-side pads.
        let mut bottom = project.clone();
        bottom.board.texts.clear();
        crate::add_board_text(&mut bottom, "A", 10.0, 11.0, Some("B.SilkS"), Some(1.0)).unwrap();
        let r = run_drc(&bottom, &lib);
        let over_bottom = r
            .checks
            .iter()
            .find(|c| c.name == "silkscreen_over_pad")
            .unwrap();
        assert!(over_bottom.ok, "{:?}", over_bottom.items);

        // Raising min_text_height flags the fixed 0.9 mm footprint reference label.
        let mut strict = project.clone();
        strict.board.texts.clear();
        strict.design_rules.silk_pad_clearance_mm = 0.0;
        strict.design_rules.min_text_height = 1.0;
        let r = run_drc(&strict, &lib);
        let t = r
            .checks
            .iter()
            .find(|c| c.name == "silkscreen_text")
            .unwrap();
        assert!(
            !t.ok && t.items.iter().any(|i| i.contains("reference R1")),
            "{:?}",
            t.items
        );
    }
}
