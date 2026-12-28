//! STEP (ISO 10303-21, AP214 `AUTOMOTIVE_DESIGN`) 3D export and import.
//!
//! Export: the board substrate (extruded outline with cutouts) and component
//! bodies as closed B-rep solids (`MANIFOLD_SOLID_BREP`), using planar
//! `ADVANCED_FACE`s (`PLANE` surfaces with `LINE` edges) plus analytic
//! `CYLINDRICAL_SURFACE` solids (`CIRCLE` edges + seam line) for cylinders, in
//! millimetres with the board top at z = 0 and the substrate spanning
//! z = -thickness..0 (the same convention as the 3D PNG preview and external
//! STL/OBJ component models).
//!
//! Import: reads planar and cylindrical B-rep faces from STEP files
//! (`LINE`/`CIRCLE` edge curves, including `SURFACE_CURVE`/`SEAM_CURVE`
//! wrappers as written by OCCT/KiCad) and tessellates them into triangles,
//! used for `.step`/`.stp` component 3D models and mesh conversion.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt::Write as _;
use std::path::Path;

use seda_cad::collect_pads;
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
    /// Open `SHELL_BASED_SURFACE_MODEL` surface models (e.g. open external meshes).
    pub surfaces: usize,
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
enum SolidKind {
    /// Closed shell of planar faces.
    Faces(Vec<Face>),
    /// Closed analytic cylinder (axis +Z): bottom/top circular planes and a
    /// `CYLINDRICAL_SURFACE` lateral face with a seam line.
    Cylinder { cx: f64, cy: f64, r: f64, z0: f64, z1: f64 },
}

#[derive(Debug, Clone)]
struct BrepSolid {
    name: String,
    color: [u8; 3],
    kind: SolidKind,
}

#[derive(Debug, Clone, Copy)]
struct CylinderPrim {
    cx: f32,
    cy: f32,
    radius: f32,
    z0: f32,
    z1: f32,
    color: [u8; 3],
}

#[derive(Default)]
struct PartCollector {
    tris: Vec<TriColor>,
    cylinders: Vec<CylinderPrim>,
}

impl MeshSink for PartCollector {
    fn tri(&mut self, p: [[f32; 3]; 3], color: [u8; 3]) {
        self.tris.push((p, color));
    }
    fn cylinder(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        z0: f32,
        z1: f32,
        color: [u8; 3],
        _segments: usize,
    ) {
        self.cylinders.push(CylinderPrim {
            cx,
            cy,
            radius,
            z0,
            z1,
            color,
        });
    }
}

// ---------------------------------------------------------------------------
// Small vector helpers
// ---------------------------------------------------------------------------

fn mul3(a: [f64; 3], k: f64) -> [f64; 3] {
    [a[0] * k, a[1] * k, a[2] * k]
}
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

fn board_drill_holes(project: &Project, library: &Library) -> Vec<(Point2, f64)> {
    let mut holes: Vec<(Point2, f64)> = Vec::new();
    for pad in collect_pads(project, library) {
        if pad.drill_mm.is_finite() && pad.drill_mm > 0.1 {
            holes.push((pad.center, pad.drill_mm / 2.0));
        }
    }
    for v in &project.board.vias {
        if v.drill.is_finite() && v.drill > 0.1 {
            holes.push((Point2::new(v.x, v.y), v.drill / 2.0));
        }
    }
    // Deduplicate coincident holes (keep the larger radius).
    let mut out: Vec<(Point2, f64)> = Vec::new();
    for (c, r) in holes {
        if let Some(existing) = out
            .iter_mut()
            .find(|(ec, _)| (ec.x - c.x).abs() < 1e-4 && (ec.y - c.y).abs() < 1e-4)
        {
            if r > existing.1 {
                existing.1 = r;
            }
        } else {
            out.push((c, r));
        }
    }
    out
}

