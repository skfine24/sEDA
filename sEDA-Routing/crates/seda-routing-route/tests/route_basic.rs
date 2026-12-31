//! Synthetic routing tests: 2/4/6/8 layers, vias, determinism, keepouts.

use seda_routing_core::{
    build_pad_geometry, compile_rules, Board, CopperLayer, CrosstalkRequirement, DesignRules,
    DiffPairSpec, ImpedanceRequirement, LengthGroup, Net, Pad, Point2, PowerRequirement,
    Requirements, RouteRules, RuleOverride, ViaKind, Zone, SCHEMA_VERSION,
};
use seda_routing_route::{route_board, RouteOptions};
use seda_routing_validate::{
    check_connectivity, check_planned_clearance, merge_plan_copper, validate_plan,
};

fn make_board(layer_count: usize, pad_specs: &[(&str, f64, f64, Vec<usize>)]) -> Board {
    let names = |i: usize| -> String {
        if i == 0 {
            "F.Cu".into()
        } else if i == layer_count - 1 {
            "B.Cu".into()
        } else {
            format!("In{i}.Cu")
        }
    };
    let copper_layers = (0..layer_count)
        .map(|i| CopperLayer {
            name: names(i),
            stack_index: i,
            thickness_mm: 0.035,
            role: seda_routing_core::LayerRole::Signal,
        })
        .collect();
    let pads: Vec<Pad> = pad_specs
        .iter()
        .enumerate()
        .map(|(i, (net, x, y, layers))| Pad {
            id: format!("U1.{}", i + 1),
            reference: "U1".into(),
            number: format!("{}", i + 1),
            net: net.to_string(),
            x: *x,
            y: *y,
            rotation: 0.0,
            shape: "circle".into(),
            drill_mm: 0.0,
            layers: layers.clone(),
            smd: true,
            geometry: build_pad_geometry("circle", *x, *y, 1.0, 1.0, 0.0, 0.0, 0.0),
        })
        .collect();
    let mut nets_map: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    for p in &pads {
        nets_map.entry(p.net.clone()).or_default().push(p.id.clone());
    }
    let nets = nets_map
        .into_iter()
        .map(|(name, pads)| Net { name, pads })
        .collect();
    Board {
        schema: SCHEMA_VERSION.into(),
        source: "synthetic".into(),
        revision: "rev-test".into(),
        kicad_version: Some(20260901),
        generator_version: Some("11.0.0".into()),
        thickness_mm: 1.6,
        copper_layers,
        stackup: vec![],
        outline: vec![vec![
            Point2::new(0.0, 0.0),
            Point2::new(30.0, 0.0),
            Point2::new(30.0, 15.0),
            Point2::new(0.0, 15.0),
        ]],
        outline_closed: true,
        footprints: vec![],
        pads,
        nets,
        tracks: vec![],
        vias: vec![],
        zones: vec![],
        netclasses: vec![seda_routing_core::NetClass {
            name: "Default".into(),
            width: 0.2,
            clearance: 0.2,
            via_diameter: 0.6,
            via_drill: 0.3,
            nets: vec![],
        }],
        rules: DesignRules::default(),
        dru_rules: vec![],
        warnings: vec![],
    }
}

fn rules_for(board: &Board) -> RouteRules {
    let mut rules = compile_rules(board, &Requirements::default(), &[]);
    rules.board_revision = board.revision.clone();
    rules
}

fn options() -> RouteOptions {
    RouteOptions {
        grid_mm: Some(0.2),
        max_iterations: 4,
        ..RouteOptions::default()
    }
}

#[test]
fn routes_two_layer_smd_net_and_passes_validation() {
    let board = make_board(
        2,
        &[("A", 2.0, 7.5, vec![0]), ("A", 28.0, 7.5, vec![0])],
    );
    let rules = rules_for(&board);
    let plan = route_board(&board, &rules, &options()).unwrap();
    assert_eq!(plan.unrouted.len(), 0);
    assert_eq!(plan.stats.nets_routed, 1);
    assert!(!plan.tracks.is_empty());
    assert!(plan.tracks.iter().all(|t| t.layer == 0));
    let issues = check_planned_clearance(&board, &plan, &rules);
    assert!(issues.is_empty(), "{issues:?}");
    let merged = merge_plan_copper(&board, &plan);
    let conn = check_connectivity(&merged, true);
    assert!(conn.iter().all(|c| c.connected), "{conn:?}");
}

#[test]
fn routes_opposite_layer_pads_with_through_via_on_four_layers() {
    let board = make_board(
        4,
        &[("A", 2.0, 7.5, vec![0]), ("A", 28.0, 7.5, vec![3])],
    );
    let rules = rules_for(&board);
    let plan = route_board(&board, &rules, &options()).unwrap();
    assert_eq!(plan.unrouted.len(), 0, "{:?}", plan.unrouted);
    assert!(!plan.vias.is_empty(), "cross-layer route needs a via");
    assert!(plan.vias.iter().all(|v| v.layers == vec![0, 1, 2, 3]));
    assert!(plan.tracks.iter().any(|t| t.layer == 0));
    assert!(plan.tracks.iter().any(|t| t.layer == 3));
    let issues = check_planned_clearance(&board, &plan, &rules);
    assert!(issues.is_empty(), "{issues:?}");
    let merged = merge_plan_copper(&board, &plan);
    let conn = check_connectivity(&merged, true);
    assert!(conn.iter().all(|c| c.connected), "{conn:?}");
}

