//! Simulated-annealing placer with fixed anchors and 3D body legality.
//!
//! Hard constraints for every move:
//! - board outline (including cutouts) and edge margin
//! - courtyard polygon gap (convex hull of courtyard graphics, bbox fallback)
//! - 3D body collision on the same side (parry3d AABB) and optional height limit
//! - fixed footprints (KiCad locked + explicit `fixed_refs`) never move
//!
//! Objective: weighted half-perimeter wire length (HPWL) of the netlist.
//! The original placement is always the baseline: SA never returns a result
//! with higher HPWL than the initial placement.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use seda_routing_core::{
    bodies_intersect_3d, body_aabb_3d, bbox_distance, dist, point_in_board, polygon_bbox,
    polygons_conflict, Board, FootprintMove, PlacementMetrics, PlacementPlan, Point2, RouteRules,
    Side, SCHEMA_VERSION,
};

#[derive(Debug, thiserror::Error)]
pub enum PlaceError {
    #[error("board revision mismatch between board and rule table")]
    RevisionMismatch,
    #[error("no movable footprints on the board")]
    NoMovableFootprints,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaceOptions {
    pub seed: u64,
    /// 0 selects an automatic iteration count (300 x movable parts, min 3000).
    pub iterations: usize,
    /// Minimum courtyard-to-courtyard gap in mm.
    pub margin_mm: f64,
    /// Optional enclosure height limit; taller parts are kept as anchors.
    pub max_height_mm: Option<f64>,
    /// Cost per millimetre a part is displaced from its original position.
    /// Regularizes the annealer so it does not scramble deliberate layout
    /// structure (interfaces, functional groups) for a small HPWL gain.
    #[serde(default = "default_displacement_weight")]
    pub displacement_weight: f64,
    /// Per-net HPWL weight multipliers (e.g. RF/clock nets = 3.0..5.0) so
    /// critical connections stay short during placement.
    #[serde(default)]
    pub net_weights: BTreeMap<String, f64>,
}

fn default_displacement_weight() -> f64 {
    0.05
}

impl Default for PlaceOptions {
    fn default() -> Self {
        Self {
            seed: 1,
            iterations: 0,
            margin_mm: 0.25,
            max_height_mm: None,
            displacement_weight: default_displacement_weight(),
            net_weights: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone)]
struct Part {
    reference: String,
    index: usize,
    initial: Point2,
    /// Courtyard polygon relative to the footprint origin.
    poly_rel: Vec<Point2>,
    /// Courtyard bbox relative to the footprint origin: [x0, y0, x1, y1].
    bbox_rel: [f64; 4],
    side: Side,
    height_mm: f64,
}

impl Part {
    fn poly_at(&self, c: Point2) -> Vec<Point2> {
        self.poly_rel
            .iter()
            .map(|p| Point2::new(p.x + c.x, p.y + c.y))
            .collect()
    }
    fn bbox_at(&self, c: Point2) -> [f64; 4] {
        [
            self.bbox_rel[0] + c.x,
            self.bbox_rel[1] + c.y,
            self.bbox_rel[2] + c.x,
            self.bbox_rel[3] + c.y,
        ]
    }
}

#[derive(Debug, Clone)]
struct Obstacle {
    poly: Vec<Point2>,
    bbox: [f64; 4],
    side: Side,
    height_mm: f64,
}

impl Obstacle {
    fn from_part(p: &Part, c: Point2) -> Self {
        Self {
            poly: p.poly_at(c),
            bbox: p.bbox_at(c),
            side: p.side,
            height_mm: p.height_mm,
        }
    }
}

#[derive(Debug, Clone)]
enum Term {
    Movable(usize, f64, f64),
    Fixed(f64, f64),
}

#[derive(Debug, Clone)]
struct NetTerm {
    weight: f64,
    terms: Vec<Term>,
}

struct Rng(u64);
impl Rng {
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545F4914F6CDD1D)
    }
    fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.next_f64()
    }
    fn usize(&mut self, n: usize) -> usize {
        (self.next_u64() % n as u64) as usize
    }
}

