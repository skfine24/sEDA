//! Scanline copper zone fill shared by native Gerber export and DRC zone audit.
//!
//! The zone polygon is sampled on a square grid (`step_mm`), each accepted sample becomes a
//! `step_mm x step_mm` aperture, and consecutive accepted samples on a scanline are merged
//! into one horizontal stroke. Samples too close to the zone boundary, board outline/cutouts,
//! keepout zones, or other-net pads/tracks/vias (with clearance) are excluded.
//!
//! Same-net SMD pads, tracks and vias connect solid to the pour. Same-net **plated
//! through-hole pads** get a thermal-relief approximation: the pad is surrounded by a
//! clearance gap (clearance from the zone/netclass/rules) except for four orthogonal spokes
//! (cross-shaped corridor, nominal width 0.4 mm, grid-quantized) that connect the pad to the
//! pour. Non-plated holes remain fully cleared. No anti-pad/thermal shapes are written to
//! `.kicad_pcb` zone outlines (they stay unfilled mirrors; refill in KiCad for exact geometry).

use crate::PadCopper;
use seda_core::{
    dist, point_in_polygon, point_polygon_distance, point_seg_distance, polygon_bbox, Point2,
    Project, Zone,
};
use seda_library::Library;

const MAX_SAMPLES: u64 = 4_000_000;
/// Half-width of the thermal-relief spoke corridor for same-net plated through-hole pads.
const THERMAL_SPOKE_HALF_MM: f64 = 0.2;

enum Obstacle {
    Circle { c: Point2, r: f64, clearance: f64 },
    Segment { a: Point2, b: Point2, r: f64, clearance: f64 },
    Poly { pts: Vec<Point2>, clearance: f64 },
    Keepout { pts: Vec<Point2> },
    /// Same-net plated through-hole pad with thermal relief (clearance ring + cross spokes).
    ThermalCircle { c: Point2, r: f64, clearance: f64 },
    ThermalPoly { pts: Vec<Point2>, center: Point2, clearance: f64 },
}

fn in_spoke(p: Point2, center: Point2, margin: f64) -> bool {
    (p.x - center.x).abs() <= THERMAL_SPOKE_HALF_MM + margin
        || (p.y - center.y).abs() <= THERMAL_SPOKE_HALF_MM + margin
}

fn point_polygon_edge_distance(p: Point2, poly: &[Point2]) -> f64 {
    if poly.len() < 2 {
        return f64::INFINITY;
    }
    let mut best = f64::INFINITY;
    for i in 0..poly.len() {
        let a = poly[i];
        let b = poly[(i + 1) % poly.len()];
        best = best.min(point_seg_distance(p, a, b));
    }
    best
}

fn blocked(p: Point2, obstacles: &[Obstacle], margin: f64) -> bool {
    for o in obstacles {
        match o {
            Obstacle::Circle { c, r, clearance } => {
                if dist(p, *c) - *r < *clearance + margin {
                    return true;
                }
            }
            Obstacle::Segment { a, b, r, clearance } => {
                if point_seg_distance(p, *a, *b) - *r < *clearance + margin {
                    return true;
                }
            }
            Obstacle::Poly { pts, clearance } => {
                if point_polygon_distance(p, pts) < *clearance + margin {
                    return true;
                }
            }
            Obstacle::Keepout { pts } => {
                if point_in_polygon(p, pts) || point_polygon_edge_distance(p, pts) <= margin {
                    return true;
                }
            }
            Obstacle::ThermalCircle { c, r, clearance } => {
                if dist(p, *c) - *r < *clearance + margin && !in_spoke(p, *c, margin) {
                    return true;
                }
            }
            Obstacle::ThermalPoly { pts, center, clearance } => {
                if point_polygon_distance(p, pts) < *clearance + margin
                    && !in_spoke(p, *center, margin)
                {
                    return true;
                }
            }
        }
    }
    false
}