#[test]
fn routes_six_and_eight_layer_boards_from_the_same_model() {
    for layers in [6usize, 8usize] {
        let board = make_board(
            layers,
            &[
                ("A", 2.0, 5.0, vec![0]),
                ("A", 28.0, 5.0, vec![layers - 1]),
                ("B", 2.0, 9.0, vec![0]),
                ("B", 28.0, 9.5, vec![0]),
            ],
        );
        let rules = rules_for(&board);
        let plan = route_board(&board, &rules, &options()).unwrap();
        assert_eq!(plan.unrouted.len(), 0, "layers={layers}: {:?}", plan.unrouted);
        assert_eq!(plan.signal_layers.len(), layers);
        assert!(plan.tracks.iter().all(|t| t.layer < layers));
        assert!(plan.vias.iter().all(|v| v.layers.len() == layers));
        let issues = check_planned_clearance(&board, &plan, &rules);
        assert!(issues.is_empty(), "layers={layers}: {issues:?}");
    }
}

#[test]
fn plane_layers_are_excluded_from_signal_routing() {
    let board = make_board(
        4,
        &[("A", 2.0, 7.5, vec![0]), ("A", 28.0, 7.5, vec![0])],
    );
    let rules = compile_rules(
        &board,
        &Requirements::default(),
        &["In1.Cu".to_string(), "In2.Cu".to_string()],
    );
    let plan = route_board(&board, &rules, &options()).unwrap();
    assert_eq!(plan.signal_layers, vec![0, 3]);
    assert!(plan.tracks.iter().all(|t| t.layer == 0 || t.layer == 3));
    assert_eq!(plan.unrouted.len(), 0);
}

#[test]
fn routes_around_keepout_zone() {
    let mut board = make_board(
        2,
        &[("A", 2.0, 7.5, vec![0]), ("A", 28.0, 7.5, vec![0])],
    );
    board.zones.push(Zone {
        net: String::new(),
        layers: vec![0, 1],
        name: Some("wall".into()),
        keepout: true,
        clearance_mm: 0.5,
        polygon: vec![
            Point2::new(14.0, 0.5),
            Point2::new(16.0, 0.5),
            Point2::new(16.0, 10.0),
            Point2::new(14.0, 10.0),
        ],
        filled: vec![],
    });
    let rules = rules_for(&board);
    let plan = route_board(&board, &rules, &options()).unwrap();
    assert_eq!(plan.unrouted.len(), 0, "{:?}", plan.unrouted);
    let issues = check_planned_clearance(&board, &plan, &rules);
    assert!(issues.is_empty(), "{issues:?}");
    let merged = merge_plan_copper(&board, &plan);
    assert!(check_connectivity(&merged, true).iter().all(|c| c.connected));
}

#[test]
fn routing_is_deterministic_for_a_seed() {
    let board = make_board(
        4,
        &[
            ("A", 2.0, 5.0, vec![0]),
            ("A", 28.0, 5.0, vec![0]),
            ("B", 2.0, 9.0, vec![0]),
            ("B", 28.0, 9.0, vec![3]),
        ],
    );
    let rules = rules_for(&board);
    let p1 = route_board(&board, &rules, &options()).unwrap();
    let p2 = route_board(&board, &rules, &options()).unwrap();
    assert_eq!(
        serde_json::to_string(&p1.tracks).unwrap(),
        serde_json::to_string(&p2.tracks).unwrap()
    );
    assert_eq!(
        serde_json::to_string(&p1.vias).unwrap(),
        serde_json::to_string(&p2.vias).unwrap()
    );
}

#[test]
fn length_group_meander_tunes_skew_cleanly() {
    let board = make_board(
        2,
        &[
            ("A", 2.0, 5.0, vec![0]),
            ("A", 28.0, 5.0, vec![0]),
            ("B", 2.0, 11.0, vec![0]),
            ("B", 28.0, 11.0, vec![0]),
            ("B", 28.0, 13.0, vec![0]),
        ],
    );
    let mut rules = rules_for(&board);
    rules.length_groups = vec![LengthGroup {
        name: "pair".into(),
        nets: vec!["A".into(), "B".into()],
        min_length_mm: None,
        max_length_mm: None,
        max_skew_mm: Some(0.5),
        max_skew_ps: None,
    }];
    let plan = route_board(&board, &rules, &options()).unwrap();
    assert_eq!(plan.unrouted.len(), 0, "{:?}", plan.unrouted);
    let la = plan.stats.net_lengths_mm["A"];
    let lb = plan.stats.net_lengths_mm["B"];
    assert!((la - lb).abs() <= 0.5 + 1e-6, "A={la} B={lb}");
    assert!(plan.warnings.iter().any(|w| w.contains("meander")), "{:?}", plan.warnings);
    let issues = check_planned_clearance(&board, &plan, &rules);
    assert!(issues.is_empty(), "{issues:?}");
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    let check = report
        .checks
        .iter()
        .find(|c| c.name == "length_groups")
        .unwrap();
    assert!(check.ok, "{:?}", check.items);
}

