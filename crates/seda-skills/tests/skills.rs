use std::time::{SystemTime, UNIX_EPOCH};

use seda_core::{write_text_atomic, LabelKind, NetLabel, Project, SchSymbol};
use seda_library::Library;
use seda_schematic::find_pin_position;
use seda_skills::{
    add_skill_file, apply_skill, builtin_skills, check_skills, disable_skill, load_enabled_skills,
    load_index, merged_pcb, remove_skill, validate_skill,
};

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("seda-skill-{tag}-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(dir.join(".seda").join("skills")).unwrap();
    dir
}

fn add_symbol(project: &mut Project, lib: &Library, part_id: &str, reference: &str, x: f64, y: f64) {
    let part = lib.get(part_id).unwrap();
    project.schematic.symbols.push(SchSymbol {
        id: format!("sym-{reference}"),
        part_id: part.id.clone(),
        reference: reference.into(),
        value: part.name.clone(),
        footprint_id: part.default_footprint().map(|f| f.id.clone()).unwrap_or_default(),
        x,
        y,
        rotation: 0.0,
        unit: 1,
        dnp: false,
        locked: false,
    });
}

fn label_at(project: &mut Project, lib: &Library, name: &str, pin: &str) {
    let p = find_pin_position(project, lib, pin).unwrap();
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

#[test]
fn builtin_skills_validate() {
    let skills = builtin_skills();
    assert_eq!(skills.len(), 4);
    for s in &skills {
        assert!(validate_skill(s).is_empty(), "{}: {:?}", s.id, validate_skill(s));
    }
    let rf = skills.iter().find(|s| s.id == "rf-short").unwrap();
    assert!(rf.pcb.net_weights.get("RF").copied().unwrap() > 1.0);
    assert_eq!(rf.pcb.via_cost, Some(30.0));
    let fc = skills.iter().find(|s| s.id == "drone-fc").unwrap();
    assert_eq!(fc.pcb.via_cost, Some(30.0));
    assert_eq!(fc.pcb.grid_mm, Some(0.2));
    assert_eq!(fc.pcb.route_passes, Some(12));
    assert!(fc.pcb.net_weights.get("ANT").copied().unwrap() >= 4.0);
}

#[test]
fn apply_disable_and_remove_skill_updates_index_and_project() {
    let dir = temp_dir("apply");
    let mut project = Project::new("skilltest");
    let skill = apply_skill(&dir, &mut project, "blinky-basics").unwrap();
    assert_eq!(skill.id, "blinky-basics");
    assert_eq!(project.applied_skills.len(), 1);
    assert!(project.applied_skills[0].sha256.len() == 64);
    let idx = load_index(&dir).unwrap();
    assert_eq!(idx.skills.len(), 1);
    assert!(idx.skills[0].enabled);
    assert!(dir.join(".seda").join("skills").join("blinky-basics.json").is_file());
    assert!(disable_skill(&dir, &mut project, "blinky-basics").unwrap());
    assert!(project.applied_skills.is_empty());
    assert!(!load_index(&dir).unwrap().skills[0].enabled);
    assert!(remove_skill(&dir, &mut project, "blinky-basics").unwrap());
    assert!(load_index(&dir).unwrap().skills.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn custom_skill_checks_required_parts_nets_and_exports_pcb_constraints() {
    let dir = temp_dir("custom");
    let lib = Library::builtin();
    let mut project = Project::new("custom");
    add_symbol(&mut project, &lib, "R_0603", "R1", 50.0, 50.0);
    add_symbol(&mut project, &lib, "LED_0603", "D1", 70.0, 50.0);
    label_at(&mut project, &lib, "LED", "R1.2");
    label_at(&mut project, &lib, "LED", "D1.2");
    for pin in ["R1.1", "D1.1"] {
        let p = find_pin_position(&project, &lib, pin).unwrap();
        project.schematic.no_connects.push(p);
    }
    let skill_path = dir.join("custom-led.json");
    write_text_atomic(
        &skill_path,
        r#"{
          "schema": "seda-skill/1",
          "id": "custom-led",
          "version": "1.0.0",
          "name": "Custom LED block",
          "parts": {"required": [{"part_id": "R_0603", "min_qty": 1}, {"part_id": "LED_0603", "min_qty": 1}]},
          "checks": [{"type": "required_net", "net": "LED"}],
          "pcb": {"net_weights": {"LED": 3.0}, "via_cost": 24.0, "fixed": ["D1"]}
        }"#,
    )
    .unwrap();
    add_skill_file(&dir, &mut project, &skill_path).unwrap();
    let (skills, warnings) = load_enabled_skills(&dir, &project).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(skills.len(), 1);
    let report = check_skills(&project, &lib, &skills);
    assert!(report.ok, "{:?}", report.results);
    assert_eq!(report.errors, 0);
    let merged = merged_pcb(&skills);
    assert_eq!(merged.net_weights.get("LED"), Some(&3.0));
    assert_eq!(merged.via_cost, Some(24.0));
    assert_eq!(merged.fixed, vec!["D1".to_string()]);

    // Remove D1 -> required part + required net both fail.
    project.schematic.symbols.retain(|s| s.reference != "D1");
    let report2 = check_skills(&project, &lib, &skills);
    assert!(!report2.ok);
    let codes: Vec<String> = report2.results[0].items.iter().map(|i| i.code.clone()).collect();
    assert!(codes.contains(&"missing_part".to_string()), "{codes:?}");
    // LED label remains at R1.2 so net LED still exists; remove it and re-check required_net.
    project.schematic.labels.retain(|l| l.name != "LED");
    let report3 = check_skills(&project, &lib, &skills);
    let codes3: Vec<String> = report3.results[0].items.iter().map(|i| i.code.clone()).collect();
    assert!(codes3.contains(&"required_net".to_string()), "{codes3:?}");
    let _ = std::fs::remove_dir_all(&dir);
}