/// Compute scanline fill runs `(y, x0, x1)` in board millimetres for one zone
/// on one copper layer. The emitted Gerber stroke uses a rectangular aperture
/// of `step_mm x step_mm` between `x0` and `x1` at `y`.
pub fn zone_fill_runs(
    project: &Project,
    _library: &Library,
    pads: &[PadCopper],
    layer: usize,
    zone: &Zone,
    step_mm: f64,
) -> Result<Vec<(f64, f64, f64)>, String> {
    if !(step_mm.is_finite() && step_mm >= 0.05) {
        return Err("zone fill step must be at least 0.05 mm".into());
    }
    let Some(bb) = polygon_bbox(&zone.polygon) else {
        return Ok(Vec::new());
    };
    if zone.polygon.len() < 3 {
        return Ok(Vec::new());
    }
    let nx = ((bb[2] - bb[0]) / step_mm).ceil() as u64;
    let ny = ((bb[3] - bb[1]) / step_mm).ceil() as u64;
    if nx == 0 || ny == 0 {
        return Ok(Vec::new());
    }
    if nx.saturating_mul(ny) > MAX_SAMPLES {
        return Err(format!(
            "zone is too large for scanline fill at {:.3} mm step ({} cells > {}); use a coarser --zone-step",
            step_mm,
            nx.saturating_mul(ny),
            MAX_SAMPLES
        ));
    }
    let board = &project.board;
    let count = board.copper_count();
    let rules = &project.design_rules;
    let zone_clearance = zone.clearance_mm.max(0.0);
    let zone_net_class = project.netclass_for(&zone.net).clearance;
    let clearance_for = |net: &str| -> f64 {
        zone_clearance
            .max(project.netclass_for(net).clearance)
            .max(zone_net_class)
            .max(rules.min_clearance)
    };
    let same_net = |net: &str| -> bool { !zone.net.is_empty() && net == zone.net };

    let mut obstacles: Vec<Obstacle> = Vec::new();
    for p in pads {
        let same = same_net(&p.net);
        if p.layers.contains(&layer) && !same {
            let clr = clearance_for(&p.net);
            if p.is_circle {
                obstacles.push(Obstacle::Circle {
                    c: p.center,
                    r: p.radius,
                    clearance: clr,
                });
            } else if p.polygon.len() >= 3 {
                obstacles.push(Obstacle::Poly {
                    pts: p.polygon.clone(),
                    clearance: clr,
                });
            }
        }
        // Same-net plated through-hole pads: thermal relief (clearance ring + cross spokes).
        if same && p.layers.contains(&layer) && !p.smd && p.plated && p.drill_mm > 0.0 {
            let clr = clearance_for(&p.net);
            if p.is_circle {
                obstacles.push(Obstacle::ThermalCircle {
                    c: p.center,
                    r: p.radius,
                    clearance: clr,
                });
            } else if p.polygon.len() >= 3 {
                obstacles.push(Obstacle::ThermalPoly {
                    pts: p.polygon.clone(),
                    center: p.center,
                    clearance: clr,
                });
            }
        }
        // Non-plated holes always need clearance from the pour.
        if !p.smd && !p.plated && p.drill_mm > 0.0 {
            obstacles.push(Obstacle::Circle {
                c: p.center,
                r: p.drill_mm / 2.0,
                clearance: zone_clearance.max(rules.hole_clearance),
            });
        }
    }
    for t in &board.tracks {
        if t.layer != layer || same_net(&t.net) {
            continue;
        }
        let clr = clearance_for(&t.net);
        for (a, b) in t.segments() {
            obstacles.push(Obstacle::Segment {
                a,
                b,
                r: t.width / 2.0,
                clearance: clr,
            });
        }
    }
    for v in &board.vias {
        if !v.layer_span(count).contains(&layer) || same_net(&v.net) {
            continue;
        }
        obstacles.push(Obstacle::Circle {
            c: Point2::new(v.x, v.y),
            r: v.diameter / 2.0,
            clearance: clearance_for(&v.net),
        });
    }
    for other in &board.zones {
        if !other.keepout {
            continue;
        }
        let layers_ok = other.layers.is_empty() || other.layers.contains(&layer);
        if layers_ok && other.polygon.len() >= 3 {
            obstacles.push(Obstacle::Keepout {
                pts: other.polygon.clone(),
            });
        }
    }

    let margin = step_mm / 2.0 + 0.001;
    let board_margin = rules.copper_edge_clearance + margin;
    let outline = &board.outline;
    let has_outline = outline.len() >= 3;
    let cutouts_ok = |p: Point2| -> bool {
        for cut in &board.cutouts {
            if cut.len() >= 3 {
                if point_in_polygon(p, cut)
                    || point_polygon_edge_distance(p, cut) < rules.copper_edge_clearance + margin
                {
                    return false;
                }
            }
        }
        true
    };

    let mut runs: Vec<(f64, f64, f64)> = Vec::new();
    for iy in 0..ny {
        let y = bb[1] + (iy as f64 + 0.5) * step_mm;
        let mut run_start: Option<f64> = None;
        let mut run_end: Option<f64> = None;
        for ix in 0..nx {
            let x = bb[0] + (ix as f64 + 0.5) * step_mm;
            let p = Point2::new(x, y);
            let mut ok = point_in_polygon(p, &zone.polygon)
                && point_polygon_edge_distance(p, &zone.polygon) >= margin;
            if ok && has_outline {
                ok = point_in_polygon(p, outline)
                    && point_polygon_edge_distance(p, outline) >= board_margin;
            }
            if ok {
                ok = cutouts_ok(p);
            }
            if ok && !obstacles.is_empty() {
                ok = !blocked(p, &obstacles, margin);
            }
            if ok {
                if run_start.is_none() {
                    run_start = Some(x);
                }
                run_end = Some(x);
            } else if let (Some(x0), Some(x1)) = (run_start.take(), run_end.take()) {
                runs.push((y, x0, x1));
            }
        }
        if let (Some(x0), Some(x1)) = (run_start, run_end) {
            runs.push((y, x0, x1));
        }
    }
    Ok(runs)
}