#[test]
fn diff_pair_follower_hugs_partner_and_tunes_skew() {
    let board = make_board(
        2,
        &[
            ("A_P", 2.0, 6.0, vec![0]),
            ("A_P", 28.0, 6.0, vec![0]),
            ("A_N", 2.0, 7.0, vec![0]),
            ("A_N", 28.0, 7.0, vec![0]),
        ],
    );
    let mut req = Requirements::default();
    req.diff_pairs.push(DiffPairSpec {
        name: "A".into(),
        p_net: "A_P".into(),
        n_net: "A_N".into(),
        gap_mm: Some(0.2),
        max_skew_mm: Some(0.4),
        max_skew_ps: Some(50.0),
        max_uncoupled_mm: Some(3.0),
    });
    let rules = compile_rules(&board, &req, &[]);
    assert_eq!(rules.diff_pairs.len(), 1);
    assert!((rules.diff_pairs[0].gap_mm - 0.2).abs() < 1e-9);
    assert!(rules.length_groups.iter().any(|g| g.name == "diffpair:A"));
    assert!(rules
        .length_groups
        .iter()
        .any(|g| g.name == "diffpair-delay:A" && g.max_skew_ps == Some(50.0)));
    assert!(rules.rule("A_P").priority > rules.rule("A_N").priority);

    let plan = route_board(&board, &rules, &options()).unwrap();
    assert_eq!(plan.unrouted.len(), 0, "{:?}", plan.unrouted);
    let issues = check_planned_clearance(&board, &plan, &rules);
    assert!(issues.is_empty(), "{issues:?}");
    // The follower should run on the preferred row beside the partner (grid
    // 0.2 mm: partner row 6.1, snapped spacing 0.6 -> row 6.7), not at its
    // original pad row (7.1).
    let follower_rows: Vec<f64> = plan
        .tracks
        .iter()
        .filter(|t| t.net == "A_N")
        .flat_map(|t| t.points.iter().map(|p| p.y))
        .collect();
    let prows: Vec<f64> = plan
        .tracks
        .iter()
        .filter(|t| t.net == "A_P")
        .flat_map(|t| t.points.iter().map(|p| p.y))
        .collect();
    // The follower stays beside the partner within the pair spacing (grid-snapped).
    let min_gap = follower_rows
        .iter()
        .map(|ny| prows.iter().map(|py| (ny - py).abs()).fold(f64::INFINITY, f64::min))
        .fold(f64::INFINITY, f64::min);
    assert!(min_gap <= 0.95, "follower rows: {follower_rows:?} partner rows: {prows:?}");
    let lp = plan.stats.net_lengths_mm["A_P"];
    let ln = plan.stats.net_lengths_mm["A_N"];
    assert!((lp - ln).abs() <= 0.4 + 1e-6, "P={lp} N={ln}");
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    let check = report
        .checks
        .iter()
        .find(|c| c.name == "length_groups")
        .unwrap();
    assert!(check.ok, "{:?}", check.items);
    let dp = report
        .checks
        .iter()
        .find(|c| c.name == "diff_pairs")
        .expect("diff_pairs check present");
    assert!(dp.ok, "{:?}", dp.items);
}

#[test]
fn max_width_cap_applies_from_the_start() {
    let board = make_board(
        2,
        &[("A", 2.0, 7.5, vec![0]), ("A", 28.0, 7.5, vec![0])],
    );
    let mut rules = rules_for(&board);
    rules.neck_down_width_mm = Some(0.15);
    let mut opts = options();
    opts.max_width_mm = Some(0.15);
    let plan = route_board(&board, &rules, &opts).unwrap();
    assert_eq!(plan.unrouted.len(), 0);
    assert!(!plan.tracks.is_empty());
    assert!(plan.tracks.iter().all(|t| t.width <= 0.15 + 1e-9), "width cap not applied");
    let issues = check_planned_clearance(&board, &plan, &rules);
    assert!(issues.is_empty(), "{issues:?}");
}

#[test]
fn unroutable_net_is_reported_not_hidden() {
    let mut board = make_board(
        2,
        &[("A", 2.0, 7.5, vec![0]), ("A", 28.0, 7.5, vec![0])],
    );
    // Blanket keepout blocks the whole board.
    board.zones.push(Zone {
        net: String::new(),
        layers: vec![0, 1],
        name: None,
        keepout: true,
        clearance_mm: 0.5,
        polygon: vec![
            Point2::new(0.5, 0.5),
            Point2::new(29.5, 0.5),
            Point2::new(29.5, 14.5),
            Point2::new(0.5, 14.5),
        ],
        filled: vec![],
    });
    let rules = rules_for(&board);
    let plan = route_board(&board, &rules, &options()).unwrap();
    assert_eq!(plan.stats.nets_routed, 0);
    assert_eq!(plan.unrouted.len(), 1);
    assert_eq!(plan.unrouted[0].net, "A");
    assert!(!plan.unrouted[0].reason.is_empty());
}

#[test]
fn impedance_target_restricts_routing_layer_and_validates() {
    let board = make_board(
        4,
        &[
            ("RF", 2.0, 7.5, vec![1]),
            ("RF", 28.0, 7.5, vec![1]),
        ],
    );
    let req = Requirements {
        impedance: vec![ImpedanceRequirement {
            net: "RF".into(),
            layer: "In1.Cu".into(),
            target_ohm: 50.0,
            differential: None,
            gap_mm: None,
            tolerance_pct: Some(10.0),
            dielectric_height_mm: None,
            dielectric_er: None,
            copper_thickness_mm: None,
        }],
        ..Default::default()
    };
    let mut rules = compile_rules(&board, &req, &[]);
    rules.board_revision = board.revision.clone();
    let rule = rules.rule("RF");
    assert_eq!(rule.layers, Some(vec![1]));
    let imp = rule.impedance.as_ref().expect("impedance target compiled");
    assert_eq!(imp.layer_index, 1);
    assert!(
        rules
            .notes
            .iter()
            .any(|n| n.contains("routing restricted to layer In1.Cu")),
        "{:?}",
        rules.notes
    );
    let plan = route_board(&board, &rules, &options()).unwrap();
    assert_eq!(plan.unrouted.len(), 0, "{:?}", plan.unrouted);
    assert!(
        plan.tracks.iter().all(|t| t.layer == 1),
        "layers: {:?}",
        plan.tracks.iter().map(|t| t.layer).collect::<Vec<_>>()
    );
    assert!(plan.vias.is_empty());
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    let check = report
        .checks
        .iter()
        .find(|c| c.name == "impedance")
        .expect("impedance check present");
    assert!(check.ok, "{:?}", check.items);
}

