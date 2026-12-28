//! STEP (ISO 10303-21, AP214 `AUTOMOTIVE_DESIGN`) 3D export of the board
//! assembly: the board substrate (extruded outline with cutouts) and component
//! bodies as closed planar B-rep solids (`MANIFOLD_SOLID_BREP`, `ADVANCED_FACE`
//! with `PLANE` surfaces and `LINE` edges), in millimetres with the board top
//! at z = 0 and the substrate spanning z = -thickness..0 (the same convention
//! as the 3D PNG preview and external STL/OBJ component models).

use std::collections::{BTreeMap, VecDeque};
use std::fmt::Write as _;
use std::path::Path;

use seda_core::{rotate_ccw, BoardDoc, Point2, Project, Side};
use seda_library::Library;

use crate::image::{
    fallback_body_box, load_mesh_triangles, render_component_body, resolve_model_path, MeshSink,
    Vec3,
};

/// Result of a STEP export.
#[derive(Debug, Clone)]
pub struct StepExport {
    /// ISO-10303-21 file text.
    pub step: String,
    /// Total `MANIFOLD_SOLID_BREP` solids (board + component solids).
    pub solids: usize,
    /// Component solids (everything except the board substrate).
    pub components: usize,
    /// Non-fatal notes (skipped non-closed meshes, unreadable external models, ...).
    pub warnings: Vec<String>,
}

type TriColor = ([[f32; 3]; 3], [u8; 3]);

#[derive(Debug, Clone)]
struct Face {
    outer: Vec<[f64; 3]>,
    holes: Vec<Vec<[f64; 3]>>,
}

#[derive(Debug, Clone)]
struct BrepSolid {
    name: String,
    color: [u8; 3],
    faces: Vec<Face>,
}

#[derive(Default)]
struct PartCollector {
    tris: Vec<TriColor>,
}

impl MeshSink for PartCollector {
    fn tri(&mut self, p: [[f32; 3]; 3], color: [u8; 3]) {
        self.tris.push((p, color));
    }
}

// ---------------------------------------------------------------------------
// Small vector helpers
// ---------------------------------------------------------------------------

fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn norm3(a: [f64; 3]) -> f64 {
    dot3(a, a).sqrt()
}
fn normalize3(a: [f64; 3]) -> [f64; 3] {
    let l = norm3(a);
    if l < 1e-12 {
        [0.0, 0.0, 1.0]
    } else {
        [a[0] / l, a[1] / l, a[2] / l]
    }
}

fn signed_area(poly: &[Point2]) -> f64 {
    let mut sum = 0.0;
    for i in 0..poly.len() {
        let a = poly[i];
        let b = poly[(i + 1) % poly.len()];
        sum += a.x * b.y - b.x * a.y;
    }
    sum / 2.0
}

/// Newell normal of a (not necessarily planar) polygon loop.
fn newell_normal(pts: &[[f64; 3]]) -> [f64; 3] {
    let mut n = [0.0; 3];
    let len = pts.len();
    if len < 3 {
        return [0.0, 0.0, 0.0];
    }
    for i in 0..len {
        let a = pts[i];
        let b = pts[(i + 1) % len];
        n[0] += (a[1] - b[1]) * (a[2] + b[2]);
        n[1] += (a[2] - b[2]) * (a[0] + b[0]);
        n[2] += (a[0] - b[0]) * (a[1] + b[1]);
    }
    n
}

/// Orient the outer loop along `hint` and hole loops against it.
fn oriented_face(mut outer: Vec<[f64; 3]>, mut holes: Vec<Vec<[f64; 3]>>, hint: [f64; 3]) -> Face {
    let n = newell_normal(&outer);
    if dot3(n, hint) < 0.0 {
        outer.reverse();
    }
    for h in &mut holes {
        let nh = newell_normal(h);
        if dot3(nh, hint) > 0.0 {
            h.reverse();
        }
    }
    Face { outer, holes }
}

