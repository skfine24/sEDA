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

    // omit tracks for a clean sPCB work board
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