fn bbox_to_poly(bb: [f64; 4]) -> Vec<Point2> {
    vec![
        Point2::new(bb[0], bb[1]),
        Point2::new(bb[2], bb[1]),
        Point2::new(bb[2], bb[3]),
        Point2::new(bb[0], bb[3]),
    ]
}

/// Courtyard polygon and panel bbox in board coordinates for footprint `i`.
fn courtyard_world(board: &Board, i: usize) -> (Vec<Point2>, [f64; 4]) {
    let fp = &board.footprints[i];
    if fp.courtyard_polygon.len() >= 3 {
        let poly = fp.courtyard_polygon.clone();
        let bb = polygon_bbox(&poly);
        return (poly, bb);
    }
    if let Some(bb) = fp.courtyard_bbox {
        return (bbox_to_poly(bb), bb);
    }
    // Pad-copper fallback with a small margin.
    let mut bb = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    for pad in board.pads.iter().filter(|p| p.reference == fp.reference) {
        let pb = pad.geometry.bbox();
        bb[0] = bb[0].min(pb[0]);
        bb[1] = bb[1].min(pb[1]);
        bb[2] = bb[2].max(pb[2]);
        bb[3] = bb[3].max(pb[3]);
    }
    if !bb[0].is_finite() {
        bb = [fp.x - 0.5, fp.y - 0.5, fp.x + 0.5, fp.y + 0.5];
    } else {
        bb = [bb[0] - 0.25, bb[1] - 0.25, bb[2] + 0.25, bb[3] + 0.25];
    }
    (bbox_to_poly(bb), bb)
}

fn legal_at(
    board: &Board,
    part: &Part,
    center: Point2,
    others: &[Obstacle],
    margin: f64,
) -> bool {
    let poly = part.poly_at(center);
    let bb = part.bbox_at(center);
    let (amin, amax) = body_aabb_3d(bb, part.side, part.height_mm);
    for obs in others {
        if obs.side != part.side {
            continue;
        }
        if bbox_distance(bb, obs.bbox) > margin {
            continue;
        }
        if polygons_conflict(&poly, &obs.poly, margin) {
            return false;
        }
        if part.height_mm > 0.0 && obs.height_mm > 0.0 {
            let (bmin, bmax) = body_aabb_3d(obs.bbox, obs.side, obs.height_mm);
            if bodies_intersect_3d(amin, amax, bmin, bmax) {
                return false;
            }
        }
    }
    // Inside the board region with the margin applied conservatively to the
    // courtyard bounding box corners, edge midpoints and centre.
    if !board.outline.is_empty() {
        let pts = [
            Point2::new(bb[0] - margin, bb[1] - margin),
            Point2::new(bb[2] + margin, bb[1] - margin),
            Point2::new(bb[2] + margin, bb[3] + margin),
            Point2::new(bb[0] - margin, bb[3] + margin),
            Point2::new((bb[0] + bb[2]) * 0.5, bb[1] - margin),
            Point2::new((bb[0] + bb[2]) * 0.5, bb[3] + margin),
            Point2::new(bb[0] - margin, (bb[1] + bb[3]) * 0.5),
            Point2::new(bb[2] + margin, (bb[1] + bb[3]) * 0.5),
            Point2::new((bb[0] + bb[2]) * 0.5, (bb[1] + bb[3]) * 0.5),
        ];
        if pts.iter().any(|p| !point_in_board(*p, &board.outline)) {
            return false;
        }
    }
    true
}

fn hpwl(state: &[Point2], nets: &[NetTerm]) -> f64 {
    let mut total = 0.0;
    for net in nets {
        let mut minx = f64::INFINITY;
        let mut miny = f64::INFINITY;
        let mut maxx = f64::NEG_INFINITY;
        let mut maxy = f64::NEG_INFINITY;
        for t in &net.terms {
            let (x, y) = match t {
                Term::Movable(i, ox, oy) => (state[*i].x + ox, state[*i].y + oy),
                Term::Fixed(x, y) => (*x, *y),
            };
            minx = minx.min(x);
            miny = miny.min(y);
            maxx = maxx.max(x);
            maxy = maxy.max(y);
        }
        if minx.is_finite() {
            total += net.weight * ((maxx - minx) + (maxy - miny));
        }
    }
    total
}

