//! KiCad 10 / 11 parser compatibility and real-demo checks.

use std::path::PathBuf;

use seda_routing_kicad::{parse_board_file, parse_board_text};

const SYNTHETIC_11: &str = r#"(kicad_pcb
  (version 20260901)
  (generator "pcbnew")
  (generator_version "11.0.0")
  (general (thickness 1.6))
  (layers
    (0 "F.Cu" signal)
    (4 "In1.Cu" signal)
    (6 "In2.Cu" power)
    (2 "B.Cu" signal)
    (25 "Edge.Cuts" user)
  )
  (setup
    (stackup
      (layer "F.Cu" (type "copper") (thickness 0.035))
      (layer "dielectric 1" (type "core") (thickness 0.2) (epsilon_r 4.5))
      (layer "In1.Cu" (type "copper") (thickness 0.035))
      (layer "dielectric 2" (type "prepreg") (thickness 0.4) (epsilon_r 4.3))
      (layer "In2.Cu" (type "copper") (thickness 0.035))
      (layer "dielectric 3" (type "core") (thickness 0.2) (epsilon_r 4.5))
      (layer "B.Cu" (type "copper") (thickness 0.035))
    )
  )
  (net "GND")
  (net "SIG")
  (footprint "Test:R_0603"
    (layer "F.Cu")
    (at 10 10 90)
    (property "Reference" "R1")
    (property "Value" "10k")
    (attr smd)
    (fp_line (start -1 -0.5) (end -1 0.5) (layer "F.CrtYd"))
    (fp_line (start -1 0.5) (end 1 0.5) (layer "F.CrtYd"))
    (fp_line (start 1 0.5) (end 1 -0.5) (layer "F.CrtYd"))
    (fp_line (start 1 -0.5) (end -1 -0.5) (layer "F.CrtYd"))
    (pad "1" smd roundrect (at 0 -0.8) (size 0.8 0.8) (layers "F.Cu") (roundrect_rratio 0.25) (net "SIG"))
    (pad "2" smd roundrect (at 0 0.8) (size 0.8 0.8) (layers "F.Cu") (roundrect_rratio 0.25) (net "GND"))
  )
  (footprint "Test:Pin"
    (layer "B.Cu")
    (at 15 10)
    (locked yes)
    (fp_text reference "J1" (at 0 0) (layer "B.SilkS"))
    (pad "1" thru_hole circle (at 0 0) (size 1.2 1.2) (drill 0.6) (layers "*.Cu" "*.Mask") (net "SIG"))
  )
  (gr_rect (start 0 0) (end 20 12) (layer "Edge.Cuts"))
  (segment (start 1 1) (end 2 1) (width 0.2) (layer "F.Cu") (net "SIG"))
  (via (at 3 3) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net "SIG"))
  (zone (net "GND") (net_name "GND") (layers "In2.Cu") (connect_pads (clearance 0.5))
    (polygon (pts (xy 1 1) (xy 19 1) (xy 19 11) (xy 1 11)))
    (filled_polygon (layer "In2.Cu") (island)
      (pts (xy 1 1) (xy 10 1) (xy 10 11) (xy 1 11)))
    (filled_polygon (layer "In2.Cu")
      (pts (xy 10 1) (xy 19 1) (xy 19 11) (xy 10 11))))
)"#;