#[test]
fn impedance_target_without_pad_on_target_layer_reports_unrouted() {
    let board = make_board(
        4,
        &[
            ("RF", 2.0, 7.5, vec![0]),
            ("RF", 28.0, 7.5, vec![0]),
            ("A", 2.0, 11.0, vec![0]),
            ("A", 28.0, 11.0, vec![0]),
        ],
    );
    let req = Requirements {
        impedance: vec![ImpedanceRequirement {
            net: "RF".into(),
            layer: "In1.Cu".into(),
            target_ohm: 50.0,
            differential: None,
            gap_mm: None,
            tolerance_pct: None,
            dielectric_height_mm: None,
            dielectric_er: None,
            copper_thickness_mm: None,
        }],
        ..Default::default()
    };
    let mut rules = compile_rules(&board, &req, &[]);
    rules.board_revision = board.revision.clone();
    let plan = route_board(&board, &rules, &options()).unwrap();
    assert_eq!(plan.stats.nets_routed, 1);
    assert_eq!(plan.unrouted.len(), 1);
    assert_eq!(plan.unrouted[0].net, "RF");
    assert!(
        plan.unrouted[0]
            .reason
            .contains("no pad on an allowed routing layer"),
        "{}",
        plan.unrouted[0].reason
    );
}

#[test]
fn max_width_cap_skips_protected_power_net() {
    let board = make_board(
        2,
        &[
            ("PWR", 2.0, 7.5, vec![0]),
            ("PWR", 28.0, 7.5, vec![0]),
        ],
    );
    let req = Requirements {
        power: vec![PowerRequirement {
            net: "PWR".into(),
            current_a: 1.0,
            copper_oz: Some(1.0),
            temp_rise_c: Some(10.0),
            external: Some(true),
            max_voltage_drop_mv: None,
        }],
        ..Default::default()
    };
    let mut rules = compile_rules(&board, &req, &[]);
    rules.board_revision = board.revision.clone();
    rules.neck_down_width_mm = Some(0.15);
    let min_required = rules.rule("PWR").width_mm;
    assert!(min_required > 0.25, "required={min_required}");
    let mut opts = options();
    opts.max_width_mm = Some(0.15);
    let plan = route_board(&board, &rules, &opts).unwrap();
    assert_eq!(plan.unrouted.len(), 0, "{:?}", plan.unrouted);
    assert!(!plan.tracks.is_empty());
    assert!(
        plan.tracks
            .iter()
            .all(|t| t.width + 1e-6 >= min_required),
        "protected power net was capped: widths {:?}",
        plan.tracks.iter().map(|t| t.width).collect::<Vec<_>>()
    );
}

#[test]
fn diff_pair_follower_places_symmetric_vias_near_partner_vias() {
    let mut board = make_board(
        4,
        &[
            ("A_P", 2.0, 7.0, vec![0]),
            ("A_P", 28.0, 7.0, vec![0]),
            ("A_N", 2.0, 7.8, vec![0]),
            ("A_N", 28.0, 7.8, vec![0]),
        ],
    );
    // Block F.Cu across the middle so the pair must change layers on both sides.
    board.zones.push(Zone {
        net: String::new(),
        layers: vec![0],
        name: Some("cut".into()),
        keepout: true,
        clearance_mm: 0.0,
        polygon: vec![
            Point2::new(10.0, 0.0),
            Point2::new(15.0, 0.0),
            Point2::new(15.0, 15.0),
            Point2::new(10.0, 15.0),
        ],
        filled: vec![],
    });
    let mut req = Requirements::default();
    req.diff_pairs.push(DiffPairSpec {
        name: "A".into(),
        p_net: "A_P".into(),
        n_net: "A_N".into(),
        gap_mm: Some(0.2),
        max_skew_mm: Some(0.6),
        max_skew_ps: None,
        max_uncoupled_mm: None,
    });
    let mut rules = compile_rules(&board, &req, &[]);
    rules.board_revision = board.revision.clone();
    let mut opts = options();
    opts.max_iterations = 8;
    let plan = route_board(&board, &rules, &opts).unwrap();
    assert_eq!(plan.unrouted.len(), 0, "{:?}", plan.unrouted);
    let p_vias: Vec<&seda_routing_core::Via> = plan.vias.iter().filter(|v| v.net == "A_P").collect();
    let n_vias: Vec<&seda_routing_core::Via> = plan.vias.iter().filter(|v| v.net == "A_N").collect();
    assert!(!p_vias.is_empty(), "P should change layers around the cutout");
    assert_eq!(p_vias.len(), n_vias.len(), "P/N via counts should match");
    for pv in &p_vias {
        let nearest = n_vias
            .iter()
            .map(|nv| ((nv.x - pv.x).powi(2) + (nv.y - pv.y).powi(2)).sqrt())
            .fold(f64::INFINITY, f64::min);
        assert!(nearest <= 1.2, "partner via too far: {nearest:.2} mm");
    }
    let issues = check_planned_clearance(&board, &plan, &rules);
    assert!(issues.is_empty(), "{issues:?}");
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    let dp = report
        .checks
        .iter()
        .find(|c| c.name == "diff_pairs")
        .expect("diff_pairs check present");
    assert!(dp.ok, "{:?}", dp.items);
}

#[test]
fn length_delay_group_is_tuned_with_meander() {
    let board = make_board(
        4,
        &[
            ("A", 2.0, 5.0, vec![0]),
            ("A", 28.0, 5.0, vec![0]),
            ("B", 2.0, 10.0, vec![1]),
            ("B", 28.0, 10.0, vec![1]),
        ],
    );
    let mut rules = rules_for(&board);
    // Force A onto outer F.Cu (microstrip) and B onto inner In1.Cu (stripline)
    // so equal geometric lengths have different propagation delays.
    rules.nets.get_mut("A").unwrap().layers = Some(vec![0]);
    rules.nets.get_mut("B").unwrap().layers = Some(vec![1]);
    rules.length_groups = vec![LengthGroup {
        name: "timed".into(),
        nets: vec!["A".into(), "B".into()],
        min_length_mm: None,
        max_length_mm: None,
        max_skew_mm: None,
        max_skew_ps: Some(5.0),
    }];
    let plan = route_board(&board, &rules, &options()).unwrap();
    assert_eq!(plan.unrouted.len(), 0, "{:?}", plan.unrouted);
    assert!(
        plan.warnings.iter().any(|w| w.contains("meander")),
        "{:?}",
        plan.warnings
    );
    let issues = check_planned_clearance(&board, &plan, &rules);
    assert!(issues.is_empty(), "{issues:?}");
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    let check = report
        .checks
        .iter()
        .find(|c| c.name == "length_delays")
        .expect("length_delays check present");
    assert!(check.ok, "{:?}", check.items);
}

