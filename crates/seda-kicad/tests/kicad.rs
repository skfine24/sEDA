use std::time::{SystemTime, UNIX_EPOCH};

use seda_cad::{add_track, add_zone, move_footprint, sync_board};
use seda_core::{LabelKind, NetLabel, Point2, Project, SchSymbol, SchWire};
use seda_kicad::export_kicad;
use seda_library::Library;
use seda_schematic::find_pin_position;

fn fixture() -> (Library, Project) {
    let lib = Library::builtin();
    let mut project = Project::new("kicadfix");
    for (part, reference, x, y) in [("R_0603", "R1", 50.0, 50.0), ("LED_0603", "D1", 70.0, 50.0)] {
        let p = lib.get(part).unwrap();
        project.schematic.symbols.push(SchSymbol {
            id: format!("sym-{reference}"),
            part_id: p.id.clone(),
            reference: reference.into(),
            value: "10k".into(),
            footprint_id: p.default_footprint().map(|f| f.id.clone()).unwrap_or_default(),
            x,
            y,
            rotation: 0.0,
            unit: 1,
            dnp: false,
            locked: false,
        });
    }
    for (pin, name) in [("R1.2", "LED"), ("D1.2", "LED")] {
        let p = find_pin_position(&project, &lib, pin).unwrap();
        let n = project.schematic.labels.len();
        project.schematic.labels.push(NetLabel {
            id: format!("l-{n}"),
            name: name.into(),
            x: p.x,
            y: p.y,
            rotation: 0.0,
            kind: LabelKind::Local,
        });
    }
    for pin in ["R1.1", "D1.1"] {
        let p = find_pin_position(&project, &lib, pin).unwrap();
        project.schematic.no_connects.push(p);
    }
    let r2 = find_pin_position(&project, &lib, "R1.2").unwrap();
    let d2 = find_pin_position(&project, &lib, "D1.2").unwrap();
    project.schematic.wires.push(SchWire {
        id: "w1".into(),
        points: vec![r2, Point2::new(r2.x, r2.y + 10.0), Point2::new(d2.x, d2.y + 10.0), d2],
    });
    sync_board(&mut project, &lib);
    move_footprint(&mut project, "R1", Some(10.0), Some(10.0), Some(0.0), None, None).unwrap();
    move_footprint(&mut project, "D1", Some(25.0), Some(10.0), Some(0.0), None, Some(true)).unwrap();
    add_track(
        &mut project,
        "LED",
        "F.Cu",
        Some(0.25),
        vec![Point2::new(10.8, 10.0), Point2::new(25.8, 10.0)],
    )
    .unwrap();
    (lib, project)
}