#[test]
fn parses_kicad_11_style_board_with_four_layers() {
    let board = parse_board_text(SYNTHETIC_11, "synthetic-11", "rev").unwrap();
    assert_eq!(board.kicad_version, Some(20260901));
    assert_eq!(board.generator_version.as_deref(), Some("11.0.0"));
    assert_eq!(board.copper_names(), vec!["F.Cu", "In1.Cu", "In2.Cu", "B.Cu"]);
    assert_eq!(board.copper_layers[2].role, seda_routing_core::LayerRole::Plane);
    assert!(board.outline_closed);
    assert_eq!(board.outline.len(), 1);
    assert!((seda_routing_core::polygon_area(&board.outline[0]) - 240.0).abs() < 1e-6);

    // Rotation: R1 is rotated 90 degrees around (10,10);
    // local (0,-0.8) -> (-0.8, 0) and local (0,+0.8) -> (+0.8, 0).
    let p1 = board.pads.iter().find(|p| p.id == "R1.1").unwrap();
    assert!((p1.x - 9.2).abs() < 1e-6, "x={}", p1.x);
    assert!((p1.y - 10.0).abs() < 1e-6, "y={}", p1.y);
    assert_eq!(p1.net, "SIG");
    assert_eq!(p1.layers, vec![0]);
    let p2 = board.pads.iter().find(|p| p.id == "R1.2").unwrap();
    assert!((p2.x - 10.8).abs() < 1e-6, "x={}", p2.x);
    assert_eq!(p2.net, "GND");

    // KiCad 11 single-name net syntax on the through-hole pad.
    let j1 = board.pads.iter().find(|p| p.id == "J1.1").unwrap();
    assert_eq!(j1.net, "SIG");
    assert_eq!(j1.layers, vec![0, 1, 2, 3]);
    assert!(!j1.smd);
    assert!(board.footprint("J1").unwrap().locked);
    assert!(board.footprint("R1").unwrap().courtyard_bbox.is_some());
    assert!(!board.footprint("R1").unwrap().courtyard_polygon.is_empty());

    // Stackup and zone.
    assert!(board.stackup.len() >= 7);
    let zone = &board.zones[0];
    assert_eq!(zone.net, "GND");
    assert_eq!(zone.layers, vec![2]);
    assert!((zone.clearance_mm - 0.5).abs() < 1e-9);
    // Saved fill islands are parsed per filled_polygon entry (layer + polygon).
    assert_eq!(zone.filled.len(), 2);
    assert_eq!(zone.filled[0].layer, 2);
    assert_eq!(zone.filled[0].polygon.len(), 4);
    assert!((zone.filled[1].polygon[0].x - 10.0).abs() < 1e-9);

    // Tracks, vias, nets.
    assert_eq!(board.tracks.len(), 1);
    assert_eq!(board.vias.len(), 1);
    assert_eq!(board.vias[0].layers, vec![0, 1, 2, 3]);
    let sig = board.nets.iter().find(|n| n.name == "SIG").unwrap();
    assert_eq!(sig.pads, vec!["J1.1", "R1.1"]);
}

const PASTE_AND_NPTH: &str = r#"(kicad_pcb
  (version 20241229)
  (generator "pcbnew")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 1 "GND")
  (gr_rect (start 0 0) (end 10 10) (layer "Edge.Cuts"))
  (footprint "T:QFN" (layer "F.Cu") (at 5 5) (property "Reference" "U1")
    (pad "1" smd rect (at 0 0) (size 0.3 0.3) (layers "F.Paste") (net 1 "GND"))
    (pad "2" smd rect (at 0.5 0) (size 0.3 0.3) (layers "F.Cu" "F.Paste" "F.Mask") (net 1 "GND"))
  )
  (footprint "T:Hole" (layer "F.Cu") (at 8 8) (property "Reference" "H1")
    (pad "" np_thru_hole circle (at 0 0) (size 1.5 1.5) (drill 1.2) (layers "*.Cu" "*.Mask"))
  )
)"#;

#[test]
fn paste_only_pads_are_skipped_and_npth_pads_have_no_copper_layers() {
    let board = parse_board_text(PASTE_AND_NPTH, "synthetic", "rev").unwrap();
    assert!(board.pads.iter().all(|p| p.id != "U1.1"), "F.Paste-only pad must not become copper");
    let copper = board.pads.iter().find(|p| p.id == "U1.2").unwrap();
    assert_eq!(copper.layers, vec![0]);
    let npth = board
        .pads
        .iter()
        .find(|p| p.reference == "H1")
        .expect("NPTH hole kept as drilled pad");
    assert!(npth.layers.is_empty(), "NPTH pad must have no copper layers");
    assert!((npth.drill_mm - 1.2).abs() < 1e-9);
    assert_eq!(board.pads.len(), 2, "paste-only pad excluded: {:?}", board.pads.iter().map(|p| p.id.clone()).collect::<Vec<_>>());
}

