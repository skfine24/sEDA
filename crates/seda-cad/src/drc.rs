//! Native cross-platform PCB DRC: geometry, clearance, connectivity and board edge.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use seda_core::{
    dist, point_in_polygon, point_polygon_distance, point_seg_distance, polygon_area,
    polygon_polygon_distance, seg_polygon_distance, seg_seg_distance, Point2, Project,
};
use seda_library::Library;

use crate::{collect_pads, pad_net_map};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DrcCheck {
    pub name: String,
    pub ok: bool,
    pub detail: String,
    #[serde(default)]
    pub items: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DrcReport {
    pub ok: bool,
    pub errors: usize,
    pub checks: Vec<DrcCheck>,
    #[serde(default)]
    pub warnings: Vec<String>,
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

fn build_items(project: &Project, library: &Library, warnings: &mut Vec<String>) -> Vec<Item> {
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
    if !project.board.zones.is_empty() {
        warnings.push(format!(
            "{} copper zone(s) are present: native DRC does not audit zone fills; use KiCad DRC after refill",
            project.board.zones.len()
        ));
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

pub fn run_drc(project: &Project, library: &Library) -> DrcReport {
    let mut checks: Vec<DrcCheck> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let board = &project.board;
    let outline = &board.outline;

    // 1. Outline
    {
        let mut ok = outline.len() >= 3 && polygon_area(outline) > 0.5;
        let mut detail = if ok {
            format!("board outline: {} vertices, area {:.1} mm^2", outline.len(), polygon_area(outline))
        } else {
            "board outline is missing or degenerate (needs >= 3 non-collinear points)".into()
        };
        for (i, cut) in board.cutouts.iter().enumerate() {
            if cut.len() < 3 || polygon_area(cut) <= 0.01 {
                ok = false;
                detail = format!("cutout #{i} is degenerate");
            }
        }
        checks.push(DrcCheck {
            name: "outline".into(),
            ok,
            detail,
            items: vec![],
        });
    }

    // 2. Footprints inside outline
    {
        let mut items = Vec::new();
        if outline.len() >= 3 {
            for fp in &board.footprints {
                let cy = fp.courtyard_world();
                let outside = cy.iter().any(|p| !point_in_polygon(*p, outline));
                if outside {
                    items.push(format!(
                        "footprint {} courtyard extends outside the board outline",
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
                format!("{} footprint(s) inside outline", board.footprints.len())
            } else {
                format!("{} footprint(s) outside outline", items.len())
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
            if v.diameter + 1e-9 < project.design_rules.min_via_diameter {
                items.push(format!(
                    "via {} diameter {:.3} mm < minimum {:.3} mm",
                    v.id, v.diameter, project.design_rules.min_via_diameter
                ));
            }
            if v.drill + 1e-9 < project.design_rules.min_via_drill {
                items.push(format!(
                    "via {} drill {:.3} mm < minimum {:.3} mm",
                    v.id, v.drill, project.design_rules.min_via_drill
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

    // Build geometric items once for clearance/connectivity/edge.
    let items = build_items(project, library, &mut warnings);

    // 6. Copper clearance
    {
        let mut violations: Vec<String> = Vec::new();
        let n = items.len();
        'outer: for i in 0..n {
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
                    if violations.len() >= 40 {
                        break 'outer;
                    }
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
                format!("{} clearance violation(s) (capped at 40 shown)", violations.len())
            },
            items: violations,
        });
    }

    // 7. Connectivity (multi-pad nets)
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
            // Restrict DSU to this net's item indices.
            let mut dsu = Dsu::new(idx_list.len());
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
                format!("{checked_nets} multi-pad net(s) connected (zone-only nets not counted)")
            } else {
                format!("{} net(s) not fully connected by tracks/vias", items_out.len())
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
                    if items_out.len() >= 40 {
                        break;
                    }
                }
            }
            if items_out.len() >= 40 {
                break;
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
        'holes: for h in &holes {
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
                    if items_out.len() >= 40 {
                        break 'holes;
                    }
                }
            }
        }
        // Hole-to-hole spacing.
        'pairs: for i in 0..holes.len() {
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
                    if items_out.len() >= 40 {
                        break 'pairs;
                    }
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

    // 10. Board edge clearance for tracks and vias
    {
        let mut items_out = Vec::new();
        if outline.len() >= 3 {
            let edge_req = project.design_rules.copper_edge_clearance;
            let dist_to_edge = |p: Point2| -> f64 {
                let mut best = f64::INFINITY;
                for i in 0..outline.len() {
                    let a = outline[i];
                    let b = outline[(i + 1) % outline.len()];
                    best = best.min(point_seg_distance(p, a, b));
                }
                best
            };
            for t in &board.tracks {
                let segs = t.segments();
                let mut outside = false;
                for (a, b) in &segs {
                    if !point_in_polygon(*a, outline) || !point_in_polygon(*b, outline) {
                        // Allow boundary points within tolerance.
                        if dist_to_edge(*a) > 0.01 || dist_to_edge(*b) > 0.01 {
                            outside = true;
                        }
                    }
                    // Sample endpoints and midpoint for edge clearance.
                    let mid = Point2::new((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
                    for p in [*a, mid, *b] {
                        let d = dist_to_edge(p) - t.width / 2.0;
                        if d + 1e-6 < edge_req {
                            items_out.push(format!(
                                "track {} (net {}) copper-to-edge {:.3} mm < required {:.3} mm",
                                t.id, t.net, d.max(0.0), edge_req
                            ));
                            break;
                        }
                    }
                    if items_out.len() >= 40 {
                        break;
                    }
                }
                if outside {
                    items_out.push(format!("track {} (net {}) lies outside the board outline", t.id, t.net));
                }
                if items_out.len() >= 40 {
                    break;
                }
            }
            for v in &board.vias {
                let inside = point_in_polygon(Point2::new(v.x, v.y), outline)
                    || dist_to_edge(Point2::new(v.x, v.y)) <= 0.01;
                if !inside {
                    items_out.push(format!("via {} (net {}) lies outside the board outline", v.id, v.net));
                    continue;
                }
                let d = dist_to_edge(Point2::new(v.x, v.y)) - v.diameter / 2.0;
                if d + 1e-6 < edge_req {
                    items_out.push(format!(
                        "via {} (net {}) copper-to-edge {:.3} mm < required {:.3} mm",
                        v.id, v.net, d.max(0.0), edge_req
                    ));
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
                    "{} track(s), {} via(s) respect copper-to-edge {:.2} mm",
                    board.tracks.len(),
                    board.vias.len(),
                    project.design_rules.copper_edge_clearance
                )
            } else {
                format!("{} board-edge violation(s)", items_out.len())
            },
            items: items_out,
        });
    }

    let errors = checks.iter().filter(|c| !c.ok).count();
    DrcReport {
        ok: errors == 0,
        errors,
        checks,
        warnings,
    }
}
