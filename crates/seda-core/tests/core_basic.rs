use seda_core::{
    default_copper_layers, rotate_ccw, stable_id, symbol_local_to_sheet, Point2, Project, Side,
    SymbolDef, PinDef, PinType, SchSymbol,
};

#[test]
fn stable_ids_are_deterministic_uuids() {
    let a = stable_id("seda:test");
    let b = stable_id("seda:test");
    let c = stable_id("seda:other");
    assert_eq!(a, b);
    assert_ne!(a, c);
    assert_eq!(a.len(), 36);
    assert_eq!(a.chars().filter(|c| *c == '-').count(), 4);
}

#[test]
fn rotation_matches_kicad_screen_convention() {
    let p = rotate_ccw(Point2::new(1.0, 0.0), 90.0);
    assert!(p.x.abs() < 1e-9 && (p.y + 1.0).abs() < 1e-9);
    let p2 = rotate_ccw(Point2::new(0.0, 1.0), 90.0);
    assert!((p2.x - 1.0).abs() < 1e-9 && p2.y.abs() < 1e-9);
}

#[test]
fn symbol_library_coordinates_are_y_up_and_flip_to_sheet() {
    // A library pin above the symbol origin (library +Y) appears above it on
    // the sheet (sheet -Y), matching KiCad schematic connectivity.
    let s = symbol_local_to_sheet(2.0, 3.0, 0.0);
    assert!((s.x - 2.0).abs() < 1e-9 && (s.y + 3.0).abs() < 1e-9);
    let sym_def = SymbolDef {
        body_rect: [-1.0, -1.0, 1.0, 1.0],
        units: 1,
        pins: vec![PinDef {
            number: "1".into(),
            name: "A".into(),
            electrical_type: PinType::Passive,
            x: 5.0,
            y: 2.5,
            length: 2.0,
            orientation: 180.0,
        }],
    };
    let sym = SchSymbol {
        id: "s".into(),
        part_id: "P".into(),
        reference: "U1".into(),
        value: "X".into(),
        footprint_id: String::new(),
        x: 10.0,
        y: 20.0,
        rotation: 0.0,
        unit: 1,
        dnp: false,
        locked: false,
    };
    let pins = sym_def.pin_world(&sym);
    assert_eq!(pins.len(), 1);
    assert!((pins[0].x - 15.0).abs() < 1e-9);
    assert!((pins[0].y - 17.5).abs() < 1e-9);
}

#[test]
fn project_defaults_and_layer_stack() {
    let p = Project::new("demo");
    assert_eq!(p.schema, "seda/1");
    assert_eq!(p.board.copper_count(), 2);
    assert_eq!(p.board.copper_names(), vec!["F.Cu", "B.Cu"]);
    assert_eq!(p.board.outline.len(), 4);
    let mut p4 = p.clone();
    p4.board.set_copper_count(4).unwrap();
    assert_eq!(p4.board.copper_names(), vec!["F.Cu", "In1.Cu", "In2.Cu", "B.Cu"]);
    assert_eq!(p4.board.layer_index("In2.Cu"), Some(2));
    assert_eq!(p4.board.layer_index("B.Cu"), Some(3));
    assert!(p4.board.set_copper_count(3).is_err());
    assert_eq!(default_copper_layers(6).len(), 6);
    let _ = Side::Top;
}

#[test]
fn design_rules_old_json_defaults_hole_to_board_edge() {
    let rules: seda_core::DesignRules = serde_json::from_str(
        r#"{"min_track_width":0.15,"min_clearance":0.15,"min_via_diameter":0.5,"min_via_drill":0.3,"hole_clearance":0.25,"copper_edge_clearance":0.3,"min_annular_ring":0.13}"#,
    )
    .unwrap();
    assert_eq!(rules.hole_to_board_edge, 0.3);
    assert_eq!(seda_core::DesignRules::default().hole_to_board_edge, 0.3);
}

#[test]
fn wildcard_patterns_and_netclass_resolution() {
    use seda_core::{NetClass, Project};
    assert!(seda_core::wildcard_match("USB_*", "USB_DP"));
    assert!(!seda_core::wildcard_match("USB_*", "VBUS"));
    assert!(seda_core::wildcard_match("M[1-4]B", "M2B"));
    assert!(!seda_core::wildcard_match("M[1-4]B", "M5B"));
    assert!(seda_core::wildcard_match("CC?", "CC1"));
    assert!(seda_core::wildcard_match("CC[!2]", "CC1"));
    assert!(!seda_core::wildcard_match("CC[!2]", "CC2"));
    assert!(seda_core::wildcard_match("*", "anything"));
    assert!(seda_core::wildcard_match("a*b*c", "aXXbYYc"));

    let mut p = Project::new("nc");
    p.netclasses.push(NetClass {
        name: "USB".into(),
        clearance: 0.15,
        width: 0.2,
        via_diameter: 0.45,
        via_drill: 0.25,
        nets: vec!["VBUS".into()],
        patterns: vec!["USB_*".into(), "CC[12]".into()],
        max_length_mm: None,
        max_skew_mm: None,
        impedance_ohm: None,
        impedance_tolerance_pct: None,
        max_current_a: None,
    });
    assert_eq!(p.netclass_for("USB_DP").name, "USB");
    assert_eq!(p.netclass_for("CC2").name, "USB");
    assert_eq!(p.netclass_for("VBUS").name, "USB");
    assert_eq!(p.netclass_for("USB_DP").clearance, 0.15);
    assert_eq!(p.netclass_for("GPIO0").name, "Default");
}

#[test]
fn pad_shape_polygon_models_oval_and_roundrect_corners() {
    use seda_core::{pad_shape_polygon, point_in_polygon, PadShape, Point2};
    let c = Point2::new(10.0, 5.0);
    let oval = pad_shape_polygon(c, 2.0, 1.0, 0.0, PadShape::Oval, 0.25);
    assert_eq!(oval.len(), 14);
    let minx = oval.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
    let maxx = oval.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max);
    let miny = oval.iter().map(|p| p.y).fold(f64::INFINITY, f64::min);
    let maxy = oval.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max);
    assert!((maxx - minx - 2.0).abs() < 1e-6);
    assert!((maxy - miny - 1.0).abs() < 1e-6);
    // The sharp rect corner is outside the stadium.
    assert!(!point_in_polygon(Point2::new(10.99, 5.49), &oval));

    let rr = pad_shape_polygon(c, 2.0, 2.0, 0.0, PadShape::RoundRect, 0.25);
    assert_eq!(rr.len(), 24);
    let minx = rr.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
    let maxx = rr.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max);
    assert!((maxx - 11.0).abs() < 1e-6 && (minx - 9.0).abs() < 1e-6);
    // Corner (11, 6) is cut away by the roundrect radius (0.25 * 2 = 0.5 mm).
    assert!(!point_in_polygon(Point2::new(10.99, 5.99), &rr));
    assert!(point_in_polygon(Point2::new(10.0, 5.0), &rr));
    // Rotation preserves the bounding extents for a square.
    let rrot = pad_shape_polygon(c, 2.0, 2.0, 45.0, PadShape::RoundRect, 0.25);
    let max_dx = rrot.iter().map(|p| (p.x - 10.0).abs()).fold(0.0, f64::max);
    // Corner circle centre (0.5, 0.5) rotated 45deg + radius 0.5 -> ~1.207 (sampled 5-step arc).
    assert!(max_dx > 1.19 && max_dx < 2f64.sqrt(), "max_dx={max_dx}");
}
