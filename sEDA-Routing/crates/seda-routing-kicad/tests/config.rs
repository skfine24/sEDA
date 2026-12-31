//! Project config + external skill pack loader tests.

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use seda_routing_core::{compile_rules, AppliedSkill, Requirements};
use seda_routing_kicad::config::{
    apply_skill_checks, collect_plane_layers, find_project_config, load_skill_packs,
    merge_skill_rules,
};
use seda_routing_kicad::parse_board_text;

const BOARD: &str = r#"(kicad_pcb
  (version 20241229)
  (generator "pcbnew")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 1 "A") (net 2 "D_P") (net 3 "D_N")
  (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
  (footprint "T:X" (layer "F.Cu") (at 5 5) (property "Reference" "U1")
    (pad "1" thru_hole circle (at 0 0) (size 1 1) (drill 0.5) (layers "*.Cu") (net 1 "A"))
    (pad "2" thru_hole circle (at 2 0) (size 1 1) (drill 0.5) (layers "*.Cu") (net 2 "D_P"))
    (pad "3" thru_hole circle (at 4 0) (size 1 1) (drill 0.5) (layers "*.Cu") (net 3 "D_N"))
  )
)"#;

fn temp_dir(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("seda-routing-cfg-{tag}-{}-{stamp}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn project_config_skills_merge_and_checks() {
    let root = temp_dir("project");
    let cfg_dir = root.join(".seda-routing");
    fs::create_dir_all(cfg_dir.join("rules")).unwrap();
    fs::create_dir_all(cfg_dir.join("skills")).unwrap();
    fs::create_dir_all(root.join("sub")).unwrap();
    fs::write(root.join("sub").join("board.kicad_pcb"), "(kicad_pcb)").unwrap();
    fs::write(
        cfg_dir.join("project.json"),
        r#"{
          "schema": "seda-routing-project/1",
          "requirements_file": "rules/requirements.json",
          "skills_index": "skills/index.json",
          "plane_layers": ["In1.Cu"],
          "fixed": ["J1", "P1"],
          "placement": { "displacement_weight": 0.07, "iterations": 2500 },
          "routing": { "grid_mm": 0.15, "route_passes": 10, "attempts": 2 }
        }"#,
    )
    .unwrap();
    let req_text = r#"{ "overrides": [ { "net": "A", "width_mm": 0.3 } ] }"#;
    fs::write(cfg_dir.join("rules").join("requirements.json"), req_text).unwrap();
    fs::write(
        cfg_dir.join("skills").join("index.json"),
        r#"{ "skills": [
          { "id": "two-layer-power", "version": "1.0", "file": "two-layer.json" },
          { "id": "four-layer-only", "version": "1.0", "file": "four.json" },
          { "id": "missing", "version": "1.0", "file": "nope.json" }
        ] }"#,
    )
    .unwrap();
    fs::write(
        cfg_dir.join("skills").join("two-layer.json"),
        r#"{
          "schema": "seda-routing-skill/1",
          "id": "two-layer-power",
          "version": "1.0",
          "applies_to": { "layers": 2, "tags": ["power"] },
          "rules": {
            "overrides": [ { "net": "A", "width_mm": 0.5 } ],
            "diff_pairs": [ { "name": "D", "p_net": "D_P", "n_net": "D_N", "gap_mm": 0.2 } ],
            "plane_layers": ["In2.Cu"]
          },
          "checks": [
            { "type": "min_clearance", "value_mm": 0.3 },
            { "type": "bogus_check", "value_mm": 1.0 }
          ]
        }"#,
    )
    .unwrap();
    fs::write(
        cfg_dir.join("skills").join("four.json"),
        r#"{ "schema": "seda-routing-skill/1", "id": "four-layer-only", "version": "1.0",
             "applies_to": { "layers": 4 }, "rules": { "overrides": [] } }"#,
    )
    .unwrap();

    let paths = find_project_config(&root.join("sub").join("board.kicad_pcb"))
        .unwrap()
        .expect("project config found from board subdirectory");
    assert_eq!(paths.config.fixed, vec!["J1", "P1"]);
    assert_eq!(paths.config.routing.grid_mm, Some(0.15));
    assert_eq!(paths.config.placement.iterations, Some(2500));

    let (packs, applied, warnings) = load_skill_packs(&paths, 2).unwrap();
    assert_eq!(packs.len(), 1, "only the two-layer skill applies; warnings={warnings:?}");
    assert_eq!(applied.len(), 1);
    assert_eq!(applied[0].id, "two-layer-power");
    assert_eq!(applied[0].version, "1.0");
    assert_eq!(applied[0].sha256.len(), 64);
    assert!(warnings.iter().any(|w| w.contains("skill file missing")), "{warnings:?}");

    let mut req: Requirements = serde_json::from_str(req_text).unwrap();
    let merge_notes = merge_skill_rules(&mut req, &packs);
    assert!(merge_notes.is_empty(), "{merge_notes:?}");
    assert_eq!(req.overrides.len(), 2);
    assert_eq!(req.diff_pairs.len(), 1);

    let plane_names = collect_plane_layers(Some(&paths.config), &packs);
    assert_eq!(plane_names, vec!["In1.Cu", "In2.Cu"]);

    let board = parse_board_text(BOARD, "synthetic", "rev").unwrap();
    let mut rules = compile_rules(&board, &req, &plane_names);
    let check_notes = apply_skill_checks(&mut rules, &packs);
    assert!((rules.rule("A").width_mm - 0.5).abs() < 1e-9);
    assert!((rules.rule("D_N").clearance_mm - 0.3).abs() < 1e-9);
    assert_eq!(rules.diff_pairs.len(), 1);
    assert!(check_notes.iter().any(|n| n.contains("bogus_check")), "{check_notes:?}");
    // The 2-layer synthetic board has no In1.Cu/In2.Cu, so none of the declared
    // plane names match a copper layer and the plane list stays empty.
    assert!(rules.plane_layers.is_empty());

    // The applied skills record serializes with the rule table.
    rules.applied_skills = applied;
    let json = serde_json::to_string(&rules).unwrap();
    assert!(json.contains("two-layer-power"));
    let parsed: seda_routing_core::RouteRules = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed.applied_skills.len(), 1);
    let _ = AppliedSkill {
        id: "x".into(),
        version: "1".into(),
        file: "f".into(),
        sha256: "0".repeat(64),
    };

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn missing_project_config_is_not_an_error() {
    let root = temp_dir("none");
    fs::write(root.join("board.kicad_pcb"), "(kicad_pcb)").unwrap();
    let found = find_project_config(&root.join("board.kicad_pcb")).unwrap();
    assert!(found.is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn legacy_spcb_config_dir_and_schemas_still_load() {
    let root = temp_dir("legacy");
    let cfg_dir = root.join(".spcb");
    fs::create_dir_all(cfg_dir.join("skills")).unwrap();
    fs::create_dir_all(root.join("sub")).unwrap();
    fs::write(root.join("sub").join("board.kicad_pcb"), "(kicad_pcb)").unwrap();
    fs::write(
        cfg_dir.join("project.json"),
        r#"{ "schema": "spcb-project/1", "fixed": ["J1"] }"#,
    )
    .unwrap();
    fs::write(
        cfg_dir.join("skills").join("index.json"),
        r#"{ "skills": [ { "id": "legacy", "version": "1.0", "file": "legacy.json" } ] }"#,
    )
    .unwrap();
    fs::write(
        cfg_dir.join("skills").join("legacy.json"),
        r#"{ "schema": "spcb-skill/1", "id": "legacy", "version": "1.0",
             "applies_to": { "layers": 2 }, "rules": { "overrides": [] } }"#,
    )
    .unwrap();
    let paths = find_project_config(&root.join("sub").join("board.kicad_pcb"))
        .unwrap()
        .expect("legacy config should load");
    assert!(paths.config_dir.ends_with(".spcb"));
    assert_eq!(paths.config.fixed, vec!["J1".to_string()]);
    let (packs, applied, warnings) = load_skill_packs(&paths, 2).unwrap();
    assert_eq!(packs.len(), 1);
    assert_eq!(applied.len(), 1);
    assert!(warnings.is_empty(), "warnings: {warnings:?}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn new_config_dir_takes_precedence_over_legacy() {
    let root = temp_dir("prefer-new");
    fs::create_dir_all(root.join(".seda-routing")).unwrap();
    fs::create_dir_all(root.join(".spcb")).unwrap();
    fs::write(root.join("board.kicad_pcb"), "(kicad_pcb)").unwrap();
    fs::write(
        root.join(".seda-routing").join("project.json"),
        r#"{ "schema": "seda-routing-project/1", "fixed": ["NEW"] }"#,
    )
    .unwrap();
    fs::write(
        root.join(".spcb").join("project.json"),
        r#"{ "schema": "spcb-project/1", "fixed": ["OLD"] }"#,
    )
    .unwrap();
    let paths = find_project_config(&root.join("board.kicad_pcb"))
        .unwrap()
        .unwrap();
    assert!(paths.config_dir.ends_with(".seda-routing"));
    assert_eq!(paths.config.fixed, vec!["NEW".to_string()]);
    let _ = fs::remove_dir_all(&root);
}
