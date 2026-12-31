//! Validator tests: connectivity through tracks/vias and planned-clearance audit.

use seda_routing_core::{
    build_pad_geometry, compile_rules, Board, CopperLayer, CrosstalkRequirement, CustomDruRule,
    DesignRules, DiffPairSpec, ImpedanceRequirement, LengthGroup, Net, Pad, Point2,
    PowerRequirement, Requirements, ResolvedDiffPair, RoutePlan, RouteRules, RouteStats,
    RuleOverride, Track, Via, Zone, ZoneFill, SCHEMA_VERSION,
};
use seda_routing_validate::{check_connectivity, check_planned_clearance, validate_plan};

fn board_with_pads(pad_specs: &[(&str, &str, &str, f64, f64, Vec<usize>)]) -> Board {
    let copper_layers = vec![
        CopperLayer { name: "F.Cu".into(), stack_index: 0, thickness_mm: 0.035, role: seda_routing_core::LayerRole::Signal },
        CopperLayer { name: "B.Cu".into(), stack_index: 1, thickness_mm: 0.035, role: seda_routing_core::LayerRole::Signal },
    ];
    let pads: Vec<Pad> = pad_specs
        .iter()
        .map(|(reference, number, net, x, y, layers)| Pad {
            id: format!("{reference}.{number}"),
            reference: reference.to_string(),
            number: number.to_string(),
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
        .filter(|(name, _)| !name.is_empty())
        .map(|(name, pads)| Net { name, pads })
        .collect();
    Board {
        schema: SCHEMA_VERSION.into(),
        source: "synthetic".into(),
        revision: "rev-val".into(),
        kicad_version: None,
        generator_version: None,
        thickness_mm: 1.6,
        copper_layers,
        stackup: vec![],
        outline: vec![vec![
            Point2::new(0.0, 0.0),
            Point2::new(20.0, 0.0),
            Point2::new(20.0, 10.0),
            Point2::new(0.0, 10.0),
        ]],
        outline_closed: true,
        footprints: vec![],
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

fn empty_plan() -> RoutePlan {
    RoutePlan {
        schema: SCHEMA_VERSION.into(),
        board_revision: "rev-val".into(),
        seed: 1,
        grid_mm: 0.2,
        signal_layers: vec![0, 1],
        replaced_nets: vec![],
        tracks: vec![],
        vias: vec![],
        unrouted: vec![],
        stats: RouteStats::default(),
        warnings: vec![],
    }
}

fn track(net: &str, layer: usize, width: f64, pts: &[(f64, f64)]) -> Track {
    Track {
        net: net.into(),
        layer,
        width,
        points: pts.iter().map(|(x, y)| Point2::new(*x, *y)).collect(),
        uuid: None,
        pad_entry: false,
    }
}

#[test]
fn track_connectivity_requires_real_copper_contact() {
    let board = board_with_pads(&[("U1", "1", "A", 2.0, 5.0, vec![0]), ("U1", "2", "A", 18.0, 5.0, vec![0])]);
    // No copper -> disconnected.
    assert!(!check_connectivity(&board, true)[0].connected);
    // Partial track -> disconnected.
    let mut b = board.clone();
    b.tracks.push(track("A", 0, 0.2, &[(2.0, 5.0), (10.0, 5.0)]));
    assert!(!check_connectivity(&b, true)[0].connected);
    // Full track -> connected.
    b.tracks.push(track("A", 0, 0.2, &[(10.0, 5.0), (18.0, 5.0)]));
    assert!(check_connectivity(&b, true)[0].connected);
}

#[test]
fn via_connects_layers_and_hole_spacing_is_checked() {
    let board = board_with_pads(&[("U1", "1", "A", 2.0, 5.0, vec![0]), ("U1", "2", "A", 18.0, 5.0, vec![0])]);
    let mut b = board.clone();
    // Route on F.Cu to the middle, via, route on B.Cu, via back.
    b.tracks.push(track("A", 0, 0.2, &[(2.0, 5.0), (8.0, 5.0)]));
    b.tracks.push(track("A", 1, 0.2, &[(8.0, 5.0), (12.0, 5.0)]));
    b.tracks.push(track("A", 0, 0.2, &[(12.0, 5.0), (18.0, 5.0)]));
    b.vias.push(Via { net: "A".into(), x: 8.0, y: 5.0, diameter: 0.6, drill: 0.3, layers: vec![0, 1], uuid: None, kind: Default::default() });
    b.vias.push(Via { net: "A".into(), x: 12.0, y: 5.0, diameter: 0.6, drill: 0.3, layers: vec![0, 1], uuid: None, kind: Default::default() });
    assert!(check_connectivity(&b, true)[0].connected);

    // Without the vias the B.Cu middle segment is isolated.
    let mut c = b.clone();
    c.vias.clear();
    assert!(!check_connectivity(&c, true)[0].connected);

    // Same-net vias closer than hole clearance are flagged by the plan audit.
    let mut rules = compile_rules(&board, &Requirements::default(), &[]);
    rules.board_revision = board.revision.clone();
    let mut plan = empty_plan();
    plan.tracks.push(track("A", 0, 0.2, &[(2.0, 5.0), (8.0, 5.0)]));
    plan.tracks.push(track("A", 1, 0.2, &[(8.0, 5.0), (8.3, 5.0)]));
    plan.tracks.push(track("A", 0, 0.2, &[(8.3, 5.0), (18.0, 5.0)]));
    plan.vias.push(Via { net: "A".into(), x: 8.0, y: 5.0, diameter: 0.6, drill: 0.3, layers: vec![0, 1], uuid: None, kind: Default::default() });
    plan.vias.push(Via { net: "A".into(), x: 8.3, y: 5.0, diameter: 0.6, drill: 0.3, layers: vec![0, 1], uuid: None, kind: Default::default() });
    let issues = check_planned_clearance(&board, &plan, &rules);
    assert!(issues.iter().any(|i| i.starts_with("hole:")), "{issues:?}");
}

#[test]
fn planned_clearance_audit_catches_foreign_pad_and_thin_track() {
    let board = board_with_pads(&[
        ("U1", "1", "A", 2.0, 5.0, vec![0]),
        ("U1", "2", "A", 18.0, 5.0, vec![0]),
        ("U2", "1", "B", 10.0, 5.0, vec![0]),
        ("U2", "2", "B", 10.0, 8.0, vec![0]),
    ]);
    let mut rules: RouteRules = compile_rules(&board, &Requirements::default(), &[]);
    rules.board_revision = board.revision.clone();
    let rule = rules.rule("A").clone();
    let mut plan = empty_plan();
    // Straight path through foreign pad U2.1 and too thin.
    plan.tracks.push(track("A", 0, rule.width_mm * 0.5, &[(2.0, 5.0), (18.0, 5.0)]));
    let issues = check_planned_clearance(&board, &plan, &rules);
    assert!(issues.iter().any(|i| i.starts_with("width:")), "{issues:?}");
    assert!(issues.iter().any(|i| i.starts_with("clearance:")), "{issues:?}");

    // Clean detour at full width has no findings.
    let mut clean = empty_plan();
    clean.tracks.push(track(
        "A",
        0,
        rule.width_mm,
        &[(2.0, 5.0), (2.0, 2.0), (18.0, 2.0), (18.0, 5.0)],
    ));
    let issues = check_planned_clearance(&board, &clean, &rules);
    assert!(issues.is_empty(), "{issues:?}");
}

#[test]
fn planned_track_keeps_hole_clearance_to_drilled_and_npth_pads() {
    let mut board = board_with_pads(&[
        ("U1", "1", "A", 2.0, 5.0, vec![0]),
        ("U1", "2", "A", 18.0, 5.0, vec![0]),
        ("H1", "1", "", 10.0, 5.0, vec![]),
    ]);
    // Turn the third pad into a 1.0 mm NPTH hole (no copper layers).
    if let Some(h) = board.pads.iter_mut().find(|p| p.reference == "H1") {
        h.drill_mm = 1.0;
        h.smd = false;
    }
    board.nets.retain(|n| n.name != "");
    let mut rules = compile_rules(&board, &Requirements::default(), &[]);
    rules.board_revision = board.revision.clone();
    let mut plan = empty_plan();
    plan.tracks
        .push(track("A", 0, 0.2, &[(2.0, 5.0), (18.0, 5.0)]));
    let issues = check_planned_clearance(&board, &plan, &rules);
    assert!(issues.iter().any(|i| i.starts_with("hole:") && i.contains("H1")), "{issues:?}");

    // A clean detour around the hole has no hole finding.
    let mut clean = empty_plan();
    clean.tracks.push(track(
        "A",
        0,
        0.2,
        &[(2.0, 5.0), (2.0, 2.0), (18.0, 2.0), (18.0, 5.0)],
    ));
    let issues = check_planned_clearance(&board, &clean, &rules);
    assert!(issues.iter().all(|i| !i.starts_with("hole:")), "{issues:?}");
}

#[test]
fn neck_down_floor_accepts_narrow_tracks_and_reports_them() {
    let board = board_with_pads(&[
        ("U1", "1", "A", 2.0, 5.0, vec![0]),
        ("U1", "2", "A", 18.0, 5.0, vec![0]),
    ]);
    let mut rules = compile_rules(&board, &Requirements::default(), &[]);
    rules.board_revision = board.revision.clone();
    let full_width = rules.rule("A").width_mm;
    let narrow = (full_width * 0.75 * 1000.0).round() / 1000.0;
    let mut plan = empty_plan();
    plan.tracks
        .push(track("A", 0, narrow, &[(2.0, 5.0), (18.0, 5.0)]));

    // Without neck-down the narrow track violates the netclass width.
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    let clearance = report.checks.iter().find(|c| c.name == "clearance_and_width").unwrap();
    assert!(!clearance.ok, "{:?}", clearance.items);
    assert!(report.checks.iter().all(|c| c.name != "neck_down"));

    // With a matching neck-down floor the track is accepted and reported.
    rules.neck_down_width_mm = Some(narrow);
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    let clearance = report.checks.iter().find(|c| c.name == "clearance_and_width").unwrap();
    assert!(clearance.ok, "{:?}", clearance.items);
    let nd = report.checks.iter().find(|c| c.name == "neck_down").unwrap();
    assert!(nd.ok);
    assert!(nd.items.iter().any(|i| i.contains("A") && i.contains(&format!("{narrow:.3}"))), "{:?}", nd.items);

    // Below the floor it is rejected again.
    rules.neck_down_width_mm = Some(full_width);
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    let clearance = report.checks.iter().find(|c| c.name == "clearance_and_width").unwrap();
    assert!(!clearance.ok);
}

#[test]
fn length_groups_check_min_max_and_skew_from_planned_lengths() {
    let board = board_with_pads(&[
        ("U1", "1", "A", 2.0, 5.0, vec![0]),
        ("U1", "2", "A", 18.0, 5.0, vec![0]),
        ("U1", "3", "B", 2.0, 8.0, vec![0]),
        ("U1", "4", "B", 18.0, 8.0, vec![0]),
    ]);
    let mut rules = compile_rules(&board, &Requirements::default(), &[]);
    rules.board_revision = board.revision.clone();
    let mut plan = empty_plan();
    plan.stats.net_lengths_mm.insert("A".into(), 25.0);
    plan.stats.net_lengths_mm.insert("B".into(), 27.0);

    // Skew 2.0 > 1.0 fails, max 30 passes, min 20 passes.
    rules.length_groups = vec![LengthGroup {
        name: "pair".into(),
        nets: vec!["A".into(), "B".into()],
        min_length_mm: Some(20.0),
        max_length_mm: Some(30.0),
        max_skew_mm: Some(1.0),
        max_skew_ps: None,
    }];
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    let check = report
        .checks
        .iter()
        .find(|c| c.name == "length_groups")
        .expect("length check present");
    assert!(!check.ok);
    assert!(check.items.iter().any(|i| i.contains("skew")), "{:?}", check.items);

    // Looser constraints pass.
    rules.length_groups[0].max_skew_mm = Some(3.0);
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    let check = report
        .checks
        .iter()
        .find(|c| c.name == "length_groups")
        .unwrap();
    assert!(check.ok, "{:?}", check.items);

    // Too tight max length fails; missing net is reported.
    rules.length_groups[0].max_length_mm = Some(26.0);
    rules.length_groups[0].nets.push("MISSING".into());
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    let check = report
        .checks
        .iter()
        .find(|c| c.name == "length_groups")
        .unwrap();
    assert!(check.items.iter().any(|i| i.contains("> max")), "{:?}", check.items);
    assert!(check.items.iter().any(|i| i.contains("MISSING")), "{:?}", check.items);
}

#[test]
fn impedance_check_enforces_layer_and_z0_tolerance() {
    let board = board_with_pads(&[
        ("U1", "1", "RF", 2.0, 5.0, vec![0]),
        ("U1", "2", "RF", 18.0, 5.0, vec![0]),
    ]);
    let req = Requirements {
        impedance: vec![ImpedanceRequirement {
            net: "RF".into(),
            layer: "F.Cu".into(),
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
    let rule = rules.nets.get("RF").unwrap();
    let width = rule.width_mm;
    assert!(rule.impedance.is_some());
    assert_eq!(rule.layers, Some(vec![0]));

    let mut plan = empty_plan();
    plan.tracks.push(track("RF", 0, width, &[(2.0, 5.0), (18.0, 5.0)]));
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    let imp = report
        .checks
        .iter()
        .find(|c| c.name == "impedance")
        .expect("impedance check present");
    assert!(imp.ok, "{:?}", imp.items);

    let mut bad_width = empty_plan();
    bad_width
        .tracks
        .push(track("RF", 0, 0.05, &[(2.0, 5.0), (18.0, 5.0)]));
    let report = validate_plan(&board, &rules, None, Some(&bad_width), &[]);
    let imp = report
        .checks
        .iter()
        .find(|c| c.name == "impedance")
        .unwrap();
    assert!(!imp.ok);
    assert!(imp.items.iter().any(|i| i.contains("Z0")), "{:?}", imp.items);

    let mut wrong_layer = empty_plan();
    wrong_layer
        .tracks
        .push(track("RF", 1, width, &[(2.0, 5.0), (18.0, 5.0)]));
    let report = validate_plan(&board, &rules, None, Some(&wrong_layer), &[]);
    let imp = report
        .checks
        .iter()
        .find(|c| c.name == "impedance")
        .unwrap();
    assert!(!imp.ok);
    assert!(
        imp.items.iter().any(|i| i.contains("target layer is F.Cu")),
        "{:?}",
        imp.items
    );
}

#[test]
fn power_width_override_violation_fails_validation_and_is_noted() {
    let board = board_with_pads(&[
        ("U1", "1", "PWR", 2.0, 5.0, vec![0]),
        ("U1", "2", "PWR", 18.0, 5.0, vec![0]),
    ]);
    let req = Requirements {
        power: vec![PowerRequirement {
            net: "PWR".into(),
            current_a: 1.0,
            copper_oz: Some(1.0),
            temp_rise_c: Some(10.0),
            external: Some(true),
            max_voltage_drop_mv: None,
        }],
        overrides: vec![RuleOverride {
            net: "PWR".into(),
            width_mm: Some(0.1),
            ..Default::default()
        }],
        ..Default::default()
    };
    let rules = compile_rules(&board, &req, &[]);
    let rule = rules.nets.get("PWR").unwrap();
    let required = rule.power_width_mm.expect("power width recorded");
    assert!(required > 0.25, "required={required}");
    assert!((rule.width_mm - 0.1).abs() < 1e-6);
    assert!(
        rules
            .notes
            .iter()
            .any(|n| n.contains("below IPC-2221 required")),
        "{:?}",
        rules.notes
    );
    let mut plan = empty_plan();
    plan.tracks
        .push(track("PWR", 0, 0.1, &[(2.0, 5.0), (18.0, 5.0)]));
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    let check = report
        .checks
        .iter()
        .find(|c| c.name == "power_width")
        .expect("power_width check present");
    assert!(!check.ok);
    assert!(
        check.items.iter().any(|i| i.contains("IPC-2221 required")),
        "{:?}",
        check.items
    );
}

#[test]
fn neck_down_on_protected_power_net_fails_validation() {
    let board = board_with_pads(&[
        ("U1", "1", "PWR", 2.0, 5.0, vec![0]),
        ("U1", "2", "PWR", 18.0, 5.0, vec![0]),
    ]);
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
    let mut plan = empty_plan();
    plan.tracks
        .push(track("PWR", 0, 0.15, &[(2.0, 5.0), (18.0, 5.0)]));
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    let nd = report
        .checks
        .iter()
        .find(|c| c.name == "neck_down")
        .expect("neck_down check present");
    assert!(!nd.ok);
    assert!(
        nd.items.iter().any(|i| i.contains("protected net PWR")),
        "{:?}",
        nd.items
    );
}

#[test]
fn via_limits_check_counts_planned_vias() {
    let board = board_with_pads(&[
        ("U1", "1", "A", 2.0, 5.0, vec![0]),
        ("U1", "2", "A", 18.0, 5.0, vec![0]),
    ]);
    let mut rules = compile_rules(&board, &Requirements::default(), &[]);
    rules.board_revision = board.revision.clone();
    let rule = rules.nets.get_mut("A").unwrap();
    rule.max_vias = Some(1);
    rule.max_layer_transitions = Some(1);
    let mut plan = empty_plan();
    plan.vias.push(Via {
        net: "A".into(),
        x: 8.0,
        y: 5.0,
        diameter: 0.6,
        drill: 0.3,
        layers: vec![0, 1],
        uuid: None, kind: Default::default() });
    plan.vias.push(Via {
        net: "A".into(),
        x: 12.0,
        y: 5.0,
        diameter: 0.6,
        drill: 0.3,
        layers: vec![0, 1],
        uuid: None, kind: Default::default() });
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    let check = report
        .checks
        .iter()
        .find(|c| c.name == "via_limits")
        .expect("via_limits check present");
    assert!(!check.ok);
    assert!(
        check.items.iter().any(|i| i.contains("> max_vias 1")),
        "{:?}",
        check.items
    );
    assert!(
        check
            .items
            .iter()
            .any(|i| i.contains("> max_layer_transitions 1")),
        "{:?}",
        check.items
    );
}

#[test]
fn diff_pair_check_detects_layer_via_and_skew_mismatch() {
    let board = board_with_pads(&[
        ("U1", "1", "P", 2.0, 5.0, vec![0]),
        ("U1", "2", "P", 18.0, 5.0, vec![0]),
        ("U1", "3", "N", 2.0, 7.0, vec![0]),
        ("U1", "4", "N", 18.0, 7.0, vec![0]),
    ]);
    let mut rules = compile_rules(&board, &Requirements::default(), &[]);
    rules.board_revision = board.revision.clone();
    rules.diff_pairs.push(ResolvedDiffPair {
        name: "D".into(),
        p_net: "P".into(),
        n_net: "N".into(),
        gap_mm: 0.2,
        max_skew_mm: Some(0.5),
        max_skew_ps: None,
        max_uncoupled_mm: None,
    });
    let mut plan = empty_plan();
    plan.tracks
        .push(track("P", 0, 0.2, &[(2.0, 5.0), (18.0, 5.0)]));
    plan.tracks
        .push(track("N", 0, 0.2, &[(2.0, 7.0), (18.0, 7.0)]));
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    let check = report
        .checks
        .iter()
        .find(|c| c.name == "diff_pairs")
        .expect("diff_pairs check present");
    assert!(check.ok, "{:?}", check.items);

    // Via on only one side fails symmetry.
    let mut via_plan = plan.clone();
    via_plan.vias.push(Via {
        net: "P".into(),
        x: 8.0,
        y: 5.0,
        diameter: 0.6,
        drill: 0.3,
        layers: vec![0, 1],
        uuid: None, kind: Default::default() });
    let report = validate_plan(&board, &rules, None, Some(&via_plan), &[]);
    let check = report.checks.iter().find(|c| c.name == "diff_pairs").unwrap();
    assert!(!check.ok);
    assert!(check.items.iter().any(|i| i.contains("via count differs")), "{:?}", check.items);

    // Different layer sets fail symmetry.
    let mut layer_plan = plan.clone();
    layer_plan.tracks[1] = track("N", 1, 0.2, &[(2.0, 7.0), (18.0, 7.0)]);
    let report = validate_plan(&board, &rules, None, Some(&layer_plan), &[]);
    let check = report.checks.iter().find(|c| c.name == "diff_pairs").unwrap();
    assert!(!check.ok);
    assert!(check.items.iter().any(|i| i.contains("layer sets differ")), "{:?}", check.items);

    // Skew above max fails.
    let mut skew_plan = plan.clone();
    skew_plan.tracks[1] = track("N", 0, 0.2, &[(2.0, 7.0), (17.0, 7.0)]);
    let report = validate_plan(&board, &rules, None, Some(&skew_plan), &[]);
    let check = report.checks.iter().find(|c| c.name == "diff_pairs").unwrap();
    assert!(!check.ok);
    assert!(check.items.iter().any(|i| i.contains("length skew")), "{:?}", check.items);

    // Closing the pair below the required edge gap fails.
    let mut close_plan = plan.clone();
    close_plan.tracks[1] = track("N", 0, 0.2, &[(2.0, 5.25), (18.0, 5.25)]);
    let report = validate_plan(&board, &rules, None, Some(&close_plan), &[]);
    let check = report.checks.iter().find(|c| c.name == "diff_pairs").unwrap();
    assert!(!check.ok);
    assert!(
        check.items.iter().any(|i| i.contains("minimum P/N edge gap")),
        "{:?}",
        check.items
    );

    // Equal via counts but far-apart vias fail partner-via proximity.
    let mut far_via_plan = plan.clone();
    far_via_plan.vias.push(Via {
        net: "P".into(),
        x: 6.0,
        y: 5.0,
        diameter: 0.6,
        drill: 0.3,
        layers: vec![0, 1],
        uuid: None, kind: Default::default() });
    far_via_plan.vias.push(Via {
        net: "N".into(),
        x: 12.0,
        y: 7.0,
        diameter: 0.6,
        drill: 0.3,
        layers: vec![0, 1],
        uuid: None, kind: Default::default() });
    let report = validate_plan(&board, &rules, None, Some(&far_via_plan), &[]);
    let check = report.checks.iter().find(|c| c.name == "diff_pairs").unwrap();
    assert!(!check.ok);
    assert!(
        check.items.iter().any(|i| i.contains("partner via too far")),
        "{:?}",
        check.items
    );

    // Uncoupled-length limit: far-apart tracks fail, tightly parallel tracks pass.
    rules.diff_pairs[0].max_uncoupled_mm = Some(5.0);
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    let check = report.checks.iter().find(|c| c.name == "diff_pairs").unwrap();
    assert!(!check.ok);
    assert!(
        check.items.iter().any(|i| i.contains("uncoupled length")),
        "{:?}",
        check.items
    );
    let mut coupled_plan = plan.clone();
    coupled_plan.tracks[1] = track("N", 0, 0.2, &[(2.0, 5.6), (18.0, 5.6)]);
    let report = validate_plan(&board, &rules, None, Some(&coupled_plan), &[]);
    let check = report.checks.iter().find(|c| c.name == "diff_pairs").unwrap();
    assert!(!check.items.iter().any(|i| i.contains("uncoupled length")), "{:?}", check.items);
}

#[test]
fn length_delay_check_uses_ps_skew_threshold() {
    let board = board_with_pads(&[
        ("U1", "1", "A", 2.0, 5.0, vec![0]),
        ("U1", "2", "A", 18.0, 5.0, vec![0]),
        ("U1", "3", "B", 2.0, 8.0, vec![0]),
        ("U1", "4", "B", 18.0, 8.0, vec![0]),
    ]);
    let mut rules = compile_rules(&board, &Requirements::default(), &[]);
    rules.board_revision = board.revision.clone();
    rules.length_groups = vec![LengthGroup {
        name: "timed".into(),
        nets: vec!["A".into(), "B".into()],
        min_length_mm: None,
        max_length_mm: None,
        max_skew_mm: None,
        max_skew_ps: Some(1.0),
    }];
    let mut plan = empty_plan();
    plan.tracks
        .push(track("A", 0, 0.2, &[(2.0, 5.0), (18.0, 5.0)]));
    plan.tracks
        .push(track("B", 0, 0.2, &[(2.0, 8.0), (18.0, 8.0)]));
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    let check = report
        .checks
        .iter()
        .find(|c| c.name == "length_delays")
        .expect("length_delays check present");
    assert!(check.ok, "{:?}", check.items);

    plan.tracks[1] = track("B", 0, 0.2, &[(2.0, 8.0), (17.0, 8.0)]);
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    let check = report
        .checks
        .iter()
        .find(|c| c.name == "length_delays")
        .unwrap();
    assert!(!check.ok);
    assert!(check.items.iter().any(|i| i.contains("delay skew")), "{:?}", check.items);
}

#[test]
fn reference_plane_and_return_via_checks() {
    let mut board = board_with_pads(&[
        ("U1", "1", "RF", 2.0, 5.0, vec![0]),
        ("U1", "2", "RF", 18.0, 5.0, vec![0]),
    ]);
    board.copper_layers = vec![
        CopperLayer { name: "F.Cu".into(), stack_index: 0, thickness_mm: 0.035, role: seda_routing_core::LayerRole::Signal },
        CopperLayer { name: "In1.Cu".into(), stack_index: 1, thickness_mm: 0.035, role: seda_routing_core::LayerRole::Plane },
        CopperLayer { name: "In2.Cu".into(), stack_index: 2, thickness_mm: 0.035, role: seda_routing_core::LayerRole::Signal },
        CopperLayer { name: "B.Cu".into(), stack_index: 3, thickness_mm: 0.035, role: seda_routing_core::LayerRole::Signal },
    ];
    board.zones.push(Zone {
        net: "GND".into(),
        layers: vec![1],
        name: Some("gnd-plane".into()),
        keepout: false,
        clearance_mm: 0.2,
        polygon: vec![
            Point2::new(0.0, 0.0),
            Point2::new(20.0, 0.0),
            Point2::new(20.0, 10.0),
            Point2::new(0.0, 10.0),
        ],
        filled: vec![],
    });
    let req = Requirements {
        impedance: vec![ImpedanceRequirement {
            net: "RF".into(),
            layer: "F.Cu".into(),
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
    let plane_names = vec!["In1.Cu".to_string()];
    let mut rules = compile_rules(&board, &req, &plane_names);
    rules.board_revision = board.revision.clone();
    let width = rules.rule("RF").width_mm;
    let mut plan = empty_plan();
    plan.tracks.push(track("RF", 0, width, &[(2.0, 5.0), (18.0, 5.0)]));
    plan.vias.push(Via {
        net: "RF".into(),
        x: 8.0,
        y: 5.0,
        diameter: 0.6,
        drill: 0.3,
        layers: vec![0, 1, 2, 3],
        uuid: None, kind: Default::default() });
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    let check = report
        .checks
        .iter()
        .find(|c| c.name == "reference_planes")
        .expect("reference_planes check present");
    assert!(!check.ok);
    assert!(check.items.iter().any(|i| i.contains("return")), "{:?}", check.items);

    // A nearby plane-net (GND) via resolves the return-via finding.
    plan.vias.push(Via {
        net: "GND".into(),
        x: 9.0,
        y: 5.0,
        diameter: 0.6,
        drill: 0.3,
        layers: vec![0, 1, 2, 3],
        uuid: None, kind: Default::default() });
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    let check = report
        .checks
        .iter()
        .find(|c| c.name == "reference_planes")
        .unwrap();
    assert!(check.ok, "{:?}", check.items);

    // A non-adjacent plane allocation fails the layer reference check.
    rules.plane_layers = vec![2];
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    let check = report
        .checks
        .iter()
        .find(|c| c.name == "reference_planes")
        .unwrap();
    assert!(!check.ok);
    assert!(
        check
            .items
            .iter()
            .any(|i| i.contains("no adjacent reference plane layer")),
        "{:?}",
        check.items
    );

    // Plane copper zone stops halfway under the RF track -> split/void failure.
    rules.plane_layers = vec![1];
    board.zones[0].polygon = vec![
        Point2::new(0.0, 0.0),
        Point2::new(10.0, 0.0),
        Point2::new(10.0, 10.0),
        Point2::new(0.0, 10.0),
    ];
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    let check = report
        .checks
        .iter()
        .find(|c| c.name == "reference_planes")
        .unwrap();
    assert!(!check.ok);
    assert!(
        check
            .items
            .iter()
            .any(|i| i.contains("crosses void/split")),
        "{:?}",
        check.items
    );

    // Full outline but saved fill only covers the left half -> still a split plane.
    board.zones[0].polygon = vec![
        Point2::new(0.0, 0.0),
        Point2::new(20.0, 0.0),
        Point2::new(20.0, 10.0),
        Point2::new(0.0, 10.0),
    ];
    board.zones[0].filled = vec![ZoneFill {
        layer: 1,
        polygon: vec![
            Point2::new(0.0, 0.0),
            Point2::new(10.0, 0.0),
            Point2::new(10.0, 10.0),
            Point2::new(0.0, 10.0),
        ],
    }];
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    let check = report
        .checks
        .iter()
        .find(|c| c.name == "reference_planes")
        .unwrap();
    assert!(!check.ok);
    assert!(
        check
            .items
            .iter()
            .any(|i| i.contains("crosses void/split")),
        "filled mode must use fill islands: {:?}",
        check.items
    );
}

#[test]
fn zone_fill_islands_detect_disconnected_net() {
    let mut board = board_with_pads(&[
        ("U1", "1", "GND", 3.0, 5.0, vec![0]),
        ("U1", "2", "GND", 17.0, 5.0, vec![0]),
    ]);
    let outline = vec![
        Point2::new(0.0, 0.0),
        Point2::new(20.0, 0.0),
        Point2::new(20.0, 10.0),
        Point2::new(0.0, 10.0),
    ];
    // Outline spans the board but the saved fill only covers the first pad.
    board.zones.push(Zone {
        net: "GND".into(),
        layers: vec![0],
        name: Some("gnd".into()),
        keepout: false,
        clearance_mm: 0.2,
        polygon: outline.clone(),
        filled: vec![ZoneFill {
            layer: 0,
            polygon: vec![
                Point2::new(1.0, 3.0),
                Point2::new(7.0, 3.0),
                Point2::new(7.0, 7.0),
                Point2::new(1.0, 7.0),
            ],
        }],
    });
    let conn = check_connectivity(&board, true);
    let gnd = conn.iter().find(|c| c.net == "GND").expect("GND entry");
    assert!(gnd.zone);
    assert!(!gnd.connected, "unfilled island must not count as connected: {gnd:?}");
    assert!(gnd.detail.contains("zone fill"), "{}", gnd.detail);

    // A single fill island covering both pads connects the net.
    board.zones[0].filled[0].polygon = vec![
        Point2::new(1.0, 3.0),
        Point2::new(19.0, 3.0),
        Point2::new(19.0, 7.0),
        Point2::new(1.0, 7.0),
    ];
    let conn = check_connectivity(&board, true);
    let gnd = conn.iter().find(|c| c.net == "GND").unwrap();
    assert!(gnd.connected, "{gnd:?}");
}

#[test]
fn crosstalk_check_detects_long_parallel_run() {
    let board = board_with_pads(&[
        ("U1", "1", "A", 2.0, 5.0, vec![0]),
        ("U1", "2", "A", 18.0, 5.0, vec![0]),
        ("U1", "3", "B", 2.0, 5.5, vec![0]),
        ("U1", "4", "B", 18.0, 5.5, vec![0]),
    ]);
    let req = Requirements {
        crosstalk: vec![CrosstalkRequirement {
            net: "A".into(),
            max_parallel_mm: 10.0,
            spacing_mm: None,
            aggressor_nets: vec![],
        }],
        ..Default::default()
    };
    let mut rules = compile_rules(&board, &req, &[]);
    rules.board_revision = board.revision.clone();
    let mut plan = empty_plan();
    plan.tracks
        .push(track("A", 0, 0.2, &[(2.0, 5.0), (18.0, 5.0)]));
    plan.tracks
        .push(track("B", 0, 0.2, &[(2.0, 5.5), (18.0, 5.5)]));
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    let check = report
        .checks
        .iter()
        .find(|c| c.name == "crosstalk")
        .expect("crosstalk check present");
    assert!(!check.ok);
    assert!(
        check.items.iter().any(|i| i.contains("parallel run") && i.contains("B")),
        "{:?}",
        check.items
    );

    // Raising the allowed run passes; a tighter explicit spacing limit also passes.
    rules.crosstalk[0].max_parallel_mm = 20.0;
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    let check = report.checks.iter().find(|c| c.name == "crosstalk").unwrap();
    assert!(check.ok, "{:?}", check.items);
    rules.crosstalk[0].max_parallel_mm = 10.0;
    rules.crosstalk[0].spacing_mm = Some(0.2);
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    let check = report.checks.iter().find(|c| c.name == "crosstalk").unwrap();
    assert!(check.ok, "{:?}", check.items);
}

#[test]
fn power_integrity_checks_ir_drop_and_via_capacity() {
    let board = board_with_pads(&[
        ("U1", "1", "PWR", 2.0, 5.0, vec![0]),
        ("U1", "2", "PWR", 18.0, 5.0, vec![0]),
    ]);
    // IR drop: 16 mm x 0.1 mm x 35 um ~= 78.8 mohm; 1 A => 78.8 mV.
    let req = Requirements {
        power: vec![PowerRequirement {
            net: "PWR".into(),
            current_a: 1.0,
            copper_oz: Some(1.0),
            temp_rise_c: Some(10.0),
            external: Some(true),
            max_voltage_drop_mv: Some(50.0),
        }],
        ..Default::default()
    };
    let mut rules = compile_rules(&board, &req, &[]);
    rules.board_revision = board.revision.clone();
    let mut plan = empty_plan();
    plan.tracks
        .push(track("PWR", 0, 0.1, &[(2.0, 5.0), (18.0, 5.0)]));
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    let check = report
        .checks
        .iter()
        .find(|c| c.name == "power_integrity")
        .expect("power_integrity check present");
    assert!(!check.ok);
    assert!(check.items.iter().any(|i| i.contains("IR drop")), "{:?}", check.items);

    // Wider copper within the same budget passes the IR-drop test.
    let mut wide = plan.clone();
    wide.tracks[0] = track("PWR", 0, 0.3, &[(2.0, 5.0), (18.0, 5.0)]);
    let report = validate_plan(&board, &rules, None, Some(&wide), &[]);
    let check = report
        .checks
        .iter()
        .find(|c| c.name == "power_integrity")
        .unwrap();
    assert!(check.ok, "{:?}", check.items);

    // Via capacity: 2 A needs ~3 x 0.3 mm vias at 10 C rise (~0.70 A each).
    let req2 = Requirements {
        power: vec![PowerRequirement {
            net: "PWR".into(),
            current_a: 2.0,
            copper_oz: Some(1.0),
            temp_rise_c: Some(10.0),
            external: Some(true),
            max_voltage_drop_mv: None,
        }],
        ..Default::default()
    };
    let mut rules2 = compile_rules(&board, &req2, &[]);
    rules2.board_revision = board.revision.clone();
    let mut via_plan = empty_plan();
    via_plan
        .tracks
        .push(track("PWR", 0, 0.5, &[(2.0, 5.0), (18.0, 5.0)]));
    for x in [8.0, 9.0] {
        via_plan.vias.push(Via {
            net: "PWR".into(),
            x,
            y: 5.0,
            diameter: 0.6,
            drill: 0.3,
            layers: vec![0, 1],
            uuid: None, kind: Default::default() });
    }
    let report = validate_plan(&board, &rules2, None, Some(&via_plan), &[]);
    let check = report
        .checks
        .iter()
        .find(|c| c.name == "power_integrity")
        .unwrap();
    assert!(!check.ok);
    assert!(check.items.iter().any(|i| i.contains("total capacity")), "{:?}", check.items);

    via_plan.vias.push(Via {
        net: "PWR".into(),
        x: 10.0,
        y: 5.0,
        diameter: 0.6,
        drill: 0.3,
        layers: vec![0, 1],
        uuid: None, kind: Default::default() });
    let report = validate_plan(&board, &rules2, None, Some(&via_plan), &[]);
    let check = report
        .checks
        .iter()
        .find(|c| c.name == "power_integrity")
        .unwrap();
    assert!(check.ok, "{:?}", check.items);
}

#[test]
fn differential_impedance_check_uses_approx_pair_model() {
    let board = board_with_pads(&[
        ("U1", "1", "P", 2.0, 5.0, vec![0]),
        ("U1", "2", "P", 18.0, 5.0, vec![0]),
        ("U1", "3", "N", 2.0, 5.6, vec![0]),
        ("U1", "4", "N", 18.0, 5.6, vec![0]),
    ]);
    let imp = |net: &str| ImpedanceRequirement {
        net: net.into(),
        layer: "F.Cu".into(),
        target_ohm: 100.0,
        differential: Some(true),
        gap_mm: Some(0.2),
        tolerance_pct: Some(10.0),
        dielectric_height_mm: None,
        dielectric_er: None,
        copper_thickness_mm: None,
    };
    let req = Requirements {
        impedance: vec![imp("P"), imp("N")],
        diff_pairs: vec![DiffPairSpec {
            name: "D".into(),
            p_net: "P".into(),
            n_net: "N".into(),
            gap_mm: Some(0.2),
            max_skew_mm: None,
            max_skew_ps: None,
            max_uncoupled_mm: None,
        }],
        ..Default::default()
    };
    let mut rules = compile_rules(&board, &req, &[]);
    rules.board_revision = board.revision.clone();
    assert!(
        rules
            .notes
            .iter()
            .any(|n| n.contains("approximate edge-coupled model")),
        "{:?}",
        rules.notes
    );
    assert_eq!(rules.diff_pairs.len(), 1);
    let width = rules.rule("P").width_mm;
    let mut plan = empty_plan();
    plan.tracks
        .push(track("P", 0, width, &[(2.0, 5.0), (18.0, 5.0)]));
    plan.tracks
        .push(track("N", 0, width, &[(2.0, 5.6), (18.0, 5.6)]));
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    let check = report
        .checks
        .iter()
        .find(|c| c.name == "impedance")
        .expect("impedance check present");
    assert!(check.ok, "{:?}", check.items);

    // A much tighter gap changes coupling enough to miss the 100 ohm target.
    rules.diff_pairs[0].gap_mm = 0.05;
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    let check = report
        .checks
        .iter()
        .find(|c| c.name == "impedance")
        .unwrap();
    assert!(!check.ok);
    assert!(
        check
            .items
            .iter()
            .any(|i| i.contains("Zdiff") && i.contains("approximate model")),
        "{:?}",
        check.items
    );
}

#[test]
fn impedance_stackup_overrides_replace_synthesized_defaults() {
    let board = board_with_pads(&[
        ("U1", "1", "RF", 2.0, 5.0, vec![0]),
        ("U1", "2", "RF", 18.0, 5.0, vec![0]),
    ]);
    let base = Requirements {
        impedance: vec![ImpedanceRequirement {
            net: "RF".into(),
            layer: "F.Cu".into(),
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
    let rules_default = compile_rules(&board, &base, &[]);
    let width_default = rules_default.rule("RF").width_mm;

    let mut req = base.clone();
    req.impedance[0].dielectric_height_mm = Some(0.1);
    req.impedance[0].dielectric_er = Some(4.0);
    req.impedance[0].copper_thickness_mm = Some(0.035);
    let mut rules = compile_rules(&board, &req, &[]);
    rules.board_revision = board.revision.clone();
    let rule = rules.rule("RF");
    let width = rule.width_mm;
    assert!((width - width_default).abs() > 1e-3, "default={width_default} override={width}");
    let target = rule.impedance.as_ref().expect("impedance target");
    assert_eq!(target.dielectric_height_mm, Some(0.1));
    assert_eq!(target.dielectric_er, Some(4.0));
    assert_eq!(target.copper_thickness_mm, Some(0.035));
    assert!(
        rules
            .notes
            .iter()
            .any(|n| n.contains("stackup overrides applied")),
        "{:?}",
        rules.notes
    );
    let mut plan = empty_plan();
    plan.tracks
        .push(track("RF", 0, width, &[(2.0, 5.0), (18.0, 5.0)]));
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    let check = report
        .checks
        .iter()
        .find(|c| c.name == "impedance")
        .expect("impedance check present");
    assert!(check.ok, "{:?}", check.items);
    assert!(
        !report
            .warnings
            .iter()
            .any(|w| w.contains("stackup dielectric missing") && w.contains("RF")),
        "{:?}",
        report.warnings
    );
}

#[test]
fn planned_clearance_uses_stricter_neighbor_netclass() {
    let board = board_with_pads(&[
        ("U1", "1", "A", 2.0, 5.0, vec![0]),
        ("U1", "2", "A", 18.0, 5.0, vec![0]),
        ("U1", "3", "B", 2.0, 7.0, vec![0]),
        ("U1", "4", "B", 18.0, 7.0, vec![0]),
    ]);
    let mut rules = compile_rules(&board, &Requirements::default(), &[]);
    rules.board_revision = board.revision.clone();
    rules.nets.get_mut("A").unwrap().clearance_mm = 0.12;
    rules.nets.get_mut("B").unwrap().clearance_mm = 0.15;
    let mut plan = empty_plan();
    plan.tracks
        .push(track("A", 0, 0.2, &[(2.0, 5.0), (18.0, 5.0)]));
    plan.tracks
        .push(track("B", 0, 0.2, &[(2.0, 5.33), (18.0, 5.33)]));
    let issues = check_planned_clearance(&board, &plan, &rules);
    assert!(
        issues.iter().any(|i| i.contains("conflicts with planned net")),
        "{issues:?}"
    );
}

#[test]
fn merge_plan_copper_replaces_planned_net_copper() {
    let board = board_with_pads(&[
        ("U1", "1", "A", 2.0, 9.0, vec![0]),
        ("U1", "2", "A", 18.0, 9.0, vec![0]),
        ("U1", "3", "B", 2.0, 6.0, vec![0]),
        ("U1", "4", "B", 18.0, 6.0, vec![0]),
    ]);
    let mut b = board.clone();
    // Stale A copper runs straight through B's channel; it is replaced by the plan.
    b.tracks.push(track("A", 0, 0.2, &[(2.0, 6.0), (18.0,6.0)]));
    let mut rules = compile_rules(&b, &Requirements::default(), &[]);
    rules.board_revision = b.revision.clone();
    let mut plan = empty_plan();
    plan.tracks.push(track("A", 0, 0.2, &[(2.0, 9.0), (18.0, 9.0)]));
    plan.tracks.push(track("B", 0, 0.2, &[(2.0, 6.0), (18.0, 6.0)]));
    let issues = check_planned_clearance(&b, &plan, &rules);
    assert!(issues.is_empty(), "stale planned-net copper must be ignored: {issues:?}");
    let merged = seda_routing_validate::merge_plan_copper(&b, &plan);
    let a_tracks: Vec<_> = merged.tracks.iter().filter(|t| t.net == "A").collect();
    assert_eq!(a_tracks.len(), 1);
    assert!((a_tracks[0].points[0].y - 9.0).abs() < 1e-9);
    assert_eq!(merged.tracks.iter().filter(|t| t.net == "B").count(), 1);
}

#[test]
fn replaced_nets_removes_old_copper_even_when_net_is_unrouted() {
    let board = board_with_pads(&[
        ("U1", "1", "A", 2.0, 6.0, vec![0]),
        ("U1", "2", "A", 18.0, 6.0, vec![0]),
        ("U1", "3", "B", 2.0, 4.0, vec![0]),
        ("U1", "4", "B", 18.0, 4.0, vec![0]),
    ]);
    let mut b = board.clone();
    // Old A copper crosses the new B route's row; A is selected for re-route
    // but ends up unrouted in this plan.
    b.tracks.push(track("A", 0, 0.2, &[(2.0, 4.0), (18.0, 4.0)]));
    let mut rules = compile_rules(&b, &Requirements::default(), &[]);
    rules.board_revision = b.revision.clone();
    let mut plan = empty_plan();
    plan.tracks.push(track("B", 0, 0.2, &[(2.0, 4.0), (18.0, 4.0)]));
    plan.replaced_nets = vec!["A".into(), "B".into()];
    let issues = check_planned_clearance(&b, &plan, &rules);
    assert!(issues.is_empty(), "{issues:?}");
    let merged = seda_routing_validate::merge_plan_copper(&b, &plan);
    assert_eq!(merged.tracks.iter().filter(|t| t.net == "A").count(), 0);
    assert_eq!(merged.tracks.iter().filter(|t| t.net == "B").count(), 1);
}

#[test]
fn pad_entry_stub_is_exempt_from_power_width_but_trunk_is_checked() {
    let board = board_with_pads(&[
        ("U1", "1", "PWR", 2.0, 5.0, vec![0]),
        ("U1", "2", "PWR", 18.0, 5.0, vec![0]),
    ]);
    let mut rules = compile_rules(&board, &Requirements::default(), &[]);
    rules.board_revision = board.revision.clone();
    {
        let rule = rules.nets.get_mut("PWR").unwrap();
        rule.width_mm = 0.5;
        rule.power_width_mm = Some(0.4);
    }
    let mut plan = empty_plan();
    plan.tracks.push(track("PWR", 0, 0.5, &[(2.0, 5.0), (10.0, 5.0)]));
    let mut stub = track("PWR", 0, 0.2, &[(10.0, 5.0), (18.0, 5.0)]);
    stub.pad_entry = true;
    plan.tracks.push(stub);
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    let pw = report.checks.iter().find(|c| c.name == "power_width").expect("power_width check");
    assert!(pw.ok, "{:?}", pw.items);

    // Without the pad-entry marker, a thin track still fails power_width.
    plan.tracks[1].pad_entry = false;
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    let pw = report.checks.iter().find(|c| c.name == "power_width").unwrap();
    assert!(!pw.ok);
}

#[test]
fn custom_pad_clearance_uses_actual_primitive_shapes_not_bbox() {
    let mut board = board_with_pads(&[("U1", "1", "A", 5.0, 5.0, vec![0])]);
    board.pads[0].geometry = seda_routing_core::PadGeometry::Custom {
        shapes: vec![
            seda_routing_core::PadGeometry::RoundedRect {
                center: Point2::new(4.4, 5.0),
                half_w: 0.2,
                half_h: 1.0,
                rot_deg: 0.0,
                r_corner: 0.0,
            },
            seda_routing_core::PadGeometry::RoundedRect {
                center: Point2::new(5.6, 5.0),
                half_w: 0.2,
                half_h: 1.0,
                rot_deg: 0.0,
                r_corner: 0.0,
            },
        ],
    };
    let mut rules = compile_rules(&board, &Requirements::default(), &[]);
    rules.board_revision = board.revision.clone();
    let mut plan = empty_plan();
    // Track through the 0.8 mm gap between the two custom-pad fingers: the
    // bounding box would cover it, the exact union of primitives does not.
    plan.tracks.push(track("B", 0, 0.2, &[(5.0, 3.0), (5.0, 7.0)]));
    let issues = check_planned_clearance(&board, &plan, &rules);
    assert!(issues.is_empty(), "{issues:?}");

    // Track clipping the left finger must still be reported.
    plan.tracks[0] = track("B", 0, 0.2, &[(4.7, 3.0), (4.7, 7.0)]);
    let issues = check_planned_clearance(&board, &plan, &rules);
    assert!(
        issues.iter().any(|i| i.contains("vs pad U1.1")),
        "{issues:?}"
    );
}

#[test]
fn replaced_nets_is_authoritative_for_stitch_only_plan_vias() {
    let board = board_with_pads(&[
        ("U1", "1", "A", 2.0, 5.0, vec![0]),
        ("U1", "2", "A", 18.0, 5.0, vec![0]),
    ]);
    let mut b = board.clone();
    // Existing GND copper that is NOT selected for replacement.
    b.tracks.push(track("GND", 0, 0.2, &[(10.0, 4.0), (10.0, 6.0)]));
    let mut rules = compile_rules(&b, &Requirements::default(), &[]);
    rules.board_revision = b.revision.clone();
    let mut plan = empty_plan();
    plan.replaced_nets = vec!["A".into()];
    plan.tracks.push(track("A", 0, 0.2, &[(2.0, 5.0), (18.0, 5.0)]));
    // A planned stitch-only via on GND (not in replaced_nets).
    plan.vias.push(Via {
        net: "GND".into(),
        x: 15.0,
        y: 9.0,
        diameter: 0.6,
        drill: 0.3,
        layers: vec![0, 1],
        uuid: None, kind: Default::default() });
    // The planned A track crosses preserved GND copper -> must be reported.
    let issues = check_planned_clearance(&b, &plan, &rules);
    assert!(
        issues.iter().any(|i| i.contains("existing GND track")),
        "{issues:?}"
    );
    let merged = seda_routing_validate::merge_plan_copper(&b, &plan);
    assert_eq!(merged.tracks.iter().filter(|t| t.net == "GND").count(), 1);
    assert_eq!(merged.vias.iter().filter(|v| v.net == "GND").count(), 1);
    assert_eq!(merged.tracks.iter().filter(|t| t.net == "A").count(), 1);
}

#[test]
fn planned_via_span_and_annular_ring_are_validated() {
    let board = board_with_pads(&[
        ("U1", "1", "A", 2.0, 5.0, vec![0]),
        ("U1", "2", "A", 18.0, 5.0, vec![0]),
    ]);
    let mut rules = compile_rules(&board, &Requirements::default(), &[]);
    rules.board_revision = board.revision.clone();
    let mut plan = empty_plan();
    // Valid through via: annular 0.15 >= 0.13, contiguous span.
    plan.vias.push(Via {
        net: "A".into(),
        x: 6.0,
        y: 5.0,
        diameter: 0.6,
        drill: 0.3,
        layers: vec![0, 1],
        uuid: None, kind: Default::default() });
    let issues = check_planned_clearance(&board, &plan, &rules);
    assert!(issues.is_empty(), "{issues:?}");

    // Thin annular ring (0.6 - 0.4) / 2 = 0.10 < 0.13.
    plan.vias[0].drill = 0.4;
    let issues = check_planned_clearance(&board, &plan, &rules);
    assert!(issues.iter().any(|i| i.starts_with("annular:")), "{issues:?}");

    // Non-contiguous / out-of-stack span.
    plan.vias[0].drill = 0.3;
    plan.vias[0].layers = vec![0, 2];
    let issues = check_planned_clearance(&board, &plan, &rules);
    assert!(issues.iter().any(|i| i.starts_with("via_span:")), "{issues:?}");
    plan.vias[0].layers = vec![0, 0];
    let issues = check_planned_clearance(&board, &plan, &rules);
    assert!(issues.iter().any(|i| i.starts_with("via_span:")), "{issues:?}");
}

#[test]
fn custom_dru_pair_clearance_is_used_by_clearance_audit() {
    let mut board = board_with_pads(&[
        ("U1", "1", "A", 2.0, 5.0, vec![0]),
        ("U1", "2", "A", 18.0, 5.0, vec![0]),
        ("U1", "3", "B", 2.0, 8.0, vec![0]),
        ("U1", "4", "B", 18.0, 8.0, vec![0]),
    ]);
    board.dru_rules.push(CustomDruRule {
        name: "ab_pair".into(),
        constraint: "clearance".into(),
        min_mm: Some(0.5),
        max_mm: None,
        opt_mm: None,
        nets: vec![],
        pairs: vec![("A".into(), "B".into())],
        layers: vec![],
        raw_condition: "A.NetClass == 'Default' && B.NetClass != 'Default'".into(),
    });
    let mut rules = compile_rules(&board, &Requirements::default(), &[]);
    rules.board_revision = board.revision.clone();
    assert!((rules.clearance_between("A", "B") - 0.5).abs() < 1e-6);
    let mut plan = empty_plan();
    // 0.6 mm centre spacing: passes base 0.2 clearance (needs 0.4) but fails the
    // 0.5 mm custom pair clearance (needs 0.7).
    plan.tracks.push(track("A", 0, 0.2, &[(2.0, 5.0), (18.0, 5.0)]));
    plan.tracks.push(track("B", 0, 0.2, &[(2.0, 5.6), (18.0, 5.6)]));
    let issues = check_planned_clearance(&board, &plan, &rules);
    assert!(
        issues.iter().any(|i| i.contains("conflicts with planned net")),
        "{issues:?}"
    );
}

#[test]
fn via_in_pad_check_flags_smd_pad_overlap_and_can_be_allowed() {
    let board = board_with_pads(&[
        ("U1", "1", "A", 2.0, 5.0, vec![0]),
        ("U1", "2", "A", 18.0, 5.0, vec![0]),
    ]);
    let mut rules = compile_rules(&board, &Requirements::default(), &[]);
    rules.board_revision = board.revision.clone();
    let mut plan = empty_plan();
    plan.tracks.push(track("A", 0, 0.2, &[(2.0, 5.0), (18.0, 5.0)]));
    // Via placed directly at the centre of SMD pad U1.1.
    plan.vias.push(Via {
        net: "A".into(),
        x: 2.0,
        y: 5.0,
        diameter: 0.6,
        drill: 0.3,
        layers: vec![0, 1],
        uuid: None,
        kind: Default::default(),
    });
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    let check = report
        .checks
        .iter()
        .find(|c| c.name == "via_in_pad")
        .expect("via_in_pad check");
    assert!(!check.ok, "{check:?}");
    assert!(
        check.items.iter().any(|i| i.contains("U1.1") && i.contains("net A")),
        "{:?}",
        check.items
    );
    // Explicit opt-in (filled/capped via process) makes the check pass.
    rules.allow_via_in_pad = true;
    let report = validate_plan(&board, &rules, None, Some(&plan), &[]);
    let check = report
        .checks
        .iter()
        .find(|c| c.name == "via_in_pad")
        .unwrap();
    assert!(check.ok, "{check:?}");
    assert!(check.detail.contains("allowed"), "{}", check.detail);
}