#[test]
fn project_loader_handles_utf8_bom_and_reports_parse_errors() {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("seda-routing-pro-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let pcb = dir.join("b.kicad_pcb");
    std::fs::write(&pcb, "(kicad_pcb)").unwrap();
    let pro = dir.join("b.kicad_pro");
    let json = r#"{"net_settings":{"classes":[{"name":"Default","track_width":0.15,"clearance":0.15,"via_diameter":0.5,"via_drill":0.3,"nets":[]}]}}"#;
    let mut bytes = vec![0xEFu8, 0xBB, 0xBF];
    bytes.extend_from_slice(json.as_bytes());
    std::fs::write(&pro, &bytes).unwrap();
    let settings = seda_routing_kicad::project::load_project_settings(&pcb);
    assert!(settings.loaded);
    assert!((settings.netclasses[0].width - 0.15).abs() < 1e-9);
    assert!((settings.netclasses[0].via_diameter - 0.5).abs() < 1e-9);
    assert!(settings.warnings.is_empty(), "{:?}", settings.warnings);

    std::fs::write(&pro, "{ not json").unwrap();
    let bad = seda_routing_kicad::project::load_project_settings(&pcb);
    assert!(!bad.loaded);
    assert!(bad.warnings.iter().any(|w| w.contains("parse failed")), "{:?}", bad.warnings);
    let _ = std::fs::remove_dir_all(&dir);
}

fn find_demo(relative: &str) -> Option<PathBuf> {
    let mut roots = Vec::new();
    if let Ok(dir) = std::env::var("KICAD_DEMO_DIR") {
        roots.push(PathBuf::from(dir));
    }
    let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".to_string());
    for version in ["11.0", "10.0", "9.0"] {
        roots.push(
            PathBuf::from(&pf)
                .join("KiCad")
                .join(version)
                .join("share")
                .join("kicad")
                .join("demos"),
        );
    }
    roots.push(PathBuf::from("/usr/share/kicad/demos"));
    for root in roots {
        let p = root.join(relative);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

#[test]
fn parses_real_ecc83_demo_board() {
    let Some(path) = find_demo("ecc83/ecc83-pp.kicad_pcb") else {
        eprintln!("skipping: KiCad demo boards not installed");
        return;
    };
    let board = parse_board_file(&path).unwrap();
    assert_eq!(board.copper_layers.len(), 2);
    assert!(board.outline_closed);
    let c1 = board.footprints.iter().find(|f| f.reference == "C1").unwrap();
    assert!((c1.rotation - 90.0).abs() < 1e-9);
    let pad2 = board.pads.iter().find(|p| p.id == "C1.2").unwrap();
    assert!((pad2.x - 141.605).abs() < 1e-3, "x={}", pad2.x);
    assert!((pad2.y - 94.695).abs() < 1e-3, "y={}", pad2.y);
    assert!(board.pads.len() > 30);
    assert!(board.tracks.len() > 10);
    assert_eq!(board.revision.len(), 64);
}

const CUSTOM_PAD_BOARD: &str = r#"(kicad_pcb
  (version 20241229)
  (generator "pcbnew")
  (general (thickness 1.6))
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 1 "GND")
  (footprint "Test:Custom" (layer "F.Cu") (at 100 100 0)
    (property "Reference" "J1")
    (property "Value" "Conn")
    (attr smd)
    (pad "1" smd custom (at 0 0 270) (size 0.2 0.2) (layers "F.Cu") (net 1 "GND")
      (options (clearance outline) (anchor circle))
      (primitives
        (gr_poly (pts (xy 1.0 -0.1) (xy 1.8 -0.1) (xy 1.8 0.1) (xy 1.0 0.1)) (width 0) (fill yes))
      )
    )
  )
)"#;

#[test]
fn parses_custom_pad_primitives_with_pad_rotation() {
    let board = parse_board_text(CUSTOM_PAD_BOARD, "custom", "rev").unwrap();
    assert_eq!(board.pads.len(), 1);
    let pad = &board.pads[0];
    assert_eq!(pad.shape, "custom");
    // Pad-local primitive (x 1.0..1.8, y -0.1..0.1) rotated 270 deg around
    // (100,100) matches KiCad's pcbnew effective polygon relative bbox
    // x [-0.1, 0.1], y [1.0, 1.8]; the anchor circle (dia 0.2) covers y -0.1..0.1.
    let bb = pad.geometry.bbox();
    assert!((bb[0] - 99.9).abs() < 1e-6, "{bb:?}");
    assert!((bb[2] - 100.1).abs() < 1e-6, "{bb:?}");
    assert!((bb[1] - 99.9).abs() < 1e-6, "{bb:?}");
    assert!((bb[3] - 101.8).abs() < 1e-6, "{bb:?}");
    assert_eq!(pad.geometry.distance_point(seda_routing_core::Point2::new(100.0, 101.4)), 0.0);
    assert!(pad.geometry.distance_point(seda_routing_core::Point2::new(100.5, 100.0)) > 0.39);
    assert!(
        !board.warnings.iter().any(|w| w.contains("approximated as bounding rectangle")),
        "{:?}",
        board.warnings
    );
}

#[test]
fn loads_supported_kicad_dru_rules_and_compiles_them() {
    let dir = std::env::temp_dir().join(format!("seda-routing-dru-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let pcb = dir.join("board.kicad_pcb");
    std::fs::write(
        &pcb,
        r#"(kicad_pcb
  (version 20241229)
  (generator "pcbnew")
  (general (thickness 1.6))
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 1 "+5V")
  (net 2 "SIG")
  (net 3 "CLK_P")
  (net 4 "CLK_N")
  (net 5 "F_ONLY")
  (net 6 "OUTER_NET")
)"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("board.kicad_pro"),
        r#"{
  "net_settings": {
    "classes": [
      {"name": "Default", "track_width": 0.15, "clearance": 0.12, "via_diameter": 0.45, "via_drill": 0.25, "nets": []},
      {"name": "Power", "track_width": 0.3, "clearance": 0.2, "via_diameter": 0.6, "via_drill": 0.3, "nets": []}
    ],
    "netclass_patterns": [{"netclass": "Power", "pattern": "+5V"}]
  }
}"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("board.kicad_dru"),
        r#"(version 1)
# comment line
(rule "power_clr"
  (constraint clearance (min 0.5mm))
  (constraint via_diameter (min 0.8mm))
  (condition "A.NetClass == 'Power'"))
(rule "sig_width"
  (constraint track_width (min 0.2mm) (max 0.4mm) (opt 0.25mm))
  (condition "(A.NetName == 'SIG')"))
(rule "skip_layer"
  (layer outer)
  (constraint track_width (min 0.1mm))
  (condition "A.NetClass == 'Power'"))
(rule "hv_pair"
  (constraint clearance (min 0.6mm))
  (condition "A.NetClass == 'Power' && B.NetClass != 'Power'"))
(rule "diff_gap"
  (constraint diff_pair_gap (min 0.25mm) (opt 0.3mm))
  (condition "A.inDiffPair('*')"))
(rule "diff_uncoupled"
  (constraint diff_pair_uncoupled (max 4mm))
  (condition "A.inDiffPair('CLK*')"))
(rule "sig_len"
  (constraint length (min 5mm) (max 20mm))
  (condition "A.NetName == 'SIG'"))
(rule "clk_skew"
  (constraint skew (max 0.5mm))
  (condition "A.inDiffPair('CLK*')"))
(rule "f_only_width"
  (constraint track_width (min 0.32mm))
  (condition "A.NetName == 'F_ONLY' && A.Layer == 'F.Cu'"))
(rule "outer_layer_width"
  (constraint track_width (min 0.35mm))
  (condition "A.NetName == 'OUTER_NET' && A.Layer != 'In9.Cu'"))
(rule "same_layer_clr"
  (constraint clearance (min 0.55mm))
  (condition "A.NetName == 'OUTER_NET' && B.NetName == 'SIG' && A.Layer == B.Layer"))
(rule "skip_unsupported"
  (constraint clearance (min 0.1mm))
  (condition "A.intersectsArea('X')"))
"#,
    )
    .unwrap();
    let board = parse_board_file(&pcb).unwrap();
    assert_eq!(board.dru_rules.len(), 12, "{:?}", board.dru_rules);
    assert!(board.dru_rules.iter().any(|r| {
        r.name == "f_only_width" && r.layers == vec![0] && r.nets == vec!["F_ONLY".to_string()]
    }));
    assert!(board.dru_rules.iter().any(|r| {
        r.name == "outer_layer_width"
            && r.layers.is_empty()
            && r.nets == vec!["OUTER_NET".to_string()]
    }));
    assert!(board.dru_rules.iter().any(|r| {
        r.name == "same_layer_clr"
            && r.layers.is_empty()
            && r.pairs.contains(&("OUTER_NET".to_string(), "SIG".to_string()))
    }));
    assert!(board
        .dru_rules
        .iter()
        .any(|r| r.name == "skip_layer" && r.layers == vec![0, 1]));
    assert!(board.dru_rules.iter().any(|r| {
        r.name == "hv_pair"
            && r.pairs
                .contains(&("+5V".to_string(), "SIG".to_string()))
    }));
    assert!(board
        .warnings
        .iter()
        .any(|w| w.contains("kicad_dru: 1 rule(s) skipped")), "{:?}", board.warnings);
    let rules = seda_routing_core::compile_rules(&board, &seda_routing_core::Requirements::default(), &[]);
    let pwr = rules.rule("+5V");
    assert!((pwr.clearance_mm - 0.5).abs() < 1e-6, "{}", pwr.clearance_mm);
    assert!(pwr.via_diameter_mm >= 0.8 - 1e-6, "{}", pwr.via_diameter_mm);
    assert!(pwr.source.contains("dru:power_clr"), "{}", pwr.source);
    let sig = rules.rule("SIG");
    assert!((sig.width_mm - 0.25).abs() < 1e-6, "{}", sig.width_mm);
    assert!((rules.rule("OUTER_NET").width_mm - 0.35).abs() < 1e-6, "{}", rules.rule("OUTER_NET").width_mm);
    assert!(rules.rule("OUTER_NET").source.contains("dru:outer_layer_width"));
    // A.Layer == 'F.Cu' only covers one of F_ONLY's two routing layers: skipped with a note.
    assert!((rules.rule("F_ONLY").width_mm - 0.15).abs() < 1e-6, "{}", rules.rule("F_ONLY").width_mm);
    assert!(rules
        .notes
        .iter()
        .any(|n| n.contains("f_only_width") && n.contains("layer filter") && n.contains("skipped")));
    assert!((rules.clearance_between("+5V", "SIG") - 0.6).abs() < 1e-6, "{}", rules.clearance_between("+5V", "SIG"));
    assert!((rules.clearance_between("OUTER_NET", "SIG") - 0.55).abs() < 1e-6, "{}", rules.clearance_between("OUTER_NET", "SIG"));
    assert!(rules.notes.iter().any(|n| n.contains("custom DRC rules:")));
    assert!(rules.notes.iter().any(|n| n.contains("custom DRC rule 'power_clr'")));
    assert!(rules.notes.iter().any(|n| n.contains("net pair(s)")));
    let clk = rules
        .diff_pairs
        .iter()
        .find(|p| p.name == "CLK")
        .expect("auto CLK diff pair");
    assert!((clk.gap_mm - 0.3).abs() < 1e-6, "{}", clk.gap_mm);
    assert_eq!(clk.max_uncoupled_mm, Some(4.0));
    assert!(rules
        .notes
        .iter()
        .any(|n| n.contains("diff pair CLK:") && n.contains(".kicad_dru")));
    let sig_len = rules
        .length_groups
        .iter()
        .find(|g| g.name == "dru:sig_len:SIG")
        .expect("dru length group for SIG");
    assert_eq!(sig_len.min_length_mm, Some(5.0));
    assert_eq!(sig_len.max_length_mm, Some(20.0));
    let clk_skew = rules
        .length_groups
        .iter()
        .find(|g| g.name == "dru:clk_skew")
        .expect("dru skew group for CLK pair");
    assert_eq!(clk_skew.max_skew_mm, Some(0.5));
    assert_eq!(clk_skew.nets.len(), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

const NUMERIC_NET_BOARD: &str = r#"(kicad_pcb
  (version 20241229)
  (generator "pcbnew")
  (general (thickness 1.6))
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "")
  (net 1 "SIG")
  (net 2 "GND")
  (segment (start 1 1) (end 2 2) (width 0.2) (layer "F.Cu") (net 1))
  (via (at 2 2) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net 1))
  (zone (net 2) (layers "B.Cu") (polygon (pts (xy 0 0) (xy 10 0) (xy 10 10) (xy 0 10))))
)"#;

#[test]
fn numeric_only_net_references_resolve_from_net_table() {
    let board = parse_board_text(NUMERIC_NET_BOARD, "numeric-net", "rev").unwrap();
    assert_eq!(board.tracks.len(), 1);
    assert_eq!(board.tracks[0].net, "SIG");
    assert_eq!(board.vias.len(), 1);
    assert_eq!(board.vias[0].net, "SIG");
    assert_eq!(board.zones.len(), 1);
    assert_eq!(board.zones[0].net, "GND");
}
