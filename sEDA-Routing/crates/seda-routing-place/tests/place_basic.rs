//! Synthetic placement tests: fixed anchors, 3D height limits, HPWL baseline.

use seda_routing_core::{
    build_pad_geometry, compile_rules, Board, Body3d, CopperLayer, DesignRules, Footprint, Net,
    Pad, Point2, Requirements, RouteRules, Side, SCHEMA_VERSION,
};
use seda_routing_place::{place_board, PlaceOptions};

fn rect_poly(x: f64, y: f64, half: f64) -> Vec<Point2> {
    vec![
        Point2::new(x - half, y - half),
        Point2::new(x + half, y - half),
        Point2::new(x + half, y + half),
        Point2::new(x - half, y + half),
    ]
}

fn fp(reference: &str, x: f64, y: f64, half: f64, locked: bool, height: f64) -> Footprint {
    Footprint {
        reference: reference.into(),
        value: "X".into(),
        lib_id: "Test:Part".into(),
        x,
        y,
        rotation: 0.0,
        side: Side::Top,
        locked,
        courtyard_bbox: Some([x - half, y - half, x + half, y + half]),
        courtyard_polygon: rect_poly(x, y, half),
        body: Body3d {
            height_mm: height,
            source: if height > 0.0 { "step_bbox".into() } else { "none".into() },
            model: None,
        },
        attributes: vec![],
    }
}

fn pad(reference: &str, number: &str, net: &str, x: f64, y: f64) -> Pad {
    Pad {
        id: format!("{reference}.{number}"),
        reference: reference.into(),
        number: number.into(),
        net: net.into(),
        x,
        y,
        rotation: 0.0,
        shape: "circle".into(),
        drill_mm: 0.0,
        layers: vec![0],
        smd: true,
        geometry: build_pad_geometry("circle", x, y, 0.8, 0.8, 0.0, 0.0, 0.0),
    }
}

fn make_board() -> Board {
    let footprints = vec![
        fp("FIXED", 3.0, 5.0, 1.0, true, 2.0),
        fp("A", 20.0, 12.0, 1.0, false, 2.0),
        fp("B", 25.0, 3.0, 1.0, false, 2.0),
        fp("TALL", 10.0, 2.0, 1.0, false, 6.0),
    ];
    let pads = vec![
        pad("FIXED", "1", "N1", 3.0, 5.0),
        pad("A", "1", "N1", 20.0, 12.0),
        pad("A", "2", "N2", 20.0, 12.0),
        pad("B", "1", "N2", 25.0, 3.0),
        pad("B", "2", "N3", 25.0, 3.0),
        pad("TALL", "1", "N3", 10.0, 2.0),
    ];
    let nets = vec![
        Net { name: "N1".into(), pads: vec!["FIXED.1".into(), "A.1".into()] },
        Net { name: "N2".into(), pads: vec!["A.2".into(), "B.1".into()] },
        Net { name: "N3".into(), pads: vec!["B.2".into(), "TALL.1".into()] },
    ];
    Board {
        schema: SCHEMA_VERSION.into(),
        source: "synthetic".into(),
        revision: "rev-place".into(),
        kicad_version: Some(20260901),
        generator_version: Some("11.0.0".into()),
        thickness_mm: 1.6,
        copper_layers: vec![
            CopperLayer { name: "F.Cu".into(), stack_index: 0, thickness_mm: 0.035, role: seda_routing_core::LayerRole::Signal },
            CopperLayer { name: "B.Cu".into(), stack_index: 1, thickness_mm: 0.035, role: seda_routing_core::LayerRole::Signal },
        ],
        stackup: vec![],
        outline: vec![vec![
            Point2::new(0.0, 0.0),
            Point2::new(30.0, 0.0),
            Point2::new(30.0, 16.0),
            Point2::new(0.0, 16.0),
        ]],
        outline_closed: true,
        footprints,
        pads,
        nets,
        tracks: vec![],
        vias: vec![],
        zones: vec![],
        netclasses: vec![],
        rules: DesignRules::default(),
        dru_rules: vec![],
        warnings: vec![],
    }
}

fn rules() -> RouteRules {
    compile_rules(&make_board(), &Requirements::default(), &[])
}

#[test]
fn locked_and_explicit_fixed_parts_never_move() {
    let board = make_board();
    let opts = PlaceOptions { seed: 5, iterations: 4000, ..PlaceOptions::default() };
    let (plan, _effective) = place_board(&board, &rules(), &["B".to_string()], &opts).unwrap();
    assert!(plan.fixed.contains(&"FIXED".to_string()));
    assert!(plan.fixed.contains(&"B".to_string()));
    assert!(plan.moves.iter().all(|m| m.reference != "FIXED" && m.reference != "B"));
    // Baseline invariant: placement must never worsen HPWL.
    assert!(plan.metrics.hpwl_after_mm <= plan.metrics.hpwl_before_mm + 1e-6);
    // The movable parts that were scrambled should move toward their nets.
    assert!(plan.metrics.moved >= 1);
}

