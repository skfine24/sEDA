//! 2D copper geometry and 3D body collision helpers.
//!
//! Board coordinates are KiCad millimetres (Y grows downwards). Rotations use
//! the KiCad convention: a positive angle rotates counter-clockwise on screen.

use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

use crate::model::{Point2, Side};

pub const EPS: f64 = 1e-9;

pub fn rotate_ccw(p: Point2, deg: f64) -> Point2 {
    if deg == 0.0 {
        return p;
    }
    let rad = deg.to_radians();
    let (s, c) = rad.sin_cos();
    Point2::new(p.x * c + p.y * s, -p.x * s + p.y * c)
}

pub fn rotate_about(p: Point2, center: Point2, deg: f64) -> Point2 {
    rotate_ccw(p.sub(center), deg).add(center)
}

pub fn dist(a: Point2, b: Point2) -> f64 {
    ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt()
}

pub fn point_seg_distance(p: Point2, a: Point2, b: Point2) -> f64 {
    let ab = b.sub(a);
    let len2 = ab.x * ab.x + ab.y * ab.y;
    if len2 <= EPS {
        return dist(p, a);
    }
    let t = (((p.x - a.x) * ab.x + (p.y - a.y) * ab.y) / len2).clamp(0.0, 1.0);
    let proj = Point2::new(a.x + ab.x * t, a.y + ab.y * t);
    dist(p, proj)
}

fn orient(a: Point2, b: Point2, c: Point2) -> f64 {
    (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)
}

fn on_segment(a: Point2, b: Point2, p: Point2) -> bool {
    p.x >= a.x.min(b.x) - EPS
        && p.x <= a.x.max(b.x) + EPS
        && p.y >= a.y.min(b.y) - EPS
        && p.y <= a.y.max(b.y) + EPS
}

pub fn segments_intersect(a: Point2, b: Point2, c: Point2, d: Point2) -> bool {
    let o1 = orient(a, b, c);
    let o2 = orient(a, b, d);
    let o3 = orient(c, d, a);
    let o4 = orient(c, d, b);
    if (o1 > EPS && o2 < -EPS || o1 < -EPS && o2 > EPS)
        && (o3 > EPS && o4 < -EPS || o3 < -EPS && o4 > EPS)
    {
        return true;
    }
    (o1.abs() <= EPS && on_segment(a, b, c))
        || (o2.abs() <= EPS && on_segment(a, b, d))
        || (o3.abs() <= EPS && on_segment(c, d, a))
        || (o4.abs() <= EPS && on_segment(c, d, b))
}

pub fn seg_seg_distance(a: Point2, b: Point2, c: Point2, d: Point2) -> f64 {
    if segments_intersect(a, b, c, d) {
        return 0.0;
    }
    point_seg_distance(a, c, d)
        .min(point_seg_distance(b, c, d))
        .min(point_seg_distance(c, a, b))
        .min(point_seg_distance(d, a, b))
}