fn others_for(state: &[Point2], parts: &[Part], fixed: &[Obstacle], exclude: &[usize]) -> Vec<Obstacle> {
    let mut others: Vec<Obstacle> = fixed.to_vec();
    for (j, part) in parts.iter().enumerate() {
        if exclude.contains(&j) {
            continue;
        }
        others.push(Obstacle::from_part(part, state[j]));
    }
    others
}

pub fn place_board(
    board: &Board,
    rules: &RouteRules,
    fixed_refs: &[String],
    opts: &PlaceOptions,
) -> Result<(PlacementPlan, Board), PlaceError> {
    if !rules.board_revision.is_empty() && rules.board_revision != board.revision {
        return Err(PlaceError::RevisionMismatch);
    }
    let mut warnings: Vec<String> = Vec::new();
    let mut fixed_set: BTreeSet<String> = fixed_refs.iter().cloned().collect();
    for fp in &board.footprints {
        if fp.locked {
            fixed_set.insert(fp.reference.clone());
        }
    }

    let mut parts: Vec<Part> = Vec::new();
    for (i, fp) in board.footprints.iter().enumerate() {
        let has_pads = board.pads.iter().any(|p| p.reference == fp.reference);
        if !has_pads || fixed_set.contains(&fp.reference) {
            fixed_set.insert(fp.reference.clone());
            continue;
        }
        if let Some(limit) = opts.max_height_mm {
            if fp.body.height_mm > limit + 1e-6 {
                warnings.push(format!(
                    "{}: height {:.2} mm exceeds limit {:.2} mm; kept as fixed anchor",
                    fp.reference, fp.body.height_mm, limit
                ));
                fixed_set.insert(fp.reference.clone());
                continue;
            }
        }
        let (poly_world, bb_world) = courtyard_world(board, i);
        let origin = Point2::new(fp.x, fp.y);
        let poly_rel: Vec<Point2> = poly_world
            .into_iter()
            .map(|p| Point2::new(p.x - origin.x, p.y - origin.y))
            .collect();
        let bbox_rel = [
            bb_world[0] - origin.x,
            bb_world[1] - origin.y,
            bb_world[2] - origin.x,
            bb_world[3] - origin.y,
        ];
        parts.push(Part {
            reference: fp.reference.clone(),
            index: i,
            initial: origin,
            poly_rel,
            bbox_rel,
            side: fp.side,
            height_mm: fp.body.height_mm,
        });
    }
    if parts.is_empty() {
        return Err(PlaceError::NoMovableFootprints);
    }

    let fixed_obstacles: Vec<Obstacle> = board
        .footprints
        .iter()
        .enumerate()
        .filter(|(_, fp)| !parts.iter().any(|p| p.reference == fp.reference))
        .map(|(i, fp)| {
            let (poly, bbox) = courtyard_world(board, i);
            Obstacle {
                poly,
                bbox,
                side: fp.side,
                height_mm: fp.body.height_mm,
            }
        })
        .collect();

    // Net terms from pads.
    let part_index: BTreeMap<&str, usize> = parts
        .iter()
        .enumerate()
        .map(|(i, p)| (p.reference.as_str(), i))
        .collect();
    let mut nets: Vec<NetTerm> = Vec::new();
    for net in &board.nets {
        let mut terms = Vec::new();
        for pad_id in &net.pads {
            let Some(pad) = board.pads.iter().find(|p| &p.id == pad_id) else {
                continue;
            };
            if let Some(&pi) = part_index.get(pad.reference.as_str()) {
                let fp = &board.footprints[parts[pi].index];
                terms.push(Term::Movable(pi, pad.x - fp.x, pad.y - fp.y));
            } else {
                terms.push(Term::Fixed(pad.x, pad.y));
            }
        }
        if terms.len() >= 2 {
            let rule = rules.rule(&net.name);
            let multiplier = opts
                .net_weights
                .get(&net.name)
                .copied()
                .filter(|w| *w > 0.0)
                .unwrap_or(1.0);
            let weight = (1.0 + rule.priority as f64 / 100.0 + 0.5 / (terms.len() as f64 - 1.0))
                * multiplier;
            nets.push(NetTerm { weight, terms });
        }
    }

    let n = parts.len();
    let initial_state: Vec<Point2> = parts.iter().map(|p| p.initial).collect();
    let hpwl_before = hpwl(&initial_state, &nets);
    // Detect an infeasible starting placement (for example an over-tight margin)
    // so a silent "0 moves" result is explained in the warnings.
    let initial_legal = (0..n).all(|i| {
        let others = others_for(&initial_state, &parts, &fixed_obstacles, &[i]);
        legal_at(board, &parts[i], initial_state[i], &others, opts.margin_mm)
    });
    if !initial_legal {
        warnings.push(format!(
            "initial placement violates courtyard/margin constraints at margin_mm={:.2}; SA only accepts legal moves",
            opts.margin_mm
        ));
    }

    // Annealing energy = pure HPWL + displacement regularization. The
    // displacement term is zero at the initial placement, so any accepted
    // best state also improves or preserves pure HPWL.
    let energy = |state: &[Point2]| -> f64 {
        let mut e = hpwl(state, &nets);
        if opts.displacement_weight > 0.0 {
            let disp: f64 = state
                .iter()
                .zip(initial_state.iter())
                .map(|(a, b)| dist(*a, *b))
                .sum();
            e += opts.displacement_weight * disp;
        }
        e
    };

    // SA from the current placement (baseline: never worse than initial).
    let iterations = if opts.iterations > 0 {
        opts.iterations
    } else {
        (300 * n).max(3000)
    };
    let mut rng = Rng(opts.seed.wrapping_mul(0x9E3779B97F4A7C15) | 1);
    let mut cur = initial_state.clone();
    let mut cur_e = energy(&cur);
    let mut best = cur.clone();
    let mut best_e = cur_e;
    let t0 = (cur_e * 0.05).max(1.0);
    let t_end = (t0 * 1e-3).max(1e-6);
    let bounds = if !board.outline.is_empty() {
        polygon_bbox(&board.outline[0])
    } else {
        let (mut x0, mut y0, mut x1, mut y1) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
        for p in &cur {
            x0 = x0.min(p.x);
            y0 = y0.min(p.y);
            x1 = x1.max(p.x);
            y1 = y1.max(p.y);
        }
        [x0 - 1.0, y0 - 1.0, x1 + 1.0, y1 + 1.0]
    };

    for it in 0..iterations {
        let frac = it as f64 / iterations as f64;
        let t = t0 * (t_end / t0).powf(frac);
        let swap = n >= 2 && rng.next_f64() < 0.3;
        let candidate: Vec<Point2>;
        if swap {
            let a = rng.usize(n);
            let mut b = rng.usize(n);
            if a == b {
                b = (b + 1) % n;
            }
            let mut next = cur.clone();
            next[a] = cur[b];
            next[b] = cur[a];
            // Both swapped parts must be legal against everything except each other.
            let others = others_for(&next, &parts, &fixed_obstacles, &[a, b]);
            if !legal_at(board, &parts[a], next[a], &others, opts.margin_mm) {
                continue;
            }
            if !legal_at(board, &parts[b], next[b], &others, opts.margin_mm) {
                continue;
            }
            // And against each other.
            let ob_a = Obstacle::from_part(&parts[a], next[a]);
            let ob_b = Obstacle::from_part(&parts[b], next[b]);
            if parts[a].side == parts[b].side
                && polygons_conflict(&ob_a.poly, &ob_b.poly, opts.margin_mm)
            {
                continue;
            }
            candidate = next;
        } else {
            let i = rng.usize(n);
            let scale = (t / t0).sqrt().max(0.05);
            let step_x = (bounds[2] - bounds[0]).max(1.0) * 0.12 * scale;
            let step_y = (bounds[3] - bounds[1]).max(1.0) * 0.12 * scale;
            let nx = (cur[i].x + rng.range(-step_x, step_x)).clamp(bounds[0], bounds[2]);
            let ny = (cur[i].y + rng.range(-step_y, step_y)).clamp(bounds[1], bounds[3]);
            let nc = Point2::new(nx, ny);
            let others = others_for(&cur, &parts, &fixed_obstacles, &[i]);
            if !legal_at(board, &parts[i], nc, &others, opts.margin_mm) {
                continue;
            }
            let mut next = cur.clone();
            next[i] = nc;
            candidate = next;
        }
        let e = energy(&candidate);
        let delta = e - cur_e;
        let accept = delta < 0.0 || rng.next_f64() < (-delta / t.max(1e-9)).exp();
        if accept {
            cur = candidate;
            cur_e = e;
            if cur_e < best_e - 1e-9 {
                best = cur.clone();
                best_e = cur_e;
            }
        }
    }

    let hpwl_after = hpwl(&best, &nets);
    let mut moves = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        let moved = (best[i].x - part.initial.x).abs() > 1e-6
            || (best[i].y - part.initial.y).abs() > 1e-6;
        if moved {
            let fp = &board.footprints[part.index];
            moves.push(FootprintMove {
                reference: part.reference.clone(),
                x: (best[i].x * 1000.0).round() / 1000.0,
                y: (best[i].y * 1000.0).round() / 1000.0,
                rotation: fp.rotation,
                side: fp.side,
            });
        }
    }
    if moves.is_empty() && !initial_legal {
        warnings.push(
            "no footprint moved because no legal move satisfied the constraints; reduce margin_mm or check overlapping courtyards"
                .into(),
        );
    }
    let mut fixed: Vec<String> = fixed_set.into_iter().collect();
    fixed.sort();
    let plan = PlacementPlan {
        schema: SCHEMA_VERSION.to_string(),
        board_revision: board.revision.clone(),
        seed: opts.seed,
        moves: moves.clone(),
        fixed,
        metrics: PlacementMetrics {
            movable: n,
            fixed: board.footprints.len().saturating_sub(n),
            moved: moves.len(),
            hpwl_before_mm: (hpwl_before * 1000.0).round() / 1000.0,
            hpwl_after_mm: (hpwl_after * 1000.0).round() / 1000.0,
            iterations,
        },
        warnings,
    };
    let effective = apply_moves_shim(board, &moves);
    Ok((plan, effective))
}