#[test]
fn height_limit_turns_tall_parts_into_fixed_anchors() {
    let board = make_board();
    let opts = PlaceOptions {
        seed: 1,
        iterations: 1000,
        max_height_mm: Some(3.0),
        ..PlaceOptions::default()
    };
    let (plan, _) = place_board(&board, &rules(), &[], &opts).unwrap();
    assert!(plan.fixed.contains(&"TALL".to_string()));
    assert!(plan.moves.iter().all(|m| m.reference != "TALL"));
    assert!(plan.warnings.iter().any(|w| w.contains("TALL")));
}

#[test]
fn fixed_anchor_is_not_moved_even_with_explicit_list() {
    let board = make_board();
    let opts = PlaceOptions { seed: 99, iterations: 1500, ..PlaceOptions::default() };
    let (plan, effective) = place_board(&board, &rules(), &["A".into(), "FIXED".into()], &opts).unwrap();
    let fixed_a = plan.moves.iter().all(|m| m.reference != "A");
    assert!(fixed_a);
    let eff_a = effective.footprints.iter().find(|f| f.reference == "A").unwrap();
    assert!((eff_a.x - 20.0).abs() < 1e-9 && (eff_a.y - 12.0).abs() < 1e-9);
    // Effective board pads moved consistently with the plan.
    for mv in &plan.moves {
        let p = effective.pads.iter().find(|p| p.reference == mv.reference).unwrap();
        let fp = effective.footprints.iter().find(|f| f.reference == mv.reference).unwrap();
        assert!((p.x - fp.x).abs() <= 0.5);
    }
}

#[test]
fn net_weights_shorten_critical_nets_in_placement() {
    let mut board = make_board();
    // Two fixed anchors left/right, one movable part A starting near the right anchor.
    board.footprints = vec![
        fp("FIXED", 3.0, 5.0, 1.0, true, 2.0),
        fp("B", 27.0, 5.0, 1.0, false, 2.0),
        fp("A", 20.0, 5.0, 1.0, false, 2.0),
    ];
    board.pads = vec![
        pad("FIXED", "1", "RF", 3.0, 5.0),
        pad("A", "1", "RF", 20.0, 5.0),
        pad("A", "2", "SIG", 20.0, 5.0),
        pad("B", "1", "SIG", 27.0, 5.0),
    ];
    board.nets = vec![
        Net { name: "RF".into(), pads: vec!["FIXED.1".into(), "A.1".into()] },
        Net { name: "SIG".into(), pads: vec!["A.2".into(), "B.1".into()] },
    ];
    let rules = compile_rules(&board, &Requirements::default(), &[]);
    let fixed = vec!["B".to_string()];
    let base = PlaceOptions { seed: 7, iterations: 4000, ..PlaceOptions::default() };
    let (unweighted, _) = place_board(&board, &rules, &fixed, &base).unwrap();
    let mut weights = std::collections::BTreeMap::new();
    weights.insert("RF".to_string(), 10.0);
    let weighted_opts = PlaceOptions { net_weights: weights, ..base };
    let (weighted, _) = place_board(&board, &rules, &fixed, &weighted_opts).unwrap();
    let ax = |plan: &seda_routing_core::PlacementPlan| {
        plan.moves
            .iter()
            .find(|m| m.reference == "A")
            .map(|m| m.x)
            .unwrap_or(20.0)
    };
    let x_unweighted = ax(&unweighted);
    let x_weighted = ax(&weighted);
    assert!(x_unweighted > 15.0, "unweighted A should stay near the right anchor: {x_unweighted}");
    assert!(
        x_weighted < 12.0 && x_weighted < x_unweighted,
        "weighted RF net should pull A toward the left anchor: {x_weighted} vs {x_unweighted}"
    );
}

#[test]
fn placement_is_deterministic_for_a_seed() {
    let board = make_board();
    let opts = PlaceOptions { seed: 11, iterations: 2000, ..PlaceOptions::default() };
    let (p1, _) = place_board(&board, &rules(), &[], &opts).unwrap();
    let (p2, _) = place_board(&board, &rules(), &[], &opts).unwrap();
    assert_eq!(p1.moves.len(), p2.moves.len());
    for (a, b) in p1.moves.iter().zip(p2.moves.iter()) {
        assert_eq!(a.reference, b.reference);
        assert!((a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() < 1e-9);
    }
}
