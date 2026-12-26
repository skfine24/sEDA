use std::time::{SystemTime, UNIX_EPOCH};

use seda_cad::{add_track, add_via, add_zone, move_footprint, set_copper_layers, sync_board};
use seda_core::{LabelKind, NetLabel, Point2, Project, SchSymbol};
use seda_gerber::{export_gerber, export_gerber_with_options, GerberOptions};
use seda_library::Library;
use seda_schematic::find_pin_position;

fn fixture(lib: &Library) -> Project {
    let mut project = Project::new("gerberfix");
    for (part, reference, x, y) in [("R_0603", "R1", 50.0, 50.0), ("C_0603", "C1", 70.0, 50.0)] {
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
    for (pin, name) in [("R1.2", "N1"), ("C1.1", "N1")] {
        let p = find_pin_position(&project, lib, pin).unwrap();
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
    for pin in ["R1.1", "C1.2"] {
        let p = find_pin_position(&project, lib, pin).unwrap();
        project.schematic.no_connects.push(p);
    }
    sync_board(&mut project, lib);
    move_footprint(&mut project, "R1", Some(10.0), Some(10.0), Some(0.0), None, None).unwrap();
    move_footprint(&mut project, "C1", Some(25.0), Some(10.0), Some(0.0), None, None).unwrap();
    add_track(
        &mut project,
        "N1",
        "F.Cu",
        Some(0.25),
        vec![Point2::new(10.8, 10.0), Point2::new(24.2, 10.0)],
    )
    .unwrap();
    add_via(&mut project, "N1", 17.5, 10.0, Some(0.8), Some(0.4)).unwrap();
    project
}

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("seda-gerber-{tag}-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn native_gerber_and_excellon_export_has_expected_layers_and_syntax() {
    let lib = Library::builtin();
    let project = fixture(&lib);
    let dir = temp_dir("layers");
    let report = export_gerber(&project, &lib, &dir).unwrap();
    assert!(report.ok);
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    assert!(report.drills >= 1);
    assert!(report.copper_features >= 4);
    let files = report.files;
    for key in [
        "copper_0",
        "copper_1",
        "edge_cuts",
        "mask_top",
        "mask_bottom",
        "paste_top",
        "paste_bottom",
        "silk_top",
        "silk_bottom",
        "drill_pth",
        "drill_npth",
    ] {
        assert!(files.contains_key(key), "missing gerber output key {key}");
        let path = files.get(key).unwrap();
        assert!(std::path::Path::new(path).is_file(), "missing file {path}");
    }
    let f_cu = std::fs::read_to_string(dir.join("F_Cu.gtl")).unwrap();
    assert!(f_cu.starts_with("G04 sEDA Gerber export*"));
    assert!(f_cu.contains("%FSLAX46Y46*%"));
    assert!(f_cu.contains("%MOMM*%"));
    assert!(f_cu.contains("%TF.FileFunction,Copper,L1,Top*%"));
    assert!(f_cu.contains("%ADD10R,") || f_cu.contains("%ADD10C,"));
    // No whitespace between D-code and aperture template.
    assert!(!f_cu.lines().any(|l| l.starts_with("%ADD") && l.contains("ADD10 ")));
    assert!(f_cu.contains("D03*"));
    assert!(f_cu.contains("D01*"));
    assert!(f_cu.trim_end().ends_with("M02*"));
    let b_cu = std::fs::read_to_string(dir.join("B_Cu.gbl")).unwrap();
    assert!(b_cu.contains("D03*"), "via should flash on B.Cu too");
    let edge = std::fs::read_to_string(dir.join("Edge_Cuts.gm1")).unwrap();
    assert!(edge.contains("Profile,NP"));
    assert!(edge.contains("D01*"));
    let mask = std::fs::read_to_string(dir.join("F_Mask.gts")).unwrap();
    assert!(mask.contains("D03*"));
    let paste = std::fs::read_to_string(dir.join("F_Paste.gtp")).unwrap();
    assert!(paste.contains("D03*"));
    let silk = std::fs::read_to_string(dir.join("F_Silkscreen.gto")).unwrap();
    assert!(silk.contains("D03*"), "silkscreen reference text should emit flashes");
    let pth = std::fs::read_to_string(dir.join("PTH.drl")).unwrap();
    assert!(pth.starts_with("M48"));
    assert!(pth.contains("METRIC"));
    assert!(pth.contains("T1C0.400"));
    assert!(pth.contains("X"));
    assert!(pth.contains("M30"));
    let npth = std::fs::read_to_string(dir.join("NPTH.drl")).unwrap();
    assert!(npth.contains("M48") && npth.contains("M30"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn four_layer_and_zone_warning() {
    let lib = Library::builtin();
    let mut project = fixture(&lib);
    set_copper_layers(&mut project, 4).unwrap();
    add_zone(
        &mut project,
        "N1",
        vec!["F.Cu".into(), "B.Cu".into()],
        false,
        None,
        vec![
            Point2::new(5.0, 5.0),
            Point2::new(20.0, 5.0),
            Point2::new(20.0, 15.0),
            Point2::new(5.0, 15.0),
        ],
    )
    .unwrap();
    let dir = temp_dir("4l");
    let report = export_gerber(&project, &lib, &dir).unwrap();
    assert!(report.ok);
    assert!(report.warnings.iter().any(|w| w.contains("zone") && w.contains("scanline")));
    assert_eq!(report.zones_filled, 2, "zone on F.Cu + B.Cu");
    assert!(report.zone_features > 20, "zone should produce scanline strokes: {}", report.zone_features);
    assert_eq!(report.zone_step_mm, 0.25);
    for name in ["F_Cu.gtl", "In1_Cu.g1", "In2_Cu.g2", "B_Cu.gbl", "PTH.drl"] {
        assert!(dir.join(name).is_file(), "missing {name}");
    }
    let inner = std::fs::read_to_string(dir.join("In1_Cu.g1")).unwrap();
    assert!(inner.contains("%TF.FileFunction,Copper,L2,Inr*%"));
    let fcu = std::fs::read_to_string(dir.join("F_Cu.gtl")).unwrap();
    assert!(fcu.contains("%ADD"), "zone fill aperture missing");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn zone_fill_step_keepout_and_validation() {
    let lib = Library::builtin();
    let mut project = fixture(&lib);
    let zone_poly = vec![
        Point2::new(2.0, 2.0),
        Point2::new(30.0, 2.0),
        Point2::new(30.0, 18.0),
        Point2::new(2.0, 18.0),
    ];
    add_zone(&mut project, "N1", vec!["F.Cu".into()], false, Some(0.2), zone_poly.clone()).unwrap();
    let dir1 = temp_dir("zone_a");
    let coarse = export_gerber_with_options(
        &project, &lib, &dir1, &GerberOptions { zone_step_mm: 0.5 },
    ).unwrap();
    let dir2 = temp_dir("zone_b");
    let fine = export_gerber(&project, &lib, &dir2).unwrap();
    assert!(coarse.zones_filled >= 1);
    assert!(coarse.zone_features > 0);
    assert!(fine.zone_features > coarse.zone_features, "finer step should produce more rows");
    // A keepout covering the whole zone polygon must suppress the fill completely.
    add_zone(
        &mut project,
        "",
        vec!["F.Cu".into()],
        true,
        None,
        zone_poly.clone(),
    )
    .unwrap();
    let dir3 = temp_dir("zone_c");
    let with_keepout = export_gerber(&project, &lib, &dir3).unwrap();
    assert!(
        with_keepout.zone_features < fine.zone_features,
        "keepout should reduce zone fill ({} vs {})",
        with_keepout.zone_features,
        fine.zone_features
    );
    assert!(with_keepout.zones_filled <= 1, "keepout should suppress zone fill");
    // Invalid step is rejected.
    assert!(export_gerber_with_options(
        &project, &lib, &dir1, &GerberOptions { zone_step_mm: 0.01 }
    ).is_err());
    let _ = std::fs::remove_dir_all(&dir1);
    let _ = std::fs::remove_dir_all(&dir2);
    let _ = std::fs::remove_dir_all(&dir3);
}