/// Local copy of the placement application so this crate stays independent of
/// `seda-routing-validate`.
fn apply_moves_shim(board: &Board, moves: &[FootprintMove]) -> Board {
    let mut out = board.clone();
    for mv in moves {
        let Some(fp) = out.footprints.iter().find(|f| f.reference == mv.reference).cloned() else {
            continue;
        };
        let dx = mv.x - fp.x;
        let dy = mv.y - fp.y;
        let delta_rot = mv.rotation - fp.rotation;
        for pad in out.pads.iter_mut().filter(|p| p.reference == mv.reference) {
            let old_center = Point2::new(pad.x, pad.y);
            pad.x += dx;
            pad.y += dy;
            pad.geometry.rotate_around(old_center, delta_rot);
            pad.geometry.translate(dx, dy);
        }
        if let Some(fpm) = out.footprints.iter_mut().find(|f| f.reference == mv.reference) {
            if let Some(bb) = fpm.courtyard_bbox {
                fpm.courtyard_bbox = Some([bb[0] + dx, bb[1] + dy, bb[2] + dx, bb[3] + dy]);
            }
            for p in &mut fpm.courtyard_polygon {
                p.x += dx;
                p.y += dy;
            }
            fpm.x = mv.x;
            fpm.y = mv.y;
        }
    }
    out
}
