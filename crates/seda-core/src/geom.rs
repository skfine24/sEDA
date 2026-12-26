//! 2D geometry shared by schematic, PCB CAD, DRC and exporters.
//!
//! Coordinate convention follows KiCad: X right, Y down on screen; footprint
//! rotation is counter-clockwise on screen, implemented as
//! `(x cos + y sin, -x sin + y cos)`.

use serde::{Deserialize, Serialize};

pub const EPS: f64 = 1e-6;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub struct Point2 {
    pub x: f64,
    pub y: f64,
}

impl Point2 {
    pub fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
    pub fn add(self, o: Point2) -> Point2 {
        Point2::new(self.x + o.x, self.y + o.y)
    }
    pub fn sub(self, o: Point2) -> Point2 {
        Point2::new(self.x - o.x, self.y - o.y)
    }
    pub fn scale(self, k: f64) -> Point2 {
        Point2::new(self.x * k, self.y * k)
    }
    pub fn len(self) -> f64 {
        (self.x * self.x + self.y * self.y).sqrt()
    }
    pub fn q(self) -> (i64, i64) {
        ((self.x * 10000.0).round() as i64, (self.y * 10000.0).round() as i64)
    }
}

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
    if len2 <= EPS * EPS {
        return dist(p, a);
    }
    let t = (((p.x - a.x) * ab.x + (p.y - a.y) * ab.y) / len2).clamp(0.0, 1.0);
    let proj = Point2::new(a.x + ab.x * t, a.y + ab.y * t);
    dist(p, proj)
}

fn orient(a: Point2, b: Point2, c: Point2) -> f64 {
    (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)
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
    let on = |p: Point2, q: Point2, r: Point2| {
        r.x >= p.x.min(q.x) - EPS
            && r.x <= p.x.max(q.x) + EPS
            && r.y >= p.y.min(q.y) - EPS
            && r.y <= p.y.max(q.y) + EPS
            && orient(p, q, r).abs() <= EPS
    };
    on(a, b, c) || on(a, b, d) || on(c, d, a) || on(c, d, b)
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

pub fn polygon_area(poly: &[Point2]) -> f64 {
    if poly.len() < 3 {
        return 0.0;
    }
    let mut sum = 0.0;
    for i in 0..poly.len() {
        let a = poly[i];
        let b = poly[(i + 1) % poly.len()];
        sum += a.x * b.y - b.x * a.y;
    }
    sum.abs() / 2.0
}

pub fn polygon_bbox(poly: &[Point2]) -> Option<[f64; 4]> {
    if poly.is_empty() {
        return None;
    }
    let mut b = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    for p in poly {
        b[0] = b[0].min(p.x);
        b[1] = b[1].min(p.y);
        b[2] = b[2].max(p.x);
        b[3] = b[3].max(p.y);
    }
    Some(b)
}

pub fn point_in_polygon(p: Point2, poly: &[Point2]) -> bool {
    if poly.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let a = poly[i];
        let b = poly[j];
        let intersects = ((a.y > p.y) != (b.y > p.y))
            && (p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y + if b.y == a.y { 1e-30 } else { 0.0 }) + a.x);
        if intersects {
            inside = !inside;
        }
        j = i;
    }
    inside
}

pub fn point_polygon_distance(p: Point2, poly: &[Point2]) -> f64 {
    if poly.is_empty() {
        return f64::INFINITY;
    }
    if poly.len() == 1 {
        return dist(p, poly[0]);
    }
    if point_in_polygon(p, poly) {
        return 0.0;
    }
    let mut best = f64::INFINITY;
    for i in 0..poly.len() {
        let a = poly[i];
        let b = poly[(i + 1) % poly.len()];
        best = best.min(point_seg_distance(p, a, b));
    }
    best
}

pub fn seg_polygon_distance(a: Point2, b: Point2, poly: &[Point2]) -> f64 {
    if poly.is_empty() {
        return f64::INFINITY;
    }
    if poly.len() == 1 {
        return point_seg_distance(poly[0], a, b);
    }
    if point_in_polygon(a, poly) || point_in_polygon(b, poly) {
        return 0.0;
    }
    let mut best = f64::INFINITY;
    for i in 0..poly.len() {
        let c = poly[i];
        let d = poly[(i + 1) % poly.len()];
        best = best.min(seg_seg_distance(a, b, c, d));
    }
    best
}

pub fn polygon_polygon_distance(a: &[Point2], b: &[Point2]) -> f64 {
    if a.is_empty() || b.is_empty() {
        return f64::INFINITY;
    }
    if a.iter().any(|p| point_in_polygon(*p, b)) || b.iter().any(|p| point_in_polygon(*p, a)) {
        return 0.0;
    }
    let mut best = f64::INFINITY;
    for i in 0..a.len() {
        let a0 = a[i];
        let a1 = a[(i + 1) % a.len()];
        for j in 0..b.len() {
            let b0 = b[j];
            let b1 = b[(j + 1) % b.len()];
            best = best.min(seg_seg_distance(a0, a1, b0, b1));
        }
    }
    best
}

pub fn bbox_overlap(a: [f64; 4], b: [f64; 4], gap: f64) -> bool {
    a[0] < b[2] + gap && b[0] < a[2] + gap && a[1] < b[3] + gap && b[1] < a[3] + gap
}

pub fn rect_polygon(cx: f64, cy: f64, w: f64, h: f64, deg: f64) -> Vec<Point2> {
    let hw = w / 2.0;
    let hh = h / 2.0;
    let corners = [
        Point2::new(-hw, -hh),
        Point2::new(hw, -hh),
        Point2::new(hw, hh),
        Point2::new(-hw, hh),
    ];
    corners
        .iter()
        .map(|p| rotate_ccw(*p, deg).add(Point2::new(cx, cy)))
        .collect()
}