#[test]
fn crosstalk_victim_routing_avoids_aggressor_parallel_band() {
    let board = make_board(
        2,
        &[
            ("A", 2.0, 6.0, vec![0]),
            ("A", 28.0, 6.0, vec![0]),
            ("B", 2.0, 8.0, vec![0]),
            ("B", 28.0, 8.0, vec![0]),
        ],
    );
    let req = Requirements {
        crosstalk: vec![CrosstalkRequirement {
            net: "A".into(),
            max_parallel_mm: 10.0,
            spacing_mm: Some(2.5),
            aggressor_nets: vec![],
        }],
        ..Default::default()
    };
    let mut rules = compile_rules(&board, &req, &[]);
    rules.board_revision = board.revision.clone();
    // Route aggressor B first so victim A's crosstalk mask sees it.
    rules.nets.get_mut("B").unwrap().priority = 40;
    let plan = route_board(&board, &rules, &options()).unwrap();
    assert_eq!(plan.unrouted.len(), 0, "{:?}", plan.unrouted);
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    let check = report
        .checks
        .iter()
        .find(|c| c.name == "crosstalk")
        .expect("crosstalk check present");
    assert!(check.ok, "{:?}", check.items);
}

#[test]
fn override_layers_restrict_router_and_auto_diff_pair_opt_out() {
    let board = make_board(
        2,
        &[
            ("A", 2.0, 7.5, vec![0, 1]),
            ("A", 28.0, 7.5, vec![0, 1]),
            ("XTAL_P", 2.0, 11.0, vec![0]),
            ("XTAL_P", 28.0, 11.0, vec![0]),
            ("XTAL_N", 2.0, 12.0, vec![0]),
            ("XTAL_N", 28.0, 12.0, vec![0]),
        ],
    );
    let req = Requirements {
        overrides: vec![seda_routing_core::RuleOverride {
            net: "A".into(),
            layers: Some(vec!["B.Cu".into()]),
            ..Default::default()
        }],
        auto_diff_pairs: Some(false),
        ..Default::default()
    };
    let mut rules = compile_rules(&board, &req, &[]);
    rules.board_revision = board.revision.clone();
    assert_eq!(rules.rule("A").layers, Some(vec![1]));
    assert!(rules.diff_pairs.is_empty());
    let plan = route_board(&board, &rules, &options()).unwrap();
    assert_eq!(plan.unrouted.len(), 0, "{:?}", plan.unrouted);
    let a_tracks: Vec<_> = plan.tracks.iter().filter(|t| t.net == "A").collect();
    assert!(!a_tracks.is_empty());
    assert!(a_tracks.iter().all(|t| t.layer == 1));

    let mut req_excl = Requirements::default();
    req_excl.exclude_diff_pairs = vec!["XTAL_P".into()];
    let rules_excl = compile_rules(&board, &req_excl, &[]);
    assert!(rules_excl.diff_pairs.is_empty());
    let rules_auto = compile_rules(&board, &Requirements::default(), &[]);
    assert!(rules_auto.diff_pairs.iter().any(|p| p.name == "XTAL"));
}

#[test]
fn include_nets_reroutes_selected_net_and_preserves_others() {
    let mut board = make_board(
        2,
        &[
            ("A", 2.0, 7.5, vec![0]),
            ("A", 28.0, 7.5, vec![0]),
            ("B", 2.0, 10.5, vec![0]),
            ("B", 28.0, 10.5, vec![0]),
        ],
    );
    let rules = rules_for(&board);
    let initial = route_board(&board, &rules, &options()).unwrap();
    assert_eq!(initial.unrouted.len(), 0);
    board.tracks.extend(initial.tracks.iter().cloned());
    board.vias.extend(initial.vias.iter().cloned());

    // Default call on a routed board refuses with a re-route hint.
    let err = route_board(&board, &rules, &options()).unwrap_err().to_string();
    assert!(err.contains("no_skip_existing"), "{err}");

    // Incremental: only B is re-routed; A's existing copper is preserved.
    let mut inc = options();
    inc.include_nets = vec!["B*".into()];
    let plan = route_board(&board, &rules, &inc).unwrap();
    assert_eq!(plan.stats.nets_routed, 1);
    assert_eq!(plan.stats.nets_skipped_filter, 1);
    assert!(!plan.tracks.is_empty());
    assert!(plan.tracks.iter().all(|t| t.net == "B"));
    assert!(plan.vias.iter().all(|v| v.net == "B"));
    assert!(plan.warnings.iter().any(|w| w.contains("net filter")));
    let issues = check_planned_clearance(&board, &plan, &rules);
    assert!(issues.is_empty(), "{issues:?}");
    let merged = merge_plan_copper(&board, &plan);
    assert_eq!(merged.tracks.iter().filter(|t| t.net == "A").count(), board.tracks.iter().filter(|t| t.net == "A").count());
    let conn = check_connectivity(&merged, true);
    assert!(conn.iter().all(|c| c.connected), "{conn:?}");
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    assert!(report.ok, "{report:?}");

    // Exclude filter on an unrouted board routes only the non-excluded net.
    let fresh = make_board(
        2,
        &[
            ("A", 2.0, 7.5, vec![0]),
            ("A", 28.0, 7.5, vec![0]),
            ("B", 2.0, 10.5, vec![0]),
            ("B", 28.0, 10.5, vec![0]),
        ],
    );
    let mut ex = options();
    ex.exclude_nets = vec!["B".into()];
    let plan_ex = route_board(&fresh, &rules_for(&fresh), &ex).unwrap();
    assert_eq!(plan_ex.stats.nets_routed, 1);
    assert_eq!(plan_ex.stats.nets_skipped_filter, 1);
    assert!(plan_ex.tracks.iter().all(|t| t.net == "A"));

    // A filter that matches nothing reports a clear error.
    let mut none = options();
    none.include_nets = vec!["NOPE*".into()];
    let err = route_board(&fresh, &rules_for(&fresh), &none).unwrap_err().to_string();
    assert!(err.contains("include_nets"), "{err}");
}