fn clean_polygon(poly: &[Point2]) -> Vec<Point2> {
    let mut out: Vec<Point2> = Vec::with_capacity(poly.len());
    for &p in poly {
        if !p.x.is_finite() || !p.y.is_finite() {
            continue;
        }
        if let Some(last) = out.last() {
            if (last.x - p.x).abs() < 1e-9 && (last.y - p.y).abs() < 1e-9 {
                continue;
            }
        }
        out.push(p);
    }
    if out.len() > 1 {
        let first = out[0];
        let last = *out.last().unwrap();
        if (first.x - last.x).abs() < 1e-9 && (first.y - last.y).abs() < 1e-9 {
            out.pop();
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Board substrate B-rep
// ---------------------------------------------------------------------------

fn board_solid(board: &BoardDoc) -> BrepSolid {
    let thickness = if board.thickness_mm.is_finite() && board.thickness_mm > 0.01 {
        board.thickness_mm
    } else {
        1.6
    };
    let mut outline = clean_polygon(&board.outline);
    if outline.len() < 3 || signed_area(&outline).abs() < 1e-9 {
        let bb = board.bbox().unwrap_or([0.0, 0.0, 60.0, 40.0]);
        let (x0, y0, x1, y1) = (bb[0], bb[1], bb[2], bb[3]);
        outline = vec![
            Point2::new(x0, y0),
            Point2::new(x1, y0),
            Point2::new(x1, y1),
            Point2::new(x0, y1),
        ];
    }
    if signed_area(&outline) < 0.0 {
        outline.reverse();
    }
    let cutouts: Vec<Vec<Point2>> = board
        .cutouts
        .iter()
        .map(|c| clean_polygon(c))
        .filter(|c| c.len() >= 3 && signed_area(c).abs() > 1e-9)
        .map(|mut c| {
            if signed_area(&c) < 0.0 {
                c.reverse();
            }
            c
        })
        .collect();

    let zt = 0.0;
    let zb = -thickness;
    let mut faces: Vec<Face> = Vec::new();
    let lift = |poly: &[Point2], z: f64| -> Vec<[f64; 3]> { poly.iter().map(|p| [p.x, p.y, z]).collect() };
    // Top (+Z) and bottom (-Z) plate faces, with cutouts as inner loops.
    faces.push(oriented_face(
        lift(&outline, zt),
        cutouts.iter().map(|c| lift(c, zt)).collect(),
        [0.0, 0.0, 1.0],
    ));
    faces.push(oriented_face(
        lift(&outline, zb),
        cutouts.iter().map(|c| lift(c, zb)).collect(),
        [0.0, 0.0, -1.0],
    ));
    // Outer side walls; for a CCW outline the outward normal of a->b is (dy, -dx, 0).
    let n = outline.len();
    for i in 0..n {
        let a = outline[i];
        let b = outline[(i + 1) % n];
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        if dx.abs() < 1e-12 && dy.abs() < 1e-12 {
            continue;
        }
        let quad = vec![[a.x, a.y, zb], [b.x, b.y, zb], [b.x, b.y, zt], [a.x, a.y, zt]];
        faces.push(oriented_face(quad, Vec::new(), [dy, -dx, 0.0]));
    }
    // Cutout walls; the wall normal points into the hole interior (-dy, dx, 0) for CCW cutouts.
    for cut in &cutouts {
        let m = cut.len();
        for i in 0..m {
            let a = cut[i];
            let b = cut[(i + 1) % m];
            let (dx, dy) = (b.x - a.x, b.y - a.y);
            if dx.abs() < 1e-12 && dy.abs() < 1e-12 {
                continue;
            }
            let quad = vec![[a.x, a.y, zb], [b.x, b.y, zb], [b.x, b.y, zt], [a.x, a.y, zt]];
            faces.push(oriented_face(quad, Vec::new(), [-dy, dx, 0.0]));
        }
    }
    BrepSolid {
        name: "PCB".into(),
        color: [24, 92, 63],
        faces,
    }
}

// ---------------------------------------------------------------------------
// Triangle meshes -> closed B-rep solids
// ---------------------------------------------------------------------------

fn quant_key(p: [f32; 3]) -> (i64, i64, i64) {
    // Weld vertices within 1 micron (PCB dimensions are normally >= 0.001 mm).
    let q = |v: f32| (v as f64 * 1000.0).round() as i64;
    (q(p[0]), q(p[1]), q(p[2]))
}

fn find_root(parent: &mut [usize], mut x: usize) -> usize {
    while parent[x] != x {
        parent[x] = parent[parent[x]];
        x = parent[x];
    }
    x
}

/// Split a colored triangle soup into connected components. Each closed,
/// consistently oriented component becomes one `BrepSolid`; open/non-manifold
/// or non-orientable components are skipped with a warning.
fn triangle_solids(name: &str, tris: &[TriColor], warnings: &mut Vec<String>) -> Vec<BrepSolid> {
    // 1. Weld shared vertices and drop degenerate triangles.
    let mut vmap: BTreeMap<(i64, i64, i64), usize> = BTreeMap::new();
    let mut verts: Vec<[f64; 3]> = Vec::new();
    let mut faces: Vec<([usize; 3], [u8; 3])> = Vec::new();
    for (tri, color) in tris {
        if !tri.iter().all(|p| p.iter().all(|v| v.is_finite())) {
            continue;
        }
        let mut ids = [0usize; 3];
        for k in 0..3 {
            let p = tri[k];
            let id = *vmap.entry(quant_key(p)).or_insert_with(|| {
                verts.push([p[0] as f64, p[1] as f64, p[2] as f64]);
                verts.len() - 1
            });
            ids[k] = id;
        }
        if ids[0] == ids[1] || ids[1] == ids[2] || ids[0] == ids[2] {
            continue;
        }
        let n = cross3(
            sub3(verts[ids[1]], verts[ids[0]]),
            sub3(verts[ids[2]], verts[ids[0]]),
        );
        if norm3(n) < 1e-12 {
            continue;
        }
        faces.push((ids, *color));
    }
    if faces.is_empty() {
        return Vec::new();
    }

    // 2. Face adjacency via undirected edges + connected components.
    let mut edge_faces: BTreeMap<(usize, usize), Vec<(usize, i8)>> = BTreeMap::new();
    for (fi, (ids, _)) in faces.iter().enumerate() {
        for k in 0..3 {
            let a = ids[k];
            let b = ids[(k + 1) % 3];
            let (lo, hi, dir) = if a < b { (a, b, 1i8) } else { (b, a, -1i8) };
            edge_faces.entry((lo, hi)).or_default().push((fi, dir));
        }
    }
    let mut parent: Vec<usize> = (0..faces.len()).collect();
    for list in edge_faces.values() {
        for w in list.windows(2) {
            let ra = find_root(&mut parent, w[0].0);
            let rb = find_root(&mut parent, w[1].0);
            if ra != rb {
                parent[rb] = ra;
            }
        }
    }
    let mut comps: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for fi in 0..faces.len() {
        let r = find_root(&mut parent, fi);
        comps.entry(r).or_default().push(fi);
    }

    // 3. Validate, orient (outward), and emit one solid per closed component.
    let mut out: Vec<BrepSolid> = Vec::new();
    for (ci, (_, flist)) in comps.into_iter().enumerate() {
        let mut emap: BTreeMap<(usize, usize), Vec<(usize, i8)>> = BTreeMap::new();
        for (li, &fi) in flist.iter().enumerate() {
            let ids = faces[fi].0;
            for k in 0..3 {
                let a = ids[k];
                let b = ids[(k + 1) % 3];
                let (lo, hi, dir) = if a < b { (a, b, 1i8) } else { (b, a, -1i8) };
                emap.entry((lo, hi)).or_default().push((li, dir));
            }
        }
        if emap.values().any(|v| v.len() != 2) {
            warnings.push(format!(
                "{name}: skipped non-closed mesh component ({} triangle(s))",
                flist.len()
            ));
            continue;
        }
        // BFS orientation: across a shared edge the two traversals must be opposite.
        let n = flist.len();
        let mut adj: Vec<Vec<(usize, bool)>> = vec![Vec::new(); n];
        for v in emap.values() {
            let (f1, d1) = v[0];
            let (f2, d2) = v[1];
            let need_flip = d1 == d2;
            adj[f1].push((f2, need_flip));
            adj[f2].push((f1, need_flip));
        }
        let mut flip: Vec<Option<bool>> = vec![None; n];
        let mut queue: VecDeque<usize> = VecDeque::new();
        flip[0] = Some(false);
        queue.push_back(0);
        let mut orientable = true;
        while let Some(f) = queue.pop_front() {
            let sf = flip[f].unwrap();
            for &(g, need_flip) in &adj[f] {
                let want = sf ^ need_flip;
                match flip[g] {
                    None => {
                        flip[g] = Some(want);
                        queue.push_back(g);
                    }
                    Some(sg) if sg != want => orientable = false,
                    _ => {}
                }
            }
        }
        if !orientable || flip.iter().any(|x| x.is_none()) {
            warnings.push(format!("{name}: skipped non-orientable mesh component"));
            continue;
        }
        let mut tris_o: Vec<[usize; 3]> = Vec::with_capacity(n);
        for (li, &fi) in flist.iter().enumerate() {
            let mut ids = faces[fi].0;
            if flip[li].unwrap() {
                ids.swap(1, 2);
            }
            tris_o.push(ids);
        }
        // Closed consistently oriented shell: signed volume < 0 means inward normals.
        let mut vol6 = 0.0f64;
        for ids in &tris_o {
            vol6 += dot3(verts[ids[0]], cross3(verts[ids[1]], verts[ids[2]]));
        }
        if vol6 < 0.0 {
            for ids in &mut tris_o {
                ids.swap(1, 2);
            }
        }
        let color = faces[flist[0]].1;
        let solid_name = if ci == 0 {
            name.to_string()
        } else {
            format!("{name}_{}", ci + 1)
        };
        let faces_out = tris_o
            .iter()
            .map(|ids| Face {
                outer: vec![verts[ids[0]], verts[ids[1]], verts[ids[2]]],
                holes: Vec::new(),
            })
            .collect();
        out.push(BrepSolid {
            name: solid_name,
            color,
            faces: faces_out,
        });
    }
    out
}

fn box_triangles(
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    z0: f32,
    z1: f32,
    top: [u8; 3],
    side: [u8; 3],
) -> Vec<TriColor> {
    let mut c = PartCollector::default();
    let p000 = [x0, y0, z0];
    let p100 = [x1, y0, z0];
    let p110 = [x1, y1, z0];
    let p010 = [x0, y1, z0];
    let p001 = [x0, y0, z1];
    let p101 = [x1, y0, z1];
    let p111 = [x1, y1, z1];
    let p011 = [x0, y1, z1];
    c.quad([p001, p101, p111, p011], top);
    c.quad([p000, p010, p110, p100], side);
    c.quad([p000, p100, p101, p001], side);
    c.quad([p100, p110, p111, p101], side);
    c.quad([p110, p010, p011, p111], side);
    c.quad([p010, p000, p001, p011], side);
    c.tris
}

// ---------------------------------------------------------------------------
// STEP Part 21 writer
// ---------------------------------------------------------------------------

fn real(v: f64) -> String {
    if !v.is_finite() {
        return "0.0".into();
    }
    let r = (v * 1e6).round() / 1e6;
    let r = if r == 0.0 { 0.0 } else { r };
    let mut s = format!("{r:.6}");
    while s.ends_with('0') {
        s.pop();
    }
    if s.ends_with('.') {
        s.push('0');
    }
    if s == "-0.0" {
        s = "0.0".into();
    }
    s
}

/// Sanitize a string for a Part 21 single-quoted literal (ASCII printable only).
fn step_ascii(s: &str) -> String {
    let out: String = s
        .chars()
        .map(|c| {
            let u = c as u32;
            if (0x20..=0x7e).contains(&u) && c != '\'' {
                c
            } else if c == '\'' {
                '_'
            } else {
                ' '
            }
        })
        .collect();
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    if out.is_empty() {
        "item".into()
    } else {
        out
    }
}

fn perpendicular_ref(n: [f64; 3]) -> [f64; 3] {
    let t = if n[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
    normalize3(cross3(n, t))
}

struct StepWriter {
    entities: Vec<String>,
}

impl StepWriter {
    fn new() -> Self {
        Self {
            entities: Vec::new(),
        }
    }
    fn add(&mut self, entity: impl Into<String>) -> usize {
        self.entities.push(entity.into());
        self.entities.len()
    }
    fn point(&mut self, p: [f64; 3]) -> usize {
        self.add(format!(
            "CARTESIAN_POINT('',({},{},{}))",
            real(p[0]),
            real(p[1]),
            real(p[2])
        ))
    }
    fn direction(&mut self, d: [f64; 3]) -> usize {
        let u = normalize3(d);
        self.add(format!(
            "DIRECTION('',({},{},{}))",
            real(u[0]),
            real(u[1]),
            real(u[2])
        ))
    }
    fn axis2(&mut self, origin: [f64; 3], axis: [f64; 3], refdir: [f64; 3]) -> usize {
        let o = self.point(origin);
        let a = self.direction(axis);
        let r = self.direction(refdir);
        self.add(format!("AXIS2_PLACEMENT_3D('',#{o},#{a},#{r})"))
    }
}

fn clean_loop_f64(pts: &[[f64; 3]]) -> Vec<[f64; 3]> {
    let mut out: Vec<[f64; 3]> = Vec::with_capacity(pts.len());
    let key = |p: &[f64; 3]| -> (i64, i64, i64) {
        (
            (p[0] * 1e4).round() as i64,
            (p[1] * 1e4).round() as i64,
            (p[2] * 1e4).round() as i64,
        )
    };
    for p in pts {
        if !p.iter().all(|v| v.is_finite()) {
            continue;
        }
        if let Some(last) = out.last() {
            if key(last) == key(p) {
                continue;
            }
        }
        out.push(*p);
    }
    if out.len() > 1 && key(&out[0]) == key(out.last().unwrap()) {
        out.pop();
    }
    out
}

struct SolidCtx {
    /// (x,y,z) at 1e-4 mm -> (VERTEX_POINT entity, CARTESIAN_POINT entity, point)
    vertices: BTreeMap<(i64, i64, i64), (usize, usize, [f64; 3])>,
    /// (min vertex entity, max vertex entity) -> EDGE_CURVE entity
    edges: BTreeMap<(usize, usize), usize>,
}

fn vertex_for(
    w: &mut StepWriter,
    ctx: &mut SolidCtx,
    p: [f64; 3],
) -> (usize, usize) {
    let key = (
        (p[0] * 1e4).round() as i64,
        (p[1] * 1e4).round() as i64,
        (p[2] * 1e4).round() as i64,
    );
    if let Some(&(vid, pid, _)) = ctx.vertices.get(&key) {
        return (vid, pid);
    }
    let pt = w.point(p);
    let vid = w.add(format!("VERTEX_POINT('',#{pt})"));
    ctx.vertices.insert(key, (vid, pt, p));
    (vid, pt)
}

/// Return `(EDGE_CURVE entity, forward)` where `forward` is true when `a -> b`
/// matches the edge's canonical (min vertex -> max vertex) direction.
fn edge_for(
    w: &mut StepWriter,
    ctx: &mut SolidCtx,
    a: [f64; 3],
    b: [f64; 3],
) -> Option<(usize, bool)> {
    let (va, pa) = vertex_for(w, ctx, a);
    let (vb, pb) = vertex_for(w, ctx, b);
    if va == vb {
        return None;
    }
    let (key, forward, v_start, p_start, c_start, v_end, c_end) = if va < vb {
        ((va, vb), true, va, pa, a, vb, b)
    } else {
        ((vb, va), false, vb, pb, b, va, a)
    };
    if let Some(&eid) = ctx.edges.get(&key) {
        return Some((eid, forward));
    }
    let dir_v = normalize3(sub3(c_end, c_start));
    let dir = w.direction(dir_v);
    let vector = w.add(format!("VECTOR('',#{dir},1.)"));
    let line = w.add(format!("LINE('',#{p_start},#{vector})"));
    let ec = w.add(format!(
        "EDGE_CURVE('',#{v_start},#{v_end},#{line},.T.)"
    ));
    ctx.edges.insert(key, ec);
    Some((ec, forward))
}

fn write_solid(w: &mut StepWriter, solid: &BrepSolid) -> usize {
    let mut ctx = SolidCtx {
        vertices: BTreeMap::new(),
        edges: BTreeMap::new(),
    };
    let mut face_ids: Vec<usize> = Vec::new();
    for face in &solid.faces {
        let outer = clean_loop_f64(&face.outer);
        if outer.len() < 3 {
            continue;
        }
        let normal_raw = newell_normal(&outer);
        if norm3(normal_raw) < 1e-12 {
            continue;
        }
        let normal = normalize3(normal_raw);
        let refd = perpendicular_ref(normal);
        let plane_axis = w.axis2(outer[0], normal, refd);
        let plane = w.add(format!("PLANE('',#{plane_axis})"));

        let mut bound_ids: Vec<usize> = Vec::new();
        // Outer bound.
        let mut oriented: Vec<usize> = Vec::new();
        for i in 0..outer.len() {
            let a = outer[i];
            let b = outer[(i + 1) % outer.len()];
            if let Some((ec, forward)) = edge_for(w, &mut ctx, a, b) {
                let sense = if forward { ".T." } else { ".F." };
                oriented.push(w.add(format!("ORIENTED_EDGE('',*,*,#{ec},{sense})")));
            }
        }
        if oriented.len() >= 3 {
            let list = oriented
                .iter()
                .map(|id| format!("#{id}"))
                .collect::<Vec<_>>()
                .join(",");
            let lp = w.add(format!("EDGE_LOOP('',({list}))"));
            bound_ids.push(w.add(format!("FACE_OUTER_BOUND('',#{lp},.T.)")));
        }
        // Inner (hole) bounds.
        for hole in &face.holes {
            let pts = clean_loop_f64(hole);
            if pts.len() < 3 {
                continue;
            }
            let mut oriented: Vec<usize> = Vec::new();
            for i in 0..pts.len() {
                let a = pts[i];
                let b = pts[(i + 1) % pts.len()];
                if let Some((ec, forward)) = edge_for(w, &mut ctx, a, b) {
                    let sense = if forward { ".T." } else { ".F." };
                    oriented.push(w.add(format!("ORIENTED_EDGE('',*,*,#{ec},{sense})")));
                }
            }
            if oriented.len() >= 3 {
                let list = oriented
                    .iter()
                    .map(|id| format!("#{id}"))
                    .collect::<Vec<_>>()
                    .join(",");
                let lp = w.add(format!("EDGE_LOOP('',({list}))"));
                bound_ids.push(w.add(format!("FACE_BOUND('',#{lp},.T.)")));
            }
        }
        if bound_ids.is_empty() {
            continue;
        }
        let bounds = bound_ids
            .iter()
            .map(|id| format!("#{id}"))
            .collect::<Vec<_>>()
            .join(",");
        face_ids.push(w.add(format!("ADVANCED_FACE('',({bounds}),#{plane},.T.)")));
    }
    let list = face_ids
        .iter()
        .map(|id| format!("#{id}"))
        .collect::<Vec<_>>()
        .join(",");
    let shell = w.add(format!("CLOSED_SHELL('',({list}))"));
    let name = step_ascii(&solid.name);
    w.add(format!("MANIFOLD_SOLID_BREP('{name}',#{shell})"))
}

fn utc_timestamp() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86400) as i64;
    let rem = secs % 86400;
    let (hh, mm, ss) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    // Howard Hinnant's civil_from_days.
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mth = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if mth <= 2 { y + 1 } else { y };
    format!("{y:04}-{mth:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}")
}

fn finish_step(project_name: &str, w: StepWriter) -> String {
    let name = step_ascii(&format!("{project_name}.step"));
    let title = step_ascii(&format!("{project_name} board assembly"));
    let mut out = String::new();
    let _ = writeln!(out, "ISO-10303-21;");
    let _ = writeln!(out, "HEADER;");
    let _ = writeln!(out, "FILE_DESCRIPTION(('{title}'),'2;1');");
    let _ = writeln!(
        out,
        "FILE_NAME('{name}','{}',('sEDA'),(''),'sEDA {}','sEDA','');",
        utc_timestamp(),
        env!("CARGO_PKG_VERSION")
    );
    let _ = writeln!(
        out,
        "FILE_SCHEMA(('AUTOMOTIVE_DESIGN {{ 1 0 10303 214 1 1 1 1 }}'));"
    );
    let _ = writeln!(out, "ENDSEC;");
    let _ = writeln!(out, "DATA;");
    for (i, e) in w.entities.iter().enumerate() {
        let _ = writeln!(out, "#{} = {};", i + 1, e);
    }
    let _ = writeln!(out, "ENDSEC;");
    let _ = writeln!(out, "END-ISO-10303-21;");
    out
}

// ---------------------------------------------------------------------------
// Public entry point
// ---------------------------------------------------------------------------

/// Export the board assembly (substrate + component bodies) as an AP214 STEP
/// file using closed planar B-rep solids in millimetres.
///
/// Components use (in order) an external STL/OBJ model attached to the
/// footprint (`fp.model`), the library footprint's procedural 3D body, or a
/// pad-extent fallback box — matching the 3D PNG preview. `board_only` skips
/// all component solids.
pub fn board_step(
    project: &Project,
    library: &Library,
    base_dir: Option<&Path>,
    board_only: bool,
) -> StepExport {
    let mut solids: Vec<BrepSolid> = vec![board_solid(&project.board)];
    let mut warnings: Vec<String> = Vec::new();
    let mut components = 0usize;
    if !board_only {
        for fp in &project.board.footprints {
            if fp.board_only {
                continue;
            }
            let mut fp_solids: Vec<BrepSolid> = Vec::new();
            let mut used_external = false;
            if let Some(model) = &fp.model {
                if let Some(path) = resolve_model_path(model, base_dir, library, &fp.part_id) {
                    match load_mesh_triangles(&path) {
                        Ok(tris) => {
                            used_external = true;
                            let scale = fp.model_scale.unwrap_or(1.0) as f32;
                            let tf: Vec<TriColor> = tris
                                .iter()
                                .map(|t| {
                                    let xf = |p: &Vec3| -> [f32; 3] {
                                        let r = rotate_ccw(
                                            Point2::new((p.x * scale) as f64, (p.y * scale) as f64),
                                            fp.rotation,
                                        );
                                        [fp.x as f32 + r.x as f32, fp.y as f32 + r.y as f32, p.z * scale]
                                    };
                                    ([xf(&t[0]), xf(&t[1]), xf(&t[2])], [140u8, 150, 164])
                                })
                                .collect();
                            fp_solids.extend(triangle_solids(&fp.reference, &tf, &mut warnings));
                        }
                        Err(e) => warnings.push(format!("{}: {e}", fp.reference)),
                    }
                }
            }
            if !used_external {
                let fp_def = library
                    .get(&fp.part_id)
                    .and_then(|p| p.footprint(&fp.footprint_id));
                if let Some(body) = fp_def.and_then(|f| f.body.as_ref()) {
                    let mut collector = PartCollector::default();
                    render_component_body(&mut collector, fp, body);
                    fp_solids.extend(triangle_solids(&fp.reference, &collector.tris, &mut warnings));
                } else if let Some((x0, y0, x1, y1, h)) = fallback_body_box(fp) {
                    let top = if fp.side == Side::Top {
                        [92u8, 98, 110]
                    } else {
                        [62u8, 68, 80]
                    };
                    let tris = box_triangles(x0, y0, x1, y1, 0.0, h, top, [46, 51, 61]);
                    fp_solids.extend(triangle_solids(&fp.reference, &tris, &mut warnings));
                }
            }
            components += fp_solids.len();
            solids.extend(fp_solids);
        }
    }

    let mut w = StepWriter::new();
    // Application + product structure.
    let app = w.add("APPLICATION_CONTEXT('core data for automotive mechanical design processes')");
    let _app_proto = w.add(format!(
        "APPLICATION_PROTOCOL_DEFINITION('international standard','automotive_design',2000,#{app})"
    ));
    // Units and 3D geometric representation context.
    let len_unit = w.add("( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) )");
    let ang_unit = w.add("( NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.) )");
    let sol_unit = w.add("( NAMED_UNIT(*) SI_UNIT($,.STERADIAN.) SOLID_ANGLE_UNIT() )");
    let unc = w.add(format!(
        "UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-06),#{len_unit},'distance_accuracy_value','confusion accuracy')"
    ));
    let ctx = w.add(format!(
        "( GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#{unc})) GLOBAL_UNIT_ASSIGNED_CONTEXT((#{len_unit},#{ang_unit},#{sol_unit})) REPRESENTATION_CONTEXT('sEDA','3D') )"
    ));
    let prod_ctx = w.add(format!("PRODUCT_CONTEXT('',#{app},'mechanical')"));
    let pname = step_ascii(&project.name);
    let product = w.add(format!("PRODUCT('{pname}','{pname}','',(#{prod_ctx}))"));
    let pdf = w.add(format!("PRODUCT_DEFINITION_FORMATION('','',#{product})"));
    let pd_ctx = w.add(format!("PRODUCT_DEFINITION_CONTEXT('part definition',#{app},'design')"));
    let pd = w.add(format!("PRODUCT_DEFINITION('design','',#{pdf},#{pd_ctx})"));
    let pds = w.add(format!("PRODUCT_DEFINITION_SHAPE('','',#{pd})"));
    let origin_axis = w.axis2([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);

    let solid_ids: Vec<usize> = solids.iter().map(|s| write_solid(&mut w, s)).collect();
    let mut rep_items = vec![origin_axis];
    rep_items.extend(solid_ids.iter().copied());
    let items = rep_items
        .iter()
        .map(|id| format!("#{id}"))
        .collect::<Vec<_>>()
        .join(",");
    let shape_rep = w.add(format!(
        "ADVANCED_BREP_SHAPE_REPRESENTATION('',({items}),#{ctx})"
    ));
    let _sdr = w.add(format!("SHAPE_DEFINITION_REPRESENTATION(#{pds},#{shape_rep})"));
    let _prpc = w.add(format!("PRODUCT_RELATED_PRODUCT_CATEGORY('part',$,(#{product}))"));

    // Per-solid colors (presentation styles).
    let mut styled: Vec<usize> = Vec::new();
    for (solid, sid) in solids.iter().zip(solid_ids.iter()) {
        let rgb = w.add(format!(
            "COLOUR_RGB('',{},{},{})",
            real(solid.color[0] as f64 / 255.0),
            real(solid.color[1] as f64 / 255.0),
            real(solid.color[2] as f64 / 255.0)
        ));
        let fasc = w.add(format!("FILL_AREA_STYLE_COLOUR('',#{rgb})"));
        let fas = w.add(format!("FILL_AREA_STYLE('',(#{fasc}))"));
        let ssfa = w.add(format!("SURFACE_STYLE_FILL_AREA(#{fas})"));
        let sss = w.add(format!("SURFACE_SIDE_STYLE('',(#{ssfa}))"));
        let ssu = w.add(format!("SURFACE_STYLE_USAGE(.BOTH.,#{sss})"));
        let psa = w.add(format!("PRESENTATION_STYLE_ASSIGNMENT((#{ssu}))"));
        styled.push(w.add(format!("STYLED_ITEM('color',(#{psa}),#{sid})")));
    }
    if !styled.is_empty() {
        let list = styled
            .iter()
            .map(|id| format!("#{id}"))
            .collect::<Vec<_>>()
            .join(",");
        w.add(format!(
            "MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION('',({list}),#{ctx})"
        ));
    }

    let step = finish_step(&project.name, w);
    StepExport {
        step,
        solids: solids.len(),
        components,
        warnings,
    }
}