#[test]
fn export_writes_kicad_pcb_sch_and_pro_mirrors() {
    let (lib, project) = fixture();
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("seda-kicad-{}-{stamp}", std::process::id()));
    let export = export_kicad(&project, &lib, &dir, "kicadfix", true).unwrap();
    assert!(export.warnings.is_empty(), "{:?}", export.warnings);
    let pcb = std::fs::read_to_string(dir.join("kicadfix.kicad_pcb")).unwrap();
    assert!(pcb.starts_with("(kicad_pcb"));
    assert!(pcb.contains("(version 20241229)"));
    assert!(pcb.contains("(footprint \"seda:R0603\""));
    assert!(pcb.contains("(footprint \"seda:LED0603\""));
    assert!(pcb.contains("(locked yes)"));
    assert!(pcb.contains("(net "));
    assert!(pcb.contains("\"LED\""));
    assert!(pcb.contains("(segment"));
    assert!(pcb.contains("(gr_line"));
    assert!(pcb.contains("(fp_rect"));
    assert!(pcb.contains("(layers \"F.Cu\" \"F.Paste\" \"F.Mask\")"));
    assert!(pcb.contains("(layers \"*.Cu\" \"*.Mask\")") == false); // only SMD parts in this fixture

    let sch = std::fs::read_to_string(dir.join("kicadfix.kicad_sch")).unwrap();
    assert!(sch.starts_with("(kicad_sch"));
    assert!(sch.contains("(lib_symbols"));
    assert!(sch.contains("(symbol \"seda:R_0603\""));
    assert!(sch.contains("(lib_id \"seda:R_0603\")"));
    assert!(sch.contains("(wire"));
    assert!(sch.contains("(label \"LED\""));
    assert!(sch.contains("(no_connect"));
    assert!(sch.contains("(sheet_instances"));
    assert!(sch.contains("(embedded_fonts no)"));

    let pro: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("kicadfix.kicad_pro")).unwrap()).unwrap();
    let classes = pro["net_settings"]["classes"].as_array().unwrap();
    assert_eq!(classes[0]["name"], "Default");
    assert_eq!(classes[0]["track_width"], 0.25);
    assert_eq!(pro["board"]["design_settings"]["rules"]["min_track_width"], 0.15);

    // omit tracks for a clean sEDA-Routing work board
    let export2 = export_kicad(&project, &lib, &dir, "clean", false).unwrap();
    assert!(export2.warnings.is_empty());
    let clean = std::fs::read_to_string(dir.join("clean.kicad_pcb")).unwrap();
    assert!(!clean.contains("(segment"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn zone_outlines_and_keepouts_are_exported_to_kicad_pcb() {
    let (lib, mut project) = fixture();
    add_zone(
        &mut project,
        "LED",
        vec!["F.Cu".into()],
        false,
        Some(0.3),
        vec![
            Point2::new(5.0, 5.0),
            Point2::new(20.0, 5.0),
            Point2::new(20.0, 8.0),
            Point2::new(5.0, 8.0),
        ],
    )
    .unwrap();
    add_zone(
        &mut project,
        "",
        vec!["F.Cu".into(), "B.Cu".into()],
        true,
        None,
        vec![
            Point2::new(30.0, 5.0),
            Point2::new(35.0, 5.0),
            Point2::new(35.0, 8.0),
            Point2::new(30.0, 8.0),
        ],
    )
    .unwrap();
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("seda-kicad-zone-{}-{stamp}", std::process::id()));
    let export = export_kicad(&project, &lib, &dir, "zones", true).unwrap();
    assert!(export.warnings.iter().any(|w| w.contains("zone(s) exported")));
    let pcb = std::fs::read_to_string(dir.join("zones.kicad_pcb")).unwrap();
    assert!(pcb.contains("(zone"));
    assert!(pcb.contains("(net_name \"LED\")"));
    assert!(pcb.contains("(clearance 0.3)"));
    assert!(pcb.contains("(keepout"));
    assert!(pcb.contains("(tracks not_allowed)"));
    // keepout spans both copper layers: one zone block per layer
    assert!(pcb.matches("(keepout").count() == 2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn kicad_export_then_import_roundtrip_preserves_board_and_pad_nets() {
    let (lib, mut project) = fixture();
    add_zone(
        &mut project,
        "LED",
        vec!["F.Cu".into()],
        false,
        Some(0.3),
        vec![
            Point2::new(5.0, 5.0),
            Point2::new(20.0, 5.0),
            Point2::new(20.0, 8.0),
            Point2::new(5.0, 8.0),
        ],
    )
    .unwrap();
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("seda-kicad-rt-{}-{stamp}", std::process::id()));
    export_kicad(&project, &lib, &dir, "rt", true).unwrap();
    let pcb_text = std::fs::read_to_string(dir.join("rt.kicad_pcb")).unwrap();
    let (imported, report) = seda_kicad::parse_kicad_pcb(&pcb_text, "rt").unwrap();
    assert_eq!(report.footprints, 2);
    assert_eq!(report.tracks, 1);
    assert_eq!(report.vias, 0);
    assert_eq!(report.zones, 1);
    assert_eq!(report.copper_layers, 2);
    assert_eq!(report.outline_points, 4);
    assert!(report.cutouts == 0);
    assert_eq!(imported.board.footprints.len(), 2);
    // Imported footprints are board-only and carry explicit pad nets.
    assert!(imported.board.footprints.iter().all(|f| f.board_only));
    let nets = seda_cad::pad_net_map(&imported, &lib);
    assert_eq!(nets.get(&("R1".into(), "2".into())).map(String::as_str), Some("LED"));
    assert_eq!(nets.get(&("D1".into(), "2".into())).map(String::as_str), Some("LED"));
    // Zone outline and track geometry survive.
    assert_eq!(imported.board.zones.len(), 1);
    assert_eq!(imported.board.zones[0].net, "LED");
    assert_eq!(imported.board.tracks[0].net, "LED");
    assert_eq!(imported.board.tracks[0].layer, 0);
    // Pad rotation exported as absolute angle and re-imported relative to the footprint.
    let (lib2, mut rotated) = fixture();
    move_footprint(&mut rotated, "R1", Some(10.0), Some(10.0), Some(90.0), None, None).unwrap();
    let dir2 = dir.join("rot");
    export_kicad(&rotated, &lib2, &dir2, "rot", true).unwrap();
    let rot_text = std::fs::read_to_string(dir2.join("rot.kicad_pcb")).unwrap();
    assert!(rot_text.contains("(at 10 10 90)"));
    let (imp_rot, _) = seda_kicad::parse_kicad_pcb(&rot_text, "rot").unwrap();
    let r1 = imp_rot.board.footprints.iter().find(|f| f.reference == "R1").unwrap();
    assert!((r1.rotation - 90.0).abs() < 1e-9);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn kicad10_inline_net_paste_apertures_and_pro_rules_import() {
    let pcb = r#"(kicad_pcb
	(version 20260206)
	(generator "pcbnew")
	(case (thickness 0))
	(general (thickness 1.2))
	(layers
		(0 "F.Cu" signal)
		(4 "In1.Cu" signal)
		(6 "In2.Cu" signal)
		(2 "B.Cu" signal)
	)
	(setup
		(stackup
			(layer "F.Cu" (type "copper") (thickness 0.035))
			(layer "dielectric 1" (type "prepreg") (thickness 0.28) (material "FR4") (epsilon_r 4.5) (loss_tangent 0.02))
			(layer "In1.Cu" (type "copper") (thickness 0.035))
			(layer "dielectric 2" (type "core") (thickness 0.28) (material "FR4") (epsilon_r 4.5) (loss_tangent 0.02))
			(layer "In2.Cu" (type "copper") (thickness 0.035))
			(layer "dielectric 3" (type "prepreg") (thickness 0.28) (material "FR4") (epsilon_r 4.5) (loss_tangent 0.02))
			(layer "B.Cu" (type "copper") (thickness 0.035))
		)
	)
	(net 0 "")
	(footprint "Lib:QFN"
		(layer "F.Cu")
		(at 10 20 90)
		(property "Reference" "U1" (at 0 0 0) (layer "F.SilkS") (hide yes))
		(property "Value" "CHIP" (at 0 0 0) (layer "F.Fab"))
		(fp_rect (start -2 -2) (end 2 2) (layer "F.CrtYd"))
		(pad "" smd roundrect (at 0 0 90) (size 1 1) (layers "F.Paste"))
		(pad "1" smd roundrect (at -1 0 90) (size 0.5 0.25) (layers "F.Cu" "F.Mask" "F.Paste") (net "SIG_A"))
		(pad "2" thru_hole circle (at 1 0 90) (size 1.2 1.2) (drill 0.6) (layers "*.Cu" "*.Mask") (net 2 "GND"))
	)
	(segment (start 10 20) (end 20 20) (width 0.2) (layer "In1.Cu") (net "SIG_A"))
	(via (at 20 20) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net 2 "GND"))
	(zone (net "GND") (layer "In2.Cu") (connect_pads (clearance 0.15)) (polygon (pts (xy 0 0) (xy 30 0) (xy 30 30) (xy 0 30))))
	(gr_rect (start 0 0) (end 30 30) (layer "Edge.Cuts"))
	(gr_text "HELLO" (at 5 5 0) (layer "F.SilkS") (effects (font (size 0.5 0.5) (thickness 0.08))))
)"#;
    let (mut project, report) = seda_kicad::parse_kicad_pcb(&pcb, "imp").unwrap();
    assert_eq!(report.copper_layers, 4);
    assert!((project.board.thickness_mm - 1.2).abs() < 1e-9);
    assert_eq!(project.board.dielectrics.len(), 3);
    assert_eq!(project.board.dielectrics[0].after_layer, 0);
    assert!((project.board.dielectrics[0].thickness_mm - 0.28).abs() < 1e-9);
    assert!((project.board.dielectrics[2].epsilon_r - 4.5).abs() < 1e-9);
    assert_eq!(project.board.dielectrics[2].material, "FR4");
    // Writer emits the dielectric stackup back to .kicad_pcb.
    let tmp_dir = std::env::temp_dir().join(format!("seda-stackup-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    std::fs::create_dir_all(&tmp_dir).unwrap();
    seda_kicad::write_kicad_pcb(&project, &Library::builtin(), &tmp_dir.join("s.kicad_pcb"), true).unwrap();
    let out = std::fs::read_to_string(tmp_dir.join("s.kicad_pcb")).unwrap();
    assert!(out.contains("(stackup") && out.contains("(epsilon_r 4.5)") && out.contains("dielectric 2"));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    assert_eq!(report.footprints, 1);
    // Paste-only pad aperture skipped; copper pad + THT pad kept.
    assert_eq!(report.pads, 2);
    assert!(report.warnings.iter().any(|w| w.contains("paste/mask-only")));
    let u1 = &project.board.footprints[0];
    assert_eq!(u1.reference, "U1");
    assert!(!u1.silk_ref);
    assert_eq!(u1.courtyard.len(), 4);
    assert!((u1.courtyard[0].x + 2.0).abs() < 1e-9);
    let p1 = u1.pads.iter().find(|p| p.number == "1").unwrap();
    // File angle 90 minus footprint rotation 90 => relative 0.
    assert!(p1.rotation.abs() < 1e-9);
    assert_eq!(p1.net.as_deref(), Some("SIG_A"));
    assert_eq!(p1.layers, vec![0]);
    let p2 = u1.pads.iter().find(|p| p.number == "2").unwrap();
    assert_eq!(p2.net.as_deref(), Some("GND"));
    assert_eq!(p2.layers, vec![0, 1, 2, 3]);
    assert!((p2.drill_mm - 0.6).abs() < 1e-9);
    assert_eq!(report.tracks, 1);
    assert_eq!(project.board.tracks[0].layer, 1);
    assert_eq!(project.board.tracks[0].net, "SIG_A");
    assert_eq!(report.vias, 1);
    assert!(project.board.vias[0].layers.is_empty());
    assert_eq!(report.zones, 1);
    assert!((project.board.zones[0].clearance_mm - 0.15).abs() < 1e-9);
    assert_eq!(report.outline_points, 4);
    assert_eq!(report.texts, 1);
    assert_eq!(report.nets, 2);

    // .kicad_pro rules + wildcard patterns.
    let pro = r#"{
      "board": {"design_settings": {"rules": {
        "min_track_width": 0.15, "min_clearance": 0.12, "min_via_diameter": 0.45,
        "min_through_hole_diameter": 0.25, "min_hole_clearance": 0.2,
        "min_hole_to_hole": 0.25, "min_copper_edge_clearance": 0.3,
        "min_via_annular_width": 0.05, "min_text_height": 0.35, "min_text_thickness": 0.06
      }}},
      "net_settings": {
        "classes": [
          {"name": "Default", "clearance": 0.12, "track_width": 0.15, "via_diameter": 0.45, "via_drill": 0.25},
          {"name": "USB", "clearance": 0.15, "track_width": 0.2, "via_diameter": 0.45, "via_drill": 0.25},
          {"name": "Battery", "clearance": 0.15, "track_width": 1.0, "via_diameter": 0.8, "via_drill": 0.4}
        ],
        "netclass_assignments": {"VBUS": "Battery"},
        "netclass_patterns": [
          {"netclass": "USB", "pattern": "USB_DP"},
          {"netclass": "USB", "pattern": "USB_DM"},
          {"netclass": "USB", "pattern": "CC[12]"}
        ]
      }
    }"#;
    let mut report = report;
    seda_kicad::apply_kicad_pro(&mut project, pro, &mut report);
    assert_eq!(project.design_rules.min_track_width, 0.15);
    assert_eq!(project.design_rules.min_clearance, 0.12);
    assert_eq!(project.design_rules.hole_clearance, 0.25);
    assert_eq!(project.design_rules.min_text_height, 0.35);
    assert_eq!(project.netclass_for("USB_DP").name, "USB");
    assert_eq!(project.netclass_for("CC2").name, "USB");
    assert_eq!(project.netclass_for("VBUS").name, "Battery");
    assert_eq!(project.netclass_for("SIG_A").name, "Default");
    assert_eq!(project.netclass_for("USB_DP").clearance, 0.15);
}

#[test]
fn kicad_schematic_flat_import_builds_parts_labels_and_netlist() {
    let sch = r##"(kicad_sch
	(version 20260101)
	(generator "eeschema")
	(title_block (title "Flat test") (rev "1.0"))
	(lib_symbols
		(symbol
			"Device:R"
			(in_bom yes)
			(on_board yes)
			(property "Reference" "R")
			(property "Value" "R")
			(symbol
				"R_0_1"
				(rectangle (start -1.016 -2.54) (end 1.016 2.54))
			)
			(symbol
				"R_1_1"
				(pin passive line (at 0 3.81 270) (length 1.27) (name "~") (number "1"))
				(pin passive line (at 0 -3.81 90) (length 1.27) (name "~") (number "2"))
			)
		)
		(symbol
			"power:PWR_FLAG"
			(power global)
			(in_bom yes)
			(on_board yes)
			(property "Reference" "#FLG")
			(property "Value" "PWR_FLAG")
			(symbol
				"PWR_FLAG_0_0"
				(pin power_out line (at 0 0 90) (length 0) (name "") (number "1"))
			)
		)
	)
	(symbol
		(lib_id "Device:R")
		(at 20 70 0)
		(unit 1)
		(in_bom yes)
		(dnp no)
		(property "Reference" "R1")
		(property "Value" "10k")
		(property "Footprint" "Resistor_SMD:R_0402")
	)
	(symbol
		(lib_id "Device:R")
		(at 40 70 0)
		(unit 1)
		(in_bom yes)
		(dnp no)
		(property "Reference" "R2")
		(property "Value" "22k")
		(property "Footprint" "Resistor_SMD:R_0402")
	)
	(symbol
		(lib_id "power:PWR_FLAG")
		(at 20 66.19 0)
		(unit 1)
		(in_bom yes)
		(dnp no)
		(property "Reference" "#FLG01")
		(property "Value" "PWR_FLAG")
		(property "Footprint" "")
	)
	(global_label "NET_A" (shape passive) (at 20 66.19 0))
	(global_label "NET_A" (shape passive) (at 40 66.19 0))
	(global_label "GND" (shape passive) (at 20 73.81 0))
	(global_label "GND" (shape passive) (at 40 73.81 0))
	(no_connect (at 50 50))
)"##;
    let import = seda_kicad::parse_kicad_sch(sch, "flat").unwrap();
    let report = &import.report;
    assert_eq!(report.lib_symbols, 2);
    assert_eq!(report.symbols, 3); // two resistors + PWR_FLAG driver
    assert_eq!(report.power_symbols, 0);
    assert_eq!(report.labels, 4);
    assert_eq!(report.no_connects, 1);
    let mut lib = Library::builtin();
    for part in &import.parts {
        lib.insert(part.clone(), "test".into());
    }
    // Placeholder footprint for the KiCad footprint assignment.
    let r1 = import.project.schematic.symbols.iter().find(|s| s.reference == "R1").unwrap();
    assert_eq!(r1.footprint_id, "Resistor_SMD:R_0402");
    let part = lib.get("Device:R").unwrap();
    assert!(part.footprints.iter().any(|f| f.id == "Resistor_SMD:R_0402"));
    assert!(!lib.get("power:PWR_FLAG").unwrap().on_board);
    let netlist = seda_schematic::extract_netlist(&import.project, &lib);
    let net_a = netlist.nets.iter().find(|n| n.name == "NET_A").unwrap();
    let net_a_components = net_a.pins.iter().filter(|p| !p.reference.starts_with('#')).count();
    assert_eq!(net_a_components, 2);
    assert!(net_a.pins.iter().any(|p| p.reference == "R1" && p.pin == "1"));
    assert!(net_a.pins.iter().any(|p| p.reference == "R2" && p.pin == "1"));
    assert!(net_a.pins.iter().any(|p| p.reference == "#FLG01"), "PWR_FLAG driver pin should sit on NET_A");
    let gnd = netlist.nets.iter().find(|n| n.name == "GND").unwrap();
    assert!(gnd.pins.iter().any(|p| p.reference == "R1" && p.pin == "2"));
    assert!(netlist.nets.iter().all(|n| n.name != "PWR_FLAG"), "PWR_FLAG must not become a net name");
    let erc = seda_schematic::run_erc(&import.project, &lib);
    assert_eq!(erc.errors, 0, "unexpected ERC errors: {:?}", erc.violations.iter().filter(|v| v.severity == "error").map(|v| v.message.clone()).collect::<Vec<_>>());
}

#[test]
fn via_kinds_and_spans_roundtrip_through_kicad_mirror() {
    let (lib, mut project) = fixture();
    project.board.copper_layers = seda_core::default_copper_layers(4);
    let via = |id: &str, x: f64, layers: Vec<usize>, kind: seda_core::ViaKind| seda_core::Via {
        id: id.into(),
        net: "LED".into(),
        x,
        y: 12.0,
        diameter: 0.3,
        drill: 0.15,
        layers,
        locked: false,
        kind,
    };
    project.board.vias = vec![
        via("v-through", 20.0, Vec::new(), seda_core::ViaKind::Through),
        via("v-blind", 22.0, vec![0, 1], seda_core::ViaKind::Blind),
        via("v-buried", 24.0, vec![1, 2], seda_core::ViaKind::Buried),
        via("v-micro", 26.0, vec![0, 1], seda_core::ViaKind::Micro),
    ];
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("seda-kicad-via-{}-{stamp}", std::process::id()));
    export_kicad(&project, &lib, &dir, "via", true).unwrap();
    let text = std::fs::read_to_string(dir.join("via.kicad_pcb")).unwrap();
    assert_eq!(text.matches("(via micro\n").count(), 1, "{text}");
    assert_eq!(text.matches("(via blind\n").count(), 2, "{text}");
    assert!(text.contains("(layers \"F.Cu\" \"B.Cu\")"), "{text}");
    assert!(text.contains("(layers \"F.Cu\" \"In1.Cu\")"), "{text}");
    assert!(text.contains("(layers \"In1.Cu\" \"In2.Cu\")"), "{text}");
    let (imported, report) = seda_kicad::parse_kicad_pcb(&text, "via").unwrap();
    assert_eq!(report.vias, 4);
    let kinds: Vec<(seda_core::ViaKind, Vec<usize>)> = imported
        .board
        .vias
        .iter()
        .map(|v| (v.kind, v.layers.clone()))
        .collect();
    assert_eq!(kinds[0], (seda_core::ViaKind::Through, Vec::new()));
    assert_eq!(kinds[1], (seda_core::ViaKind::Blind, vec![0, 1]));
    assert_eq!(kinds[2], (seda_core::ViaKind::Buried, vec![1, 2]));
    assert_eq!(kinds[3], (seda_core::ViaKind::Micro, vec![0, 1]));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn export_writes_footprint_3d_model_blocks() {
    let (lib, mut project) = fixture();
    let fp = project.board.footprints.iter_mut().find(|f| f.reference == "R1").unwrap();
    fp.model = Some("${KICAD10_3DMODEL_DIR}/Resistor_SMD.3dshapes/R_0603_1608Metric.step".into());
    fp.model_scale = Some(1.0);
    fp.model_offset = [0.25, -0.5, 0.1];
    fp.model_rotation = [0.0, 0.0, 90.0];
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("seda-kicad-model-{}-{stamp}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let pcb_path = dir.join("model.kicad_pcb");
    seda_kicad::write_kicad_pcb(&project, &lib, &pcb_path, true).unwrap();
    let pcb = std::fs::read_to_string(&pcb_path).unwrap();
    assert!(pcb.contains("(model \"${KICAD10_3DMODEL_DIR}/Resistor_SMD.3dshapes/R_0603_1608Metric.step\""), "model block missing");
    assert!(pcb.contains("(offset (xyz 0.25 -0.5 0.1))"), "model offset missing: {pcb}");
    assert!(pcb.contains("(scale (xyz 1 1 1))"), "model scale missing");
    assert!(pcb.contains("(rotate (xyz 0 0 90))"), "model rotate missing: {pcb}");
    assert_eq!(pcb.matches("(model ").count(), 1);
    let (parsed, _) = seda_kicad::parse_kicad_pcb(&pcb, "model_rt").unwrap();
    let r = parsed.board.footprints.iter().find(|f| f.reference == "R1").unwrap();
    assert_eq!(r.model_offset, [0.25, -0.5, 0.1]);
    assert_eq!(r.model_rotation, [0.0, 0.0, 90.0]);
    assert!((r.model_scale.unwrap_or(1.0) - 1.0).abs() < 1e-9);
    let _ = std::fs::remove_dir_all(&dir);
}