#[test]
fn fine_pitch_pad_exit_gets_narrow_pad_entry_stub() {
    let mut board = make_board(
        2,
        &[
            ("A", 2.0, 5.0, vec![0]),
            ("A", 18.0, 5.0, vec![0]),
            ("B", 2.0, 5.4, vec![0]),
            ("B", 2.0, 12.0, vec![0]),
        ],
    );
    for p in &mut board.pads {
        p.geometry = build_pad_geometry("circle", p.x, p.y, 0.2, 0.2, 0.0, 0.0, 0.0);
    }
    let req = Requirements {
        overrides: vec![
            RuleOverride {
                net: "A".into(),
                width_mm: Some(0.33),
                clearance_mm: Some(0.12),
                ..Default::default()
            },
            RuleOverride {
                net: "B".into(),
                clearance_mm: Some(0.15),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let mut rules = compile_rules(&board, &req, &[]);
    rules.board_revision = board.revision.clone();
    let opts = RouteOptions {
        grid_mm: Some(0.1),
        max_iterations: 8,
        ..RouteOptions::default()
    };
    let plan = route_board(&board, &rules, &opts).unwrap();
    assert_eq!(plan.unrouted.len(), 0, "{:?}", plan.unrouted);
    assert!(
        plan.warnings.iter().any(|w| w.contains("pad-entry neck-down")),
        "{:?}",
        plan.warnings
    );
    let a_stub = plan
        .tracks
        .iter()
        .find(|t| t.net == "A" && t.pad_entry)
        .expect("expected a narrowed pad-entry stub for net A");
    assert!(a_stub.width < 0.33 - 1e-6, "stub width {}", a_stub.width);
    assert!(a_stub.width + 1e-9 >= board.rules.min_track_width);
    let a_trunk: Vec<_> = plan
        .tracks
        .iter()
        .filter(|t| t.net == "A" && !t.pad_entry)
        .collect();
    assert!(!a_trunk.is_empty());
    assert!(a_trunk.iter().all(|t| (t.width - 0.33).abs() < 1e-9));
    let issues = check_planned_clearance(&board, &plan, &rules);
    assert!(issues.is_empty(), "{issues:?}");
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    assert!(report.ok, "{report:?}");
}

#[test]
fn full_reroute_ignores_old_copper_of_replaced_nets() {
    let mut board = make_board(
        2,
        &[
            ("A", 2.0, 5.0, vec![0]),
            ("A", 18.0, 5.0, vec![0]),
            ("B", 2.0, 8.0, vec![0]),
            ("B", 18.0, 8.0, vec![0]),
        ],
    );
    let rules = rules_for(&board);
    // Stale old copper: A's old route runs along B's pad row and vice versa.
    board.tracks.push(seda_routing_core::Track {
        net: "A".into(),
        layer: 0,
        width: 0.2,
        points: vec![Point2::new(2.0, 8.0), Point2::new(18.0, 8.0)],
        uuid: None,
        pad_entry: false,
    });
    board.tracks.push(seda_routing_core::Track {
        net: "B".into(),
        layer: 0,
        width: 0.2,
        points: vec![Point2::new(2.0, 5.0), Point2::new(18.0, 5.0)],
        uuid: None,
        pad_entry: false,
    });
    let mut opts = options();
    opts.skip_existing = false;
    let plan = route_board(&board, &rules, &opts).unwrap();
    assert_eq!(plan.unrouted.len(), 0, "{:?}", plan.unrouted);
    assert!(plan.replaced_nets.iter().any(|n| n == "A"));
    assert!(plan.replaced_nets.iter().any(|n| n == "B"));
    let issues = check_planned_clearance(&board, &plan, &rules);
    assert!(issues.is_empty(), "{issues:?}");
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    assert!(report.ok, "{report:?}");
}

#[test]
fn auto_stitching_adds_plane_return_via_for_critical_net_vias() {
    let mut board = make_board(
        4,
        &[
            ("A_P", 2.0, 5.0, vec![0]),
            ("A_P", 28.0, 5.0, vec![3]),
            ("A_N", 2.0, 8.0, vec![0]),
            ("A_N", 28.0, 8.0, vec![3]),
        ],
    );
    board.zones.push(Zone {
        net: "GND".into(),
        layers: vec![1, 2],
        name: Some("gnd-plane".into()),
        keepout: false,
        clearance_mm: 0.2,
        polygon: vec![
            Point2::new(0.0, 0.0),
            Point2::new(30.0, 0.0),
            Point2::new(30.0, 15.0),
            Point2::new(0.0, 15.0),
        ],
        filled: vec![],
    });
    let plane_names = vec!["In1.Cu".to_string(), "In2.Cu".to_string()];
    let mut rules = compile_rules(&board, &Requirements::default(), &plane_names);
    rules.board_revision = board.revision.clone();
    assert_eq!(rules.plane_layers, vec![1, 2]);
    assert!(rules.diff_pairs.iter().any(|p| p.name == "A"));
    let plan = route_board(&board, &rules, &options()).unwrap();
    assert_eq!(plan.unrouted.len(), 0, "{:?}", plan.unrouted);
    assert!(plan.vias.iter().any(|v| v.net == "A_P" || v.net == "A_N"));
    assert!(
        plan.vias.iter().any(|v| v.net == "GND"),
        "expected auto GND stitching via: {:?}",
        plan.vias
    );
    assert!(plan
        .warnings
        .iter()
        .any(|w| w.contains("auto stitching")));
    let issues = check_planned_clearance(&board, &plan, &rules);
    assert!(issues.is_empty(), "{issues:?}");
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    assert!(report.ok, "{report:?}");

    // Disabled: no stitching via is added and reference_planes reports the gap.
    let opts = RouteOptions {
        auto_stitch_vias: false,
        ..options()
    };
    let plan2 = route_board(&board, &rules, &opts).unwrap();
    assert!(!plan2.vias.iter().any(|v| v.net == "GND"));
    let report2 = validate_plan(&board, &rules, None, Some(&plan2), &[]);
    let rp = report2
        .checks
        .iter()
        .find(|c| c.name == "reference_planes")
        .expect("reference_planes check");
    assert!(!rp.ok, "{rp:?}");
}

#[test]
fn microvia_and_blind_via_transitions_are_generated() {
    // Adjacent-layer microvia: pads on F.Cu and In1.Cu.
    let board = make_board(
        4,
        &[("A", 2.0, 5.0, vec![0]), ("A", 28.0, 5.0, vec![1])],
    );
    let rules = rules_for(&board);
    let opts = RouteOptions {
        grid_mm: Some(0.2),
        max_iterations: 4,
        microvias: true,
        ..RouteOptions::default()
    };
    let plan = route_board(&board, &rules, &opts).unwrap();
    assert_eq!(plan.unrouted.len(), 0, "{:?}", plan.unrouted);
    let micros: Vec<_> = plan
        .vias
        .iter()
        .filter(|v| v.kind == ViaKind::Micro)
        .collect();
    assert!(!micros.is_empty(), "expected microvia: {:?}", plan.vias);
    assert!(micros.iter().all(|v| v.layers == vec![0, 1]));
    let issues = check_planned_clearance(&board, &plan, &rules);
    assert!(issues.is_empty(), "{issues:?}");
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    assert!(report.ok, "{report:?}");

    // Explicit blind pair F.Cu..In2.Cu.
    let board2 = make_board(
        4,
        &[("B", 2.0, 5.0, vec![0]), ("B", 28.0, 5.0, vec![2])],
    );
    let rules2 = rules_for(&board2);
    let opts2 = RouteOptions {
        grid_mm: Some(0.2),
        max_iterations: 4,
        via_pairs: vec![(0, 2)],
        ..RouteOptions::default()
    };
    let plan2 = route_board(&board2, &rules2, &opts2).unwrap();
    assert_eq!(plan2.unrouted.len(), 0, "{:?}", plan2.unrouted);
    assert!(
        plan2
            .vias
            .iter()
            .any(|v| v.kind == ViaKind::Blind && v.layers == vec![0, 1, 2]),
        "expected blind via span 0..2: {:?}",
        plan2.vias
    );
    let issues2 = check_planned_clearance(&board2, &plan2, &rules2);
    assert!(issues2.is_empty(), "{issues2:?}");
    let report2 = validate_plan(&board2, &rules2, None, Some(&plan2), &[]);
    assert!(report2.ok, "{report2:?}");
}

#[test]
fn critical_net_avoids_reference_plane_void() {
    let mut board = make_board(
        4,
        &[("RF", 2.0, 5.0, vec![0]), ("RF", 26.0, 5.0, vec![0])],
    );
    let outline = vec![
        Point2::new(0.0, 0.0),
        Point2::new(30.0, 0.0),
        Point2::new(30.0, 15.0),
        Point2::new(0.0, 15.0),
    ];
    // In1.Cu GND plane fill covers the whole board except a void x=10..20, y=0..10;
    // the bridge strip y=10..15 connects the left and right halves.
    board.zones.push(Zone {
        net: "GND".into(),
        layers: vec![1],
        name: Some("gnd-plane".into()),
        keepout: false,
        clearance_mm: 0.2,
        polygon: outline,
        filled: vec![
            seda_routing_core::ZoneFill {
                layer: 1,
                polygon: vec![
                    Point2::new(0.0, 0.0),
                    Point2::new(10.0, 0.0),
                    Point2::new(10.0, 15.0),
                    Point2::new(0.0, 15.0),
                ],
            },
            seda_routing_core::ZoneFill {
                layer: 1,
                polygon: vec![
                    Point2::new(20.0, 0.0),
                    Point2::new(30.0, 0.0),
                    Point2::new(30.0, 15.0),
                    Point2::new(20.0, 15.0),
                ],
            },
            seda_routing_core::ZoneFill {
                layer: 1,
                polygon: vec![
                    Point2::new(10.0, 10.0),
                    Point2::new(20.0, 10.0),
                    Point2::new(20.0, 15.0),
                    Point2::new(10.0, 15.0),
                ],
            },
        ],
    });
    let req = Requirements {
        impedance: vec![ImpedanceRequirement {
            net: "RF".into(),
            layer: "F.Cu".into(),
            target_ohm: 50.0,
            differential: None,
            gap_mm: None,
            tolerance_pct: Some(10.0),
            dielectric_height_mm: Some(0.2),
            dielectric_er: Some(4.5),
            copper_thickness_mm: Some(0.035),
        }],
        ..Default::default()
    };
    let plane_names = vec!["In1.Cu".to_string()];
    let mut rules = compile_rules(&board, &req, &plane_names);
    rules.board_revision = board.revision.clone();
    let opts = RouteOptions {
        grid_mm: Some(0.2),
        max_iterations: 6,
        ..RouteOptions::default()
    };
    let plan = route_board(&board, &rules, &opts).unwrap();
    assert_eq!(plan.unrouted.len(), 0, "{:?}", plan.unrouted);
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    let rp = report
        .checks
        .iter()
        .find(|c| c.name == "reference_planes")
        .expect("reference_planes check");
    assert!(rp.ok, "plane-avoiding route must stay on plane copper: {rp:?}");

    // Disabled: straight F.Cu track crosses the void -> validation fails.
    let opts_off = RouteOptions {
        avoid_plane_voids: false,
        ..opts
    };
    let plan2 = route_board(&board, &rules, &opts_off).unwrap();
    let report2 = validate_plan(&board, &rules, None, Some(&plan2), &[]);
    let rp2 = report2
        .checks
        .iter()
        .find(|c| c.name == "reference_planes")
        .expect("reference_planes check");
    assert!(!rp2.ok, "expected straight route to cross plane void: {rp2:?}");
}

#[test]
fn microvia_ignores_copper_on_unspanned_layers() {
    let mut board = make_board(
        4,
        &[
            ("A", 2.0, 5.0, vec![0]),
            ("A", 18.0, 5.0, vec![1]),
            ("B", 15.0, 7.5, vec![3]),
        ],
    );
    // Huge foreign copper only on B.Cu (layer 3): blocks every through via
    // (which spans all layers) but must not block an F.Cu..In1.Cu microvia.
    if let Some(bpad) = board.pads.iter_mut().find(|p| p.net == "B") {
        bpad.geometry = build_pad_geometry("roundrect", 15.0, 7.5, 29.0, 14.0, 0.0, 0.0, 0.0);
    }
    let rules = rules_for(&board);
    let opts_through = RouteOptions {
        grid_mm: Some(0.2),
        max_iterations: 4,
        ..RouteOptions::default()
    };
    let plan_through = route_board(&board, &rules, &opts_through).unwrap();
    assert!(
        !plan_through.unrouted.is_empty(),
        "through-via-only route should be blocked by B.Cu copper: {:?}",
        plan_through.vias
    );

    let opts = RouteOptions {
        grid_mm: Some(0.2),
        max_iterations: 6,
        microvias: true,
        ..RouteOptions::default()
    };
    let plan = route_board(&board, &rules, &opts).unwrap();
    assert_eq!(plan.unrouted.len(), 0, "{:?}", plan.unrouted);
    assert!(
        plan.vias.iter().any(|v| v.kind == ViaKind::Micro),
        "expected microvia: {:?}",
        plan.vias
    );
    let issues = check_planned_clearance(&board, &plan, &rules);
    assert!(issues.is_empty(), "{issues:?}");
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    assert!(report.ok, "{report:?}");
}

#[test]
fn blind_via_pair_ignores_copper_on_unspanned_layers() {
    let mut board = make_board(
        4,
        &[
            ("A", 2.0, 5.0, vec![0]),
            ("A", 18.0, 5.0, vec![2]),
            ("B", 15.0, 7.5, vec![3]),
        ],
    );
    // Huge foreign copper only on B.Cu (layer 3): blocks every through via
    // (which spans all layers) but must not block an F.Cu..In2.Cu blind pair.
    if let Some(bpad) = board.pads.iter_mut().find(|p| p.net == "B") {
        bpad.geometry = build_pad_geometry("roundrect", 15.0, 7.5, 29.0, 14.0, 0.0, 0.0, 0.0);
    }
    let rules = rules_for(&board);
    let opts_through = RouteOptions {
        grid_mm: Some(0.2),
        max_iterations: 4,
        ..RouteOptions::default()
    };
    let plan_through = route_board(&board, &rules, &opts_through).unwrap();
    assert!(
        !plan_through.unrouted.is_empty(),
        "through-via-only route should be blocked by B.Cu copper: {:?}",
        plan_through.vias
    );

    let opts = RouteOptions {
        grid_mm: Some(0.2),
        max_iterations: 6,
        via_pairs: vec![(0, 2)],
        ..RouteOptions::default()
    };
    let plan = route_board(&board, &rules, &opts).unwrap();
    assert_eq!(plan.unrouted.len(), 0, "{:?}", plan.unrouted);
    assert!(
        plan.vias
            .iter()
            .any(|v| v.kind == ViaKind::Blind && v.layers == vec![0, 1, 2]),
        "expected blind via span 0..2: {:?}",
        plan.vias
    );
    assert!(
        !plan.vias.iter().any(|v| v.layers.contains(&3)),
        "blind pair must not span B.Cu: {:?}",
        plan.vias
    );
    let issues = check_planned_clearance(&board, &plan, &rules);
    assert!(issues.is_empty(), "{issues:?}");
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    assert!(report.ok, "{report:?}");
}

#[test]
fn router_avoids_placing_vias_inside_smd_pads_by_default() {
    let board = make_board(
        4,
        &[
            ("A", 2.0, 7.5, vec![0]),
            ("A", 28.0, 7.5, vec![2]),
        ],
    );
    let rules = rules_for(&board);
    let opts = RouteOptions {
        grid_mm: Some(0.2),
        max_iterations: 6,
        ..RouteOptions::default()
    };
    let plan = route_board(&board, &rules, &opts).unwrap();
    assert_eq!(plan.unrouted.len(), 0, "{:?}", plan.unrouted);
    assert!(!plan.vias.is_empty(), "cross-layer route needs a via");
    for via in &plan.vias {
        let vc = Point2::new(via.x, via.y);
        for pad in &board.pads {
            let on_span = pad.layers.iter().any(|l| via.layers.contains(l));
            if on_span {
                assert!(
                    pad.geometry.distance_point(vc) + 1e-6 >= via.drill * 0.5,
                    "via {:?} drill overlaps SMD pad {}",
                    via,
                    pad.id
                );
            }
        }
    }
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    let check = report
        .checks
        .iter()
        .find(|c| c.name == "via_in_pad")
        .expect("via_in_pad check");
    assert!(check.ok, "{check:?}");
    assert!(report.ok, "{report:?}");
}
