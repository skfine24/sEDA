//! In-engine validation: connectivity, clearance, width, outline and fixed
//! footprint invariants. KiCad DRC is run separately via `kicad-cli`.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use seda_routing_core::{
    bbox_overlap, differential_impedance_ohm_with, dist, distance_to_outline, point_in_polygon,
    point_seg_distance, point_to_polygon_distance, polygon_bbox, polygons_conflict, rotate_about,
    seg_seg_distance, segment_to_outline_distance, segment_to_polygon_distance,
    track_delay_ps_per_mm, track_delay_ps_per_mm_with, track_impedance_ohm_with,
    track_resistance_ohm, via_current_capacity_a, via_delay_ps, via_resistance_ohm, Board,
    PlacementPlan, Point2, RoutePlan, RouteRules, Track, Via, ViaKind, SCHEMA_VERSION,
};

/// Reference-plane copper coverage at `p` on `layer`: keepouts always void;
/// if any copper zone exists on the layer, at least one must contain `p`;
/// a plane layer with no zone geometry is treated as a solid plane. Zones with
/// saved fill geometry (`filled_polygon`) are checked against the actual fill
/// islands so split planes and voids are respected; zones without fill data
/// fall back to the outline polygon.
fn plane_copper_covers(board: &Board, layer: usize, p: Point2) -> bool {
    let zone_on_layer = |z: &seda_routing_core::Zone| z.layers.is_empty() || z.layers.contains(&layer);
    let in_keepout = board
        .zones
        .iter()
        .any(|z| z.keepout && zone_on_layer(z) && point_in_polygon(p, &z.polygon));
    if in_keepout {
        return false;
    }
    let zones_on_layer: Vec<&seda_routing_core::Zone> = board
        .zones
        .iter()
        .filter(|z| !z.keepout && zone_on_layer(z))
        .collect();
    if zones_on_layer.is_empty() {
        return true;
    }
    zones_on_layer.iter().any(|z| {
        if z.filled.is_empty() {
            point_in_polygon(p, &z.polygon)
        } else {
            z.filled
                .iter()
                .any(|f| f.layer == layer && point_in_polygon(p, &f.polygon))
        }
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ValidationCheck {
    pub name: String,
    pub ok: bool,
    pub detail: String,
    #[serde(default)]
    pub items: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetConnectivity {
    pub net: String,
    pub pads: usize,
    pub connected: bool,
    pub zone: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ValidationReport {
    pub schema: String,
    pub board_revision: String,
    pub ok: bool,
    pub checks: Vec<ValidationCheck>,
    pub connectivity: Vec<NetConnectivity>,
    pub warnings: Vec<String>,
}

/// Apply a placement plan to a copy of the board (pads move with footprints).
pub fn apply_placement_in_memory(board: &Board, plan: &PlacementPlan) -> Board {
    let mut out = board.clone();
    for mv in &plan.moves {
        let Some(fp) = out.footprints.iter().find(|f| f.reference == mv.reference).cloned() else {
            continue;
        };
        let new_center = Point2::new(mv.x, mv.y);
        let delta_rot = mv.rotation - fp.rotation;
        let changed_side = mv.side != fp.side;
        for pad in out.pads.iter_mut().filter(|p| p.reference == mv.reference) {
            let old = Point2::new(pad.x, pad.y);
            let p = if delta_rot.abs() > 1e-9 {
                rotate_about(old, Point2::new(fp.x, fp.y), delta_rot)
            } else {
                old
            };
            let shifted = Point2::new(
                p.x - fp.x + new_center.x,
                p.y - fp.y + new_center.y,
            );
            let dx = shifted.x - pad.x;
            let dy = shifted.y - pad.y;
            let old_center = Point2::new(pad.x, pad.y);
            pad.x = shifted.x;
            pad.y = shifted.y;
            pad.rotation += delta_rot;
            pad.geometry.rotate_around(old_center, delta_rot);
            pad.geometry.translate(dx, dy);
        }
        if let Some(fpm) = out.footprints.iter_mut().find(|f| f.reference == mv.reference) {
            if let Some(bb) = fpm.courtyard_bbox {
                let dx = new_center.x - fp.x;
                let dy = new_center.y - fp.y;
                if delta_rot.abs() < 1e-9 && !changed_side {
                    fpm.courtyard_bbox = Some([bb[0] + dx, bb[1] + dy, bb[2] + dx, bb[3] + dy]);
                } else {
                    // Rotation changes invalidate the axis-aligned courtyard;
                    // drop it so callers cannot trust a stale box.
                    fpm.courtyard_bbox = None;
                }
            }
            if delta_rot.abs() < 1e-9 && !changed_side && !fpm.courtyard_polygon.is_empty() {
                let dx = new_center.x - fp.x;
                let dy = new_center.y - fp.y;
                for p in &mut fpm.courtyard_polygon {
                    p.x += dx;
                    p.y += dy;
                }
            } else if delta_rot.abs() >= 1e-9 || changed_side {
                fpm.courtyard_polygon.clear();
            }
            fpm.x = new_center.x;
            fpm.y = new_center.y;
            fpm.rotation = mv.rotation;
            fpm.side = mv.side;
        }
    }
    out
}

pub fn merge_plan_copper(board: &Board, plan: &RoutePlan) -> Board {
    // A route plan is the new copper for every net it contains (matching the
    // apply script, which replaces old copper of planned nets). Nets not in the
    // plan keep their existing copper, so incremental net-selective plans are
    // validated against exactly what apply would produce.
    // `replaced_nets` is authoritative when present: other nets appearing in
    // the plan (e.g. automatically added plane stitching vias) keep their
    // existing board copper. Older plans without the list fall back to the
    // nets present in tracks/vias.
    let planned_nets: BTreeSet<&str> = if !plan.replaced_nets.is_empty() {
        plan.replaced_nets.iter().map(|n| n.as_str()).collect()
    } else {
        plan.tracks
            .iter()
            .map(|t| t.net.as_str())
            .chain(plan.vias.iter().map(|v| v.net.as_str()))
            .collect()
    };
    let mut out = board.clone();
    if !planned_nets.is_empty() {
        out.tracks.retain(|t| !planned_nets.contains(t.net.as_str()));
        out.vias.retain(|v| !planned_nets.contains(v.net.as_str()));
    }
    out.tracks.extend(plan.tracks.iter().cloned());
    out.vias.extend(plan.vias.iter().cloned());
    out
}

// ---------------------------------------------------------------------------
// Connectivity
// ---------------------------------------------------------------------------

struct Dsu {
    parent: Vec<usize>,
}

impl Dsu {
    fn new(n: usize) -> Self {
        Self {
            parent: (0..n).collect(),
        }
    }
    fn find(&mut self, mut x: usize) -> usize {
        while self.parent[x] != x {
            self.parent[x] = self.parent[self.parent[x]];
            x = self.parent[x];
        }
        x
    }
    fn union(&mut self, a: usize, b: usize) {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra != rb {
            self.parent[ra] = rb;
        }
    }
}

/// Check that every pad of each multi-pad net is connected by tracks/vias
/// (or covered by a zone for zone-connected nets).
pub fn check_connectivity(board: &Board, zones_connect: bool) -> Vec<NetConnectivity> {
    let mut results = Vec::new();
    let zone_nets: BTreeSet<String> = board
        .zones
        .iter()
        .filter(|z| !z.keepout && !z.net.is_empty())
        .map(|z| z.net.clone())
        .collect();
    for net in &board.nets {
        let pads: Vec<&seda_routing_core::Pad> = board
            .pads
            .iter()
            .filter(|p| p.net == net.name)
            .collect();
        if pads.len() < 2 {
            continue;
        }
        let has_zone = zone_nets.contains(&net.name);
        // Saved zone fill islands for this net (one polygon per island/layer).
        let net_fills: Vec<(usize, &[Point2])> = board
            .zones
            .iter()
            .filter(|z| !z.keepout && z.net == net.name)
            .flat_map(|z| {
                z.filled.iter().filter(|f| f.polygon.len() >= 3).map(move |f| {
                    (f.layer, f.polygon.as_slice())
                })
            })
            .collect();
        if has_zone && zones_connect && net_fills.is_empty() {
            // No saved fill geometry (never refilled / outline-only board):
            // preserve the legacy assumption that the pour connects the net.
            results.push(NetConnectivity {
                net: net.name.clone(),
                pads: pads.len(),
                connected: true,
                zone: true,
                detail: "connected through copper zone (refill required)".into(),
            });
            continue;
        }
        let zone_mode = has_zone && zones_connect && !net_fills.is_empty();
        let tracks: Vec<&Track> = board.tracks.iter().filter(|t| t.net == net.name).collect();
        let vias: Vec<&Via> = board.vias.iter().filter(|v| v.net == net.name).collect();
        let p_count = pads.len();
        let t_count = tracks.len();
        let v_count = vias.len();
        let z_count = if zone_mode { net_fills.len() } else { 0 };
        let mut dsu = Dsu::new(p_count + t_count + v_count + z_count);
        let tol = 1e-4;
        let pad_polys: Vec<Vec<Point2>> = pads.iter().map(|p| p.geometry.polygon()).collect();

        // track-track and track-pad and track-via
        for ti in 0..t_count {
            let t = tracks[ti];
            let t_node = p_count + ti;
            let t_bb = polyline_bbox(&t.points);
            for tj in (ti + 1)..t_count {
                let u = tracks[tj];
                if t.layer != u.layer {
                    continue;
                }
                let u_bb = polyline_bbox(&u.points);
                if !bbox_overlap(t_bb, u_bb) {
                    continue;
                }
                let mut touches = false;
                'seg: for (a, b) in t.segments() {
                    for (c, d) in u.segments() {
                        if seg_seg_distance(a, b, c, d) <= (t.width + u.width) * 0.5 + tol {
                            touches = true;
                            break 'seg;
                        }
                    }
                }
                if touches {
                    dsu.union(t_node, p_count + tj);
                }
            }
            for (pi, pad) in pads.iter().enumerate() {
                if !pad.layers.contains(&t.layer) {
                    continue;
                }
                let poly = &pad_polys[pi];
                if !bbox_overlap(polygon_bbox(poly), t_bb) {
                    continue;
                }
                let touches = t
                    .segments()
                    .iter()
                    .any(|(a, b)| segment_to_polygon_distance(*a, *b, poly) <= t.width * 0.5 + tol);
                if touches {
                    dsu.union(t_node, pi);
                }
            }
            for (vi, via) in vias.iter().enumerate() {
                if !via.layers.contains(&t.layer) {
                    continue;
                }
                let c = Point2::new(via.x, via.y);
                let touches = t
                    .segments()
                    .iter()
                    .any(|(a, b)| point_seg_distance(c, *a, *b) <= (via.diameter + t.width) * 0.5 + tol);
                if touches {
                    dsu.union(t_node, p_count + t_count + vi);
                }
            }
        }
        // via-pad and via-via
        for (vi, via) in vias.iter().enumerate() {
            let v_node = p_count + t_count + vi;
            let c = Point2::new(via.x, via.y);
            for (pi, pad) in pads.iter().enumerate() {
                if !pad.layers.iter().any(|l| via.layers.contains(l)) {
                    continue;
                }
                if pad.geometry.distance_point(c) <= via.diameter * 0.5 + tol {
                    dsu.union(v_node, pi);
                }
            }
            for (vj, other) in vias.iter().enumerate().skip(vi + 1) {
                let shared = via.layers.iter().any(|l| other.layers.contains(l));
                if !shared {
                    continue;
                }
                if dist(c, Point2::new(other.x, other.y)) <= (via.diameter + other.diameter) * 0.5 + tol {
                    dsu.union(v_node, p_count + t_count + vj);
                }
            }
        }
        // Zone fill islands as copper nodes: islands connect pads/tracks/vias
        // and each other on the same layer, so split planes and unfilled
        // islands are detected instead of trusting the zone outline.
        if zone_mode {
            let fill_base = p_count + t_count + v_count;
            for (zi, fill) in net_fills.iter().enumerate() {
                let layer = fill.0;
                let poly: &[Point2] = fill.1;
                let z_node = fill_base + zi;
                for (pi, pad) in pads.iter().enumerate() {
                    if !pad.layers.contains(&layer) {
                        continue;
                    }
                    if polygons_conflict(&pad_polys[pi], poly, tol) {
                        dsu.union(z_node, pi);
                    }
                }
                for (ti, t) in tracks.iter().enumerate() {
                    if t.layer != layer {
                        continue;
                    }
                    if t.segments()
                        .iter()
                        .any(|(a, b)| segment_to_polygon_distance(*a, *b, poly) <= t.width * 0.5 + tol)
                    {
                        dsu.union(z_node, p_count + ti);
                    }
                }
                for (vi, via) in vias.iter().enumerate() {
                    if !via.layers.contains(&layer) {
                        continue;
                    }
                    let c = Point2::new(via.x, via.y);
                    if point_to_polygon_distance(c, poly) <= via.diameter * 0.5 + tol {
                        dsu.union(z_node, p_count + t_count + vi);
                    }
                }
                for (zj, other) in net_fills.iter().enumerate().skip(zi + 1) {
                    if other.0 == layer && polygons_conflict(poly, other.1, tol) {
                        dsu.union(z_node, fill_base + zj);
                    }
                }
            }
        }
        let root = dsu.find(0);
        let connected = (1..p_count).all(|i| dsu.find(i) == root);
        results.push(NetConnectivity {
            net: net.name.clone(),
            pads: p_count,
            connected,
            zone: zone_mode,
            detail: if connected {
                if zone_mode {
                    format!(
                        "{p_count} pads connected (including {} zone fill island(s))",
                        net_fills.len()
                    )
                } else {
                    format!("{p_count} pads connected")
                }
            } else {
                format!(
                    "{} pad group(s) disconnected among {p_count} pads{}",
                    (0..p_count).map(|i| dsu.find(i)).collect::<BTreeSet<_>>().len(),
                    if zone_mode {
                        " (zone fill islands checked)"
                    } else {
                        ""
                    }
                )
            },
        });
    }
    results
}

fn polyline_bbox(points: &[Point2]) -> [f64; 4] {
    let mut bb = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    for p in points {
        bb[0] = bb[0].min(p.x);
        bb[1] = bb[1].min(p.y);
        bb[2] = bb[2].max(p.x);
        bb[3] = bb[3].max(p.y);
    }
    bb
}

// ---------------------------------------------------------------------------
// Clearance / width audit of planned copper
// ---------------------------------------------------------------------------

/// Check the planned tracks/vias against the board (before the plan is
/// written) and against each other. The board may already contain existing
/// copper; existing copper is an obstacle, never reported as a violation.
pub fn check_planned_clearance(
    board: &Board,
    plan: &RoutePlan,
    rules: &RouteRules,
) -> Vec<String> {
    let mut issues: Vec<String> = Vec::new();
    let tol = 1e-4;
    let edge_clear = board.rules.copper_edge_clearance;
    let hole_clear = board.rules.hole_clearance;
    let has_outline = !board.outline.is_empty();
    let fmt = |p: Point2| format!("({:.2},{:.2})", p.x, p.y);
    // Existing board copper of nets present in the plan is replaced on apply,
    // so it is not an obstacle for other planned nets (same semantics as
    // merge_plan_copper and the apply script).
    let planned_nets: BTreeSet<&str> = if !plan.replaced_nets.is_empty() {
        plan.replaced_nets.iter().map(|n| n.as_str()).collect()
    } else {
        plan.tracks
            .iter()
            .map(|t| t.net.as_str())
            .chain(plan.vias.iter().map(|v| v.net.as_str()))
            .collect()
    };

    // Width rule checks. When neck-down is enabled the accepted floor is
    // min(netclass width, max(neck_down_width, board minimum track width)).
    for t in &plan.tracks {
        let rule = rules.rule(&t.net);
        let min_allowed = if t.pad_entry {
            // Short pad-exit/entry stub from fine-pitch neck-down: must at
            // least respect the board minimum track width; clearance is still
            // checked segment by segment below.
            board.rules.min_track_width.min(rule.width_mm)
        } else {
            match rules.neck_down_width_mm {
                Some(nw) => rule.width_mm.min(nw.max(board.rules.min_track_width)),
                None => rule.width_mm,
            }
        };
        if t.width + 1e-6 < min_allowed {
            issues.push(format!(
                "width: net {} track on layer {} is {:.3} mm < allowed {:.3} mm",
                t.net, board.copper_layers[t.layer].name, t.width, min_allowed
            ));
        }
    }
    for v in &plan.vias {
        let rule = rules.rule(&v.net);
        // Microvias are laser-drilled adjacent-layer vias: validated by
        // positive geometry + annular ring (below), not by through-via netclass
        // minimum diameter/drill.
        if v.kind != ViaKind::Micro
            && (v.diameter + 1e-6 < rule.via_diameter_mm
                || v.drill + 1e-6 < rule.via_drill_mm)
        {
            issues.push(format!(
                "via size: net {} via {:.3}/{:.3} mm < rule {:.3}/{:.3} mm at {}",
                v.net, v.diameter, v.drill, rule.via_diameter_mm, rule.via_drill_mm,
                fmt(Point2::new(v.x, v.y))
            ));
        }
        if v.kind == ViaKind::Micro && (v.layers.len() != 2 || v.diameter <= 0.0 || v.drill <= 0.0) {
            issues.push(format!(
                "via size: net {} microvia at {} must have positive size and exactly two adjacent layers",
                v.net,
                fmt(Point2::new(v.x, v.y))
            ));
        }
    }

    // Planned track segments.
    for (ti, t) in plan.tracks.iter().enumerate() {
        let rule = rules.rule(&t.net);
        let clr = rule.clearance_mm;
        let hw = t.width * 0.5;
        let layer_name = &board.copper_layers[t.layer].name;
        for (a, b) in t.segments() {
            if has_outline {
                let d = segment_to_outline_distance(a, b, &board.outline);
                if d + tol < edge_clear + hw {
                    issues.push(format!(
                        "edge: net {} track on {} at {}..{} is {:.3} mm from outline (need {:.3})",
                        t.net, layer_name, fmt(a), fmt(b), d, edge_clear + hw
                    ));
                }
            }
            // Foreign board pads. Required clearance is the larger of the two
            // connected nets' netclass clearances.
            for pad in &board.pads {
                if pad.net == t.net || !pad.layers.contains(&t.layer) {
                    continue;
                }
                let pad_clr = if pad.net.is_empty() {
                    clr
                } else {
                    rules.clearance_between(&t.net, &pad.net)
                };
                if pad.geometry.distance_segment(a, b) + tol < pad_clr + hw {
                    issues.push(format!(
                        "clearance: net {} track on {} at {}..{} vs pad {} (net {}) needs {:.3} mm",
                        t.net, layer_name, fmt(a), fmt(b), pad.id, pad.net, pad_clr + hw
                    ));
                }
            }
            // Drilled holes (NPTH/PTH) keep hole clearance to foreign track copper.
            for pad in &board.pads {
                if pad.drill_mm <= 0.0 || pad.net == t.net {
                    continue;
                }
                let pc = Point2::new(pad.x, pad.y);
                if point_seg_distance(pc, a, b) + tol < pad.drill_mm * 0.5 + hole_clear + hw {
                    issues.push(format!(
                        "hole: net {} track on {} at {}..{} is too close to drilled hole of pad {} (need {:.3} mm from hole edge)",
                        t.net, layer_name, fmt(a), fmt(b), pad.id, hole_clear
                    ));
                }
            }
            // Foreign existing tracks/vias.
            for other in &board.tracks {
                if other.net == t.net
                    || other.layer != t.layer
                    || planned_nets.contains(other.net.as_str())
                {
                    continue;
                }
                let clr_eff = rules.clearance_between(&t.net, &other.net);
                if !bbox_overlap(polyline_bbox(&other.points), [a.x.min(b.x), a.y.min(b.y), a.x.max(b.x), a.y.max(b.y)]) {
                    // inflated bbox check is only an optimization hint
                }
                for (c, d) in other.segments() {
                    if seg_seg_distance(a, b, c, d) + tol < clr_eff + hw + other.width * 0.5 {
                        issues.push(format!(
                            "clearance: net {} track on {} at {}..{} vs existing {} track needs {:.3} mm",
                            t.net, layer_name, fmt(a), fmt(b), other.net, clr_eff + hw + other.width * 0.5
                        ));
                        break;
                    }
                }
            }
            for via in &board.vias {
                if via.net == t.net
                    || !via.layers.contains(&t.layer)
                    || planned_nets.contains(via.net.as_str())
                {
                    continue;
                }
                let clr_eff = rules.clearance_between(&t.net, &via.net);
                let vc = Point2::new(via.x, via.y);
                if point_seg_distance(vc, a, b) + tol < clr_eff + hw + via.diameter * 0.5 {
                    issues.push(format!(
                        "clearance: net {} track on {} at {}..{} vs existing via of {} at {}",
                        t.net, layer_name, fmt(a), fmt(b), via.net, fmt(vc)
                    ));
                }
            }
            // Keepouts.
            for z in board.zones.iter().filter(|z| z.keepout && z.polygon.len() >= 3) {
                if !z.layers.is_empty() && !z.layers.contains(&t.layer) {
                    continue;
                }
                if segment_to_polygon_distance(a, b, &z.polygon) + tol < hw {
                    issues.push(format!(
                        "keepout: net {} track on {} at {}..{} enters keepout zone",
                        t.net, layer_name, fmt(a), fmt(b)
                    ));
                }
            }
            // Other planned segments of different nets.
            for (tj, other) in plan.tracks.iter().enumerate() {
                if tj == ti || other.net == t.net || other.layer != t.layer {
                    continue;
                }
                let clr_eff = rules.clearance_between(&t.net, &other.net);
                for (c, d) in other.segments() {
                    if seg_seg_distance(a, b, c, d) + tol < clr_eff + hw + other.width * 0.5 {
                        issues.push(format!(
                            "clearance: planned net {} conflicts with planned net {} on {} (need {:.3} mm)",
                            t.net, other.net, layer_name, clr_eff + hw + other.width * 0.5
                        ));
                        break;
                    }
                }
            }
            for via in &plan.vias {
                if via.net == t.net || !via.layers.contains(&t.layer) {
                    continue;
                }
                let clr_eff = rules.clearance_between(&t.net, &via.net);
                let vc = Point2::new(via.x, via.y);
                if point_seg_distance(vc, a, b) + tol < clr_eff + hw + via.diameter * 0.5 {
                    issues.push(format!(
                        "clearance: planned net {} track conflicts with planned via of {} at {}",
                        t.net, via.net, fmt(vc)
                    ));
                }
            }
        }
    }

    // Planned vias.
    for (vi, via) in plan.vias.iter().enumerate() {
        let rule = rules.rule(&via.net);
        let clr = rule.clearance_mm;
        let vr = via.diameter * 0.5;
        let vc = Point2::new(via.x, via.y);
        // Layer span must be a non-empty, duplicate-free contiguous run of
        // copper stack indices (through, blind, buried or microvia span).
        let mut span = via.layers.clone();
        span.sort_unstable();
        span.dedup();
        let span_valid = !via.layers.is_empty()
            && span.len() == via.layers.len()
            && span.windows(2).all(|w| w[1] == w[0] + 1)
            && span
                .iter()
                .all(|l| board.copper_layers.iter().any(|c| c.stack_index == *l));
        if !span_valid {
            issues.push(format!(
                "via_span: net {} via at {} has invalid or non-contiguous layer span {:?}",
                via.net, fmt(vc), via.layers
            ));
        }
        let annular = (via.diameter - via.drill) * 0.5;
        if via.diameter <= via.drill || annular + 1e-6 < board.rules.min_annular_ring {
            issues.push(format!(
                "annular: net {} via at {} annular ring {:.3} mm < minimum {:.3} mm (diameter {:.3}, drill {:.3})",
                via.net,
                fmt(vc),
                annular,
                board.rules.min_annular_ring,
                via.diameter,
                via.drill
            ));
        }
        if has_outline {
            let d = distance_to_outline(vc, &board.outline);
            if d + tol < edge_clear + vr {
                issues.push(format!(
                    "edge: net {} via at {} is {:.3} mm from outline (need {:.3})",
                    via.net, fmt(vc), d, edge_clear + vr
                ));
            }
        }
        for pad in &board.pads {
            let clr_eff = if pad.net.is_empty() {
                clr
            } else {
                rules.clearance_between(&via.net, &pad.net)
            };
            let pad_on_via_layer = pad.layers.iter().any(|l| via.layers.contains(l));
            if pad.net != via.net
                && pad_on_via_layer
                && pad.geometry.distance_point(vc) + tol < clr_eff + vr
            {
                issues.push(format!(
                    "clearance: net {} via at {} vs pad {} (net {}) needs {:.3} mm",
                    via.net, fmt(vc), pad.id, pad.net, clr_eff + vr
                ));
            }
            if pad.drill_mm > 0.0
                && dist(vc, Point2::new(pad.x, pad.y)) + tol
                    < via.drill * 0.5 + pad.drill_mm * 0.5 + hole_clear
            {
                issues.push(format!(
                    "hole: net {} via at {} too close to drilled pad {}",
                    via.net, fmt(vc), pad.id
                ));
            }
        }
        for track in &board.tracks {
            if track.net == via.net || planned_nets.contains(track.net.as_str()) {
                continue;
            }
            let clr_eff = rules.clearance_between(&via.net, &track.net);
            let shared = via.layers.contains(&track.layer);
            if shared {
                for (a, b) in track.segments() {
                    if point_seg_distance(vc, a, b) + tol < clr_eff + vr + track.width * 0.5 {
                        issues.push(format!(
                            "clearance: net {} via at {} vs existing {} track needs {:.3} mm",
                            via.net, fmt(vc), track.net, clr_eff + vr + track.width * 0.5
                        ));
                        break;
                    }
                }
            }
        }
        for other in &board.vias {
            if other.net == via.net || planned_nets.contains(other.net.as_str()) {
                continue;
            }
            let clr_eff = rules.clearance_between(&via.net, &other.net);
            let oc = Point2::new(other.x, other.y);
            if dist(vc, oc) + tol < clr_eff + vr + other.diameter * 0.5 {
                issues.push(format!(
                    "clearance: net {} via at {} vs existing via of {} at {}",
                    via.net, fmt(vc), other.net, fmt(oc)
                ));
            }
            if dist(vc, oc) + tol < via.drill * 0.5 + other.drill * 0.5 + hole_clear {
                issues.push(format!(
                    "hole: net {} via at {} vs existing via of {} hole spacing",
                    via.net, fmt(vc), other.net
                ));
            }
        }
        for z in board.zones.iter().filter(|z| z.keepout && z.polygon.len() >= 3) {
            if point_to_polygon_distance(vc, &z.polygon) + tol < vr {
                issues.push(format!(
                    "keepout: net {} via at {} enters keepout zone",
                    via.net, fmt(vc)
                ));
            }
        }
        for (vj, other) in plan.vias.iter().enumerate() {
            if vj == vi {
                continue;
            }
            let oc = Point2::new(other.x, other.y);
            let shared = via.layers.iter().any(|l| other.layers.contains(l));
            let clr_eff = rules.clearance_between(&via.net, &other.net);
            if other.net != via.net
                && shared
                && dist(vc, oc) + tol < clr_eff + vr + other.diameter * 0.5
            {
                issues.push(format!(
                    "clearance: planned via of {} at {} conflicts with planned via of {} at {}",
                    via.net, fmt(vc), other.net, fmt(oc)
                ));
            }
            if dist(vc, oc) + tol < via.drill * 0.5 + other.drill * 0.5 + hole_clear {
                issues.push(format!(
                    "hole: planned via of {} at {} conflicts with planned via hole of {}",
                    via.net, fmt(vc), other.net
                ));
            }
        }
    }

    // Deduplicate while preserving order, cap the list for readability.
    let mut seen = BTreeSet::new();
    issues.retain(|i| seen.insert(i.clone()));
    if issues.len() > 60 {
        let extra = issues.len() - 60;
        issues.truncate(60);
        issues.push(format!("... {extra} more clearance finding(s) truncated"));
    }
    issues
}

pub fn check_fixed_invariant(
    board: &Board,
    placement: Option<&PlacementPlan>,
    fixed_refs: &[String],
) -> Vec<String> {
    let mut issues = Vec::new();
    let mut fixed: BTreeSet<String> = fixed_refs.iter().cloned().collect();
    for fp in &board.footprints {
        if fp.locked {
            fixed.insert(fp.reference.clone());
        }
    }
    if let Some(plan) = placement {
        for reference in &plan.fixed {
            fixed.insert(reference.clone());
        }
        for reference in &fixed {
            if plan.moves.iter().any(|m| &m.reference == reference) {
                issues.push(format!(
                    "fixed footprint {reference} appears in placement moves"
                ));
            }
        }
        for mv in &plan.moves {
            if !board.footprints.iter().any(|f| f.reference == mv.reference) {
                issues.push(format!("placement move targets unknown footprint {}", mv.reference));
            }
        }
    }
    issues
}

/// Run the full in-engine validation bundle.
pub fn validate_plan(
    base_board: &Board,
    rules: &RouteRules,
    placement: Option<&PlacementPlan>,
    route_plan: Option<&RoutePlan>,
    fixed_refs: &[String],
) -> ValidationReport {
    let mut checks: Vec<ValidationCheck> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();

    // Outline.
    let outline_ok = !base_board.outline.is_empty() && base_board.outline_closed;
    checks.push(ValidationCheck {
        name: "outline".into(),
        ok: outline_ok,
        detail: if outline_ok {
            format!(
                "{} closed outline loop(s), board area {:.1} mm^2",
                base_board.outline.len(),
                seda_routing_core::polygon_area(&base_board.outline[0])
            )
        } else if base_board.outline.is_empty() {
            "no Edge.Cuts outline".into()
        } else {
            "Edge.Cuts outline is not closed".into()
        },
        items: vec![],
    });

    // Fixed footprint invariant.
    let fixed_issues = check_fixed_invariant(base_board, placement, fixed_refs);
    let fixed_count = base_board
        .footprints
        .iter()
        .filter(|f| {
            let in_plan = placement
                .map(|p| p.fixed.iter().any(|r| r == &f.reference))
                .unwrap_or(false);
            f.locked || in_plan || fixed_refs.iter().any(|r| r == &f.reference)
        })
        .count();
    checks.push(ValidationCheck {
        name: "fixed_footprints".into(),
        ok: fixed_issues.is_empty(),
        detail: format!("{fixed_count} fixed footprint(s) respected"),
        items: fixed_issues,
    });

    // Effective board.
    let mut effective = match placement {
        Some(p) => apply_placement_in_memory(base_board, p),
        None => base_board.clone(),
    };
    let planned_issues = match route_plan {
        Some(plan) => {
            let issues = check_planned_clearance(&effective, plan, rules);
            effective = merge_plan_copper(&effective, plan);
            issues
        }
        None => vec![],
    };
    let copper_count = route_plan
        .map(|p| p.tracks.len() + p.vias.len())
        .unwrap_or(0);
    checks.push(ValidationCheck {
        name: "clearance_and_width".into(),
        ok: planned_issues.is_empty(),
        detail: if route_plan.is_some() {
            format!("{copper_count} planned track(s)/via(s) checked against board and each other")
        } else {
            "no routing plan supplied; clearance self-check skipped".into()
        },
        items: planned_issues,
    });

    // Via-in-pad: open via drill holes inside SMD pads wick solder during
    // reflow. Checked on the final copper set (existing + planned vias).
    {
        let mut via_in_pad_items: Vec<String> = Vec::new();
        let via_count = effective.vias.len();
        if !rules.allow_via_in_pad {
            for via in &effective.vias {
                let vc = Point2::new(via.x, via.y);
                let hr = via.drill * 0.5;
                for pad in &effective.pads {
                    if !pad.smd || pad.drill_mm > 0.0 {
                        continue;
                    }
                    if !pad.layers.iter().any(|l| via.layers.contains(l)) {
                        continue;
                    }
                    if pad.geometry.distance_point(vc) + 1e-6 < hr {
                        via_in_pad_items.push(format!(
                            "via_in_pad: via of net {} at ({:.3}, {:.3}) drill {:.3} overlaps SMD pad {} (net {})",
                            via.net, via.x, via.y, via.drill, pad.id, pad.net
                        ));
                    }
                }
            }
        }
        let ok = via_in_pad_items.is_empty();
        checks.push(ValidationCheck {
            name: "via_in_pad".into(),
            ok,
            detail: if rules.allow_via_in_pad {
                format!("{via_count} via(s) checked; via-in-pad allowed by rules")
            } else if ok {
                format!("{via_count} via(s) clear of SMD pad copper")
            } else {
                format!(
                    "{} via hole(s) overlap SMD pad copper (solder wicking risk)",
                    via_in_pad_items.len()
                )
            },
            items: via_in_pad_items,
        });
    }

    // Connectivity.
    let connectivity = check_connectivity(&effective, true);
    let disconnected: Vec<String> = connectivity
        .iter()
        .filter(|c| !c.connected)
        .map(|c| format!("{}: {} pad(s), {}", c.net, c.pads, c.detail))
        .collect();
    let multi = connectivity.iter().filter(|c| c.pads >= 2).count();
    checks.push(ValidationCheck {
        name: "connectivity".into(),
        ok: disconnected.is_empty(),
        detail: format!(
            "{} of {} multi-pad net(s) connected by tracks/vias (zone nets counted via pour)",
            multi - disconnected.len(),
            multi
        ),
        items: disconnected,
    });

    // Electrical checks: impedance, power width, via limits, protected neck-down.
    if let Some(plan) = route_plan {
        // Impedance-controlled nets: layer must match the target layer and the
        // actual track width (single-ended) or pair width/gap (differential
        // approximate model) must meet the target tolerance.
        let mut imp_items: Vec<String> = Vec::new();
        let mut imp_nets = 0usize;
        let mut imp_diff_nets = 0usize;
        let mut imp_tracks = 0usize;
        let mut synth_warned: BTreeSet<usize> = BTreeSet::new();
        let mut diff_warned: BTreeSet<String> = BTreeSet::new();
        let mut width_pair_reported: BTreeSet<String> = BTreeSet::new();
        for (net, rule) in &rules.nets {
            let Some(imp) = &rule.impedance else {
                continue;
            };
            let target_layer = base_board
                .layer_index(&imp.layer)
                .unwrap_or(imp.layer_index);
            let mut bad_layers: BTreeSet<usize> = BTreeSet::new();
            let mut reported_widths: BTreeSet<(usize, i64)> = BTreeSet::new();
            for t in effective.tracks.iter().filter(|t| &t.net == net) {
                if t.layer != target_layer {
                    if bad_layers.insert(t.layer) {
                        let lname = base_board
                            .copper_layers
                            .get(t.layer)
                            .map(|l| l.name.clone())
                            .unwrap_or_else(|| format!("layer {}", t.layer));
                        imp_items.push(format!(
                            "net {}: track on {} but impedance target layer is {}",
                            net, lname, imp.layer
                        ));
                    }
                    continue;
                }
                imp_tracks += 1;
                if imp.differential {
                    continue;
                }
                let Some((z0, synthesized)) = track_impedance_ohm_with(
                    base_board,
                    t.layer,
                    t.width,
                    imp.dielectric_height_mm,
                    imp.dielectric_er,
                    imp.copper_thickness_mm,
                ) else {
                    imp_items.push(format!(
                        "net {}: cannot estimate impedance for layer {}",
                        net, t.layer
                    ));
                    continue;
                };
                if synthesized && synth_warned.insert(t.layer) {
                    warnings.push(format!(
                        "impedance net {}: stackup dielectric missing for {}; impedance estimated with assumed stackup values",
                        net, imp.layer
                    ));
                }
                let err_pct = (z0 - imp.target_ohm).abs() / imp.target_ohm.abs().max(1e-9) * 100.0;
                if err_pct > imp.tolerance_pct + 1e-6 {
                    let key = (t.layer, (t.width * 1000.0).round() as i64);
                    if reported_widths.insert(key) {
                        imp_items.push(format!(
                            "net {}: width {:.3} mm on {} gives Z0 {:.1} ohm vs target {:.1} ohm +/-{:.1}% ({:.1}% error)",
                            net, t.width, imp.layer, z0, imp.target_ohm, imp.tolerance_pct, err_pct
                        ));
                    }
                }
            }
            if imp.differential {
                if let Some(pair) = rules
                    .diff_pairs
                    .iter()
                    .find(|p| p.p_net == *net || p.n_net == *net)
                {
                    imp_diff_nets += 1;
                    let partner = if pair.p_net == *net {
                        &pair.n_net
                    } else {
                        &pair.p_net
                    };
                    let partner_width = rules.rule(partner).width_mm;
                    if (rule.width_mm - partner_width).abs() > 1e-6
                        && width_pair_reported.insert(pair.name.clone())
                    {
                        imp_items.push(format!(
                            "net {}: diff pair {} trace widths differ ({:.3} mm vs {:.3} mm on {})",
                            net, pair.name, rule.width_mm, partner_width, partner
                        ));
                    }
                    match differential_impedance_ohm_with(
                        base_board,
                        target_layer,
                        rule.width_mm,
                        pair.gap_mm,
                        imp.dielectric_height_mm,
                        imp.dielectric_er,
                        imp.copper_thickness_mm,
                    ) {
                        Some((zdiff, synthesized)) => {
                            if synthesized && synth_warned.insert(target_layer) {
                                warnings.push(format!(
                                    "impedance net {}: stackup dielectric missing for {}; differential impedance estimated with assumed stackup values",
                                    net, imp.layer
                                ));
                            }
                            let err_pct = (zdiff - imp.target_ohm).abs()
                                / imp.target_ohm.abs().max(1e-9)
                                * 100.0;
                            if err_pct > imp.tolerance_pct + 1e-6
                                && reported_widths.insert(
                                    (target_layer, (pair.gap_mm * 1000.0).round() as i64),
                                )
                            {
                                imp_items.push(format!(
                                    "net {} (diff pair {}): width {:.3} mm gap {:.3} mm on {} gives Zdiff {:.1} ohm vs target {:.1} ohm +/-{:.1}% ({:.1}% error, approximate model)",
                                    net,
                                    pair.name,
                                    rule.width_mm,
                                    pair.gap_mm,
                                    imp.layer,
                                    zdiff,
                                    imp.target_ohm,
                                    imp.tolerance_pct,
                                    err_pct
                                ));
                            }
                        }
                        None => imp_items.push(format!(
                            "net {}: cannot estimate differential impedance for layer {}",
                            net, target_layer
                        )),
                    }
                } else if diff_warned.insert(net.clone()) {
                    warnings.push(format!(
                        "impedance net {}: differential target {} ohm on {} has no diff_pairs entry; differential impedance not validated",
                        net, imp.target_ohm, imp.layer
                    ));
                }
            } else {
                imp_nets += 1;
            }
        }
        if imp_nets > 0 || imp_diff_nets > 0 || !diff_warned.is_empty() {
            checks.push(ValidationCheck {
                name: "impedance".into(),
                ok: imp_items.is_empty(),
                detail: format!(
                    "{} single-ended + {} differential impedance net(s), {} track(s) checked against target ohm tolerance",
                    imp_nets, imp_diff_nets, imp_tracks
                ),
                items: imp_items,
            });
        }

        // Power nets: planned/existing copper width must not fall below IPC-2221.
        let mut power_items: Vec<String> = Vec::new();
        let mut power_nets = 0usize;
        for (net, rule) in &rules.nets {
            let Some(req_w) = rule.power_width_mm else {
                continue;
            };
            power_nets += 1;
            // Short pad-entry stubs are excluded from the IPC width requirement
            // (per-pin neck-down); the trunk routing must still meet it.
            let mut min_w = f64::INFINITY;
            let mut min_trunk_w = f64::INFINITY;
            for t in effective.tracks.iter().filter(|t| &t.net == net) {
                min_w = min_w.min(t.width);
                if !t.pad_entry {
                    min_trunk_w = min_trunk_w.min(t.width);
                }
            }
            let checked_w = if min_trunk_w.is_finite() { min_trunk_w } else { min_w };
            if checked_w.is_finite() && checked_w + 1e-6 < req_w {
                power_items.push(format!(
                    "net {}: narrowest track {:.3} mm < IPC-2221 required {:.3} mm",
                    net, checked_w, req_w
                ));
            }
        }
        if power_nets > 0 {
            checks.push(ValidationCheck {
                name: "power_width".into(),
                ok: power_items.is_empty(),
                detail: format!(
                    "{} power net(s) checked against IPC-2221 required widths",
                    power_nets
                ),
                items: power_items,
            });
        }

        // Optional per-net via / layer-transition limits (Phase 1 counts vias).
        let via_limited = rules
            .nets
            .values()
            .any(|r| r.max_vias.is_some() || r.max_layer_transitions.is_some());
        if via_limited {
            let mut via_items: Vec<String> = Vec::new();
            for (net, rule) in &rules.nets {
                if rule.max_vias.is_none() && rule.max_layer_transitions.is_none() {
                    continue;
                }
                let count = effective.vias.iter().filter(|v| &v.net == net).count();
                if let Some(max) = rule.max_vias {
                    if count > max {
                        via_items.push(format!(
                            "net {}: {} via(s) > max_vias {}",
                            net, count, max
                        ));
                    }
                }
                if let Some(max) = rule.max_layer_transitions {
                    if count > max {
                        via_items.push(format!(
                            "net {}: {} layer transition(s) > max_layer_transitions {} (counted as through vias)",
                            net, count, max
                        ));
                    }
                }
            }
            checks.push(ValidationCheck {
                name: "via_limits".into(),
                ok: via_items.is_empty(),
                detail: format!(
                    "{} net(s) checked for max_vias/max_layer_transitions",
                    rules
                        .nets
                        .values()
                        .filter(|r| r.max_vias.is_some() || r.max_layer_transitions.is_some())
                        .count()
                ),
                items: via_items,
            });
        }

        // Neck-down report: informational for generic nets, but a failure when a
        // protected (impedance / power / diff-pair) net is thinned below its width.
        if let Some(nw) = rules.neck_down_width_mm {
            let mut narrow: std::collections::BTreeMap<String, f64> = Default::default();
            for t in &plan.tracks {
                // Pad-entry stubs are intentional per-pin neck-down; report them
                // separately via plan warnings, not as protected-net violations.
                if t.pad_entry {
                    continue;
                }
                let rule = rules.rule(&t.net);
                if t.width + 1e-6 < rule.width_mm {
                    let e = narrow.entry(t.net.clone()).or_insert(t.width);
                    if t.width < *e {
                        *e = t.width;
                    }
                }
            }
            let mut protected_violations: Vec<String> = Vec::new();
            let items: Vec<String> = narrow
                .iter()
                .map(|(net, w)| {
                    let rule = rules.rule(net);
                    if rules.is_neck_down_protected(net) {
                        let msg = format!(
                            "protected net {}: narrowest track {:.3} mm < required {:.3} mm",
                            net, w, rule.width_mm
                        );
                        protected_violations.push(msg.clone());
                        msg
                    } else {
                        format!(
                            "net {}: narrowest track {:.3} mm (netclass {:.3} mm)",
                            net, w, rule.width_mm
                        )
                    }
                })
                .collect();
            checks.push(ValidationCheck {
                name: "neck_down".into(),
                ok: protected_violations.is_empty(),
                detail: if protected_violations.is_empty() {
                    format!(
                        "neck-down floor {:.3} mm: {} net(s) use tracks thinner than netclass width",
                        nw,
                        narrow.len()
                    )
                } else {
                    format!(
                        "neck-down floor {:.3} mm: {} protected net(s) thinned below required width ({} total net(s) necked down)",
                        nw,
                        protected_violations.len(),
                        narrow.len()
                    )
                },
                items,
            });
        }
    }

    // Unrouted list from the plan.
    if let Some(plan) = route_plan {
        let items: Vec<String> = plan
            .unrouted
            .iter()
            .map(|u| format!("{}: {}", u.net, u.reason))
            .collect();
        checks.push(ValidationCheck {
            name: "route_plan_unrouted".into(),
            ok: items.is_empty(),
            detail: format!(
                "{} net(s) routed, {} unrouted",
                plan.stats.nets_routed,
                plan.unrouted.len()
            ),
            items,
        });
        if !plan.warnings.is_empty() {
            warnings.extend(plan.warnings.iter().cloned());
        }

        // Length verification groups (min/max/skew against planned lengths).
        if !rules.length_groups.is_empty() {
            let mut len_items: Vec<String> = Vec::new();
            for group in &rules.length_groups {
                let mut lengths: Vec<(String, f64)> = Vec::new();
                for net in &group.nets {
                    match plan.stats.net_lengths_mm.get(net) {
                        Some(len) => lengths.push((net.clone(), *len)),
                        None => len_items.push(format!(
                            "group {}: net {} has no planned length (unrouted or excluded)",
                            group.name, net
                        )),
                    }
                }
                for (net, len) in &lengths {
                    if let Some(max) = group.max_length_mm {
                        if *len > max + 1e-6 {
                            len_items.push(format!(
                                "group {}: net {} length {:.2} mm > max {:.2} mm",
                                group.name, net, len, max
                            ));
                        }
                    }
                    if let Some(min) = group.min_length_mm {
                        if *len + 1e-6 < min {
                            len_items.push(format!(
                                "group {}: net {} length {:.2} mm < min {:.2} mm",
                                group.name, net, len, min
                            ));
                        }
                    }
                }
                if let Some(skew) = group.max_skew_mm {
                    if lengths.len() >= 2 {
                        let mn = lengths
                            .iter()
                            .map(|(_, l)| *l)
                            .fold(f64::INFINITY, f64::min);
                        let mx = lengths
                            .iter()
                            .map(|(_, l)| *l)
                            .fold(f64::NEG_INFINITY, f64::max);
                        if mx - mn > skew + 1e-6 {
                            len_items.push(format!(
                                "group {}: skew {:.2} mm > max {:.2} mm (min {:.2}, max {:.2})",
                                group.name,
                                mx - mn,
                                skew,
                                mn,
                                mx
                            ));
                        }
                    }
                }
            }
            checks.push(ValidationCheck {
                name: "length_groups".into(),
                ok: len_items.is_empty(),
                detail: format!(
                    "{} length group(s) checked against planned net lengths",
                    rules.length_groups.len()
                ),
                items: len_items,
            });
        }

        // Delay-aware skew groups (stackup-dependent ps; includes through-via delay).
        let delay_groups = rules
            .length_groups
            .iter()
            .filter(|g| g.max_skew_ps.is_some())
            .count();
        if delay_groups > 0 {
            let mut delay_items: Vec<String> = Vec::new();
            let mut synth_layers: BTreeSet<usize> = BTreeSet::new();
            let (via_ps, via_synth) = via_delay_ps(base_board);
            let mut via_synth_warned = false;
            for group in &rules.length_groups {
                let Some(max_skew_ps) = group.max_skew_ps else {
                    continue;
                };
                let mut delays: Vec<(String, f64)> = Vec::new();
                for net in &group.nets {
                    let tracks: Vec<&Track> = effective
                        .tracks
                        .iter()
                        .filter(|t| &t.net == net)
                        .collect();
                    if tracks.is_empty() {
                        delay_items.push(format!(
                            "group {}: net {} has no routed tracks for delay calculation",
                            group.name, net
                        ));
                        continue;
                    }
                    let mut delay = 0.0f64;
                    let mut ok = true;
                    for t in tracks {
                        let delay_res = match rules
                            .rule(net)
                            .impedance
                            .as_ref()
                            .filter(|imp| imp.layer_index == t.layer)
                        {
                            Some(imp) => track_delay_ps_per_mm_with(
                                base_board,
                                t.layer,
                                t.width,
                                imp.dielectric_height_mm,
                                imp.dielectric_er,
                                imp.copper_thickness_mm,
                            ),
                            None => track_delay_ps_per_mm(base_board, t.layer, t.width),
                        };
                        let Some((ps_per_mm, synth)) = delay_res else {
                            delay_items.push(format!(
                                "group {}: net {} cannot estimate delay on layer {}",
                                group.name, net, t.layer
                            ));
                            ok = false;
                            break;
                        };
                        if synth {
                            synth_layers.insert(t.layer);
                        }
                        let len: f64 = t
                            .segments()
                            .into_iter()
                            .map(|(a, b)| dist(a, b))
                            .sum();
                        delay += len * ps_per_mm;
                    }
                    if !ok {
                        continue;
                    }
                    let vias = effective.vias.iter().filter(|v| &v.net == net).count();
                    if vias > 0 {
                        delay += vias as f64 * via_ps;
                        if via_synth && !via_synth_warned {
                            via_synth_warned = true;
                            warnings.push(
                                "length_delays: stackup dielectric missing; via delay estimated with assumed Er 4.5"
                                    .into(),
                            );
                        }
                    }
                    delays.push((net.clone(), delay));
                }
                if delays.len() >= 2 {
                    let mn = delays
                        .iter()
                        .map(|(_, d)| *d)
                        .fold(f64::INFINITY, f64::min);
                    let mx = delays
                        .iter()
                        .map(|(_, d)| *d)
                        .fold(f64::NEG_INFINITY, f64::max);
                    if mx - mn > max_skew_ps + 1e-6 {
                        delay_items.push(format!(
                            "group {}: delay skew {:.1} ps > max {:.1} ps (min {:.1}, max {:.1} ps)",
                            group.name,
                            mx - mn,
                            max_skew_ps,
                            mn,
                            mx
                        ));
                    }
                }
            }
            if !synth_layers.is_empty() {
                let names: Vec<String> = synth_layers
                    .iter()
                    .map(|i| {
                        base_board
                            .copper_layers
                            .get(*i)
                            .map(|l| l.name.clone())
                            .unwrap_or_else(|| format!("layer {i}"))
                    })
                    .collect();
                warnings.push(format!(
                    "length_delays: stackup dielectric missing for {}; delay estimated with assumed Er values",
                    names.join(", ")
                ));
            }
            checks.push(ValidationCheck {
                name: "length_delays".into(),
                ok: delay_items.is_empty(),
                detail: format!(
                    "{} length group(s) checked with stackup-dependent delay (ps) including through-via delay",
                    delay_groups
                ),
                items: delay_items,
            });
        }

        // Differential pair symmetry/skew checks.
        if !rules.diff_pairs.is_empty() {
            let mut dp_items: Vec<String> = Vec::new();
            for pair in &rules.diff_pairs {
                let p_tracks: Vec<&Track> = effective
                    .tracks
                    .iter()
                    .filter(|t| t.net == pair.p_net)
                    .collect();
                let n_tracks: Vec<&Track> = effective
                    .tracks
                    .iter()
                    .filter(|t| t.net == pair.n_net)
                    .collect();
                let mut missing = false;
                if p_tracks.is_empty() {
                    dp_items.push(format!(
                        "pair {}: net {} has no routed tracks",
                        pair.name, pair.p_net
                    ));
                    missing = true;
                }
                if n_tracks.is_empty() {
                    dp_items.push(format!(
                        "pair {}: net {} has no routed tracks",
                        pair.name, pair.n_net
                    ));
                    missing = true;
                }
                if missing {
                    continue;
                }
                let p_layers: BTreeSet<usize> = p_tracks.iter().map(|t| t.layer).collect();
                let n_layers: BTreeSet<usize> = n_tracks.iter().map(|t| t.layer).collect();
                if p_layers != n_layers {
                    dp_items.push(format!(
                        "pair {}: layer sets differ ({}: {:?}, {}: {:?})",
                        pair.name, pair.p_net, p_layers, pair.n_net, n_layers
                    ));
                }
                let p_via_list: Vec<&Via> = effective
                    .vias
                    .iter()
                    .filter(|v| v.net == pair.p_net)
                    .collect();
                let n_via_list: Vec<&Via> = effective
                    .vias
                    .iter()
                    .filter(|v| v.net == pair.n_net)
                    .collect();
                let p_vias = p_via_list.len();
                let n_vias = n_via_list.len();
                if p_vias != n_vias {
                    dp_items.push(format!(
                        "pair {}: via count differs ({}: {}, {}: {})",
                        pair.name, pair.p_net, p_vias, pair.n_net, n_vias
                    ));
                } else if p_vias > 0 {
                    // Coupled via transitions: every P via should have a nearby N via.
                    let mut worst = 0.0f64;
                    for pv in &p_via_list {
                        let nearest = n_via_list
                            .iter()
                            .map(|nv| {
                                dist(
                                    Point2::new(pv.x, pv.y),
                                    Point2::new(nv.x, nv.y),
                                )
                            })
                            .fold(f64::INFINITY, f64::min);
                        if nearest.is_finite() {
                            worst = worst.max(nearest);
                        }
                    }
                    if worst > 2.0 + 1e-9 {
                        dp_items.push(format!(
                            "pair {}: partner via too far ({:.2} mm > 2.00 mm)",
                            pair.name, worst
                        ));
                    }
                }
                let p_width = rules.rule(&pair.p_net).width_mm;
                let n_width = rules.rule(&pair.n_net).width_mm;
                if (p_width - n_width).abs() > 1e-6 {
                    dp_items.push(format!(
                        "pair {}: trace widths differ ({}: {:.3} mm, {}: {:.3} mm)",
                        pair.name, pair.p_net, p_width, pair.n_net, n_width
                    ));
                }
                // Minimum P/N edge-to-edge gap between routed tracks.
                let mut min_gap = f64::INFINITY;
                for pt in &p_tracks {
                    for nt in &n_tracks {
                        if pt.layer != nt.layer {
                            continue;
                        }
                        let half_widths = (pt.width + nt.width) * 0.5;
                        for (pa, pb) in pt.segments() {
                            for (na, nb) in nt.segments() {
                                let edge_gap =
                                    seg_seg_distance(pa, pb, na, nb) - half_widths;
                                if edge_gap < min_gap {
                                    min_gap = edge_gap;
                                }
                            }
                        }
                    }
                }
                if min_gap.is_finite() && min_gap + 1e-6 < pair.gap_mm {
                    dp_items.push(format!(
                        "pair {}: minimum P/N edge gap {:.3} mm < required gap {:.3} mm",
                        pair.name, min_gap, pair.gap_mm
                    ));
                }
                if let Some(max_uncoupled) = pair.max_uncoupled_mm {
                    // Coupling band allows grid snapping of the follower spacing.
                    let coupling_band = pair.gap_mm + plan.grid_mm.max(0.0) + 1e-6;
                    let coupled_length = |own: &[&Track], partner: &[&Track]| -> (f64, f64) {
                        let mut total = 0.0f64;
                        let mut coupled = 0.0f64;
                        for ot in own {
                            for (oa, ob) in ot.segments() {
                                let olen = dist(oa, ob);
                                if olen < 1e-6 {
                                    continue;
                                }
                                total += olen;
                                let ou = Point2::new(
                                    (ob.x - oa.x) / olen,
                                    (ob.y - oa.y) / olen,
                                );
                                let mut overlap_sum = 0.0f64;
                                for pt in partner {
                                    if pt.layer != ot.layer {
                                        continue;
                                    }
                                    let half = (ot.width + pt.width) * 0.5;
                                    for (pa, pb) in pt.segments() {
                                        let plen = dist(pa, pb);
                                        if plen < 1e-6 {
                                            continue;
                                        }
                                        let cross = (ou.x * (pb.y - pa.y)
                                            - ou.y * (pb.x - pa.x))
                                            .abs()
                                            / plen;
                                        if cross > 0.087 {
                                            continue;
                                        }
                                        let t0 = (pa.x - oa.x) * ou.x
                                            + (pa.y - oa.y) * ou.y;
                                        let t1 = (pb.x - oa.x) * ou.x
                                            + (pb.y - oa.y) * ou.y;
                                        let (mn, mx) =
                                            if t0 <= t1 { (t0, t1) } else { (t1, t0) };
                                        let overlap =
                                            (olen.min(mx) - 0.0f64.max(mn)).max(0.0);
                                        if overlap < 1e-6 {
                                            continue;
                                        }
                                        let edge_gap =
                                            seg_seg_distance(oa, ob, pa, pb) - half;
                                        if edge_gap <= coupling_band {
                                            overlap_sum += overlap;
                                        }
                                    }
                                }
                                coupled += overlap_sum.min(olen);
                            }
                        }
                        (total, coupled)
                    };
                    let (p_total, p_coupled) = coupled_length(&p_tracks, &n_tracks);
                    let (n_total, n_coupled) = coupled_length(&n_tracks, &p_tracks);
                    let uncoupled_p = (p_total - p_coupled).max(0.0);
                    let uncoupled_n = (n_total - n_coupled).max(0.0);
                    if uncoupled_p.max(uncoupled_n) > max_uncoupled + 1e-6 {
                        dp_items.push(format!(
                            "pair {}: uncoupled length P {:.1} mm / N {:.1} mm > max {:.1} mm (coupling band edge gap <= {:.2} mm)",
                            pair.name,
                            uncoupled_p,
                            uncoupled_n,
                            max_uncoupled,
                            coupling_band
                        ));
                    }
                }
                if let Some(max_skew) = pair.max_skew_mm {
                    let track_len = |tracks: &[&Track]| -> f64 {
                        tracks
                            .iter()
                            .flat_map(|t| t.segments())
                            .map(|(a, b)| dist(a, b))
                            .sum()
                    };
                    let lp = track_len(&p_tracks);
                    let ln = track_len(&n_tracks);
                    let skew = (lp - ln).abs();
                    if skew > max_skew + 1e-6 {
                        dp_items.push(format!(
                            "pair {}: length skew {:.2} mm > max {:.2} mm ({} {:.2} mm, {} {:.2} mm)",
                            pair.name, skew, max_skew, pair.p_net, lp, pair.n_net, ln
                        ));
                    }
                }
            }
            checks.push(ValidationCheck {
                name: "diff_pairs".into(),
                ok: dp_items.is_empty(),
                detail: format!(
                    "{} diff pair(s) checked for routed tracks, layer/via symmetry, partner-via proximity, minimum gap and max skew",
                    rules.diff_pairs.len()
                ),
                items: dp_items,
            });
        }

        // Power integrity: conservative DC IR drop and via aggregate current capacity.
        if rules.nets.values().any(|r| r.current_a.is_some()) {
            let mut pi_items: Vec<String> = Vec::new();
            let mut power_nets = 0usize;
            for (net, rule) in &rules.nets {
                let Some(current) = rule.current_a else {
                    continue;
                };
                power_nets += 1;
                let tracks: Vec<&Track> = effective
                    .tracks
                    .iter()
                    .filter(|t| &t.net == net)
                    .collect();
                let vias: Vec<&Via> = effective
                    .vias
                    .iter()
                    .filter(|v| &v.net == net)
                    .collect();
                if tracks.is_empty() && vias.is_empty() {
                    continue;
                }
                let default_thickness = rule.power_copper_oz.unwrap_or(1.0) * 0.035;
                let mut r_total = 0.0f64;
                for t in &tracks {
                    let thickness = base_board
                        .copper_layers
                        .get(t.layer)
                        .map(|l| l.thickness_mm)
                        .filter(|v| *v > 0.0)
                        .unwrap_or(default_thickness);
                    let len: f64 = t
                        .segments()
                        .into_iter()
                        .map(|(a, b)| dist(a, b))
                        .sum();
                    r_total += track_resistance_ohm(len, t.width, thickness);
                }
                for v in &vias {
                    r_total += via_resistance_ohm(base_board, v.drill);
                }
                if let Some(budget) = rule.max_voltage_drop_mv {
                    let drop_mv = current * r_total * 1000.0;
                    if drop_mv > budget + 1e-6 {
                        pi_items.push(format!(
                            "net {}: IR drop {:.1} mV > budget {:.1} mV ({} track(s), {} via(s), R={:.4} ohm)",
                            net,
                            drop_mv,
                            budget,
                            tracks.len(),
                            vias.len(),
                            r_total
                        ));
                    }
                }
                if !vias.is_empty() {
                    let dt = rule.power_temp_rise_c.unwrap_or(10.0);
                    let capacity: f64 = vias
                        .iter()
                        .map(|v| via_current_capacity_a(v.drill, dt))
                        .sum();
                    if current > capacity + 1e-9 {
                        pi_items.push(format!(
                            "net {}: {} via(s) total capacity {:.2} A < {:.2} A required ({:.2} A/via at {:.0} C rise)",
                            net,
                            vias.len(),
                            capacity,
                            current,
                            capacity / vias.len() as f64,
                            dt
                        ));
                    }
                }
            }
            checks.push(ValidationCheck {
                name: "power_integrity".into(),
                ok: pi_items.is_empty(),
                detail: format!(
                    "{} power net(s) checked for conservative total-copper IR drop and via current capacity",
                    power_nets
                ),
                items: pi_items,
            });
        }

        // Crosstalk: long parallel runs of other nets within a spacing limit.
        if !rules.crosstalk.is_empty() {
            let mut xt_items: Vec<String> = Vec::new();
            for spec in &rules.crosstalk {
                let victim_tracks: Vec<&Track> = effective
                    .tracks
                    .iter()
                    .filter(|t| t.net == spec.net)
                    .collect();
                if victim_tracks.is_empty() {
                    xt_items.push(format!(
                        "net {}: no routed tracks for crosstalk check",
                        spec.net
                    ));
                    continue;
                }
                let victim_width = rules.rule(&spec.net).width_mm;
                let spacing_limit = spec.spacing_mm.unwrap_or(victim_width * 2.0);
                let mut runs: BTreeMap<String, f64> = BTreeMap::new();
                for vt in &victim_tracks {
                    for (va, vb) in vt.segments() {
                        let vlen = dist(va, vb);
                        if vlen < 1e-6 {
                            continue;
                        }
                        let vu = Point2::new((vb.x - va.x) / vlen, (vb.y - va.y) / vlen);
                        for at in effective.tracks.iter().filter(|t| {
                            t.layer == vt.layer
                                && t.net != spec.net
                                && (spec.aggressor_nets.is_empty()
                                    || spec.aggressor_nets.iter().any(|a| a == &t.net))
                        }) {
                            let half_widths = (vt.width + at.width) * 0.5;
                            for (aa, ab) in at.segments() {
                                let alen = dist(aa, ab);
                                if alen < 1e-6 {
                                    continue;
                                }
                                // Only count nearly parallel segments (within ~5 degrees).
                                let cross =
                                    (vu.x * (ab.y - aa.y) - vu.y * (ab.x - aa.x)).abs() / alen;
                                if cross > 0.087 {
                                    continue;
                                }
                                let t0 = (aa.x - va.x) * vu.x + (aa.y - va.y) * vu.y;
                                let t1 = (ab.x - va.x) * vu.x + (ab.y - va.y) * vu.y;
                                let (bmin, bmax) = if t0 <= t1 { (t0, t1) } else { (t1, t0) };
                                let overlap = (vlen.min(bmax) - 0.0f64.max(bmin)).max(0.0);
                                if overlap < 1e-6 {
                                    continue;
                                }
                                let edge_gap = seg_seg_distance(va, vb, aa, ab) - half_widths;
                                if edge_gap <= spacing_limit + 1e-9 {
                                    *runs.entry(at.net.clone()).or_insert(0.0) += overlap;
                                }
                            }
                        }
                    }
                }
                for (aggressor, run) in runs {
                    if run > spec.max_parallel_mm + 1e-6 {
                        xt_items.push(format!(
                            "victim {}: parallel run {:.1} mm with {} (edge gap <= {:.2} mm) exceeds max {:.1} mm",
                            spec.net, run, aggressor, spacing_limit, spec.max_parallel_mm
                        ));
                    }
                }
            }
            checks.push(ValidationCheck {
                name: "crosstalk".into(),
                ok: xt_items.is_empty(),
                detail: format!(
                    "{} crosstalk requirement(s) checked for parallel-run length within spacing limit",
                    rules.crosstalk.len()
                ),
                items: xt_items,
            });
        }

        // Reference plane adjacency/coverage + return/stitching via proximity.
        let mut critical_nets: BTreeSet<String> = rules
            .nets
            .iter()
            .filter(|(_, r)| r.impedance.is_some())
            .map(|(n, _)| n.clone())
            .collect();
        for pair in &rules.diff_pairs {
            critical_nets.insert(pair.p_net.clone());
            critical_nets.insert(pair.n_net.clone());
        }
        if !critical_nets.is_empty() && !rules.plane_layers.is_empty() {
            let plane_layers: BTreeSet<usize> = rules.plane_layers.iter().copied().collect();
            let mut ref_items: Vec<String> = Vec::new();
            let mut cu: Vec<usize> = base_board
                .copper_layers
                .iter()
                .map(|l| l.stack_index)
                .collect();
            cu.sort_unstable();
            let mut failed_layers: BTreeSet<(String, usize)> = BTreeSet::new();
            for net in &critical_nets {
                for t in effective.tracks.iter().filter(|t| &t.net == net) {
                    let key = (net.clone(), t.layer);
                    if failed_layers.contains(&key) {
                        continue;
                    }
                    let lower = cu.iter().copied().filter(|i| *i < t.layer).max();
                    let upper = cu.iter().copied().filter(|i| *i > t.layer).min();
                    let candidates: Vec<usize> = [lower, upper]
                        .into_iter()
                        .flatten()
                        .filter(|i| plane_layers.contains(i))
                        .collect();
                    let lname = base_board
                        .copper_layers
                        .get(t.layer)
                        .map(|l| l.name.clone())
                        .unwrap_or_else(|| format!("layer {}", t.layer));
                    if candidates.is_empty() {
                        ref_items.push(format!(
                            "net {}: layer {} has no adjacent reference plane layer",
                            net, lname
                        ));
                        failed_layers.insert(key);
                        continue;
                    }
                    // Sample along every track segment: at least one adjacent
                    // plane layer must cover the full path (no split/void).
                    let mut uncovered = 0usize;
                    let mut samples = 0usize;
                    for (a, b) in t.segments() {
                        let len = dist(a, b);
                        if len < 1e-9 {
                            continue;
                        }
                        let steps = ((len / 0.5).ceil() as usize).max(1);
                        for i in 0..=steps {
                            let tt = i as f64 / steps as f64;
                            let p = Point2::new(a.x + (b.x - a.x) * tt, a.y + (b.y - a.y) * tt);
                            samples += 1;
                            if !candidates
                                .iter()
                                .any(|pl| plane_copper_covers(base_board, *pl, p))
                            {
                                uncovered += 1;
                            }
                        }
                    }
                    if samples > 0 && uncovered > 0 {
                        let names: Vec<String> = candidates
                            .iter()
                            .map(|pl| {
                                base_board
                                    .copper_layers
                                    .get(*pl)
                                    .map(|l| l.name.clone())
                                    .unwrap_or_else(|| format!("layer {pl}"))
                            })
                            .collect();
                        ref_items.push(format!(
                            "net {}: track on {} crosses void/split on reference plane layer(s) {} ({} of {} samples uncovered)",
                            net, lname, names.join("/"), uncovered, samples
                        ));
                        failed_layers.insert(key);
                    }
                }
            }
            let plane_nets: BTreeSet<String> = base_board
                .zones
                .iter()
                .filter(|z| {
                    !z.net.is_empty()
                        && (z.layers.is_empty()
                            || z.layers.iter().any(|l| plane_layers.contains(l)))
                })
                .map(|z| z.net.clone())
                .collect();
            if !plane_nets.is_empty() {
                const RETURN_VIA_MAX_MM: f64 = 2.0;
                let mut checked_vias: BTreeSet<(String, i64, i64)> = BTreeSet::new();
                for v in effective
                    .vias
                    .iter()
                    .filter(|v| critical_nets.contains(&v.net))
                {
                    let key = (
                        v.net.clone(),
                        (v.x * 1000.0).round() as i64,
                        (v.y * 1000.0).round() as i64,
                    );
                    if !checked_vias.insert(key) {
                        continue;
                    }
                    let nearest = effective
                        .vias
                        .iter()
                        .filter(|o| o.net != v.net && plane_nets.contains(&o.net))
                        .map(|o| {
                            dist(
                                Point2::new(v.x, v.y),
                                Point2::new(o.x, o.y),
                            )
                        })
                        .fold(f64::INFINITY, f64::min);
                    if nearest > RETURN_VIA_MAX_MM + 1e-9 {
                        ref_items.push(if nearest.is_finite() {
                            format!(
                                "net {}: via at ({:.2}, {:.2}) has no plane-net return via within {:.1} mm (nearest {:.2} mm)",
                                v.net, v.x, v.y, RETURN_VIA_MAX_MM, nearest
                            )
                        } else {
                            format!(
                                "net {}: via at ({:.2}, {:.2}) has no plane-net return/stitching via",
                                v.net, v.x, v.y
                            )
                        });
                    }
                }
            } else {
                warnings.push(
                    "reference_planes: no zone net on a plane layer; return-via proximity check skipped"
                        .into(),
                );
            }
            checks.push(ValidationCheck {
                name: "reference_planes".into(),
                ok: ref_items.is_empty(),
                detail: format!(
                    "{} high-speed net(s) checked for adjacent plane layer, plane copper coverage along tracks, and return-via proximity (<=2.0 mm)",
                    critical_nets.len()
                ),
                items: ref_items,
            });
        } else if !critical_nets.is_empty() && rules.plane_layers.is_empty() {
            warnings.push(
                "reference_planes: no plane layers designated; reference plane checks skipped"
                    .into(),
            );
        }
    }
    for w in &base_board.warnings {
        warnings.push(w.clone());
    }

    let ok = checks.iter().all(|c| c.ok);
    ValidationReport {
        schema: SCHEMA_VERSION.to_string(),
        board_revision: base_board.revision.clone(),
        ok,
        checks,
        connectivity,
        warnings,
    }
}