pub fn point_in_polygon(p: Point2, poly: &[Point2]) -> bool {
    if poly.len() < 3 {
        return false;
    }
    let mut inside = false;
    let n = poly.len();
    let mut j = n - 1;
    for i in 0..n {
        let pi = poly[i];
        let pj = poly[j];
        if (pi.y > p.y) != (pj.y > p.y) {
            let x = (pj.x - pi.x) * (p.y - pi.y) / (pj.y - pi.y) + pi.x;
            if p.x < x {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

pub fn polygon_area(poly: &[Point2]) -> f64 {
    if poly.len() < 3 {
        return 0.0;
    }
    let mut sum = 0.0;
    let n = poly.len();
    for i in 0..n {
        let a = poly[i];
        let b = poly[(i + 1) % n];
        sum += a.x * b.y - b.x * a.y;
    }
    sum.abs() * 0.5
}

pub fn polygon_bbox(poly: &[Point2]) -> [f64; 4] {
    let mut bb = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    for p in poly {
        bb[0] = bb[0].min(p.x);
        bb[1] = bb[1].min(p.y);
        bb[2] = bb[2].max(p.x);
        bb[3] = bb[3].max(p.y);
    }
    bb
}

pub fn bbox_of_points(points: &[Point2]) -> Option<[f64; 4]> {
    if points.is_empty() {
        return None;
    }
    Some(polygon_bbox(points))
}

pub fn bbox_overlap(a: [f64; 4], b: [f64; 4]) -> bool {
    a[0] <= b[2] + EPS && b[0] <= a[2] + EPS && a[1] <= b[3] + EPS && b[1] <= a[3] + EPS
}

pub fn bbox_distance(a: [f64; 4], b: [f64; 4]) -> f64 {
    let dx = (a[0] - b[2]).max(b[0] - a[2]).max(0.0);
    let dy = (a[1] - b[3]).max(b[1] - a[3]).max(0.0);
    (dx * dx + dy * dy).sqrt()
}

pub fn bbox_inflate(b: [f64; 4], margin: f64) -> [f64; 4] {
    [b[0] - margin, b[1] - margin, b[2] + margin, b[3] + margin]
}

/// True when `p` is inside the board region: inside the outer loop and not
/// inside any cutout loop. With no outline the whole plane is allowed.
pub fn point_in_board(p: Point2, outline: &[Vec<Point2>]) -> bool {
    if outline.is_empty() {
        return true;
    }
    if !point_in_polygon(p, &outline[0]) {
        return false;
    }
    !outline[1..].iter().any(|poly| point_in_polygon(p, poly))
}

/// Shortest distance from `p` to any outline edge (0 when on an edge).
pub fn distance_to_outline(p: Point2, outline: &[Vec<Point2>]) -> f64 {
    let mut best = f64::INFINITY;
    for poly in outline {
        for i in 0..poly.len() {
            let a = poly[i];
            let b = poly[(i + 1) % poly.len()];
            best = best.min(point_seg_distance(p, a, b));
        }
    }
    best
}

/// Shortest distance between a track centreline and the outline edges.
pub fn segment_to_outline_distance(a: Point2, b: Point2, outline: &[Vec<Point2>]) -> f64 {
    let mut best = f64::INFINITY;
    for poly in outline {
        for i in 0..poly.len() {
            let c = poly[i];
            let d = poly[(i + 1) % poly.len()];
            best = best.min(seg_seg_distance(a, b, c, d));
        }
    }
    best
}

pub fn point_to_polygon_distance(p: Point2, poly: &[Point2]) -> f64 {
    if poly.len() < 2 {
        return f64::INFINITY;
    }
    if poly.len() >= 3 && point_in_polygon(p, poly) {
        return 0.0;
    }
    let n = poly.len();
    let mut best = f64::INFINITY;
    for i in 0..n {
        best = best.min(point_seg_distance(p, poly[i], poly[(i + 1) % n]));
    }
    best
}

/// 0 when the segment touches or enters the polygon, otherwise the shortest
/// gap between the segment and the polygon boundary.
pub fn segment_to_polygon_distance(a: Point2, b: Point2, poly: &[Point2]) -> f64 {
    if poly.len() < 2 {
        return f64::INFINITY;
    }
    if poly.len() >= 3 && (point_in_polygon(a, poly) || point_in_polygon(b, poly)) {
        return 0.0;
    }
    let n = poly.len();
    let mut best = f64::INFINITY;
    for i in 0..n {
        let c = poly[i];
        let d = poly[(i + 1) % n];
        let d2 = seg_seg_distance(a, b, c, d);
        if d2 == 0.0 {
            return 0.0;
        }
        best = best.min(d2);
    }
    best
}

/// True when two closed polygons overlap or their gap is smaller than
/// `margin`. Both polygons are treated as filled.
pub fn polygons_conflict(a: &[Point2], b: &[Point2], margin: f64) -> bool {
    if a.len() < 3 || b.len() < 3 {
        return false;
    }
    let bb_a = polygon_bbox(a);
    let bb_b = polygon_bbox(b);
    // The bbox gap is a lower bound of the polygon gap.
    if bbox_distance(bb_a, bb_b) > margin {
        return false;
    }
    if point_in_polygon(a[0], b) || point_in_polygon(b[0], a) {
        return true;
    }
    let na = a.len();
    let nb = b.len();
    for i in 0..na {
        let a1 = a[i];
        let a2 = a[(i + 1) % na];
        for j in 0..nb {
            let b1 = b[j];
            let b2 = b[(j + 1) % nb];
            if seg_seg_distance(a1, a2, b1, b2) + 1e-9 < margin.max(EPS) {
                return true;
            }
        }
    }
    false
}

/// Convex hull (monotone chain) of 2D points; returns CCW order in the
/// Y-down board coordinate system.
pub fn convex_hull_points(points: &[Point2]) -> Vec<Point2> {
    let mut pts = points.to_vec();
    pts.sort_by(|a, b| {
        a.x.partial_cmp(&b.x)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.y.partial_cmp(&b.y).unwrap_or(std::cmp::Ordering::Equal))
    });
    pts.dedup_by(|a, b| (a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() < 1e-9);
    if pts.len() <= 2 {
        return pts;
    }
    let cross = |o: Point2, a: Point2, b: Point2| -> f64 {
        (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x)
    };
    let mut lower: Vec<Point2> = Vec::new();
    for &p in &pts {
        while lower.len() >= 2 && cross(lower[lower.len() - 2], lower[lower.len() - 1], p) <= 0.0 {
            lower.pop();
        }
        lower.push(p);
    }
    let mut upper: Vec<Point2> = Vec::new();
    for &p in pts.iter().rev() {
        while upper.len() >= 2 && cross(upper[upper.len() - 2], upper[upper.len() - 1], p) <= 0.0 {
            upper.pop();
        }
        upper.push(p);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

// ---------------------------------------------------------------------------
// Pad copper geometry
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PadGeometry {
    Circle {
        center: Point2,
        r: f64,
    },
    Capsule {
        a: Point2,
        b: Point2,
        r: f64,
    },
    RoundedRect {
        center: Point2,
        half_w: f64,
        half_h: f64,
        rot_deg: f64,
        r_corner: f64,
    },
    /// Filled polygon with optional stroke inflation (`stroke` = half the
    /// stroke width) for custom pad primitives.
    Polygon {
        points: Vec<Point2>,
        stroke: f64,
    },
    /// Union of copper shapes (KiCad custom pad anchor + primitives).
    Custom {
        shapes: Vec<PadGeometry>,
    },
}

impl PadGeometry {
    pub fn bbox(&self) -> [f64; 4] {
        match self {
            PadGeometry::Circle { center, r } => {
                [center.x - r, center.y - r, center.x + r, center.y + r]
            }
            PadGeometry::Capsule { a, b, r } => [
                a.x.min(b.x) - r,
                a.y.min(b.y) - r,
                a.x.max(b.x) + r,
                a.y.max(b.y) + r,
            ],
            PadGeometry::RoundedRect {
                center,
                half_w,
                half_h,
                rot_deg,
                ..
            } => {
                let rad = rot_deg.to_radians();
                let (s, c) = rad.sin_cos();
                let ex = half_w * c.abs() + half_h * s.abs();
                let ey = half_w * s.abs() + half_h * c.abs();
                [center.x - ex, center.y - ey, center.x + ex, center.y + ey]
            }
            PadGeometry::Polygon { points, stroke } => {
                let mut bb = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
                for p in points {
                    bb[0] = bb[0].min(p.x - stroke);
                    bb[1] = bb[1].min(p.y - stroke);
                    bb[2] = bb[2].max(p.x + stroke);
                    bb[3] = bb[3].max(p.y + stroke);
                }
                if !bb.iter().all(|v| v.is_finite()) {
                    [0.0; 4]
                } else {
                    bb
                }
            }
            PadGeometry::Custom { shapes } => {
                let mut bb = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
                for s in shapes {
                    let sb = s.bbox();
                    bb[0] = bb[0].min(sb[0]);
                    bb[1] = bb[1].min(sb[1]);
                    bb[2] = bb[2].max(sb[2]);
                    bb[3] = bb[3].max(sb[3]);
                }
                if !bb.iter().all(|v| v.is_finite()) {
                    [0.0; 4]
                } else {
                    bb
                }
            }
        }
    }

    /// Minimum copper-to-copper gap between two pad geometries (0 when they
    /// touch or overlap). `Custom` unions recurse into their primitive shapes,
    /// so disjoint fingers do not create phantom clearance gaps.
    pub fn distance_to(&self, other: &PadGeometry) -> f64 {
        match (self, other) {
            (PadGeometry::Custom { shapes }, _) => shapes
                .iter()
                .map(|s| s.distance_to(other))
                .fold(f64::INFINITY, f64::min),
            (_, PadGeometry::Custom { shapes }) => shapes
                .iter()
                .map(|s| self.distance_to(s))
                .fold(f64::INFINITY, f64::min),
            _ => {
                let pa = self.polygon();
                let pb = other.polygon();
                if pa.len() >= 3 && pb.len() >= 3 && polygons_conflict(&pa, &pb, EPS) {
                    return 0.0;
                }
                let mut best = f64::INFINITY;
                for i in 0..pa.len() {
                    let a = pa[i];
                    let b = pa[(i + 1) % pa.len()];
                    best = best.min(other.distance_segment(a, b));
                }
                for i in 0..pb.len() {
                    let a = pb[i];
                    let b = pb[(i + 1) % pb.len()];
                    best = best.min(self.distance_segment(a, b));
                }
                best
            }
        }
    }

    /// Distance from a straight segment to the copper (0 when it touches or
    /// enters the copper).
    pub fn distance_segment(&self, a: Point2, b: Point2) -> f64 {
        match self {
            PadGeometry::Circle { center, r } => (point_seg_distance(*center, a, b) - r).max(0.0),
            PadGeometry::Capsule { a: ca, b: cb, r } => {
                (seg_seg_distance(a, b, *ca, *cb) - r).max(0.0)
            }
            PadGeometry::RoundedRect { .. } => segment_to_polygon_distance(a, b, &self.polygon()),
            PadGeometry::Polygon { points, stroke } => {
                if points.len() < 2 {
                    return f64::INFINITY;
                }
                (segment_to_polygon_distance(a, b, points) - stroke).max(0.0)
            }
            PadGeometry::Custom { shapes } => shapes
                .iter()
                .map(|s| s.distance_segment(a, b))
                .fold(f64::INFINITY, f64::min),
        }
    }

    /// Translate all geometry primitives in place.
    pub fn translate(&mut self, dx: f64, dy: f64) {
        match self {
            PadGeometry::Circle { center, .. } => {
                center.x += dx;
                center.y += dy;
            }
            PadGeometry::Capsule { a, b, .. } => {
                a.x += dx;
                a.y += dy;
                b.x += dx;
                b.y += dy;
            }
            PadGeometry::RoundedRect { center, .. } => {
                center.x += dx;
                center.y += dy;
            }
            PadGeometry::Polygon { points, .. } => {
                for p in points {
                    p.x += dx;
                    p.y += dy;
                }
            }
            PadGeometry::Custom { shapes } => {
                for s in shapes {
                    s.translate(dx, dy);
                }
            }
        }
    }

    /// Rotate all geometry primitives around `pivot` and update shape angles.
    pub fn rotate_around(&mut self, pivot: Point2, deg: f64) {
        if deg == 0.0 {
            return;
        }
        match self {
            PadGeometry::Circle { center, .. } => *center = rotate_about(*center, pivot, deg),
            PadGeometry::Capsule { a, b, .. } => {
                *a = rotate_about(*a, pivot, deg);
                *b = rotate_about(*b, pivot, deg);
            }
            PadGeometry::RoundedRect {
                center, rot_deg, ..
            } => {
                *center = rotate_about(*center, pivot, deg);
                *rot_deg += deg;
            }
            PadGeometry::Polygon { points, .. } => {
                for p in points {
                    *p = rotate_about(*p, pivot, deg);
                }
            }
            PadGeometry::Custom { shapes } => {
                for s in shapes {
                    s.rotate_around(pivot, deg);
                }
            }
        }
    }

    /// Distance from a point to the copper (0 when inside).
    pub fn distance_point(&self, p: Point2) -> f64 {
        match self {
            PadGeometry::Circle { center, r } => (dist(p, *center) - r).max(0.0),
            PadGeometry::Capsule { a, b, r } => (point_seg_distance(p, *a, *b) - r).max(0.0),
            PadGeometry::RoundedRect {
                center,
                half_w,
                half_h,
                rot_deg,
                r_corner,
            } => {
                let local = rotate_ccw(p.sub(*center), -*rot_deg);
                let iw = (half_w - r_corner).max(0.0);
                let ih = (half_h - r_corner).max(0.0);
                let dx = local.x.abs() - iw;
                let dy = local.y.abs() - ih;
                let outside = (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt();
                let inside = dx.max(dy).min(0.0);
                (outside + inside - r_corner).max(0.0)
            }
            PadGeometry::Polygon { points, stroke } => {
                if points.len() < 2 {
                    return f64::INFINITY;
                }
                (point_to_polygon_distance(p, points) - stroke).max(0.0)
            }
            PadGeometry::Custom { shapes } => shapes
                .iter()
                .map(|s| s.distance_point(p))
                .fold(f64::INFINITY, f64::min),
        }
    }

    pub fn contains(&self, p: Point2) -> bool {
        self.distance_point(p) <= EPS
    }

    /// Polygon approximation of the copper, used for exact clearance checks.
    pub fn polygon(&self) -> Vec<Point2> {
        match self {
            PadGeometry::Circle { center, r } => (0..24)
                .map(|i| {
                    let t = 2.0 * PI * i as f64 / 24.0;
                    Point2::new(center.x + r * t.cos(), center.y + r * t.sin())
                })
                .collect(),
            PadGeometry::Capsule { a, b, r } => {
                let d = b.sub(*a);
                let len = (d.x * d.x + d.y * d.y).sqrt();
                if len <= EPS {
                    return PadGeometry::Circle {
                        center: *a,
                        r: *r,
                    }
                    .polygon();
                }
                let ux = d.x / len;
                let uy = d.y / len;
                let vx = -uy;
                let vy = ux;
                let mut pts = Vec::with_capacity(28);
                let n = 8;
                for i in 0..=n {
                    let t = -PI / 2.0 + PI * i as f64 / n as f64;
                    let (c, s) = (t.cos(), t.sin());
                    pts.push(Point2::new(
                        b.x + r * (ux * c + vx * s),
                        b.y + r * (uy * c + vy * s),
                    ));
                }
                for i in 0..=n {
                    let t = PI / 2.0 + PI * i as f64 / n as f64;
                    let (c, s) = (t.cos(), t.sin());
                    pts.push(Point2::new(
                        a.x + r * (ux * c + vx * s),
                        a.y + r * (uy * c + vy * s),
                    ));
                }
                pts
            }
            PadGeometry::RoundedRect {
                center,
                half_w,
                half_h,
                rot_deg,
                r_corner,
            } => {
                let iw = (half_w - r_corner).max(0.0);
                let ih = (half_h - r_corner).max(0.0);
                let mut local = Vec::with_capacity(20);
                if *r_corner <= EPS {
                    local.extend([
                        Point2::new(iw, ih),
                        Point2::new(-iw, ih),
                        Point2::new(-iw, -ih),
                        Point2::new(iw, -ih),
                    ]);
                } else {
                    let corners = [
                        (iw, ih, 0.0_f64),
                        (-iw, ih, PI / 2.0),
                        (-iw, -ih, PI),
                        (iw, -ih, 3.0 * PI / 2.0),
                    ];
                    let steps = 4;
                    for (cx, cy, start) in corners {
                        for k in 0..=steps {
                            let t = start + (PI / 2.0) * k as f64 / steps as f64;
                            local.push(Point2::new(cx + r_corner * t.cos(), cy + r_corner * t.sin()));
                        }
                    }
                }
                local
                    .into_iter()
                    .map(|p| rotate_ccw(p, *rot_deg).add(*center))
                    .collect()
            }
            PadGeometry::Polygon { points, .. } => points.clone(),
            PadGeometry::Custom { shapes } => {
                let mut pts: Vec<Point2> = Vec::new();
                for s in shapes {
                    pts.extend(s.polygon());
                }
                convex_hull_points(&pts)
            }
        }
    }
}

/// Build pad geometry from footprint-local KiCad pad parameters.
#[allow(clippy::too_many_arguments)]
pub fn build_pad_geometry(
    shape: &str,
    cx: f64,
    cy: f64,
    sx: f64,
    sy: f64,
    rot_deg: f64,
    roundrect_ratio: f64,
    drill_mm: f64,
) -> PadGeometry {
    let center = Point2::new(cx, cy);
    match shape {
        "circle" => PadGeometry::Circle {
            center,
            r: sx.max(sy) * 0.5,
        },
        "oval" => {
            if (sx - sy).abs() <= EPS {
                PadGeometry::Circle {
                    center,
                    r: sx * 0.5,
                }
            } else {
                let r = sx.min(sy) * 0.5;
                let half = (sx.max(sy) * 0.5 - r).max(0.0);
                let dx = if sx >= sy { half } else { 0.0 };
                let dy = if sy > sx { half } else { 0.0 };
                let axis = rotate_ccw(Point2::new(dx, dy), rot_deg);
                PadGeometry::Capsule {
                    a: center.sub(axis),
                    b: center.add(axis),
                    r,
                }
            }
        }
        "roundrect" => {
            let r = (roundrect_ratio.clamp(0.0, 0.5)) * sx.min(sy);
            PadGeometry::RoundedRect {
                center,
                half_w: sx * 0.5,
                half_h: sy * 0.5,
                rot_deg,
                r_corner: r,
            }
        }
        _ => {
            // Rect, trapezoid, custom and future shapes fall back to the
            // bounding rectangle; callers add a warning where accuracy matters.
            if drill_mm > 0.0 && (sx - sy).abs() <= EPS && shape == "circle" {
                PadGeometry::Circle {
                    center,
                    r: sx * 0.5,
                }
            } else {
                PadGeometry::RoundedRect {
                    center,
                    half_w: sx * 0.5,
                    half_h: sy * 0.5,
                    rot_deg,
                    r_corner: 0.0,
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 3D body collision (parry3d)
// ---------------------------------------------------------------------------

/// 3D AABB of a component body: XY from the courtyard bbox, Z from the side
/// and body height (top side occupies z >= 0, bottom side z <= 0).
pub fn body_aabb_3d(courtyard_bbox: [f64; 4], side: Side, height_mm: f64) -> ([f64; 3], [f64; 3]) {
    let h = height_mm.max(0.0);
    let z = match side {
        Side::Top => (0.0, h),
        // A tiny gap at the board plane keeps top and bottom bodies disjoint
        // in the 3D kernel even when they both touch z = 0.
        Side::Bottom => (-h, -1e-6),
    };
    (
        [courtyard_bbox[0], courtyard_bbox[1], z.0],
        [courtyard_bbox[2], courtyard_bbox[3], z.1],
    )
}

/// True when two 3D body boxes intersect, using parry3d's Aabb kernel.
pub fn bodies_intersect_3d(a_min: [f64; 3], a_max: [f64; 3], b_min: [f64; 3], b_max: [f64; 3]) -> bool {
    // parry3d 0.31 uses glam-based `parry3d::math::Vector` (f32 by default).
    use parry3d::bounding_volume::{Aabb, BoundingVolume};
    use parry3d::math::Vector;
    let a = Aabb::new(
        Vector::new(a_min[0] as f32, a_min[1] as f32, a_min[2] as f32),
        Vector::new(a_max[0] as f32, a_max[1] as f32, a_max[2] as f32),
    );
    let b = Aabb::new(
        Vector::new(b_min[0] as f32, b_min[1] as f32, b_min[2] as f32),
        Vector::new(b_max[0] as f32, b_max[1] as f32, b_max[2] as f32),
    );
    a.intersects(&b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_matches_kicad_rotation_90() {
        let p = rotate_ccw(Point2::new(5.0, 0.0), 90.0);
        assert!((p.x).abs() < 1e-9);
        assert!((p.y + 5.0).abs() < 1e-9);
    }

    #[test]
    fn segment_distance_handles_crossing() {
        let d = seg_seg_distance(
            Point2::new(0.0, 0.0),
            Point2::new(2.0, 2.0),
            Point2::new(0.0, 2.0),
            Point2::new(2.0, 0.0),
        );
        assert_eq!(d, 0.0);
    }

    #[test]
    fn point_in_polygon_basic() {
        let sq = vec![
            Point2::new(0.0, 0.0),
            Point2::new(10.0, 0.0),
            Point2::new(10.0, 10.0),
            Point2::new(0.0, 10.0),
        ];
        assert!(point_in_polygon(Point2::new(5.0, 5.0), &sq));
        assert!(!point_in_polygon(Point2::new(11.0, 5.0), &sq));
    }

    #[test]
    fn rounded_rect_distance() {
        let g = PadGeometry::RoundedRect {
            center: Point2::new(0.0, 0.0),
            half_w: 1.0,
            half_h: 0.5,
            rot_deg: 0.0,
            r_corner: 0.2,
        };
        assert_eq!(g.distance_point(Point2::new(0.5, 0.0)), 0.0);
        let d = g.distance_point(Point2::new(1.3, 0.0));
        assert!((d - 0.3).abs() < 1e-9, "d={d}");
    }

    #[test]
    fn bodies_on_opposite_sides_do_not_collide() {
        let bb = [0.0, 0.0, 2.0, 2.0];
        let (amin, amax) = body_aabb_3d(bb, Side::Top, 3.0);
        let (bmin, bmax) = body_aabb_3d(bb, Side::Bottom, 3.0);
        assert!(!bodies_intersect_3d(amin, amax, bmin, bmax));
        let (cmin, cmax) = body_aabb_3d([1.0, 1.0, 3.0, 3.0], Side::Top, 1.0);
        assert!(bodies_intersect_3d(amin, amax, cmin, cmax));
    }
}