fn board_solid(board: &BoardDoc, drill_holes: &[(Point2, f64)]) -> BrepSolid {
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
    // Drill holes (pads/vias) as 16-gon polygons in the substrate plates.
    let hole_polys: Vec<Vec<Point2>> = drill_holes
        .iter()
        .filter(|(c, r)| r.is_finite() && *r > 0.05 && c.x.is_finite() && c.y.is_finite())
        .map(|(c, r)| {
            (0..16usize)
                .map(|i| {
                    let a = i as f64 * std::f64::consts::TAU / 16.0;
                    Point2::new(c.x + r * a.cos(), c.y + r * a.sin())
                })
                .collect()
        })
        .collect();
    // Top (+Z) and bottom (-Z) plate faces, with cutouts and drill holes as inner loops.
    let mut top_holes: Vec<Vec<[f64; 3]>> = cutouts.iter().map(|c| lift(c, zt)).collect();
    top_holes.extend(hole_polys.iter().map(|h| lift(h, zt)));
    let mut bot_holes: Vec<Vec<[f64; 3]>> = cutouts.iter().map(|c| lift(c, zb)).collect();
    bot_holes.extend(hole_polys.iter().map(|h| lift(h, zb)));
    faces.push(oriented_face(lift(&outline, zt), top_holes, [0.0, 0.0, 1.0]));
    faces.push(oriented_face(lift(&outline, zb), bot_holes, [0.0, 0.0, -1.0]));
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
    // Drill hole walls (normal pointing toward the hole centre = -dy, dx for CCW rings).
    for hole in &hole_polys {
        let m = hole.len();
        for i in 0..m {
            let a = hole[i];
            let b = hole[(i + 1) % m];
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
        kind: SolidKind::Faces(faces),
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

struct MeshParts {
    solids: Vec<BrepSolid>,
    /// Welded faces of open / non-manifold / non-orientable components.
    surfaces: Vec<Face>,
}

/// Split a colored triangle soup into connected components. Closed orientable
/// components become `BrepSolid`s; open, non-manifold or non-orientable
/// components are returned as planar triangle faces for an open surface model.
fn triangle_solids_and_surfaces(name: &str, tris: &[TriColor]) -> MeshParts {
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
    let mut result = MeshParts {
        solids: Vec::new(),
        surfaces: Vec::new(),
    };
    if faces.is_empty() {
        return result;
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

    // 3. Closed components -> solids; everything else -> open surface faces.
    for (_, flist) in comps.into_iter() {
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
        let mut closed_ok = false;
        let mut tris_o: Vec<[usize; 3]> = Vec::with_capacity(flist.len());
        if emap.values().all(|v| v.len() == 2) {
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
            if orientable && flip.iter().all(|x| x.is_some()) {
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
                closed_ok = true;
            }
        }
        if closed_ok {
            let color = faces[flist[0]].1;
            let solid_name = if result.solids.is_empty() {
                name.to_string()
            } else {
                format!("{name}_{}", result.solids.len() + 1)
            };
            let faces_out = tris_o
                .iter()
                .map(|ids| Face {
                    outer: vec![verts[ids[0]], verts[ids[1]], verts[ids[2]]],
                    holes: Vec::new(),
                })
                .collect();
            result.solids.push(BrepSolid {
                name: solid_name,
                color,
                kind: SolidKind::Faces(faces_out),
            });
        } else {
            // Open / non-manifold / non-orientable component: keep triangles as surface faces.
            for &fi in &flist {
                let ids = faces[fi].0;
                result.surfaces.push(Face {
                    outer: vec![verts[ids[0]], verts[ids[1]], verts[ids[2]]],
                    holes: Vec::new(),
                });
            }
        }
    }
    result
}

fn triangle_solids(name: &str, tris: &[TriColor], warnings: &mut Vec<String>) -> Vec<BrepSolid> {
    let parts = triangle_solids_and_surfaces(name, tris);
    if !parts.surfaces.is_empty() {
        warnings.push(format!(
            "{name}: {} open surface triangle(s) skipped",
            parts.surfaces.len()
        ));
    }
    parts.solids
}

fn cyl_solid(name: String, c: &CylinderPrim) -> BrepSolid {
    BrepSolid {
        name,
        color: c.color,
        kind: SolidKind::Cylinder {
            cx: c.cx as f64,
            cy: c.cy as f64,
            r: c.radius as f64,
            z0: c.z0 as f64,
            z1: c.z1 as f64,
        },
    }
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

/// Encode a string as a Part 21 string literal body (without the surrounding
/// quotes): apostrophes are doubled and non-ASCII runs use the `\X2\...\X0\`
/// UTF-16 escape.
fn step_string(s: &str) -> String {
    let mut out = String::new();
    let mut wide: Vec<u16> = Vec::new();
    fn flush(wide: &mut Vec<u16>, out: &mut String) {
        if wide.is_empty() {
            return;
        }
        out.push_str("\\X2\\");
        for u in wide.drain(..) {
            let _ = write!(out, "{u:04X}");
        }
        out.push_str("\\X0\\");
    }
    for ch in s.chars() {
        let u = ch as u32;
        if (0x20..=0x7e).contains(&u) {
            flush(&mut wide, &mut out);
            if ch == '\'' {
                out.push_str("''");
            } else {
                out.push(ch);
            }
        } else {
            let mut buf = [0u16; 2];
            for unit in ch.encode_utf16(&mut buf) {
                wide.push(*unit);
            }
        }
    }
    flush(&mut wide, &mut out);
    out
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

fn vertex_for(w: &mut StepWriter, ctx: &mut SolidCtx, p: [f64; 3]) -> (usize, usize) {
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
    let ec = w.add(format!("EDGE_CURVE('',#{v_start},#{v_end},#{line},.T.)"));
    ctx.edges.insert(key, ec);
    Some((ec, forward))
}

/// Emit PLANE `ADVANCED_FACE`s (vertices/edges shared within the call) and
/// return their entity ids.
fn emit_planar_faces(w: &mut StepWriter, faces: &[Face]) -> Vec<usize> {
    let mut ctx = SolidCtx {
        vertices: BTreeMap::new(),
        edges: BTreeMap::new(),
    };
    let mut face_ids: Vec<usize> = Vec::new();
    for face in faces {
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
            let list = oriented.iter().map(|id| format!("#{id}")).collect::<Vec<_>>().join(",");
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
                let list = oriented.iter().map(|id| format!("#{id}")).collect::<Vec<_>>().join(",");
                let lp = w.add(format!("EDGE_LOOP('',({list}))"));
                bound_ids.push(w.add(format!("FACE_BOUND('',#{lp},.T.)")));
            }
        }
        if bound_ids.is_empty() {
            continue;
        }
        let bounds = bound_ids.iter().map(|id| format!("#{id}")).collect::<Vec<_>>().join(",");
        face_ids.push(w.add(format!("ADVANCED_FACE('',({bounds}),#{plane},.T.)")));
    }
    face_ids
}

fn write_planar_solid(w: &mut StepWriter, name: &str, faces: &[Face]) -> usize {
    let face_ids = emit_planar_faces(w, faces);
    let list = face_ids.iter().map(|id| format!("#{id}")).collect::<Vec<_>>().join(",");
    let shell = w.add(format!("CLOSED_SHELL('',({list}))"));
    w.add(format!("MANIFOLD_SOLID_BREP('{}',#{shell})", step_string(name)))
}

/// Analytic cylinder along +Z: two planar circular caps (outer bound = a single
/// full-circle edge) and a `CYLINDRICAL_SURFACE` lateral face whose seam line
/// appears twice (up and down) in its edge loop.
fn write_cylinder_solid(w: &mut StepWriter, name: &str, cx: f64, cy: f64, r: f64, z0: f64, z1: f64) -> usize {
    let pb = [cx + r, cy, z0];
    let pt = [cx + r, cy, z1];
    let pbid = w.point(pb);
    let vb = w.add(format!("VERTEX_POINT('',#{pbid})"));
    let ptid = w.point(pt);
    let vt = w.add(format!("VERTEX_POINT('',#{ptid})"));
    // Bottom and top full circles (CCW around +Z, starting at the seam vertex).
    let ax_b = w.axis2([cx, cy, z0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let circ_b = w.add(format!("CIRCLE('',#{ax_b},{})", real(r)));
    let ec_b = w.add(format!("EDGE_CURVE('',#{vb},#{vb},#{circ_b},.T.)"));
    let ax_t = w.axis2([cx, cy, z1], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let circ_t = w.add(format!("CIRCLE('',#{ax_t},{})", real(r)));
    let ec_t = w.add(format!("EDGE_CURVE('',#{vt},#{vt},#{circ_t},.T.)"));
    // Seam line along the surface from bottom to top.
    let up = w.direction([0.0, 0.0, 1.0]);
    let up_vec = w.add(format!("VECTOR('',#{up},1.)"));
    let seam_line = w.add(format!("LINE('',#{pbid},#{up_vec})"));
    let seam = w.add(format!("EDGE_CURVE('',#{vb},#{vt},#{seam_line},.T.)"));

    // Lateral face: bottom circle CCW, seam up, top circle CW, seam down.
    let oe1 = w.add(format!("ORIENTED_EDGE('',*,*,#{ec_b},.T.)"));
    let oe2 = w.add(format!("ORIENTED_EDGE('',*,*,#{seam},.T.)"));
    let oe3 = w.add(format!("ORIENTED_EDGE('',*,*,#{ec_t},.F.)"));
    let oe4 = w.add(format!("ORIENTED_EDGE('',*,*,#{seam},.F.)"));
    let lat_loop = w.add(format!("EDGE_LOOP('',(#{oe1},#{oe2},#{oe3},#{oe4}))"));
    let lat_bound = w.add(format!("FACE_OUTER_BOUND('',#{lat_loop},.T.)"));
    let ax_cyl = w.axis2([cx, cy, z0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let cyl_surf = w.add(format!("CYLINDRICAL_SURFACE('',#{ax_cyl},{})", real(r)));
    let f_lat = w.add(format!("ADVANCED_FACE('',(#{lat_bound}),#{cyl_surf},.T.)"));

    // Bottom cap: plane normal -Z, circle traversed clockwise seen from +Z.
    let oe_b = w.add(format!("ORIENTED_EDGE('',*,*,#{ec_b},.F.)"));
    let lp_b = w.add(format!("EDGE_LOOP('',(#{oe_b}))"));
    let bd_b = w.add(format!("FACE_OUTER_BOUND('',#{lp_b},.T.)"));
    let ax_plb = w.axis2([cx, cy, z0], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]);
    let pl_b = w.add(format!("PLANE('',#{ax_plb})"));
    let f_b = w.add(format!("ADVANCED_FACE('',(#{bd_b}),#{pl_b},.T.)"));

    // Top cap: plane normal +Z, circle traversed counter-clockwise seen from +Z.
    let oe_t = w.add(format!("ORIENTED_EDGE('',*,*,#{ec_t},.T.)"));
    let lp_t = w.add(format!("EDGE_LOOP('',(#{oe_t}))"));
    let bd_t = w.add(format!("FACE_OUTER_BOUND('',#{lp_t},.T.)"));
    let ax_plt = w.axis2([cx, cy, z1], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let pl_t = w.add(format!("PLANE('',#{ax_plt})"));
    let f_t = w.add(format!("ADVANCED_FACE('',(#{bd_t}),#{pl_t},.T.)"));

    let shell = w.add(format!("CLOSED_SHELL('',(#{f_lat},#{f_b},#{f_t}))"));
    w.add(format!("MANIFOLD_SOLID_BREP('{}',#{shell})", step_string(name)))
}

fn write_solid(w: &mut StepWriter, solid: &BrepSolid) -> usize {
    match &solid.kind {
        SolidKind::Faces(faces) => write_planar_solid(w, &solid.name, faces),
        SolidKind::Cylinder { cx, cy, r, z0, z1 } => {
            write_cylinder_solid(w, &solid.name, *cx, *cy, *r, *z0, *z1)
        }
    }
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

fn finish_step(project_name: &str, w: StepWriter, timestamp: Option<&str>) -> String {
    let file_name = step_string(&format!("{project_name}.step"));
    let title = step_string(&format!("{project_name} board assembly"));
    let ts = match timestamp {
        Some(t) if !t.trim().is_empty() => t.trim().to_string(),
        _ => utc_timestamp(),
    };
    let mut out = String::new();
    let _ = writeln!(out, "ISO-10303-21;");
    let _ = writeln!(out, "HEADER;");
    let _ = writeln!(out, "FILE_DESCRIPTION(('{title}'),'2;1');");
    let _ = writeln!(
        out,
        "FILE_NAME('{file_name}','{ts}',('sEDA'),(''),'sEDA {}','sEDA','');",
        env!("CARGO_PKG_VERSION")
    );
    let _ = writeln!(out, "FILE_SCHEMA(('AUTOMOTIVE_DESIGN {{ 1 0 10303 214 1 1 1 1 }}'));");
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
// Public export entry point
// ---------------------------------------------------------------------------

fn unique_name(used: &mut BTreeSet<String>, base: &str) -> String {
    if used.insert(base.to_string()) {
        return base.to_string();
    }
    let mut k = 2usize;
    loop {
        let cand = format!("{base}_{k}");
        if used.insert(cand.clone()) {
            return cand;
        }
        k += 1;
    }
}

enum GroupKind {
    Solids(Vec<BrepSolid>),
    /// Open triangles exported as a `SHELL_BASED_SURFACE_MODEL` (non-closed meshes).
    Surface(Vec<Face>),
}

struct ProductGroup {
    name: String,
    /// Footprint origin and rotation (None for the board substrate in world coordinates).
    placement: Option<(f64, f64, f64)>,
    kind: GroupKind,
}

/// Move a component solid from board coordinates into footprint-local
/// coordinates so the STEP assembly can place it with an occurrence transform.
fn faces_to_local(faces: &mut [Face], ox: f64, oy: f64, rot_deg: f64) {
    let inv = |p: [f64; 3]| -> [f64; 3] {
        let r = rotate_ccw(Point2::new(p[0] - ox, p[1] - oy), -rot_deg);
        [r.x, r.y, p[2]]
    };
    for f in faces {
        f.outer = f.outer.iter().map(|p| inv(*p)).collect();
        for h in &mut f.holes {
            *h = h.iter().map(|p| inv(*p)).collect();
        }
    }
}

fn solid_to_local(solid: &mut BrepSolid, ox: f64, oy: f64, rot_deg: f64) {
    match &mut solid.kind {
        SolidKind::Faces(faces) => faces_to_local(faces, ox, oy, rot_deg),
        SolidKind::Cylinder { cx, cy, .. } => {
            let r = rotate_ccw(Point2::new(*cx - ox, *cy - oy), -rot_deg);
            *cx = r.x;
            *cy = r.y;
        }
    }
}

/// Export the board assembly (substrate + component bodies) as an AP214 STEP
/// file using closed B-rep solids (planar faces and analytic cylinders) in
/// millimetres.
///
/// Components use (in order) an external STL/OBJ/STEP model attached to the
/// footprint (`fp.model`), the library footprint's procedural 3D body, or a
/// pad-extent fallback box - matching the 3D PNG preview. `board_only` skips
/// all component solids.
/// Options for [`board_step_with_options`].
#[derive(Debug, Clone, Default)]
pub struct StepOptions {
    /// Export only the board substrate (skip component bodies).
    pub board_only: bool,
    /// Fuse overlapping component sub-parts with CSG boolean union.
    pub fuse_shapes: bool,
    /// Fixed STEP header timestamp (defaults to the current UTC time).
    pub timestamp: Option<String>,
    /// Export outer-layer copper (pads, tracks, via barrels) as a `Copper` product.
    pub include_copper: bool,
    /// Export silkscreen references / board texts as flat faces in a `Silkscreen` product.
    pub include_silkscreen: bool,
    /// Cut pad/via drill holes (16-gon cylinders) through the board substrate.
    pub drill_holes: bool,
}

pub fn board_step(
    project: &Project,
    library: &Library,
    base_dir: Option<&Path>,
    board_only: bool,
) -> StepExport {
    board_step_with_options(
        project,
        library,
        base_dir,
        &StepOptions {
            board_only,
            ..Default::default()
        },
    )
}

/// Export the board assembly with explicit options (board-only, CSG shape
/// fusion, fixed header timestamp).
pub fn board_step_with_options(
    project: &Project,
    library: &Library,
    base_dir: Option<&Path>,
    opts: &StepOptions,
) -> StepExport {
    let holes = if opts.drill_holes {
        board_drill_holes(project, library)
    } else {
        Vec::new()
    };
    let mut groups: Vec<ProductGroup> = vec![ProductGroup {
        name: "PCB".into(),
        placement: None,
        kind: GroupKind::Solids(vec![board_solid(&project.board, &holes)]),
    }];
    let mut warnings: Vec<String> = Vec::new();
    let mut components = 0usize;
    let mut surface_models = 0usize;
    let mut used_names: BTreeSet<String> = BTreeSet::new();
    used_names.insert("PCB".into());
    if !opts.board_only {
        for fp in &project.board.footprints {
            if fp.board_only {
                continue;
            }
            let mut fp_solids: Vec<BrepSolid> = Vec::new();
            let mut fp_already_local = false;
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
                            let parts = triangle_solids_and_surfaces(&fp.reference, &tf);
                            fp_solids.extend(parts.solids);
                            if !parts.surfaces.is_empty() {
                                let base = format!("{}_surf", fp.reference);
                                let sname = unique_name(&mut used_names, &base);
                                groups.push(ProductGroup {
                                    name: sname,
                                    placement: Some((fp.x, fp.y, fp.rotation)),
                                    kind: GroupKind::Surface(parts.surfaces),
                                });
                                surface_models += 1;
                            }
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
                    let mut fused = false;
                    if opts.fuse_shapes {
                        // Fuse in footprint-local coordinates: better f32 precision and
                        // predictable directional separation offsets around the origin.
                        // Tessellate analytic cylinders (24 sides) so CSG can merge them
                        // with the box sub-parts too; fused output is a planar solid.
                        let to_local = |p: [f32; 3]| -> [f32; 3] {
                            let r = rotate_ccw(
                                Point2::new(p[0] as f64 - fp.x, p[1] as f64 - fp.y),
                                -fp.rotation,
                            );
                            [r.x as f32, r.y as f32, p[2]]
                        };
                        // Tessellated cylinders go first (component 0, unshifted) so a
                        // box stacked on top of a cylinder is shifted downward into it.
                        let mut all_tris: Vec<TriColor> = Vec::new();
                        for c in &collector.cylinders {
                            let mut tmp = PartCollector::default();
                            crate::image::mesh_cylinder(
                                &mut tmp, c.cx, c.cy, c.radius, c.z0, c.z1, c.color, 24,
                            );
                            all_tris.extend(tmp.tris.iter().map(|(t, col)| {
                                (
                                    [to_local(t[0]), to_local(t[1]), to_local(t[2])],
                                    *col,
                                )
                            }));
                        }
                        all_tris.extend(collector.tris.iter().map(|(t, c)| {
                            (
                                [to_local(t[0]), to_local(t[1]), to_local(t[2])],
                                *c,
                            )
                        }));
                        if let Some(fused_tris) = crate::csg::fuse_triangle_meshes(&all_tris) {
                            let mut trial_warn = Vec::new();
                            let trial = triangle_solids(&fp.reference, &fused_tris, &mut trial_warn);
                            if trial_warn.is_empty() && !trial.is_empty() {
                                fp_solids.extend(trial);
                                fused = true;
                                fp_already_local = true;
                            } else {
                                warnings.push(format!(
                                    "{}: shape fusion failed validation; kept separate solids",
                                    fp.reference
                                ));
                            }
                        }
                    }
                    if !fused {
                        for (ci, cyl) in collector.cylinders.iter().enumerate() {
                            let cname = if collector.cylinders.len() == 1 && collector.tris.is_empty() {
                                fp.reference.clone()
                            } else {
                                format!("{}_cyl{}", fp.reference, ci + 1)
                            };
                            fp_solids.push(cyl_solid(cname, cyl));
                        }
                        fp_solids.extend(triangle_solids(&fp.reference, &collector.tris, &mut warnings));
                    }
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
            if fp_solids.is_empty() {
                continue;
            }
            components += fp_solids.len();
            if !fp_already_local {
                for s in &mut fp_solids {
                    solid_to_local(s, fp.x, fp.y, fp.rotation);
                }
            }
            let gname = unique_name(&mut used_names, &fp.reference);
            groups.push(ProductGroup {
                name: gname,
                placement: Some((fp.x, fp.y, fp.rotation)),
                kind: GroupKind::Solids(fp_solids),
            });
        }
    }
    // Convert open surface groups to footprint-local coordinates and re-order
    // them after the footprint products (group order is cosmetic).
    for g in &mut groups {
        if let GroupKind::Surface(faces) = &mut g.kind {
            if let Some((ox, oy, rot)) = g.placement {
                faces_to_local(faces, ox, oy, rot);
            }
        }
    }
    if opts.include_copper {
        let copper = copper_solids(project, library);
        if !copper.is_empty() {
            let gname = unique_name(&mut used_names, "Copper");
            groups.push(ProductGroup {
                name: gname,
                placement: None,
                kind: GroupKind::Solids(copper),
            });
        }
    }
    if opts.include_silkscreen {
        let silk = silkscreen_faces(project);
        if !silk.is_empty() {
            let gname = unique_name(&mut used_names, "Silkscreen");
            groups.push(ProductGroup {
                name: gname,
                placement: None,
                kind: GroupKind::Surface(silk),
            });
        }
    }

    let mut w = StepWriter::new();
    // Application, units and 3D representation context.
    let app = w.add("APPLICATION_CONTEXT('core data for automotive mechanical design processes')");
    let _app_proto = w.add(format!(
        "APPLICATION_PROTOCOL_DEFINITION('international standard','automotive_design',2000,#{app})"
    ));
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
    let pd_ctx = w.add(format!("PRODUCT_DEFINITION_CONTEXT('part definition',#{app},'design')"));

    // Root assembly product with an empty shape representation; the board and
    // every component are child products placed through NEXT_ASSEMBLY_USAGE_OCCURRENCE.
    let pname = step_string(&project.name);
    let root_product = w.add(format!("PRODUCT('{pname}','{pname}','',(#{prod_ctx}))"));
    let root_pdf = w.add(format!("PRODUCT_DEFINITION_FORMATION('','',#{root_product})"));
    let root_pd = w.add(format!("PRODUCT_DEFINITION('design','',#{root_pdf},#{pd_ctx})"));
    let root_pds = w.add(format!("PRODUCT_DEFINITION_SHAPE('','',#{root_pd})"));
    let root_axis = w.axis2([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let root_rep = w.add(format!("SHAPE_REPRESENTATION('',(#{root_axis}),#{ctx})"));
    let _root_sdr = w.add(format!("SHAPE_DEFINITION_REPRESENTATION(#{root_pds},#{root_rep})"));
    let _root_prpc = w.add(format!("PRODUCT_RELATED_PRODUCT_CATEGORY('part',$,(#{root_product}))"));

    let mut styled: Vec<usize> = Vec::new();
    let mut total_solids = 0usize;
    let mut total_surfaces = 0usize;
    for (gi, group) in groups.iter().enumerate() {
        let gname = step_string(&group.name);
        let product = w.add(format!("PRODUCT('{gname}','{gname}','',(#{prod_ctx}))"));
        let pdf = w.add(format!("PRODUCT_DEFINITION_FORMATION('','',#{product})"));
        let pd = w.add(format!("PRODUCT_DEFINITION('design','',#{pdf},#{pd_ctx})"));
        let pds = w.add(format!("PRODUCT_DEFINITION_SHAPE('','',#{pd})"));
        let local_axis = w.axis2([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let mut style_targets: Vec<(usize, [u8; 3])> = Vec::new();
        let part_rep = match &group.kind {
            GroupKind::Solids(solids) => {
                let solid_ids: Vec<usize> = solids.iter().map(|s| write_solid(&mut w, s)).collect();
                total_solids += solid_ids.len();
                for (solid, sid) in solids.iter().zip(solid_ids.iter()) {
                    style_targets.push((*sid, solid.color));
                }
                let mut rep_items = vec![local_axis];
                rep_items.extend(solid_ids.iter().copied());
                let items = rep_items.iter().map(|id| format!("#{id}")).collect::<Vec<_>>().join(",");
                w.add(format!("ADVANCED_BREP_SHAPE_REPRESENTATION('',({items}),#{ctx})"))
            }
            GroupKind::Surface(faces) => {
                total_surfaces += 1;
                let face_ids = emit_planar_faces(&mut w, faces);
                let list = face_ids.iter().map(|id| format!("#{id}")).collect::<Vec<_>>().join(",");
                let open_shell = w.add(format!("OPEN_SHELL('',({list}))"));
                let sbsm = w.add(format!(
                    "SHELL_BASED_SURFACE_MODEL('{gname}',(#{open_shell}))"
                ));
                w.add(format!(
                    "MANIFOLD_SURFACE_SHAPE_REPRESENTATION('',(#{local_axis},#{sbsm}),#{ctx})"
                ))
            }
        };
        let _sdr = w.add(format!("SHAPE_DEFINITION_REPRESENTATION(#{pds},#{part_rep})"));
        let world_axis = match group.placement {
            Some((tx, ty, rot)) => {
                // sEDA footprint rotation follows `rotate_ccw` (x, y) -> (x c + y s, -x s + y c),
                // so the local X axis maps to (cos rot, -sin rot) in board coordinates.
                let rad = rot.to_radians();
                w.axis2([tx, ty, 0.0], [0.0, 0.0, 1.0], [rad.cos(), -rad.sin(), 0.0])
            }
            None => local_axis,
        };
        let xform = w.add(format!(
            "ITEM_DEFINED_TRANSFORMATION('','',#{local_axis},#{world_axis})"
        ));
        let rrwt = w.add(format!(
            "( REPRESENTATION_RELATIONSHIP('','',#{part_rep},#{root_rep}) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#{xform}) SHAPE_REPRESENTATION_RELATIONSHIP() )"
        ));
        let occ_id = step_string(&format!("{}", gi + 1));
        let nauo = w.add(format!(
            "NEXT_ASSEMBLY_USAGE_OCCURRENCE('{occ_id}','{gname}','',#{root_pd},#{pd},$)"
        ));
        let pds_place = w.add(format!(
            "PRODUCT_DEFINITION_SHAPE('Placement','Placement of an item',#{nauo})"
        ));
        let _cdsr = w.add(format!(
            "CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#{rrwt},#{pds_place})"
        ));
        let _prpc = w.add(format!("PRODUCT_RELATED_PRODUCT_CATEGORY('part',$,(#{product}))"));
        for (sid, color) in style_targets {
            let rgb = w.add(format!(
                "COLOUR_RGB('',{},{},{})",
                real(color[0] as f64 / 255.0),
                real(color[1] as f64 / 255.0),
                real(color[2] as f64 / 255.0)
            ));
            let fasc = w.add(format!("FILL_AREA_STYLE_COLOUR('',#{rgb})"));
            let fas = w.add(format!("FILL_AREA_STYLE('',(#{fasc}))"));
            let ssfa = w.add(format!("SURFACE_STYLE_FILL_AREA(#{fas})"));
            let sss = w.add(format!("SURFACE_SIDE_STYLE('',(#{ssfa}))"));
            let ssu = w.add(format!("SURFACE_STYLE_USAGE(.BOTH.,#{sss})"));
            let psa = w.add(format!("PRESENTATION_STYLE_ASSIGNMENT((#{ssu}))"));
            styled.push(w.add(format!("STYLED_ITEM('color',(#{psa}),#{sid})")));
        }
    }
    if !styled.is_empty() {
        let list = styled.iter().map(|id| format!("#{id}")).collect::<Vec<_>>().join(",");
        w.add(format!(
            "MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION('',({list}),#{ctx})"
        ));
    }

    let step = finish_step(&project.name, w, opts.timestamp.as_deref());
    StepExport {
        step,
        solids: total_solids,
        surfaces: surface_models.max(total_surfaces),
        components,
        warnings,
    }
}

// ---------------------------------------------------------------------------
// Optional outer-layer copper geometry (pads, tracks, via barrels)
// ---------------------------------------------------------------------------

fn capsule_polygon(a: Point2, b: Point2, r: f64, seg: usize) -> Vec<Point2> {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1e-9 || r <= 1e-9 {
        return Vec::new();
    }
    let th = dy.atan2(dx);
    let half_pi = std::f64::consts::FRAC_PI_2;
    let mut pts = Vec::with_capacity((seg + 1) * 2);
    for i in 0..=seg {
        let ang = th - half_pi + std::f64::consts::PI * i as f64 / seg as f64;
        pts.push(Point2::new(b.x + r * ang.cos(), b.y + r * ang.sin()));
    }
    for i in 0..=seg {
        let ang = th + half_pi + std::f64::consts::PI * i as f64 / seg as f64;
        pts.push(Point2::new(a.x + r * ang.cos(), a.y + r * ang.sin()));
    }
    pts
}

/// Extrude a CCW/CW polygon into a planar prism solid spanning `z0..z1`.
fn prism_solid(name: String, poly: &[Point2], z0: f64, z1: f64, color: [u8; 3]) -> Option<BrepSolid> {
    let mut clean = clean_polygon(poly);
    if clean.len() < 3 || signed_area(&clean).abs() < 1e-9 {
        return None;
    }
    if signed_area(&clean) < 0.0 {
        clean.reverse();
    }
    let lift = |z: f64| -> Vec<[f64; 3]> { clean.iter().map(|p| [p.x, p.y, z]).collect() };
    let mut faces = vec![
        oriented_face(lift(z1), Vec::new(), [0.0, 0.0, 1.0]),
        oriented_face(lift(z0), Vec::new(), [0.0, 0.0, -1.0]),
    ];
    let n = clean.len();
    for i in 0..n {
        let a = clean[i];
        let b = clean[(i + 1) % n];
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        if dx.abs() < 1e-12 && dy.abs() < 1e-12 {
            continue;
        }
        faces.push(oriented_face(
            vec![[a.x, a.y, z0], [b.x, b.y, z0], [b.x, b.y, z1], [a.x, a.y, z1]],
            Vec::new(),
            [dy, -dx, 0.0],
        ));
    }
    Some(BrepSolid {
        name,
        color,
        kind: SolidKind::Faces(faces),
    })
}

/// Extruded polygon prism with a circular drill hole (16-gon) through it.
fn prism_solid_with_hole(
    name: String,
    poly: &[Point2],
    cx: f64,
    cy: f64,
    hole_r: f64,
    z0: f64,
    z1: f64,
    color: [u8; 3],
) -> Option<BrepSolid> {
    let mut clean = clean_polygon(poly);
    if clean.len() < 3 || signed_area(&clean).abs() < 1e-9 {
        return None;
    }
    if signed_area(&clean) < 0.0 {
        clean.reverse();
    }
    if hole_r <= 1e-5 {
        return prism_solid(name, &clean, z0, z1, color);
    }
    const SEG: usize = 16;
    let hole = |z: f64| -> Vec<[f64; 3]> {
        (0..SEG)
            .map(|i| {
                let a = i as f64 * std::f64::consts::TAU / SEG as f64;
                [cx + hole_r * a.cos(), cy + hole_r * a.sin(), z]
            })
            .collect()
    };
    let outer = |z: f64| -> Vec<[f64; 3]> { clean.iter().map(|p| [p.x, p.y, z]).collect() };
    let mut faces = vec![
        oriented_face(outer(z1), vec![hole(z1)], [0.0, 0.0, 1.0]),
        oriented_face(outer(z0), vec![hole(z0)], [0.0, 0.0, -1.0]),
    ];
    let n = clean.len();
    for i in 0..n {
        let a = clean[i];
        let b = clean[(i + 1) % n];
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        if dx.abs() < 1e-12 && dy.abs() < 1e-12 {
            continue;
        }
        faces.push(oriented_face(
            vec![[a.x, a.y, z0], [b.x, b.y, z0], [b.x, b.y, z1], [a.x, a.y, z1]],
            Vec::new(),
            [dy, -dx, 0.0],
        ));
    }
    let h0 = hole(z0);
    let h1 = hole(z1);
    for i in 0..SEG {
        let j = (i + 1) % SEG;
        let (dx, dy) = (h0[j][0] - h0[i][0], h0[j][1] - h0[i][1]);
        faces.push(oriented_face(
            vec![h0[i], h0[j], h1[j], h1[i]],
            Vec::new(),
            [-dy, dx, 0.0],
        ));
    }
    Some(BrepSolid {
        name,
        color,
        kind: SolidKind::Faces(faces),
    })
}

/// Z extents `(z_bottom, z_top)` of every copper layer by stack index: outer layers
/// sit above/below the substrate (top z = 0..t, bottom z = -bt - t..-bt); inner
/// layers are embedded inside the substrate using dielectric gap thicknesses when
/// present (else an even share of `board_thickness - sum(copper)`).
fn copper_layer_spans(board: &BoardDoc) -> Vec<(f64, f64)> {
    let n = board.copper_count();
    if n < 2 {
        return Vec::new();
    }
    let bt = if board.thickness_mm.is_finite() && board.thickness_mm > 0.05 {
        board.thickness_mm
    } else {
        1.6
    };
    let mut t = vec![0.035f64; n];
    for l in &board.copper_layers {
        if l.stack_index < n && l.thickness_mm.is_finite() && l.thickness_mm > 0.0 {
            t[l.stack_index] = l.thickness_mm.min(2.0);
        }
    }
    let mut spans = vec![(0.0f64, 0.0f64); n];
    spans[0] = (0.0, t[0]);
    spans[n - 1] = (-bt - t[n - 1], -bt);
    if n > 2 {
        let copper_total: f64 = t.iter().sum();
        let default_gap = ((bt - copper_total) / (n - 1) as f64).max(0.01);
        let mut gaps = vec![default_gap; n - 1];
        for k in 0..n - 1 {
            let sum: f64 = board
                .dielectrics
                .iter()
                .filter(|d| d.after_layer == k && d.thickness_mm.is_finite() && d.thickness_mm > 0.0)
                .map(|d| d.thickness_mm)
                .sum();
            if sum > 0.0 {
                gaps[k] = sum;
            }
        }
        let mut z = 0.0;
        for k in 1..n - 1 {
            z -= t[k - 1] + gaps[k - 1];
            spans[k] = (z - t[k], z);
        }
    }
    spans
}

/// Plated through-hole copper tube: outer/inner walls plus top/bottom annular rings.
fn via_tube_solid(
    name: String,
    x: f64,
    y: f64,
    r_out: f64,
    r_in: f64,
    z0: f64,
    z1: f64,
    color: [u8; 3],
    seg: usize,
) -> Option<BrepSolid> {
    if !(r_out > r_in && r_in > 1e-6 && z1 > z0 + 1e-6) {
        return None;
    }
    let ring = |r: f64, z: f64| -> Vec<[f64; 3]> {
        (0..seg)
            .map(|i| {
                let a = i as f64 * std::f64::consts::TAU / seg as f64;
                [x + r * a.cos(), y + r * a.sin(), z]
            })
            .collect()
    };
    let outer_t = ring(r_out, z1);
    let inner_t = ring(r_in, z1);
    let outer_b = ring(r_out, z0);
    let inner_b = ring(r_in, z0);
    let mut faces = vec![
        oriented_face(outer_t.clone(), vec![inner_t.clone()], [0.0, 0.0, 1.0]),
        oriented_face(outer_b.clone(), vec![inner_b.clone()], [0.0, 0.0, -1.0]),
    ];
    for i in 0..seg {
        let j = (i + 1) % seg;
        let ao = outer_b[i];
        let bo = outer_b[j];
        let (dx, dy) = (bo[0] - ao[0], bo[1] - ao[1]);
        faces.push(oriented_face(
            vec![ao, bo, outer_t[j], outer_t[i]],
            Vec::new(),
            [dy, -dx, 0.0],
        ));
        let ai = inner_b[i];
        let bi = inner_b[j];
        faces.push(oriented_face(
            vec![ai, bi, inner_t[j], inner_t[i]],
            Vec::new(),
            [-dy, dx, 0.0],
        ));
    }
    Some(BrepSolid {
        name,
        color,
        kind: SolidKind::Faces(faces),
    })
}

/// Copper solids for every copper layer (outer pads/tracks/vias plus inner-layer
/// pads and tracks, positioned from the dielectric/copper stackup). Plated THT
/// pads keep their drill hole (annular ring); NPTH pads have no copper layers.
/// Zones, solder mask and silkscreen are not part of this function.
fn copper_solids(project: &Project, library: &Library) -> Vec<BrepSolid> {
    let board = &project.board;
    let n = board.copper_count();
    if n < 2 {
        return Vec::new();
    }
    let spans = copper_layer_spans(board);
    let color = [184u8, 115, 51];
    let mut out: Vec<BrepSolid> = Vec::new();
    let cname = |len: usize| format!("CU_{:04}", len + 1);

    // Pads on every copper layer in their `layers` list (SMD outer pads and plated
    // THT pads on all layers); pads with a drill become annular rings around a
    // plated barrel (barrel wall = 0.025 mm plating, inner radius = drill).
    const PLATING_T: f64 = 0.025;
    for pad in collect_pads(project, library) {
        let mut layers: Vec<usize> = pad.layers.iter().copied().filter(|k| *k < n).collect();
        layers.sort_unstable();
        layers.dedup();
        if layers.is_empty() {
            continue;
        }
        let drill_r = if pad.drill_mm.is_finite() && pad.drill_mm > 0.1 {
            pad.drill_mm / 2.0
        } else {
            0.0
        };
        let hole_r = if drill_r > 1e-4 { drill_r + PLATING_T } else { 0.0 };
        for k in &layers {
            let (z0, z1) = spans[*k];
            if z1 - z0 <= 1e-6 {
                continue;
            }
            if pad.is_circle && pad.radius > 1e-4 {
                if hole_r > 1e-4 && pad.radius > hole_r + 1e-4 {
                    if let Some(s) = via_tube_solid(
                        cname(out.len()),
                        pad.center.x,
                        pad.center.y,
                        pad.radius,
                        hole_r,
                        z0,
                        z1,
                        color,
                        16,
                    ) {
                        out.push(s);
                    }
                } else {
                    out.push(BrepSolid {
                        name: cname(out.len()),
                        color,
                        kind: SolidKind::Cylinder {
                            cx: pad.center.x,
                            cy: pad.center.y,
                            r: pad.radius,
                            z0,
                            z1,
                        },
                    });
                }
            } else if pad.polygon.len() >= 3 {
                if hole_r > 1e-4 {
                    if let Some(s) = prism_solid_with_hole(
                        cname(out.len()),
                        &pad.polygon,
                        pad.center.x,
                        pad.center.y,
                        hole_r,
                        z0,
                        z1,
                        color,
                    ) {
                        out.push(s);
                    }
                } else if let Some(s) = prism_solid(cname(out.len()), &pad.polygon, z0, z1, color) {
                    out.push(s);
                }
            }
        }
        // Plated barrel wall connecting the pad rings through the board.
        if drill_r > 1e-4 && pad.plated {
            let (z0, z1) = (spans[n - 1].0, spans[0].1);
            if let Some(s) = via_tube_solid(
                cname(out.len()),
                pad.center.x,
                pad.center.y,
                hole_r,
                drill_r,
                z0,
                z1,
                color,
                16,
            ) {
                out.push(s);
            }
        }
    }
    // Tracks on every copper layer as capsule prisms per segment.
    for t in &board.tracks {
        if !(t.width > 1e-4) || t.layer >= n {
            continue;
        }
        let (z0, z1) = spans[t.layer];
        if z1 - z0 <= 1e-6 {
            continue;
        }
        for (a, b) in t.segments() {
            let poly = capsule_polygon(a, b, t.width / 2.0, 6);
            if let Some(s) = prism_solid(cname(out.len()), &poly, z0, z1, color) {
                out.push(s);
            }
        }
    }
    // Vias: plated copper barrel (tube with drill hole) spanning the outer surfaces.
    let (z0, z1) = (spans[n - 1].0, spans[0].1);
    for v in &board.vias {
        let r_out = v.diameter / 2.0;
        let r_in = v.drill / 2.0;
        if r_out <= 1e-4 {
            continue;
        }
        if r_out > r_in && r_in > 1e-4 {
            if let Some(s) = via_tube_solid(cname(out.len()), v.x, v.y, r_out, r_in, z0, z1, color, 16) {
                out.push(s);
            }
        } else {
            out.push(BrepSolid {
                name: cname(out.len()),
                color,
                kind: SolidKind::Cylinder {
                    cx: v.x,
                    cy: v.y,
                    r: r_out,
                    z0,
                    z1,
                },
            });
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Optional silkscreen geometry (footprint references and board texts, 5x7 font)
// ---------------------------------------------------------------------------

fn text_faces(
    text: &str,
    origin: Point2,
    size_mm: f64,
    rot_deg: f64,
    mirror_x: bool,
    top: bool,
    z: f64,
) -> Vec<Face> {
    let cell = (size_mm / 7.0).max(0.05);
    let mut faces = Vec::new();
    for (ci, ch) in text.chars().enumerate() {
        let Some(rows) = crate::image::glyph(ch) else { continue };
        for (ry, row) in rows.iter().enumerate() {
            let mut col = 0u8;
            while col < 5 {
                if row & (1 << (4 - col)) == 0 {
                    col += 1;
                    continue;
                }
                let start = col;
                while col < 5 && (row & (1 << (4 - col))) != 0 {
                    col += 1;
                }
                let end = col; // exclusive
                let lx0 = (ci as f64 * 6.0 + start as f64) * cell;
                let lx1 = (ci as f64 * 6.0 + end as f64) * cell;
                let ly0 = ry as f64 * cell;
                let ly1 = (ry as f64 + 1.0) * cell;
                let mut pts = Vec::with_capacity(4);
                for (lx, ly) in [(lx0, ly0), (lx1, ly0), (lx1, ly1), (lx0, ly1)] {
                    let sx = if mirror_x { -lx } else { lx };
                    let r = rotate_ccw(Point2::new(sx, ly), rot_deg);
                    pts.push([origin.x + r.x, origin.y + r.y, z]);
                }
                if !top {
                    // Bottom silk faces point downward (-Z).
                    pts.reverse();
                }
                faces.push(Face {
                    outer: pts,
                    holes: Vec::new(),
                });
            }
        }
    }
    faces
}

/// Flat silkscreen faces: footprint reference labels (`silk_ref`, top/bottom by
/// footprint side) and board texts (`F.*` top, `B.*` bottom). Top ink sits at
/// z = 0.01, bottom ink at z = -board_thickness - 0.01.
fn silkscreen_faces(project: &Project) -> Vec<Face> {
    let board = &project.board;
    let bt = if board.thickness_mm.is_finite() && board.thickness_mm > 0.05 {
        board.thickness_mm
    } else {
        1.6
    };
    let z_top = 0.01;
    let z_bot = -bt - 0.01;
    let mut faces: Vec<Face> = Vec::new();
    for fp in &board.footprints {
        if fp.board_only || !fp.silk_ref || fp.reference.trim().is_empty() {
            continue;
        }
        let bottom = fp.side == Side::Bottom;
        let size = 1.0_f64;
        let cell = size / 7.0;
        let total_w = (fp.reference.chars().count() as f64 * 6.0 * cell - cell).max(cell);
        // Reference label centered at (fp.x, fp.y - 0.3) extending upward, like the 2D SVG.
        let ox = if bottom {
            fp.x + total_w / 2.0
        } else {
            fp.x - total_w / 2.0
        };
        let origin = Point2::new(ox, fp.y - 0.3 - size);
        faces.extend(text_faces(
            &fp.reference,
            origin,
            size,
            0.0,
            bottom,
            !bottom,
            if bottom { z_bot } else { z_top },
        ));
    }
    for t in &board.texts {
        if t.text.trim().is_empty() {
            continue;
        }
        let bottom = t.layer.starts_with("B.");
        let size = if t.size_mm.is_finite() && t.size_mm > 0.2 {
            t.size_mm
        } else {
            1.0
        };
        faces.extend(text_faces(
            &t.text,
            Point2::new(t.x, t.y),
            size,
            t.rotation,
            bottom,
            !bottom,
            if bottom { z_bot } else { z_top },
        ));
    }
    faces
}

// ---------------------------------------------------------------------------
// STEP Part 21 reader -> triangle mesh
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum Val {
    Ref(usize),
    Str(String),
    Num(f64),
    Enum(String),
    List(Vec<Val>),
    Null,
    Star,
    Typed(String, Vec<Val>),
}

type EntMap = BTreeMap<usize, (String, Vec<Val>)>;

struct P21<'a> {
    s: &'a [u8],
    pos: usize,
}

impl<'a> P21<'a> {
    fn new(s: &'a [u8], pos: usize) -> Self {
        Self { s, pos }
    }
    fn cur_opt(&self) -> Option<u8> {
        self.s.get(self.pos).copied()
    }
    fn skip_ws(&mut self) {
        loop {
            while let Some(c) = self.cur_opt() {
                if c.is_ascii_whitespace() {
                    self.pos += 1;
                } else {
                    break;
                }
            }
            if self.s[self.pos..].starts_with(b"/*") {
                match self.s[self.pos + 2..].windows(2).position(|w| w == b"*/") {
                    Some(i) => self.pos += 2 + i + 2,
                    None => {
                        self.pos = self.s.len();
                        return;
                    }
                }
            } else {
                break;
            }
        }
    }
    fn expect(&mut self, b: u8) -> Result<(), String> {
        self.skip_ws();
        if self.cur_opt() == Some(b) {
            self.pos += 1;
            Ok(())
        } else {
            Err(format!("STEP syntax error: expected '{}' at byte {}", b as char, self.pos))
        }
    }
    fn read_uint(&mut self) -> Result<usize, String> {
        let start = self.pos;
        while let Some(c) = self.cur_opt() {
            if c.is_ascii_digit() {
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.pos == start {
            return Err(format!("STEP syntax error: expected integer at byte {}", self.pos));
        }
        std::str::from_utf8(&self.s[start..self.pos])
            .unwrap_or("")
            .parse::<usize>()
            .map_err(|_| "invalid STEP integer".to_string())
    }
    fn parse_arg_list(&mut self) -> Result<Vec<Val>, String> {
        let mut out = Vec::new();
        self.skip_ws();
        if self.cur_opt() == Some(b')') {
            self.pos += 1;
            return Ok(out);
        }
        loop {
            let v = self.parse_val()?;
            out.push(v);
            self.skip_ws();
            match self.cur_opt() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b')') => {
                    self.pos += 1;
                    return Ok(out);
                }
                other => {
                    return Err(format!(
                        "STEP syntax error: expected ',' or ')' at byte {} (got {:?})",
                        self.pos,
                        other.map(|c| c as char)
                    ))
                }
            }
        }
    }
    /// Complex-entity value list `( A() B() ... )`: values may be separated by
    /// whitespace or commas (unlike regular argument lists).
    fn parse_complex_list(&mut self) -> Result<Vec<Val>, String> {
        let mut out = Vec::new();
        loop {
            self.skip_ws();
            match self.cur_opt() {
                Some(b')') => {
                    self.pos += 1;
                    return Ok(out);
                }
                None => return Err("unterminated STEP complex entity".into()),
                _ => {}
            }
            out.push(self.parse_val()?);
            self.skip_ws();
            if self.cur_opt() == Some(b',') {
                self.pos += 1;
            }
        }
    }
    fn parse_val(&mut self) -> Result<Val, String> {
        self.skip_ws();
        let c = self.cur_opt().ok_or("unexpected end of STEP data")?;
        match c {
            b'#' => {
                self.pos += 1;
                Ok(Val::Ref(self.read_uint()?))
            }
            b'(' => {
                self.pos += 1;
                Ok(Val::List(self.parse_arg_list()?))
            }
            b'\'' => {
                self.pos += 1;
                let mut raw = String::new();
                loop {
                    let ch = self.cur_opt().ok_or("unterminated STEP string")?;
                    self.pos += 1;
                    if ch == b'\'' {
                        if self.cur_opt() == Some(b'\'') {
                            raw.push('\'');
                            self.pos += 1;
                        } else {
                            break;
                        }
                    } else {
                        raw.push(ch as char);
                    }
                }
                Ok(Val::Str(decode_p21_string(&raw)))
            }
            b'$' => {
                self.pos += 1;
                Ok(Val::Null)
            }
            b'*' => {
                self.pos += 1;
                Ok(Val::Star)
            }
            b'.' => {
                self.pos += 1;
                let mut e = String::new();
                while let Some(ch) = self.cur_opt() {
                    self.pos += 1;
                    if ch == b'.' {
                        break;
                    }
                    e.push(ch as char);
                }
                Ok(Val::Enum(e))
            }
            b'0'..=b'9' | b'+' | b'-' => {
                let start = self.pos;
                while let Some(ch) = self.cur_opt() {
                    if ch.is_ascii_digit() || matches!(ch, b'+' | b'-' | b'.' | b'e' | b'E') {
                        self.pos += 1;
                    } else {
                        break;
                    }
                }
                let tok = std::str::from_utf8(&self.s[start..self.pos]).unwrap_or("");
                parse_step_real(tok)
                    .map(Val::Num)
                    .ok_or_else(|| format!("bad STEP number '{tok}'"))
            }
            ch if ch.is_ascii_alphabetic() || ch == b'_' => {
                let start = self.pos;
                while let Some(ch) = self.cur_opt() {
                    if ch.is_ascii_alphanumeric() || ch == b'_' {
                        self.pos += 1;
                    } else {
                        break;
                    }
                }
                let name = std::str::from_utf8(&self.s[start..self.pos])
                    .unwrap_or("")
                    .to_string();
                self.skip_ws();
                if self.cur_opt() == Some(b'(') {
                    self.pos += 1;
                    let args = self.parse_arg_list()?;
                    Ok(Val::Typed(name, args))
                } else {
                    Ok(Val::Enum(name))
                }
            }
            other => Err(format!(
                "unexpected character '{}' in STEP data at byte {}",
                other as char, self.pos
            )),
        }
    }
}

fn parse_step_real(tok: &str) -> Option<f64> {
    let mut t = tok.trim().to_string();
    t = t.replace(".E", "E").replace(".e", "e");
    if t.starts_with('.') {
        t.insert(0, '0');
    } else if t.starts_with("-.") || t.starts_with("+.") {
        t.insert(1, '0');
    }
    if t.ends_with('.') {
        t.push('0');
    }
    t.parse::<f64>().ok()
}

/// Decode Part 21 string escapes (`''`, `\X2\...\X0\` UTF-16 and `\X\hh`).
fn decode_p21_string(raw: &str) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < raw.len() {
        let rest = &raw[i..];
        if rest.starts_with("\\X2\\") {
            let after = &rest[4..];
            if let Some(end) = after.find("\\X0\\") {
                let hex = &after[..end];
                let mut units: Vec<u16> = Vec::new();
                let mut j = 0;
                while j + 4 <= hex.len() {
                    if let Ok(u) = u16::from_str_radix(&hex[j..j + 4], 16) {
                        units.push(u);
                    }
                    j += 4;
                }
                out.push_str(&String::from_utf16_lossy(&units));
                i += 4 + end + 4;
                continue;
            }
        } else if rest.starts_with("\\X\\") && rest.len() >= 5 {
            if let Ok(b) = u8::from_str_radix(&rest[3..5], 16) {
                out.push(b as char);
                i += 5;
                continue;
            }
        } else if rest.starts_with("\\\\") {
            out.push('\\');
            i += 2;
            continue;
        }
        let ch = rest.chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn parse_part21(text: &str) -> Result<EntMap, String> {
    let bytes = text.as_bytes();
    let start = text
        .find("DATA;")
        .ok_or("STEP file has no DATA section")?
        + 5;
    let mut p = P21::new(bytes, start);
    let mut ents = EntMap::new();
    loop {
        p.skip_ws();
        if p.pos >= p.s.len() {
            break;
        }
        if p.s[p.pos..].starts_with(b"ENDSEC;") {
            break;
        }
        p.expect(b'#')?;
        let id = p.read_uint()?;
        p.skip_ws();
        p.expect(b'=')?;
        p.skip_ws();
        let val = if p.cur_opt() == Some(b'(') {
            p.pos += 1;
            Val::List(p.parse_complex_list()?)
        } else {
            p.parse_val()?
        };
        p.skip_ws();
        p.expect(b';')?;
        match val {
            Val::Typed(kind, args) => {
                ents.insert(id, (kind, args));
            }
            Val::List(items) => {
                ents.insert(id, ("(COMPLEX)".into(), items));
            }
            _ => {}
        }
    }
    if ents.is_empty() {
        return Err("STEP DATA section has no entities".into());
    }
    Ok(ents)
}

fn vref(v: &Val) -> Option<usize> {
    if let Val::Ref(r) = v {
        Some(*r)
    } else {
        None
    }
}
fn vlist(v: &Val) -> Option<&[Val]> {
    if let Val::List(l) = v {
        Some(l)
    } else {
        None
    }
}
fn vnum(v: &Val) -> Option<f64> {
    if let Val::Num(n) = v {
        Some(*n)
    } else {
        None
    }
}
fn vbool(v: &Val) -> Option<bool> {
    if let Val::Enum(e) = v {
        match e.as_str() {
            "T" => Some(true),
            "F" => Some(false),
            _ => None,
        }
    } else {
        None
    }
}

#[derive(Debug, Clone, Copy)]
struct Ax {
    origin: [f64; 3],
    axis: [f64; 3],
    x: [f64; 3],
}

fn step_pt(ents: &EntMap, id: usize) -> Option<[f64; 3]> {
    let (k, args) = ents.get(&id)?;
    if k != "CARTESIAN_POINT" {
        return None;
    }
    let l = vlist(args.get(1)?)?;
    if l.len() < 3 {
        return None;
    }
    Some([vnum(&l[0])?, vnum(&l[1])?, vnum(&l[2])?])
}

fn step_dir(ents: &EntMap, v: &Val) -> Option<[f64; 3]> {
    let id = vref(v)?;
    let (k, args) = ents.get(&id)?;
    if k != "DIRECTION" {
        return None;
    }
    let l = vlist(args.get(1)?)?;
    if l.len() < 3 {
        return None;
    }
    let d = [vnum(&l[0])?, vnum(&l[1])?, vnum(&l[2])?];
    let n = norm3(d);
    if n < 1e-12 {
        None
    } else {
        Some([d[0] / n, d[1] / n, d[2] / n])
    }
}

fn step_axis(ents: &EntMap, id: usize) -> Option<Ax> {
    let (k, args) = ents.get(&id)?;
    if k != "AXIS2_PLACEMENT_3D" {
        return None;
    }
    let origin = step_pt(ents, vref(args.get(1)?)?)?;
    let axis = args.get(2).and_then(|v| step_dir(ents, v)).unwrap_or([0.0, 0.0, 1.0]);
    let x0 = args
        .get(3)
        .and_then(|v| step_dir(ents, v))
        .unwrap_or_else(|| perpendicular_ref(axis));
    let d = dot3(x0, axis);
    let x = normalize3([x0[0] - axis[0] * d, x0[1] - axis[1] * d, x0[2] - axis[2] * d]);
    Some(Ax { origin, axis, x })
}

#[derive(Debug, Clone)]
enum Curve {
    Line,
    Circle { ax: Ax, r: f64 },
    Ellipse { ax: Ax, rx: f64, ry: f64 },
    BSpline(Bspline),
}

#[derive(Debug, Clone)]
struct Bspline {
    degree: usize,
    ctrl: Vec<[f64; 3]>,
    /// Expanded knot vector (length = ctrl.len() + degree + 1).
    knots: Vec<f64>,
}

fn sqdist3(a: [f64; 3], b: [f64; 3]) -> f64 {
    let d = sub3(a, b);
    dot3(d, d)
}
fn lerp3(a: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

impl Bspline {
    fn domain(&self) -> (f64, f64) {
        let n = self.ctrl.len();
        (self.knots[self.degree], self.knots[n])
    }
    /// Cox-de Boor evaluation of the non-rational B-spline curve at parameter `u`.
    fn eval(&self, u: f64) -> [f64; 3] {
        let p = self.degree;
        let n = self.ctrl.len();
        if n == 0 {
            return [0.0; 3];
        }
        if p == 0 || n <= p {
            return self.ctrl[0];
        }
        let u = u.clamp(self.knots[p], self.knots[n.min(self.knots.len() - 1)]);
        let mut k = p;
        while k + 1 < n && u >= self.knots[k + 1] {
            k += 1;
        }
        let mut d: Vec<[f64; 3]> = (0..=p).map(|j| self.ctrl[(k + j - p).min(n - 1)]).collect();
        for r in 1..=p {
            for j in (r..=p).rev() {
                let i = k + j - p;
                let k_hi = (i + p + 1 - r).min(self.knots.len() - 1);
                let k_lo = i.min(self.knots.len() - 1);
                let denom = self.knots[k_hi] - self.knots[k_lo];
                let alpha = if denom.abs() < 1e-15 {
                    0.0
                } else {
                    (u - self.knots[k_lo]) / denom
                };
                d[j] = lerp3(d[j - 1], d[j], alpha);
            }
        }
        d[p]
    }
    /// Parameter whose evaluated point is closest to `target` (dense scan +
    /// golden-section refinement within one scan interval).
    fn nearest_param(&self, target: [f64; 3]) -> Option<f64> {
        let (a, b) = self.domain();
        if !(b > a + 1e-12) {
            return None;
        }
        let steps = 64usize;
        let mut best_u = a;
        let mut best_d = f64::INFINITY;
        for i in 0..=steps {
            let u = a + (b - a) * i as f64 / steps as f64;
            let d = sqdist3(self.eval(u), target);
            if d < best_d {
                best_d = d;
                best_u = u;
            }
        }
        let h = (b - a) / steps as f64;
        let mut lo = (best_u - h).max(a);
        let mut hi = (best_u + h).min(b);
        for _ in 0..48 {
            let m1 = lo + (hi - lo) * 0.382;
            let m2 = lo + (hi - lo) * 0.618;
            if sqdist3(self.eval(m1), target) < sqdist3(self.eval(m2), target) {
                hi = m2;
            } else {
                lo = m1;
            }
        }
        Some((lo + hi) / 2.0)
    }
}

fn curve_of(ents: &EntMap, id: usize, depth: usize) -> Option<Curve> {
    if depth > 6 {
        return None;
    }
    let (k, args) = ents.get(&id)?;
    match k.as_str() {
        "LINE" => Some(Curve::Line),
        "CIRCLE" => {
            let ax = step_axis(ents, vref(args.get(1)?)?)?;
            let r = vnum(args.get(2)?)?;
            if r > 1e-9 {
                Some(Curve::Circle { ax, r })
            } else {
                None
            }
        }
        "ELLIPSE" => {
            let ax = step_axis(ents, vref(args.get(1)?)?)?;
            let rx = vnum(args.get(2)?)?;
            let ry = vnum(args.get(3)?)?;
            if rx > 1e-9 && ry > 1e-9 {
                Some(Curve::Ellipse { ax, rx, ry })
            } else {
                None
            }
        }
        "B_SPLINE_CURVE_WITH_KNOTS" => {
            let dv = vnum(args.get(1)?)?;
            if !(dv >= 1.0 && dv <= 8.0) || dv.fract() != 0.0 {
                return None;
            }
            let degree = dv as usize;
            let mut ctrl = Vec::new();
            for v in vlist(args.get(2)?)? {
                ctrl.push(step_pt(ents, vref(v)?)?);
            }
            let mults = vlist(args.get(6)?)?;
            let knot_vals = vlist(args.get(7)?)?;
            if mults.len() != knot_vals.len() || mults.is_empty() {
                return None;
            }
            let mut knots = Vec::new();
            for (m, kv) in mults.iter().zip(knot_vals.iter()) {
                let m = vnum(m)?.round().max(0.0) as usize;
                let kv = vnum(kv)?;
                for _ in 0..m {
                    knots.push(kv);
                }
            }
            if ctrl.len() < degree + 1 || knots.len() != ctrl.len() + degree + 1 {
                return None;
            }
            Some(Curve::BSpline(Bspline { degree, ctrl, knots }))
        }
        "SURFACE_CURVE" | "SEAM_CURVE" | "INTERSECTION_CURVE" | "TRIMMED_CURVE" => {
            curve_of(ents, vref(args.get(1)?)?, depth + 1)
        }
        _ => None,
    }
}

fn vertex_pt(ents: &EntMap, vid: usize) -> Option<[f64; 3]> {
    let (k, args) = ents.get(&vid)?;
    if k != "VERTEX_POINT" {
        return None;
    }
    step_pt(ents, vref(args.get(1)?)?)
}

fn sample_arc(ax: &Ax, r: f64, start: [f64; 3], end: [f64; 3], ccw: bool) -> Vec<[f64; 3]> {
    let n = ax.axis;
    let x = ax.x;
    let y = cross3(n, x);
    let ang = |p: [f64; 3]| -> f64 {
        let d = sub3(p, ax.origin);
        dot3(d, y).atan2(dot3(d, x))
    };
    let a0 = ang(start);
    let tau = std::f64::consts::TAU;
    let full = norm3(sub3(start, end)) < 1e-5;
    let mut delta = if ccw {
        (ang(end) - a0).rem_euclid(tau)
    } else {
        (a0 - ang(end)).rem_euclid(tau)
    };
    if full || delta < 1e-9 {
        delta = tau;
    }
    let segs = ((delta / (std::f64::consts::PI / 18.0)).ceil() as usize)
        .clamp(2, 180);
    let mut out = Vec::with_capacity(segs + 1);
    for i in 0..=segs {
        let t = a0 + if ccw { 1.0 } else { -1.0 } * delta * (i as f64 / segs as f64);
        let (ct, st) = (t.cos(), t.sin());
        out.push([
            ax.origin[0] + r * (x[0] * ct + y[0] * st),
            ax.origin[1] + r * (x[1] * ct + y[1] * st),
            ax.origin[2] + r * (x[2] * ct + y[2] * st),
        ]);
    }
    out
}

fn sample_ellipse_arc(
    ax: &Ax,
    rx: f64,
    ry: f64,
    start: [f64; 3],
    end: [f64; 3],
    ccw: bool,
) -> Vec<[f64; 3]> {
    let n = ax.axis;
    let x = ax.x;
    let y = cross3(n, x);
    let ang = |p: [f64; 3]| -> f64 {
        let d = sub3(p, ax.origin);
        (dot3(d, y) / ry).atan2(dot3(d, x) / rx)
    };
    let a0 = ang(start);
    let tau = std::f64::consts::TAU;
    let full = norm3(sub3(start, end)) < 1e-5;
    let mut delta = if ccw {
        (ang(end) - a0).rem_euclid(tau)
    } else {
        (a0 - ang(end)).rem_euclid(tau)
    };
    if full || delta < 1e-9 {
        delta = tau;
    }
    let segs = ((delta / (std::f64::consts::PI / 18.0)).ceil() as usize).clamp(2, 180);
    let mut out = Vec::with_capacity(segs + 1);
    for i in 0..=segs {
        let t = a0 + if ccw { 1.0 } else { -1.0 } * delta * (i as f64 / segs as f64);
        let (ct, st) = (t.cos(), t.sin());
        out.push([
            ax.origin[0] + rx * ct * x[0] + ry * st * y[0],
            ax.origin[1] + rx * ct * x[1] + ry * st * y[1],
            ax.origin[2] + rx * ct * x[2] + ry * st * y[2],
        ]);
    }
    out
}

fn sample_bspline_edge(bs: &Bspline, start: [f64; 3], end: [f64; 3], forward: bool) -> Vec<[f64; 3]> {
    let (a, b) = bs.domain();
    if !(b > a + 1e-12) {
        return vec![start, end];
    }
    let closed = norm3(sub3(start, end)) < 1e-5;
    let (us, ue) = if closed {
        if forward {
            (a, b)
        } else {
            (b, a)
        }
    } else {
        let Some(us) = bs.nearest_param(start) else {
            return vec![start, end];
        };
        let Some(ue) = bs.nearest_param(end) else {
            return vec![start, end];
        };
        if (ue - us).abs() < 1e-9 {
            return vec![start, end];
        }
        (us, ue)
    };
    let frac = ((ue - us).abs() / (b - a)).min(1.0);
    let segs = ((frac * 48.0).ceil() as usize).clamp(4, 96);
    let mut out = Vec::with_capacity(segs + 1);
    for i in 0..=segs {
        let t = i as f64 / segs as f64;
        if i == 0 {
            out.push(start);
        } else if i == segs {
            out.push(end);
        } else {
            out.push(bs.eval(us + (ue - us) * t));
        }
    }
    out
}

fn loop_has_full_circle(ents: &EntMap, loop_id: usize) -> bool {
    let Some((k, args)) = ents.get(&loop_id) else { return false };
    if k != "EDGE_LOOP" {
        return false;
    }
    let Some(list) = args.get(1).and_then(vlist) else { return false };
    for oe in list {
        let Some(oid) = vref(oe) else { continue };
        let Some((ok, oa)) = ents.get(&oid) else { continue };
        if ok != "ORIENTED_EDGE" {
            continue;
        }
        let Some(ec_id) = oa.iter().filter_map(vref).next() else { continue };
        let Some((ek, ea)) = ents.get(&ec_id) else { continue };
        if ek != "EDGE_CURVE" {
            continue;
        }
        let (Some(sv), Some(ev), Some(gid)) = (
            ea.get(1).and_then(vref),
            ea.get(2).and_then(vref),
            ea.get(3).and_then(vref),
        ) else {
            continue;
        };
        if sv == ev {
            if let Some(Curve::Circle { .. }) = curve_of(ents, gid, 0) {
                return true;
            }
        }
    }
    false
}

fn loop_polyline(ets: &EntMap, loop_id: usize) -> Result<Vec<[f64; 3]>, String> {
    let (k, args) = ets.get(&loop_id).ok_or("missing edge loop")?;
    if k != "EDGE_LOOP" {
        return Err(format!("unsupported loop entity {k}"));
    }
    let list = args
        .get(1)
        .and_then(vlist)
        .ok_or("EDGE_LOOP without edges")?;
    let mut poly: Vec<[f64; 3]> = Vec::new();
    for oe in list {
        let oid = vref(oe).ok_or("bad oriented edge reference")?;
        let (ok, oa) = ets.get(&oid).ok_or("missing oriented edge")?;
        if ok != "ORIENTED_EDGE" {
            return Err(format!("unexpected {ok} in edge loop"));
        }
        let ec_id = oa
            .iter()
            .filter_map(vref)
            .next()
            .ok_or("oriented edge without edge element")?;
        let orient = oa.last().and_then(vbool).unwrap_or(true);
        let (ek, ea) = ets.get(&ec_id).ok_or("missing edge curve")?;
        if ek != "EDGE_CURVE" {
            return Err(format!("unexpected {ek} as oriented edge element"));
        }
        let sv = ea.get(1).and_then(vref).ok_or("edge start vertex")?;
        let ev = ea.get(2).and_then(vref).ok_or("edge end vertex")?;
        let geom_id = ea.get(3).and_then(vref).ok_or("edge geometry")?;
        let same_sense = ea.get(4).and_then(vbool).unwrap_or(true);
        let mut start = vertex_pt(ets, sv).ok_or("bad start vertex point")?;
        let mut end = vertex_pt(ets, ev).ok_or("bad end vertex point")?;
        if !orient {
            std::mem::swap(&mut start, &mut end);
        }
        let effective = if orient { same_sense } else { !same_sense };
        let curve = curve_of(ets, geom_id, 0)
            .ok_or_else(|| "unsupported edge curve type".to_string())?;
        let start_matches = poly
            .last()
            .map_or(true, |p| norm3(sub3(*p, start)) < 1e-5);
        if !start_matches {
            poly.push(start);
        }
        match curve {
            Curve::Line => poly.push(end),
            Curve::Circle { ax, r } => {
                if poly.is_empty() {
                    poly.push(start);
                }
                let pts = sample_arc(&ax, r, start, end, effective);
                poly.extend_from_slice(&pts[1..]);
            }
            Curve::Ellipse { ax, rx, ry } => {
                if poly.is_empty() {
                    poly.push(start);
                }
                let pts = sample_ellipse_arc(&ax, rx, ry, start, end, effective);
                poly.extend_from_slice(&pts[1..]);
            }
            Curve::BSpline(bs) => {
                if poly.is_empty() {
                    poly.push(start);
                }
                let pts = sample_bspline_edge(&bs, start, end, effective);
                poly.extend_from_slice(&pts[1..]);
            }
        }
    }
    if poly.len() > 1 && norm3(sub3(poly[0], *poly.last().unwrap())) < 1e-5 {
        poly.pop();
    }
    // Remove consecutive duplicates.
    let mut out: Vec<[f64; 3]> = Vec::with_capacity(poly.len());
    for p in poly {
        if let Some(last) = out.last() {
            if norm3(sub3(*last, p)) < 1e-6 {
                continue;
            }
        }
        out.push(p);
    }
    if out.len() > 1 && norm3(sub3(out[0], *out.last().unwrap())) < 1e-6 {
        out.pop();
    }
    if out.len() < 3 {
        return Err("degenerate loop".into());
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// 2D polygon triangulation with holes (ear clipping + bridge insertion)
// ---------------------------------------------------------------------------

fn poly_area2(p: &[[f64; 2]]) -> f64 {
    let mut s = 0.0;
    for i in 0..p.len() {
        let a = p[i];
        let b = p[(i + 1) % p.len()];
        s += a[0] * b[1] - b[0] * a[1];
    }
    s / 2.0
}

fn near2(a: [f64; 2], b: [f64; 2]) -> bool {
    (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9
}

fn point_in_poly2(p: [f64; 2], poly: &[[f64; 2]]) -> bool {
    let mut inside = false;
    let n = poly.len();
    for i in 0..n {
        let a = poly[i];
        let b = poly[(i + 1) % n];
        if (a[1] > p[1]) != (b[1] > p[1]) {
            let x = a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
            if p[0] < x {
                inside = !inside;
            }
        }
    }
    inside
}

fn point_in_tri2(p: [f64; 2], a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> bool {
    let o = |u: [f64; 2], v: [f64; 2], w: [f64; 2]| {
        (v[0] - u[0]) * (w[1] - u[1]) - (v[1] - u[1]) * (w[0] - u[0])
    };
    let d1 = o(a, b, p);
    let d2 = o(b, c, p);
    let d3 = o(c, a, p);
    let neg = d1 < -1e-10 || d2 < -1e-10 || d3 < -1e-10;
    let pos = d1 > 1e-10 || d2 > 1e-10 || d3 > 1e-10;
    !(neg && pos)
}

fn seg_proper_intersect(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> bool {
    let o = |p: [f64; 2], q: [f64; 2], r: [f64; 2]| {
        (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0])
    };
    let o1 = o(a, b, c);
    let o2 = o(a, b, d);
    let o3 = o(c, d, a);
    let o4 = o(c, d, b);
    let e = 1e-11;
    ((o1 > e && o2 < -e) || (o1 < -e && o2 > e)) && ((o3 > e && o4 < -e) || (o3 < -e && o4 > e))
}

fn ear_clip(poly: &[[f64; 2]]) -> Vec<[[f64; 2]; 3]> {
    let mut idx: Vec<usize> = (0..poly.len()).collect();
    let mut tris: Vec<[[f64; 2]; 3]> = Vec::new();
    let mut guard = 0usize;
    while idx.len() > 3 && guard < poly.len() * poly.len() + 32 {
        guard += 1;
        let mut clipped = false;
        for i in 0..idx.len() {
            let ip = idx[(i + idx.len() - 1) % idx.len()];
            let ic = idx[i];
            let inx = idx[(i + 1) % idx.len()];
            let (a, b, c) = (poly[ip], poly[ic], poly[inx]);
            let cross = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
            if cross <= 1e-12 {
                continue;
            }
            let mut inside = false;
            let minx = a[0].min(b[0]).min(c[0]) - 1e-12;
            let maxx = a[0].max(b[0]).max(c[0]) + 1e-12;
            let miny = a[1].min(b[1]).min(c[1]) - 1e-12;
            let maxy = a[1].max(b[1]).max(c[1]) + 1e-12;
            for &j in &idx {
                if j == ip || j == ic || j == inx {
                    continue;
                }
                let p = poly[j];
                if p[0] < minx || p[0] > maxx || p[1] < miny || p[1] > maxy {
                    continue;
                }
                if near2(p, a) || near2(p, b) || near2(p, c) {
                    continue;
                }
                if point_in_tri2(p, a, b, c) {
                    inside = true;
                    break;
                }
            }
            if inside {
                continue;
            }
            tris.push([a, b, c]);
            idx.remove(i);
            clipped = true;
            break;
        }
        if !clipped {
            // Drop duplicate / collinear spikes and retry.
            let mut removed = false;
            for i in 0..idx.len() {
                let ip = idx[(i + idx.len() - 1) % idx.len()];
                let ic = idx[i];
                let inx = idx[(i + 1) % idx.len()];
                let (a, b, c) = (poly[ip], poly[ic], poly[inx]);
                let cross = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
                if near2(a, b) || near2(b, c) || cross.abs() <= 1e-12 {
                    idx.remove(i);
                    removed = true;
                    break;
                }
            }
            if !removed {
                break;
            }
        }
    }
    if idx.len() == 3 {
        let (a, b, c) = (poly[idx[0]], poly[idx[1]], poly[idx[2]]);
        let cross = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        if cross > 1e-12 {
            tris.push([a, b, c]);
        }
    } else if idx.len() > 3 {
        for k in 1..idx.len() - 1 {
            tris.push([poly[idx[0]], poly[idx[k]], poly[idx[k + 1]]]);
        }
    }
    tris
}

/// Visibility test for a hole-outer bridge segment `hole[hi] -> outer[vi]`:
/// no proper crossing with the other outer/hole edges and midpoint inside the
/// polygon but outside the hole.
fn bridge_ok(poly: &[[f64; 2]], hole: &[[f64; 2]], hi: usize, vi: usize) -> bool {
    let h = hole[hi];
    let v = poly[vi];
    if near2(h, v) {
        return false;
    }
    let n = poly.len();
    for i in 0..n {
        if i == vi || (i + 1) % n == vi {
            continue;
        }
        if seg_proper_intersect(h, v, poly[i], poly[(i + 1) % n]) {
            return false;
        }
    }
    let m = hole.len();
    for i in 0..m {
        if i == hi || (i + 1) % m == hi {
            continue;
        }
        if seg_proper_intersect(h, v, hole[i], hole[(i + 1) % m]) {
            return false;
        }
    }
    let mid = [(h[0] + v[0]) / 2.0, (h[1] + v[1]) / 2.0];
    point_in_poly2(mid, poly) && !point_in_poly2(mid, hole)
}

/// Nearest visible bridge vertex: candidates are visited in order of distance
/// from the hole vertex and the first visible one is taken (identical result
/// to the exhaustive minimum-distance scan, but stops at the first success).
fn nearest_bridge(poly: &[[f64; 2]], hole: &[[f64; 2]], hi: usize) -> Option<usize> {
    let h = hole[hi];
    let mut order: Vec<(f64, usize)> = poly
        .iter()
        .enumerate()
        .filter(|(_, v)| !near2(h, **v))
        .map(|(i, v)| {
            let d = (h[0] - v[0]).powi(2) + (h[1] - v[1]).powi(2);
            (d, i)
        })
        .collect();
    order.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    for (_, vi) in order {
        if bridge_ok(poly, hole, hi, vi) {
            return Some(vi);
        }
    }
    None
}

fn triangulate_with_holes(mut outer: Vec<[f64; 2]>, mut holes: Vec<Vec<[f64; 2]>>) -> Vec<[[f64; 2]; 3]> {
    if outer.len() < 3 {
        return Vec::new();
    }
    if poly_area2(&outer) < 0.0 {
        outer.reverse();
    }
    for h in &mut holes {
        if poly_area2(h) > 0.0 {
            h.reverse();
        }
    }
    let max_x = |p: &[[f64; 2]]| p.iter().map(|q| q[0]).fold(f64::NEG_INFINITY, f64::max);
    holes.sort_by(|a, b| max_x(b).partial_cmp(&max_x(a)).unwrap_or(std::cmp::Ordering::Equal));
    let mut poly = outer;
    for hole in holes {
        if hole.len() < 3 {
            continue;
        }
        let hi = (0..hole.len())
            .max_by(|&a, &b| hole[a][0].partial_cmp(&hole[b][0]).unwrap_or(std::cmp::Ordering::Equal))
            .unwrap_or(0);
        // Fast path: earcut-style horizontal ray from the hole's rightmost vertex finds
        // the bridge candidate in O(V); verify it and fall back to the exhaustive scan
        // when the ray candidate is blocked or misses.
        let vi = nearest_bridge(&poly, &hole, hi);
        let Some(vi) = vi else { continue };
        let mut np = Vec::with_capacity(poly.len() + hole.len() + 2);
        np.extend_from_slice(&poly[..=vi]);
        for k in 0..hole.len() {
            np.push(hole[(hi + k) % hole.len()]);
        }
        np.push(hole[hi]);
        np.push(poly[vi]);
        np.extend_from_slice(&poly[vi + 1..]);
        poly = np;
    }
    ear_clip(&poly)
}

fn dedupe2(pts: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let mut out: Vec<[f64; 2]> = Vec::with_capacity(pts.len());
    for &p in pts {
        if let Some(last) = out.last() {
            if (last[0] - p[0]).abs() < 1e-9 && (last[1] - p[1]).abs() < 1e-9 {
                continue;
            }
        }
        out.push(p);
    }
    if out.len() > 1 {
        let first = out[0];
        let last = *out.last().unwrap();
        if (first[0] - last[0]).abs() < 1e-9 && (first[1] - last[1]).abs() < 1e-9 {
            out.pop();
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Public STEP import API
// ---------------------------------------------------------------------------

/// Triangle mesh extracted from a STEP file.
#[derive(Debug, Clone, Default)]
pub struct StepMesh {
    pub triangles: Vec<[[f32; 3]; 3]>,
    /// Number of `MANIFOLD_SOLID_BREP` solids found in the file.
    pub solids: usize,
    /// Faces whose surface was planar or cylindrical and produced triangles.
    pub faces: usize,
    /// Faces skipped (unsupported surface type or invalid bounds/loops).
    pub skipped_faces: usize,
    /// Cylindrical faces tessellated.
    pub cylinders: usize,
    /// Conical faces tessellated.
    pub cones: usize,
    /// Decoded `MANIFOLD_SOLID_BREP` names.
    pub names: Vec<String>,
    /// Triangle bounding box `[minx, miny, minz, maxx, maxy, maxz]`.
    pub bbox: Option<[f64; 6]>,
    pub warnings: Vec<String>,
}

/// Rigid affine transform `p' = m * p + t` (3x3 row-major matrix).
#[derive(Debug, Clone, Copy)]
struct Xform {
    m: [[f64; 3]; 3],
    t: [f64; 3],
}

impl Xform {
    fn identity() -> Self {
        Self {
            m: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            t: [0.0; 3],
        }
    }
    fn apply(&self, p: [f64; 3]) -> [f64; 3] {
        [
            self.m[0][0] * p[0] + self.m[0][1] * p[1] + self.m[0][2] * p[2] + self.t[0],
            self.m[1][0] * p[0] + self.m[1][1] * p[1] + self.m[1][2] * p[2] + self.t[1],
            self.m[2][0] * p[0] + self.m[2][1] * p[1] + self.m[2][2] * p[2] + self.t[2],
        ]
    }
    /// `self` applied after `inner` (`(self o inner)(p) = self.apply(inner.apply(p))`).
    fn after(&self, inner: &Xform) -> Xform {
        let mut m = [[0.0; 3]; 3];
        for i in 0..3 {
            for j in 0..3 {
                m[i][j] = self.m[i][0] * inner.m[0][j]
                    + self.m[i][1] * inner.m[1][j]
                    + self.m[i][2] * inner.m[2][j];
            }
        }
        let t = self.apply(inner.t);
        Xform { m, t }
    }
    /// Frame `a` (source, part-local) to frame `b` (target, parent assembly):
    /// `p' = b.origin + R_b * R_a^T * (p - a.origin)`.
    fn from_axes(a: &Ax, b: &Ax) -> Xform {
        let basis = |ax: &Ax| -> [[f64; 3]; 3] {
            let y = cross3(ax.axis, ax.x);
            [ax.x, y, ax.axis]
        };
        let ab = basis(a);
        let bb = basis(b);
        let mut m = [[0.0; 3]; 3];
        for k in 0..3 {
            for l in 0..3 {
                let mut s = 0.0;
                for j in 0..3 {
                    s += bb[j][k] * ab[j][l];
                }
                m[k][l] = s;
            }
        }
        let mut t = b.origin;
        for j in 0..3 {
            let d = dot3(ab[j], a.origin);
            for k in 0..3 {
                t[k] -= bb[j][k] * d;
            }
        }
        Xform { m, t }
    }
}

/// Loop polylines of a face's bounds plus whether any loop contains a full
/// circle edge (closed edge with start vertex == end vertex).
fn face_loop_points(ents: &EntMap, bounds: &[Val], full: &mut bool) -> Vec<Vec<[f64; 3]>> {
    let mut loops_pts = Vec::new();
    for b in bounds {
        let Some(bid) = vref(b) else { continue };
        let Some((_, ba)) = ents.get(&bid) else { continue };
        let Some(loop_id) = ba.get(1).and_then(vref) else { continue };
        if loop_has_full_circle(ents, loop_id) {
            *full = true;
        }
        if let Ok(pts) = loop_polyline(ents, loop_id) {
            loops_pts.push(pts);
        }
    }
    loops_pts
}

/// Angular span `(start, span)` around an axis: full circle when `full` or when
/// the loop vertices cover the circle without a gap; otherwise the arc after
/// the largest angular gap.
fn angular_span(angles: &mut [f64], full: bool) -> (f64, f64) {
    let tau = std::f64::consts::TAU;
    if full || angles.is_empty() {
        return (0.0, tau);
    }
    angles.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mut best_gap = 0.0;
    let mut start = 0.0;
    for i in 0..angles.len() {
        let a = angles[i];
        let b = if i + 1 < angles.len() {
            angles[i + 1]
        } else {
            angles[0] + tau
        };
        let g = b - a;
        if g > best_gap {
            best_gap = g;
            start = b.rem_euclid(tau);
        }
    }
    if best_gap < 1e-3 {
        (0.0, tau)
    } else {
        (start, tau - best_gap)
    }
}

/// Orient a triangle so its normal points along `dir` (flip winding otherwise);
/// returns false for degenerate triangles.
fn orient_tri_to(tri: [[f64; 3]; 3], dir: [f64; 3]) -> Option<[[f64; 3]; 3]> {
    let n = cross3(sub3(tri[1], tri[0]), sub3(tri[2], tri[0]));
    if norm3(n) < 1e-12 {
        return None;
    }
    if dot3(n, dir) < 0.0 {
        Some([tri[0], tri[2], tri[1]])
    } else {
        Some(tri)
    }
}

fn rep_world(
    rep: usize,
    rep_parent: &BTreeMap<usize, (usize, Xform)>,
    memo: &mut BTreeMap<usize, Xform>,
    depth: usize,
) -> Xform {
    if let Some(&x) = memo.get(&rep) {
        return x;
    }
    if depth > 32 {
        return Xform::identity();
    }
    let x = match rep_parent.get(&rep) {
        Some((parent, local)) => rep_world(*parent, rep_parent, memo, depth + 1).after(local),
        None => Xform::identity(),
    };
    memo.insert(rep, x);
    x
}

/// Build the world transform for every `ADVANCED_FACE` from the STEP assembly
/// graph: `CONTEXT_DEPENDENT_SHAPE_REPRESENTATION` ->
/// `( REPRESENTATION_RELATIONSHIP(child_rep, parent_rep)
///    REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#item_defined_transformation) ... )`
/// with `ITEM_DEFINED_TRANSFORMATION(local_axis, world_axis)`. Flat files without
/// assembly relations map every face to the identity transform.
fn assembly_face_transforms(ents: &EntMap) -> BTreeMap<usize, Xform> {
    let mut rep_parent: BTreeMap<usize, (usize, Xform)> = BTreeMap::new();
    for (_, (kind, args)) in ents {
        if kind != "CONTEXT_DEPENDENT_SHAPE_REPRESENTATION" {
            continue;
        }
        let (Some(rr_id), Some(_)) = (args.first().and_then(vref), args.get(1).and_then(vref)) else {
            continue;
        };
        let Some((_, rr_items)) = ents.get(&rr_id) else { continue };
        let mut child: Option<usize> = None;
        let mut parent: Option<usize> = None;
        let mut xf = Xform::identity();
        for item in rr_items {
            let Val::Typed(tk, targs) = item else { continue };
            match tk.as_str() {
                "REPRESENTATION_RELATIONSHIP" => {
                    child = targs.get(2).and_then(vref);
                    parent = targs.get(3).and_then(vref);
                }
                "REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION" => {
                    if let Some(tid) = targs.first().and_then(vref) {
                        if let Some((xkind, xargs)) = ents.get(&tid) {
                            if xkind == "ITEM_DEFINED_TRANSFORMATION" {
                                let a_id = xargs.get(2).and_then(vref);
                                let b_id = xargs.get(3).and_then(vref);
                                if let (Some(a), Some(b)) = (
                                    a_id.and_then(|i| step_axis(ents, i)),
                                    b_id.and_then(|i| step_axis(ents, i)),
                                ) {
                                    xf = Xform::from_axes(&a, &b);
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        if let (Some(c), Some(p)) = (child, parent) {
            rep_parent.insert(c, (p, xf));
        }
    }
    let mut memo: BTreeMap<usize, Xform> = BTreeMap::new();
    let mut solid_xf: BTreeMap<usize, Xform> = BTreeMap::new();
    for (rep_id, (kind, args)) in ents {
        if kind != "ADVANCED_BREP_SHAPE_REPRESENTATION"
            && kind != "SHAPE_REPRESENTATION"
            && kind != "MANIFOLD_SURFACE_SHAPE_REPRESENTATION"
        {
            continue;
        }
        let Some(items) = args.get(1).and_then(vlist) else { continue };
        let world = rep_world(*rep_id, &rep_parent, &mut memo, 0);
        for it in items {
            let Some(item_id) = vref(it) else { continue };
            if let Some((ik, _)) = ents.get(&item_id) {
                if ik == "MANIFOLD_SOLID_BREP" || ik == "SHELL_BASED_SURFACE_MODEL" {
                    solid_xf.insert(item_id, world);
                }
            }
        }
    }
    let mut face_xf: BTreeMap<usize, Xform> = BTreeMap::new();
    for (sid, (kind, args)) in ents {
        if kind != "MANIFOLD_SOLID_BREP" && kind != "SHELL_BASED_SURFACE_MODEL" {
            continue;
        }
        let xf = solid_xf.get(sid).copied().unwrap_or_else(Xform::identity);
        let add_shell = |shell_id: usize, face_xf: &mut BTreeMap<usize, Xform>| {
            if let Some((sk, sargs)) = ents.get(&shell_id) {
                if sk == "CLOSED_SHELL" || sk == "OPEN_SHELL" {
                    if let Some(flist) = sargs.get(1).and_then(vlist) {
                        for f in flist {
                            if let Some(fid) = vref(f) {
                                face_xf.insert(fid, xf);
                            }
                        }
                    }
                }
            }
        };
        if kind == "MANIFOLD_SOLID_BREP" {
            if let Some(shell_id) = args.get(1).and_then(vref) {
                add_shell(shell_id, &mut face_xf);
            }
        } else if let Some(shells) = args.get(1).and_then(vlist) {
            for sh in shells {
                if let Some(sid2) = vref(sh) {
                    add_shell(sid2, &mut face_xf);
                }
            }
        }
    }
    face_xf
}

fn push_tri_xf(mesh: &mut StepMesh, tri: [[f64; 3]; 3], flip: bool, xf: &Xform) {
    let mut t = tri;
    if flip {
        t.swap(1, 2);
    }
    let t = t.map(|p| xf.apply(p));
    mesh.triangles.push([
        [t[0][0] as f32, t[0][1] as f32, t[0][2] as f32],
        [t[1][0] as f32, t[1][1] as f32, t[1][2] as f32],
        [t[2][0] as f32, t[2][1] as f32, t[2][2] as f32],
    ]);
}

/// Parse a STEP Part 21 file and tessellate its planar (`PLANE`) and cylindrical
/// (`CYLINDRICAL_SURFACE`) B-rep faces into triangles (millimetres).
pub fn parse_step_mesh(text: &str) -> Result<StepMesh, String> {
    let ents = parse_part21(text)?;
    let mut mesh = StepMesh::default();
    let mut names_seen: BTreeSet<String> = BTreeSet::new();
    for (_, (kind, args)) in &ents {
        if kind == "MANIFOLD_SOLID_BREP" {
            mesh.solids += 1;
            if let Some(Val::Str(n)) = args.first() {
                if names_seen.insert(n.clone()) {
                    mesh.names.push(n.clone());
                }
            }
        }
    }
    let mut skipped_types: BTreeMap<String, usize> = BTreeMap::new();
    let mut skipped_invalid = 0usize;
    let face_xforms = assembly_face_transforms(&ents);

    for (fid, (kind, args)) in &ents {
        if kind != "ADVANCED_FACE" {
            continue;
        }
        let face_xf = face_xforms
            .get(fid)
            .copied()
            .unwrap_or_else(Xform::identity);
        let Some(bounds) = args.get(1).and_then(vlist) else {
            skipped_invalid += 1;
            continue;
        };
        let Some(geom_id) = args.get(2).and_then(vref) else {
            skipped_invalid += 1;
            continue;
        };
        let same_sense = args.get(3).and_then(vbool).unwrap_or(true);
        let Some((gk, ga)) = ents.get(&geom_id) else {
            skipped_invalid += 1;
            continue;
        };
        match gk.as_str() {
            "PLANE" => {
                let Some(ax) = ga
                    .get(1)
                    .and_then(vref)
                    .and_then(|id| step_axis(&ents, id))
                else {
                    skipped_invalid += 1;
                    continue;
                };
                let mut loops2d: Vec<(bool, Vec<[f64; 2]>)> = Vec::new();
                let mut bad = false;
                for b in bounds {
                    let Some(bid) = vref(b) else { continue };
                    let Some((bk, ba)) = ents.get(&bid) else { continue };
                    let is_outer_kind = bk == "FACE_OUTER_BOUND";
                    let Some(loop_id) = ba.get(1).and_then(vref) else { continue };
                    let orientation = ba.get(2).and_then(vbool).unwrap_or(true);
                    match loop_polyline(&ents, loop_id) {
                        Ok(mut pts) => {
                            if !orientation {
                                pts.reverse();
                            }
                            let y = cross3(ax.axis, ax.x);
                            let p2: Vec<[f64; 2]> = pts
                                .iter()
                                .map(|p| {
                                    let d = sub3(*p, ax.origin);
                                    [dot3(d, ax.x), dot3(d, y)]
                                })
                                .collect();
                            let p2 = dedupe2(&p2);
                            if p2.len() >= 3 {
                                loops2d.push((is_outer_kind, p2));
                            }
                        }
                        Err(_) => bad = true,
                    }
                }
                if bad || loops2d.is_empty() {
                    skipped_invalid += 1;
                    continue;
                }
                let outer_pos = if let Some(pos) = loops2d.iter().position(|(o, _)| *o) {
                    pos
                } else {
                    let mut best = 0usize;
                    let mut best_a = -1.0;
                    for (i, (_, p)) in loops2d.iter().enumerate() {
                        let a = poly_area2(p).abs();
                        if a > best_a {
                            best_a = a;
                            best = i;
                        }
                    }
                    best
                };
                let outer = loops2d[outer_pos].1.clone();
                let holes: Vec<Vec<[f64; 2]>> = loops2d
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i != outer_pos)
                    .map(|(_, (_, p))| p.clone())
                    .collect();
                let tris2 = triangulate_with_holes(outer, holes);
                if tris2.is_empty() {
                    skipped_invalid += 1;
                    continue;
                }
                let y = cross3(ax.axis, ax.x);
                for t in tris2 {
                    let p3 = |q: [f64; 2]| -> [f64; 3] {
                        [
                            ax.origin[0] + ax.x[0] * q[0] + y[0] * q[1],
                            ax.origin[1] + ax.x[1] * q[0] + y[1] * q[1],
                            ax.origin[2] + ax.x[2] * q[0] + y[2] * q[1],
                        ]
                    };
                    push_tri_xf(&mut mesh, [p3(t[0]), p3(t[1]), p3(t[2])], !same_sense, &face_xf);
                }
                mesh.faces += 1;
            }
            "CYLINDRICAL_SURFACE" => {
                let Some(ax) = ga
                    .get(1)
                    .and_then(vref)
                    .and_then(|id| step_axis(&ents, id))
                else {
                    skipped_invalid += 1;
                    continue;
                };
                let Some(r) = ga.get(2).and_then(vnum) else {
                    skipped_invalid += 1;
                    continue;
                };
                if r <= 1e-9 {
                    skipped_invalid += 1;
                    continue;
                }
                let mut loops_pts: Vec<Vec<[f64; 3]>> = Vec::new();
                let mut full = false;
                for b in bounds {
                    let Some(bid) = vref(b) else { continue };
                    let Some((_, ba)) = ents.get(&bid) else { continue };
                    let Some(loop_id) = ba.get(1).and_then(vref) else { continue };
                    if loop_has_full_circle(&ents, loop_id) {
                        full = true;
                    }
                    if let Ok(pts) = loop_polyline(&ents, loop_id) {
                        loops_pts.push(pts);
                    }
                }
                if loops_pts.is_empty() {
                    skipped_invalid += 1;
                    continue;
                }
                let n = ax.axis;
                let x = ax.x;
                let y = cross3(n, x);
                let mut tmin = f64::INFINITY;
                let mut tmax = f64::NEG_INFINITY;
                let mut angles: Vec<f64> = Vec::new();
                for lp in &loops_pts {
                    for p in lp {
                        let d = sub3(*p, ax.origin);
                        let t = dot3(d, n);
                        tmin = tmin.min(t);
                        tmax = tmax.max(t);
                        angles.push(dot3(d, y).atan2(dot3(d, x)));
                    }
                }
                if !(tmax - tmin > 1e-6) {
                    skipped_invalid += 1;
                    continue;
                }
                let tau = std::f64::consts::TAU;
                let (a_start, span) = if full {
                    (0.0, tau)
                } else {
                    angles.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                    let mut best_gap = 0.0;
                    let mut start = 0.0;
                    for i in 0..angles.len() {
                        let a = angles[i];
                        let b = if i + 1 < angles.len() {
                            angles[i + 1]
                        } else {
                            angles[0] + tau
                        };
                        let g = b - a;
                        if g > best_gap {
                            best_gap = g;
                            start = b.rem_euclid(tau);
                        }
                    }
                    if best_gap < 1e-3 {
                        (0.0, tau)
                    } else {
                        (start, tau - best_gap)
                    }
                };
                let segs = ((span / (std::f64::consts::PI / 12.0)).ceil() as usize)
                    .clamp(4, 72);
                let pt = |a: f64, t: f64| -> [f64; 3] {
                    let (ca, sa) = (a.cos(), a.sin());
                    [
                        ax.origin[0] + n[0] * t + r * (x[0] * ca + y[0] * sa),
                        ax.origin[1] + n[1] * t + r * (x[1] * ca + y[1] * sa),
                        ax.origin[2] + n[2] * t + r * (x[2] * ca + y[2] * sa),
                    ]
                };
                for i in 0..segs {
                    let a0 = a_start + span * i as f64 / segs as f64;
                    let a1 = a_start + span * (i + 1) as f64 / segs as f64;
                    let p00 = pt(a0, tmin);
                    let p01 = pt(a1, tmin);
                    let p10 = pt(a0, tmax);
                    let p11 = pt(a1, tmax);
                    push_tri_xf(&mut mesh, [p00, p01, p11], !same_sense, &face_xf);
                    push_tri_xf(&mut mesh, [p00, p11, p10], !same_sense, &face_xf);
                }
                mesh.faces += 1;
                mesh.cylinders += 1;
            }
            "CONICAL_SURFACE" => {
                let Some(ax) = ga
                    .get(1)
                    .and_then(vref)
                    .and_then(|id| step_axis(&ents, id))
                else {
                    skipped_invalid += 1;
                    continue;
                };
                let (Some(r0), Some(semi)) = (ga.get(2).and_then(vnum), ga.get(3).and_then(vnum))
                else {
                    skipped_invalid += 1;
                    continue;
                };
                let tan_a = semi.tan();
                if !tan_a.is_finite() || r0 < 0.0 {
                    skipped_invalid += 1;
                    continue;
                }
                let mut full = false;
                let loops_pts = face_loop_points(&ents, bounds, &mut full);
                if loops_pts.is_empty() {
                    skipped_invalid += 1;
                    continue;
                }
                let n = ax.axis;
                let x = ax.x;
                let y = cross3(n, x);
                let mut tmin = f64::INFINITY;
                let mut tmax = f64::NEG_INFINITY;
                let mut angles: Vec<f64> = Vec::new();
                for lp in &loops_pts {
                    for p in lp {
                        let d = sub3(*p, ax.origin);
                        tmin = tmin.min(dot3(d, n));
                        tmax = tmax.max(dot3(d, n));
                        angles.push(dot3(d, y).atan2(dot3(d, x)));
                    }
                }
                if !(tmax - tmin > 1e-6) {
                    skipped_invalid += 1;
                    continue;
                }
                let r_at = |t: f64| -> f64 { r0 + t * tan_a };
                if r_at(tmin) <= 1e-6 && r_at(tmax) <= 1e-6 {
                    skipped_invalid += 1;
                    continue;
                }
                let (a_start, span) = angular_span(&mut angles, full);
                let segs = ((span / (std::f64::consts::PI / 12.0)).ceil() as usize).clamp(4, 72);
                let pt = |a: f64, t: f64| -> [f64; 3] {
                    let rr = r_at(t).max(0.0);
                    let (ca, sa) = (a.cos(), a.sin());
                    [
                        ax.origin[0] + n[0] * t + rr * (x[0] * ca + y[0] * sa),
                        ax.origin[1] + n[1] * t + rr * (x[1] * ca + y[1] * sa),
                        ax.origin[2] + n[2] * t + rr * (x[2] * ca + y[2] * sa),
                    ]
                };
                for i in 0..segs {
                    let a0 = a_start + span * i as f64 / segs as f64;
                    let a1 = a_start + span * (i + 1) as f64 / segs as f64;
                    let p00 = pt(a0, tmin);
                    let p01 = pt(a1, tmin);
                    let p10 = pt(a0, tmax);
                    let p11 = pt(a1, tmax);
                    for tri in [[p00, p01, p11], [p00, p11, p10]] {
                        let mid = [
                            (tri[0][0] + tri[1][0] + tri[2][0]) / 3.0,
                            (tri[0][1] + tri[1][1] + tri[2][1]) / 3.0,
                            (tri[0][2] + tri[1][2] + tri[2][2]) / 3.0,
                        ];
                        let d = sub3(mid, ax.origin);
                        let radial = sub3(d, mul3(n, dot3(d, n)));
                        // Cone outward gradient: radial direction minus tan(semi) along the axis.
                        let grad = sub3(radial, mul3(n, tan_a));
                        let dir = if same_sense { grad } else { [-grad[0], -grad[1], -grad[2]] };
                        if let Some(t) = orient_tri_to(tri, dir) {
                            push_tri_xf(&mut mesh, t, false, &face_xf);
                        }
                    }
                }
                mesh.faces += 1;
                mesh.cones += 1;
            }
            other => {
                *skipped_types.entry(other.to_string()).or_insert(0) += 1;
                mesh.skipped_faces += 1;
            }
        }
    }
    mesh.skipped_faces += skipped_invalid;
    if !skipped_types.is_empty() {
        let total: usize = skipped_types.values().sum();
        let summary: Vec<String> = skipped_types
            .iter()
            .map(|(k, v)| format!("{k} x{v}"))
            .collect();
        mesh.warnings.push(format!(
            "{total} face(s) on unsupported curved/surface types skipped: {}",
            summary.join(", ")
        ));
    }
    if skipped_invalid > 0 {
        mesh.warnings
            .push(format!("{skipped_invalid} face(s) skipped (invalid or unsupported bounds/loops)"));
    }
    if mesh.triangles.is_empty() {
        return Err("STEP file contains no meshable planar or cylindrical B-rep faces".into());
    }
    let mut bb = [
        f64::INFINITY,
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for t in &mesh.triangles {
        for p in t {
            for k in 0..3 {
                let v = p[k] as f64;
                bb[k] = bb[k].min(v);
                bb[k + 3] = bb[k + 3].max(v);
            }
        }
    }
    mesh.bbox = Some(bb);
    Ok(mesh)
}

/// Read a STEP file from disk and tessellate it into a triangle mesh.
pub fn load_step_mesh(path: &Path) -> Result<StepMesh, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read STEP {}: {e}", path.display()))?;
    let text = String::from_utf8_lossy(&bytes);
    parse_step_mesh(&text)
}

/// ASCII STL representation of a triangle mesh.
pub fn mesh_to_ascii_stl(triangles: &[[[f32; 3]; 3]], name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
        .collect();
    let mut out = String::new();
    let _ = writeln!(out, "solid {safe}");
    for t in triangles {
        let a = [t[0][0] as f64, t[0][1] as f64, t[0][2] as f64];
        let b = [t[1][0] as f64, t[1][1] as f64, t[1][2] as f64];
        let c = [t[2][0] as f64, t[2][1] as f64, t[2][2] as f64];
        let n = normalize3(cross3(sub3(b, a), sub3(c, a)));
        let _ = writeln!(out, "  facet normal {:.6e} {:.6e} {:.6e}", n[0], n[1], n[2]);
        let _ = writeln!(out, "    outer loop");
        for p in [a, b, c] {
            let _ = writeln!(out, "      vertex {:.6} {:.6} {:.6}", p[0], p[1], p[2]);
        }
        let _ = writeln!(out, "    endloop");
        let _ = writeln!(out, "  endfacet");
    }
    let _ = writeln!(out, "endsolid {safe}");
    out
}

/// Wavefront OBJ representation of a triangle mesh.
pub fn mesh_to_obj(triangles: &[[[f32; 3]; 3]]) -> String {
    let mut out = String::new();
    let mut idx = 0usize;
    for t in triangles {
        for p in t {
            let _ = writeln!(out, "v {:.6} {:.6} {:.6}", p[0], p[1], p[2]);
        }
        let _ = writeln!(out, "f {} {} {}", idx + 1, idx + 2, idx + 3);
        idx += 3;
    }
    out
}


#[cfg(test)]
mod tests {
    use super::*;

    fn triangles_area(ts: &[[[f64; 2]; 3]]) -> f64 {
        ts.iter()
            .map(|t| {
                let a = t[0];
                let b = t[1];
                let c = t[2];
                0.5 * ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])).abs()
            })
            .sum()
    }

    #[test]
    fn triangulate_with_many_holes_preserves_area() {
        let outer = vec![[0.0, 0.0], [100.0, 0.0], [100.0, 80.0], [0.0, 80.0]];
        let mut holes: Vec<Vec<[f64; 2]>> = Vec::new();
        for row in 0..5 {
            for col in 0..8 {
                let cx = 8.0 + col as f64 * 12.0;
                let cy = 8.0 + row as f64 * 15.0;
                let r = 1.6 + 0.3 * ((row + col) % 3) as f64;
                let h: Vec<[f64; 2]> = (0..16)
                    .map(|i| {
                        let a = -(i as f64) * std::f64::consts::TAU / 16.0;
                        [cx + r * a.cos(), cy + r * a.sin()]
                    })
                    .collect();
                holes.push(h);
            }
        }
        let hole_area: f64 = holes.iter().map(|h| poly_area2(h).abs()).sum();
        let tris = triangulate_with_holes(outer, holes);
        let area = triangles_area(&tris);
        let expected = 100.0 * 80.0 - hole_area;
        assert!(
            (area - expected).abs() < 1e-4,
            "area {area} vs expected {expected} with {} triangles",
            tris.len()
        );
        // n outer + 40*16 hole vertices + 2 bridge dups per hole -> n + 2h - 2 triangles
        // (some collinear ears may be dropped, so allow a small tolerance).
        let approx_expected = 4 + 40 * 16 + 2 + 2 * 40 - 2;
        assert!(
            (tris.len() as i64 - approx_expected as i64).abs() <= 4,
            "triangles {} vs ~{}",
            tris.len(),
            approx_expected
        );
    }
}
