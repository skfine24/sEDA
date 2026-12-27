//! Board statistics and design-quality metrics (net lengths, layer usage, placement density,
//! DRC summary). Pure computation over the native project/library.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};
use seda_core::{dist, polygon_area, Project, Side};
use seda_library::Library;

use crate::{board_summary, collect_pads, pad_net_map, run_drc};

fn r3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

#[derive(Default)]
struct NetAcc {
    pads: usize,
    tracks: usize,
    track_segments: usize,
    track_length_mm: f64,
    vias: usize,
    zones: usize,
    layers: BTreeSet<String>,
    zone_layers: BTreeSet<String>,
}

#[derive(Default)]
struct LayerAcc {
    tracks: usize,
    track_segments: usize,
    track_length_mm: f64,
}

/// Compute board/copper/net/component statistics plus a compact native DRC summary.
pub fn board_stats(project: &Project, library: &Library) -> Value {
    let board = &project.board;
    let pads = collect_pads(project, library);
    let pad_nets = pad_net_map(project, library);
    let mut nets: BTreeMap<String, NetAcc> = BTreeMap::new();
    for net in pad_nets.values() {
        if !net.is_empty() {
            nets.entry(net.clone()).or_default().pads += 1;
        }
    }

    let mut layer_acc: BTreeMap<usize, LayerAcc> = BTreeMap::new();
    let mut total_tracks = 0usize;
    let mut total_segments = 0usize;
    let mut total_track_length = 0.0f64;
    let mut min_width = f64::INFINITY;
    let mut max_width = 0.0f64;
    for t in &board.tracks {
        let segs = t.segments();
        let len: f64 = segs.iter().map(|(a, b)| dist(*a, *b)).sum();
        total_tracks += 1;
        total_segments += segs.len();
        total_track_length += len;
        min_width = min_width.min(t.width);
        max_width = max_width.max(t.width);
        let layer = layer_acc.entry(t.layer).or_default();
        layer.tracks += 1;
        layer.track_segments += segs.len();
        layer.track_length_mm += len;
        if !t.net.is_empty() {
            let acc = nets.entry(t.net.clone()).or_default();
            acc.tracks += 1;
            acc.track_segments += segs.len();
            acc.track_length_mm += len;
            if let Some(name) = board.layer_name(t.layer) {
                acc.layers.insert(name.to_string());
            }
        }
    }
    if !min_width.is_finite() {
        min_width = 0.0;
    }

    let copper_count = board.copper_count();
    for v in &board.vias {
        if !v.net.is_empty() {
            nets.entry(v.net.clone()).or_default().vias += 1;
        }
    }
    let all_layer_names: Vec<String> = board
        .copper_layers
        .iter()
        .map(|l| l.name.clone())
        .collect();
    let mut copper_zone_count = 0usize;
    let mut keepout_count = 0usize;
    for z in &board.zones {
        if z.keepout {
            keepout_count += 1;
            continue;
        }
        copper_zone_count += 1;
        if !z.net.is_empty() {
            let acc = nets.entry(z.net.clone()).or_default();
            acc.zones += 1;
            let layers: Vec<usize> = if z.layers.is_empty() {
                (0..copper_count).collect()
            } else {
                z.layers.clone()
            };
            for l in layers {
                if let Some(name) = board.layer_name(l) {
                    acc.zone_layers.insert(name.to_string());
                }
            }
        }
    }

    let mut top = 0usize;
    let mut bottom = 0usize;
    let mut board_only = 0usize;
    let mut locked = 0usize;
    let mut smd_pads = 0usize;
    let mut tht_pads = 0usize;
    let mut courtyard_area = 0.0f64;
    for fp in &board.footprints {
        match fp.side {
            Side::Top => top += 1,
            Side::Bottom => bottom += 1,
        }
        if fp.board_only {
            board_only += 1;
        }
        if fp.locked {
            locked += 1;
        }
        for p in &fp.pads {
            if p.smd {
                smd_pads += 1;
            } else {
                tht_pads += 1;
            }
        }
        let cy = fp.courtyard_world();
        if cy.len() >= 3 {
            courtyard_area += polygon_area(&cy);
        }
    }

    let outline_area = polygon_area(&board.outline);
    let cutout_area: f64 = board.cutouts.iter().map(|c| polygon_area(c)).sum();
    let net_area = (outline_area - cutout_area).max(0.0);
    let utilization_pct = if net_area > 1e-9 {
        courtyard_area / net_area * 100.0
    } else {
        0.0
    };

    let layers: Vec<Value> = board
        .copper_layers
        .iter()
        .map(|l| {
            let acc = layer_acc.get(&l.stack_index);
            json!({
                "index": l.stack_index,
                "name": l.name,
                "tracks": acc.map(|a| a.tracks).unwrap_or(0),
                "track_segments": acc.map(|a| a.track_segments).unwrap_or(0),
                "track_length_mm": r3(acc.map(|a| a.track_length_mm).unwrap_or(0.0)),
            })
        })
        .collect();

    let net_values: Vec<Value> = nets
        .iter()
        .map(|(name, acc)| {
            json!({
                "name": name,
                "pads": acc.pads,
                "tracks": acc.tracks,
                "track_segments": acc.track_segments,
                "track_length_mm": r3(acc.track_length_mm),
                "vias": acc.vias,
                "zones": acc.zones,
                "layers": acc.layers.iter().cloned().collect::<Vec<_>>(),
                "zone_layers": acc.zone_layers.iter().cloned().collect::<Vec<_>>(),
            })
        })
        .collect();

    let drc = run_drc(project, library);
    let failed_checks: Vec<Value> = drc
        .checks
        .iter()
        .filter(|c| !c.ok)
        .map(|c| {
            json!({
                "name": c.name,
                "detail": c.detail,
                "items": c.items.len(),
            })
        })
        .collect();
    let waived_checks: Vec<Value> = drc
        .checks
        .iter()
        .filter(|c| c.detail.contains("waived"))
        .map(|c| json!({"name": c.name, "detail": c.detail}))
        .collect();

    json!({
        "board": {
            "summary": board_summary(project),
            "outline_bbox": board.outline_bbox(),
            "outline_area_mm2": r3(outline_area),
            "cutout_area_mm2": r3(cutout_area),
            "net_area_mm2": r3(net_area),
            "layers": copper_count,
            "layer_names": all_layer_names,
            "thickness_mm": board.thickness_mm,
            "netclasses": project.netclasses.len(),
            "applied_skills": project.applied_skills.iter().map(|s| format!("{}@{}", s.id, s.version)).collect::<Vec<_>>(),
        },
        "components": {
            "footprints": board.footprints.len(),
            "top": top,
            "bottom": bottom,
            "board_only": board_only,
            "locked": locked,
            "smd_pads": smd_pads,
            "tht_pads": tht_pads,
            "courtyard_area_mm2": r3(courtyard_area),
            "courtyard_utilization_pct": r3(utilization_pct),
        },
        "copper": {
            "tracks": total_tracks,
            "track_segments": total_segments,
            "track_length_mm": r3(total_track_length),
            "min_track_width_mm": r3(min_width),
            "max_track_width_mm": r3(max_width),
            "vias": board.vias.len(),
            "copper_zones": copper_zone_count,
            "keepout_zones": keepout_count,
            "texts": board.texts.len(),
            "by_layer": layers,
        },
        "nets": net_values,
        "drc": {
            "ok": drc.ok,
            "errors": drc.errors,
            "waived_count": drc.waived_count,
            "warnings": drc.warnings,
            "total_checks": drc.checks.len(),
            "failed_checks": failed_checks,
            "waived_checks": waived_checks,
        },
        "pads_total": pads.len(),
    })
}
