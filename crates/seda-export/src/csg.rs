//! Minimal BSP-tree CSG union of closed triangle meshes (csg.js style), used by
//! the STEP exporter's optional `fuse_shapes` mode to merge overlapping
//! component sub-parts (e.g. chip body + metal end caps, header plastic + pins,
//! IC body + lead blocks) into a single solid.
//!
//! The union result is repaired for T-junctions (vertices of other polygons
//! lying on a polygon edge are inserted into that edge) and triangulated, so
//! the exporter's closed-shell validation can weld it into one B-rep solid.
//! If anything is degenerate the caller falls back to the unfused solids.

type Tri = ([[f32; 3]; 3], [u8; 3]);

const EPS: f64 = 1e-5;

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn mul(a: [f64; 3], s: f64) -> [f64; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn norm(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}

#[derive(Clone, Copy, Debug)]
struct Plane {
    n: [f64; 3],
    w: f64,
}

impl Plane {
    fn from_triangle(a: [f64; 3], b: [f64; 3], c: [f64; 3]) -> Option<Plane> {
        let n = cross(sub(b, a), sub(c, a));
        let l = norm(n);
        if l < 1e-12 {
            return None;
        }
        let n = mul(n, 1.0 / l);
        Some(Plane { n, w: dot(n, a) })
    }
    fn flip(&mut self) {
        self.n = mul(self.n, -1.0);
        self.w = -self.w;
    }
    fn classify(&self, p: [f64; 3]) -> u8 {
        let t = dot(self.n, p) - self.w;
        if t < -EPS {
            2
        } else if t > EPS {
            1
        } else {
            0
        }
    }
    /// Split `poly` relative to this plane. Coplanar polygons go to `cf` when
    /// facing the same way as the plane normal, otherwise to `cb`.
    fn split_polygon(
        &self,
        poly: &Poly,
        cf: &mut Vec<Poly>,
        cb: &mut Vec<Poly>,
        front: &mut Vec<Poly>,
        back: &mut Vec<Poly>,
    ) {
        let mut ty = 0u8;
        for v in &poly.verts {
            ty |= self.classify(*v);
        }
        match ty {
            0 => {
                if dot(self.n, poly.plane.n) > 0.0 {
                    cf.push(poly.clone());
                } else {
                    cb.push(poly.clone());
                }
            }
            1 => front.push(poly.clone()),
            2 => back.push(poly.clone()),
            _ => {
                let mut f: Vec<[f64; 3]> = Vec::new();
                let mut b: Vec<[f64; 3]> = Vec::new();
                let n = poly.verts.len();
                for i in 0..n {
                    let vi = poly.verts[i];
                    let vj = poly.verts[(i + 1) % n];
                    let ti = self.classify(vi);
                    let tj = self.classify(vj);
                    if ti != 2 {
                        f.push(vi);
                    }
                    if ti != 1 {
                        b.push(vi);
                    }
                    if (ti | tj) == 3 {
                        let d = sub(vj, vi);
                        let denom = dot(self.n, d);
                        if denom.abs() > 1e-14 {
                            let t = (self.w - dot(self.n, vi)) / denom;
                            let v = add(vi, mul(d, t));
                            f.push(v);
                            b.push(v);
                        }
                    }
                }
                if f.len() >= 3 {
                    if let Some(p) = Poly::from_verts(f, poly.color) {
                        front.push(p);
                    }
                }
                if b.len() >= 3 {
                    if let Some(p) = Poly::from_verts(b, poly.color) {
                        back.push(p);
                    }
                }
            }
        }
    }
}

#[derive(Clone, Debug)]
struct Poly {
    verts: Vec<[f64; 3]>,
    plane: Plane,
    color: [u8; 3],
}

impl Poly {
    fn from_verts(raw: Vec<[f64; 3]>, color: [u8; 3]) -> Option<Poly> {
        // Remove consecutive duplicate vertices.
        let mut verts: Vec<[f64; 3]> = Vec::with_capacity(raw.len());
        for v in raw {
            if let Some(last) = verts.last() {
                if norm(sub(*last, v)) < 1e-9 {
                    continue;
                }
            }
            verts.push(v);
        }
        while verts.len() > 1 && norm(sub(verts[0], *verts.last().unwrap())) < 1e-9 {
            verts.pop();
        }
        if verts.len() < 3 {
            return None;
        }
        // Find a non-degenerate plane from the first three non-collinear points.
        let mut plane = None;
        for i in 1..verts.len() - 1 {
            if let Some(p) = Plane::from_triangle(verts[0], verts[i], verts[i + 1]) {
                plane = Some(p);
                break;
            }
        }
        plane.map(|plane| Poly { verts, plane, color })
    }
    fn flip(&mut self) {
        self.verts.reverse();
        self.plane.flip();
    }
    fn to_triangles(&self) -> Vec<Tri> {
        let c = |p: [f64; 3]| -> [f32; 3] { [p[0] as f32, p[1] as f32, p[2] as f32] };
        let mut out = Vec::new();
        for i in 1..self.verts.len().saturating_sub(1) {
            out.push((
                [c(self.verts[0]), c(self.verts[i]), c(self.verts[i + 1])],
                self.color,
            ));
        }
        out
    }
}

#[derive(Default)]
struct Node {
    plane: Option<Plane>,
    front: Option<Box<Node>>,
    back: Option<Box<Node>>,
    polys: Vec<Poly>,
}

impl Node {
    fn new(polys: Vec<Poly>) -> Box<Node> {
        let mut n = Box::new(Node::default());
        n.build(polys, 0);
        n
    }
    fn invert(&mut self) {
        for p in &mut self.polys {
            p.flip();
        }
        if let Some(pl) = &mut self.plane {
            pl.flip();
        }
        if let Some(f) = &mut self.front {
            f.invert();
        }
        if let Some(b) = &mut self.back {
            b.invert();
        }
        std::mem::swap(&mut self.front, &mut self.back);
    }
    fn clip_polygons(&self, polys: Vec<Poly>, depth: usize) -> Vec<Poly> {
        let Some(plane) = self.plane else {
            return polys;
        };
        if depth > 200 {
            return Vec::new();
        }
        let mut front = Vec::new();
        let mut back = Vec::new();
        let mut cf = Vec::new();
        let mut cb = Vec::new();
        for p in &polys {
            plane.split_polygon(p, &mut cf, &mut cb, &mut front, &mut back);
        }
        front.extend(cf);
        front.extend(cb);
        let mut front = match &self.front {
            Some(f) => f.clip_polygons(front, depth + 1),
            None => front,
        };
        let back = match &self.back {
            Some(b) => b.clip_polygons(back, depth + 1),
            None => Vec::new(),
        };
        front.extend(back);
        front
    }
    fn clip_to(&mut self, other: &Node, depth: usize) {
        if depth > 200 {
            return;
        }
        let polys = std::mem::take(&mut self.polys);
        self.polys = other.clip_polygons(polys, 0);
        if let Some(f) = &mut self.front {
            f.clip_to(other, depth + 1);
        }
        if let Some(b) = &mut self.back {
            b.clip_to(other, depth + 1);
        }
    }
    fn all_polygons(&self) -> Vec<Poly> {
        let mut out = self.polys.clone();
        if let Some(f) = &self.front {
            out.extend(f.all_polygons());
        }
        if let Some(b) = &self.back {
            out.extend(b.all_polygons());
        }
        out
    }
    fn build(&mut self, polys: Vec<Poly>, depth: usize) {
        if polys.is_empty() || depth > 200 {
            if depth > 200 {
                self.polys.extend(polys);
            }
            return;
        }
        if self.plane.is_none() {
            self.plane = Some(polys[0].plane);
        }
        let plane = self.plane.unwrap();
        let mut front = Vec::new();
        let mut back = Vec::new();
        let mut cf = Vec::new();
        let mut cb = Vec::new();
        for p in &polys {
            plane.split_polygon(p, &mut cf, &mut cb, &mut front, &mut back);
        }
        self.polys.extend(cf);
        self.polys.extend(cb);
        if !front.is_empty() {
            let f = self.front.get_or_insert_with(|| Box::new(Node::default()));
            f.build(front, depth + 1);
        }
        if !back.is_empty() {
            let b = self.back.get_or_insert_with(|| Box::new(Node::default()));
            b.build(back, depth + 1);
        }
    }
}

fn union_polys(a: Vec<Poly>, b: Vec<Poly>) -> Vec<Poly> {
    let mut na = Node::new(a);
    let mut nb = Node::new(b);
    na.clip_to(&nb, 0);
    nb.clip_to(&na, 0);
    nb.invert();
    nb.clip_to(&na, 0);
    nb.invert();
    na.build(nb.all_polygons(), 0);
    na.all_polygons()
}

/// Deterministic tiny translation for component `k` (golden-ratio spaced on
/// each axis, magnitude 0.004..0.010 mm = 4-10 microns: well above the 1 micron
/// vertex weld and far below mechanical significance); component 0 stays fixed.
fn tiny_shift(k: usize, _centroid: [f64; 3]) -> [f64; 3] {
    if k == 0 {
        return [0.0, 0.0, 0.0];
    }
    let f = |seed: f64| -> f64 {
        let x = (k as f64 + 1.0) * seed;
        let frac = x - x.floor();
        let sign = if frac < 0.5 { -1.0 } else { 1.0 };
        sign * (0.004 + 0.006 * ((frac * 2.0) % 1.0))
    };
    [f(0.7548776662), f(0.5698402909), f(0.6180339887)]
}

fn quant_key(p: [f64; 3]) -> (i64, i64, i64) {
    let q = |v: f64| (v * 1000.0).round() as i64;
    (q(p[0]), q(p[1]), q(p[2]))
}

/// Split triangles into connected components (shared vertices at 1 micron).
fn split_components(tris: &[Tri]) -> Vec<Vec<Tri>> {
    let mut key_to_id: std::collections::BTreeMap<(i64, i64, i64), usize> = std::collections::BTreeMap::new();
    let mut parent: Vec<usize> = Vec::new();
    fn find(parent: &mut Vec<usize>, mut x: usize) -> usize {
        while parent[x] != x {
            parent[x] = parent[parent[x]];
            x = parent[x];
        }
        x
    }
    for (tri, _) in tris {
        let mut ids = [0usize; 3];
        for k in 0..3 {
            let p = tri[k];
            let key = quant_key([p[0] as f64, p[1] as f64, p[2] as f64]);
            let id = *key_to_id.entry(key).or_insert_with(|| {
                parent.push(parent.len());
                parent.len() - 1
            });
            ids[k] = id;
        }
        let ra = find(&mut parent, ids[0]);
        for k in 1..3 {
            let rb = find(&mut parent, ids[k]);
            if ra != rb {
                parent[rb] = ra;
            }
        }
    }
    let mut groups: std::collections::BTreeMap<usize, Vec<Tri>> = std::collections::BTreeMap::new();
    for (tri, color) in tris {
        let key = quant_key([tri[0][0] as f64, tri[0][1] as f64, tri[0][2] as f64]);
        let vid = key_to_id[&key];
        let root = find(&mut parent, vid);
        groups.entry(root).or_default().push((*tri, *color));
    }
    groups.into_values().collect()
}

fn triangles_to_polys(tris: &[Tri]) -> Option<Vec<Poly>> {
    let mut out = Vec::with_capacity(tris.len());
    for (tri, color) in tris {
        let v = |p: [f32; 3]| [p[0] as f64, p[1] as f64, p[2] as f64];
        let poly = Poly::from_verts(vec![v(tri[0]), v(tri[1]), v(tri[2])], *color)?;
        out.push(poly);
    }
    Some(out)
}

/// Insert vertices lying on polygon edges (T-junction repair) so the
/// triangulated union welds into a closed manifold shell.
fn repair_tjunctions(polys: &mut [Poly]) {
    let mut verts: Vec<[f64; 3]> = Vec::new();
    for p in polys.iter() {
        verts.extend_from_slice(&p.verts);
    }
    // Deduplicate candidate vertices at 0.1 micron.
    let mut seen: std::collections::BTreeSet<(i64, i64, i64)> = std::collections::BTreeSet::new();
    verts.retain(|v| {
        let key = (
            (v[0] * 1e4).round() as i64,
            (v[1] * 1e4).round() as i64,
            (v[2] * 1e4).round() as i64,
        );
        seen.insert(key)
    });
    const ON_EDGE_TOL: f64 = 5e-4;
    for poly in polys.iter_mut() {
        let n = poly.verts.len();
        let mut new_verts: Vec<[f64; 3]> = Vec::with_capacity(n);
        for i in 0..n {
            let a = poly.verts[i];
            let b = poly.verts[(i + 1) % n];
            new_verts.push(a);
            let ab = sub(b, a);
            let len = norm(ab);
            if len < 1e-9 {
                continue;
            }
            let mut extra: Vec<(f64, [f64; 3])> = Vec::new();
            for &v in &verts {
                let av = sub(v, a);
                let t = dot(av, ab) / (len * len);
                if t <= 1e-4 || t >= 1.0 - 1e-4 {
                    continue;
                }
                let proj = add(a, mul(ab, t));
                if norm(sub(v, proj)) < ON_EDGE_TOL {
                    extra.push((t, v));
                }
            }
            extra.sort_by(|x, y| x.0.partial_cmp(&y.0).unwrap_or(std::cmp::Ordering::Equal));
            for (_, v) in extra {
                if let Some(last) = new_verts.last() {
                    if norm(sub(*last, v)) < 1e-7 {
                        continue;
                    }
                }
                new_verts.push(v);
            }
        }
        poly.verts = new_verts;
    }
}

/// Fuse all connected sub-meshes of a triangle soup with boolean union.
///
/// Returns `None` when the soup has fewer than two connected components (no
/// union needed) or when a component cannot be converted to polygons; the
/// caller validates the returned triangles and falls back to the original
/// solids if the fused mesh is not a closed manifold.
pub(crate) fn fuse_triangle_meshes(tris: &[Tri]) -> Option<Vec<Tri>> {
    let comps = split_components(tris);
    if comps.len() < 2 {
        return None;
    }
    let mut acc: Option<Vec<Poly>> = None;
    for (k, comp) in comps.iter().enumerate() {
        // Break exact coplanar contacts between sub-parts (e.g. chip body and
        // end caps sharing z = 0) with a deterministic sub-centimillimetre
        // offset; BSP union of partially overlapping coplanar faces otherwise
        // drops the shared region. Offsets stay far above the 1 micron weld
        // tolerance and far below mechanical significance (< 0.01 mm).
        let mut cmin = [f64::INFINITY; 3];
        let mut cmax = [f64::NEG_INFINITY; 3];
        for (t, _) in comp {
            for p in t {
                for a in 0..3 {
                    let v = p[a] as f64;
                    cmin[a] = cmin[a].min(v);
                    cmax[a] = cmax[a].max(v);
                }
            }
        }
        let centroid = [
            (cmin[0] + cmax[0]) / 2.0,
            (cmin[1] + cmax[1]) / 2.0,
            (cmin[2] + cmax[2]) / 2.0,
        ];
        let sh = tiny_shift(k, centroid);
        let shifted: Vec<Tri> = if k == 0 {
            comp.clone()
        } else {
            comp.iter()
                .map(|(t, c)| {
                    (
                        t.map(|p| {
                            [
                                (p[0] as f64 + sh[0]) as f32,
                                (p[1] as f64 + sh[1]) as f32,
                                (p[2] as f64 + sh[2]) as f32,
                            ]
                        }),
                        *c,
                    )
                })
                .collect()
        };
        let polys = triangles_to_polys(&shifted)?;
        if polys.is_empty() {
            return None;
        }
        acc = Some(match acc {
            None => polys,
            Some(prev) => union_polys(prev, polys),
        });
        if acc.as_ref().map_or(true, |p| p.is_empty()) {
            return None;
        }
    }
    let mut polys = acc?;
    repair_tjunctions(&mut polys);
    let mut out: Vec<Tri> = Vec::new();
    for p in &polys {
        out.extend(triangulate_poly(p));
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

fn cross2(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

fn near2(a: [f64; 2], b: [f64; 2]) -> bool {
    (a[0] - b[0]).abs() < 1e-10 && (a[1] - b[1]).abs() < 1e-10
}

fn point_in_tri_2d(p: [f64; 2], a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> bool {
    let o = |u: [f64; 2], v: [f64; 2], w: [f64; 2]| cross2([v[0] - u[0], v[1] - u[1]], [w[0] - u[0], w[1] - u[1]]);
    let d1 = o(a, b, p);
    let d2 = o(b, c, p);
    let d3 = o(c, a, p);
    let neg = d1 < -1e-12 || d2 < -1e-12 || d3 < -1e-12;
    let pos = d1 > 1e-12 || d2 > 1e-12 || d3 > 1e-12;
    !(neg && pos)
}

/// Ear-clip a convex (possibly collinear-vertex) planar polygon into non-degenerate
/// triangles, honoring T-junction vertices inserted along its edges.
fn triangulate_poly(poly: &Poly) -> Vec<Tri> {
    let n = poly.verts.len();
    if n < 3 {
        return Vec::new();
    }
    let nrm = poly.plane.n;
    // Polygon area check: drop zero-area slivers.
    let mut area_vec = [0.0; 3];
    for i in 0..n {
        area_vec = add(area_vec, cross(poly.verts[i], poly.verts[(i + 1) % n]));
    }
    if dot(area_vec, nrm).abs() * 0.5 < 1e-9 {
        return Vec::new();
    }
    if n == 3 {
        return poly.to_triangles();
    }
    let t = if nrm[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
    let bx0 = sub(t, mul(nrm, dot(nrm, t)));
    let bx = mul(bx0, 1.0 / norm(bx0));
    let by = cross(nrm, bx);
    let p2: Vec<[f64; 2]> = poly.verts.iter().map(|p| [dot(*p, bx), dot(*p, by)]).collect();
    let mut signed = 0.0;
    for i in 0..n {
        signed += cross2(p2[i], p2[(i + 1) % n]);
    }
    let mut idx: Vec<usize> = (0..n).collect();
    if signed < 0.0 {
        idx.reverse();
    }
    let mut tris: Vec<[usize; 3]> = Vec::new();
    let mut guard = 0usize;
    while idx.len() > 3 && guard < n * n + 32 {
        guard += 1;
        let m = idx.len();
        let mut clipped = false;
        for i in 0..m {
            let ip = idx[(i + m - 1) % m];
            let ic = idx[i];
            let inx = idx[(i + 1) % m];
            let (a, b, c) = (p2[ip], p2[ic], p2[inx]);
            let cr = cross2([b[0] - a[0], b[1] - a[1]], [c[0] - a[0], c[1] - a[1]]);
            if cr <= 1e-11 {
                continue;
            }
            let mut blocked = false;
            for &j in &idx {
                if j == ip || j == ic || j == inx {
                    continue;
                }
                let p = p2[j];
                if near2(p, a) || near2(p, b) || near2(p, c) {
                    continue;
                }
                if point_in_tri_2d(p, a, b, c) {
                    blocked = true;
                    break;
                }
            }
            if blocked {
                continue;
            }
            tris.push([ip, ic, inx]);
            idx.remove(i);
            clipped = true;
            break;
        }
        if !clipped {
            break;
        }
    }
    if idx.len() == 3 {
        let (a, b, c) = (p2[idx[0]], p2[idx[1]], p2[idx[2]]);
        let cr = cross2([b[0] - a[0], b[1] - a[1]], [c[0] - a[0], c[1] - a[1]]);
        if cr > 1e-11 {
            tris.push([idx[0], idx[1], idx[2]]);
        }
    }
    let c3 = |p: [f64; 3]| -> [f32; 3] { [p[0] as f32, p[1] as f32, p[2] as f32] };
    tris.into_iter()
        .map(|t| {
            (
                [
                    c3(poly.verts[t[0]]),
                    c3(poly.verts[t[1]]),
                    c3(poly.verts[t[2]]),
                ],
                poly.color,
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn box_tris(x0: f32, y0: f32, z0: f32, x1: f32, y1: f32, z1: f32) -> Vec<Tri> {
        let p = |x: f32, y: f32, z: f32| [x, y, z];
        let v = [
            p(x0, y0, z0),
            p(x1, y0, z0),
            p(x1, y1, z0),
            p(x0, y1, z0),
            p(x0, y0, z1),
            p(x1, y0, z1),
            p(x1, y1, z1),
            p(x0, y1, z1),
        ];
        let quads = [
            [4, 5, 6, 7], // top
            [0, 3, 2, 1], // bottom
            [0, 1, 5, 4],
            [1, 2, 6, 5],
            [2, 3, 7, 6],
            [3, 0, 4, 7],
        ];
        let mut out = Vec::new();
        for q in quads {
            out.push(([v[q[0]], v[q[1]], v[q[2]]], [10, 20, 30]));
            out.push(([v[q[0]], v[q[2]], v[q[3]]], [10, 20, 30]));
        }
        out
    }

    fn volume(tris: &[Tri]) -> f64 {
        let mut v6 = 0.0;
        for (t, _) in tris {
            let a = [t[0][0] as f64, t[0][1] as f64, t[0][2] as f64];
            let b = [t[1][0] as f64, t[1][1] as f64, t[1][2] as f64];
            let c = [t[2][0] as f64, t[2][1] as f64, t[2][2] as f64];
            v6 += dot(a, cross(b, c));
        }
        v6 / 6.0
    }

    #[test]
    fn csg_union_merges_overlapping_boxes() {
        let mut tris = box_tris(0.0, 0.0, 0.0, 2.0, 2.0, 2.0);
        tris.extend(box_tris(1.0, 1.0, 1.0, 3.0, 3.0, 3.0));
        assert_eq!(split_components(&tris).len(), 2);
        let fused = fuse_triangle_meshes(&tris).expect("fused mesh");
        // Union volume = 8 + 8 - 1 = 15.
        let vol = volume(&fused).abs();
        assert!((vol - 15.0).abs() < 0.05, "union volume {vol}");
        // Single connected closed component: every undirected edge paired.
        let comps = split_components(&fused);
        assert_eq!(comps.len(), 1);
        let mut edges: std::collections::BTreeMap<((i64, i64, i64), (i64, i64, i64)), i32> = std::collections::BTreeMap::new();
        for (t, _) in &fused {
            let k = |p: [f32; 3]| quant_key([p[0] as f64, p[1] as f64, p[2] as f64]);
            let ks = [k(t[0]), k(t[1]), k(t[2])];
            for i in 0..3 {
                let a = ks[i];
                let b = ks[(i + 1) % 3];
                let key = if a < b { (a, b) } else { (b, a) };
                *edges.entry(key).or_insert(0) += if a < b { 1 } else { -1 };
            }
        }
        assert!(edges.values().all(|c| *c == 0), "unpaired edges: {:?}", edges.iter().filter(|(_, c)| **c != 0).count());
    }

    #[test]
    fn csg_union_disjoint_boxes_stays_two_components() {
        let mut tris = box_tris(0.0, 0.0, 0.0, 1.0, 1.0, 1.0);
        tris.extend(box_tris(5.0, 0.0, 0.0, 6.0, 1.0, 1.0));
        let fused = fuse_triangle_meshes(&tris).expect("fused mesh");
        let vol = volume(&fused).abs();
        assert!((vol - 2.0).abs() < 0.02, "disjoint volume {vol}");
        assert_eq!(split_components(&fused).len(), 2);
    }
}
