use seda_cad::{
    add_board_footprint, add_track, add_via, add_zone, collect_pads, import_spcb_plans,
    move_footprint, remove_footprint, run_drc, set_footprint_fields, set_outline_rect,
    sync_board,
};
use seda_core::{LabelKind, NetLabel, Point2, Project, SchSymbol, Side};
use seda_library::Library;
use seda_schematic::find_pin_position;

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

fn add_label(project: &mut Project, lib: &Library, name: &str, pin: &str) {
    let p = find_pin_position(project, lib, pin).unwrap();
    let n = project.schematic.labels.len();
    project.schematic.labels.push(NetLabel {
        id: format!("lbl-{n}"),
        name: name.into(),
        x: p.x,
        y: p.y,
        rotation: 0.0,
        kind: LabelKind::Local,
    });
}

fn two_connector_project(lib: &Library) -> Project {
    let mut project = Project::new("cad");
    set_outline_rect(&mut project, 0.0, 0.0, 60.0, 40.0).unwrap();
    add_symbol(&mut project, lib, "Conn_01x02", "J1", 25.0, 40.0);
    add_symbol(&mut project, lib, "Conn_01x02", "J2", 50.0, 40.0);
    add_label(&mut project, lib, "N1", "J1.1");
    add_label(&mut project, lib, "N1", "J2.1");
    for pin in ["J1.2", "J2.2"] {
        let p = find_pin_position(&project, lib, pin).unwrap();
        project.schematic.no_connects.push(p);
    }
    project
}

#[test]
fn sync_board_builds_footprints_and_pad_nets() {
    let lib = Library::builtin();
    let mut project = two_connector_project(&lib);
    let report = sync_board(&mut project, &lib);
    assert_eq!(report.added.len(), 2);
    assert_eq!(project.board.footprints.len(), 2);
    let j1 = project.board.footprints.iter().find(|f| f.reference == "J1").unwrap();
    assert!(j1.pads.iter().all(|p| !p.smd && p.drill_mm > 0.0));
    assert!(j1.pads.iter().all(|p| p.layers.len() == 2));
    let pads = collect_pads(&project, &lib);
    let j1p1 = pads.iter().find(|p| p.reference == "J1" && p.number == "1").unwrap();
    assert_eq!(j1p1.net, "N1");
    let j1p2 = pads.iter().find(|p| p.reference == "J1" && p.number == "2").unwrap();
    assert_eq!(j1p2.net, "");
    // Second sync preserves placement and does not duplicate footprints.
    move_footprint(&mut project, "J1", Some(12.0), Some(12.0), Some(90.0), None, Some(true)).unwrap();
    let report2 = sync_board(&mut project, &lib);
    assert!(report2.added.is_empty());
    assert_eq!(project.board.footprints.len(), 2);
    let j1 = project.board.footprints.iter().find(|f| f.reference == "J1").unwrap();
    assert_eq!((j1.x, j1.y, j1.rotation, j1.locked), (12.0, 12.0, 90.0, true));
}

#[test]
fn drc_checks_connectivity_clearance_and_width() {
    let lib = Library::builtin();
    let mut project = two_connector_project(&lib);
    sync_board(&mut project, &lib);
    move_footprint(&mut project, "J1", Some(10.0), Some(10.0), Some(0.0), None, None).unwrap();
    move_footprint(&mut project, "J2", Some(30.0), Some(10.0), Some(0.0), None, None).unwrap();
    // Before routing: connectivity fails, everything else passes.
    let pre = run_drc(&project, &lib);
    assert!(!pre.ok);
    let conn = pre.checks.iter().find(|c| c.name == "connectivity").unwrap();
    assert!(!conn.ok);
    for c in &pre.checks {
        if c.name != "connectivity" {
            assert!(c.ok, "unexpected pre-route failure: {} {} {:?}", c.name, c.detail, c.items);
        }
    }
    // Add a track between the two N1 pads (pad 1 local y=-2.54 -> world y=7.46).
    add_track(
        &mut project,
        "N1",
        "F.Cu",
        Some(0.25),
        vec![Point2::new(10.0, 7.46), Point2::new(30.0, 7.46)],
    )
    .unwrap();
    let post = run_drc(&project, &lib);
    assert!(post.ok, "{:?}", post.checks.iter().filter(|c| !c.ok).collect::<Vec<_>>());

    // Foreign-net track crossing the N1 track violates clearance.
    add_track(
        &mut project,
        "OTHER",
        "F.Cu",
        Some(0.25),
        vec![Point2::new(20.0, 5.0), Point2::new(20.0, 10.0)],
    )
    .unwrap();
    let bad = run_drc(&project, &lib);
    assert!(!bad.ok);
    let clearance = bad.checks.iter().find(|c| c.name == "clearance").unwrap();
    assert!(!clearance.ok, "{}", clearance.detail);
    assert!(clearance.items.iter().any(|i| i.contains("clearance")));

    // Reject invalid track width and via drill >= diameter.
    assert!(add_track(&mut project, "N1", "F.Cu", Some(0.0), vec![Point2::new(1.0, 1.0), Point2::new(2.0, 2.0)]).is_err());
    assert!(add_via(&mut project, "N1", 20.0, 20.0, Some(0.5), Some(0.5)).is_err());
    assert!(add_track(&mut project, "N1", "NoSuchLayer", None, vec![Point2::new(1.0, 1.0), Point2::new(2.0, 2.0)]).is_err());
}

#[test]
fn drc_hole_clearance_detects_foreign_track_near_via_hole() {
    let lib = Library::builtin();
    let mut project = two_connector_project(&lib);
    sync_board(&mut project, &lib);
    move_footprint(&mut project, "J1", Some(10.0), Some(10.0), Some(0.0), None, None).unwrap();
    move_footprint(&mut project, "J2", Some(30.0), Some(10.0), Some(0.0), None, None).unwrap();
    add_track(
        &mut project,
        "N1",
        "F.Cu",
        Some(0.25),
        vec![Point2::new(10.0, 7.46), Point2::new(30.0, 7.46)],
    )
    .unwrap();
    add_via(&mut project, "N1", 20.0, 12.0, Some(0.8), Some(0.4)).unwrap();
    let clean = run_drc(&project, &lib);
    assert!(clean.ok, "{:?}", clean.checks.iter().filter(|c| !c.ok).collect::<Vec<_>>());
    let hole_check = clean.checks.iter().find(|c| c.name == "hole_clearance").unwrap();
    assert!(hole_check.ok, "{}", hole_check.detail);
    // Foreign track passing 0.35 mm from the via center: hole clearance 0.35 - 0.2 - 0.125 = 0.025 < 0.25.
    add_track(
        &mut project,
        "OTHER",
        "F.Cu",
        Some(0.25),
        vec![Point2::new(15.0, 12.35), Point2::new(25.0, 12.35)],
    )
    .unwrap();
    let bad = run_drc(&project, &lib);
    assert!(!bad.ok);
    let hole_bad = bad.checks.iter().find(|c| c.name == "hole_clearance").unwrap();
    assert!(!hole_bad.ok, "{}", hole_bad.detail);
    assert!(hole_bad.items.iter().any(|i| i.contains("via hole")), "{:?}", hole_bad.items);
    // Reject invalid via drill >= diameter too.
    assert!(add_via(&mut project, "N1", 25.0, 25.0, Some(0.5), Some(0.5)).is_err());
}

#[test]
fn board_only_mounting_hole_survives_sync_and_checks_hole_clearance() {
    let lib = Library::builtin();
    let mut project = two_connector_project(&lib);
    sync_board(&mut project, &lib);
    move_footprint(&mut project, "J1", Some(10.0), Some(10.0), Some(0.0), None, None).unwrap();
    move_footprint(&mut project, "J2", Some(30.0), Some(10.0), Some(0.0), None, None).unwrap();
    add_track(
        &mut project,
        "N1",
        "F.Cu",
        Some(0.25),
        vec![Point2::new(10.0, 7.46), Point2::new(30.0, 7.46)],
    )
    .unwrap();
    let reference = add_board_footprint(
        &mut project,
        &lib,
        "MountingHole_3.2mm",
        Some("H1"),
        50.0,
        30.0,
        0.0,
        None,
        true,
    )
    .unwrap();
    assert_eq!(reference, "H1");
    let h1 = project.board.footprints.iter().find(|f| f.reference == "H1").unwrap();
    assert!(h1.board_only && h1.locked);
    assert_eq!(h1.pads.len(), 1);
    assert!(!h1.pads[0].smd && !h1.pads[0].plated);
    assert!(h1.pads[0].layers.is_empty(), "NPTH pad must not have copper layers");
    // Sync from schematic keeps the board-only footprint.
    let report = sync_board(&mut project, &lib);
    assert!(project.board.footprints.iter().any(|f| f.reference == "H1"));
    assert!(!report.removed.contains(&"H1".to_string()));
    let clean = run_drc(&project, &lib);
    assert!(clean.ok, "{:?}", clean.checks.iter().filter(|c| !c.ok).collect::<Vec<_>>());
    // Auto reference for a second mounting hole.
    let h2 = add_board_footprint(&mut project, &lib, "MountingHole_3.2mm", None, 55.0, 30.0, 0.0, None, false).unwrap();
    assert_eq!(h2, "H2");
    // Foreign copper too close to H1 hole (radius 1.6): 1.9 - 1.6 - 0.125 = 0.175 < 0.25.
    add_track(
        &mut project,
        "OTHER",
        "F.Cu",
        Some(0.25),
        vec![Point2::new(45.0, 31.9), Point2::new(55.0, 31.9)],
    )
    .unwrap();
    let bad = run_drc(&project, &lib);
    assert!(!bad.ok);
    let hole = bad.checks.iter().find(|c| c.name == "hole_clearance").unwrap();
    assert!(!hole.ok, "{}", hole.detail);
    assert!(hole.items.iter().any(|i| i.contains("H1")), "{:?}", hole.items);
    // Adding a duplicate reference is rejected.
    assert!(add_board_footprint(&mut project, &lib, "MountingHole_3.2mm", Some("H1"), 5.0, 5.0, 0.0, None, false).is_err());
}

#[test]
fn drc_keepout_zone_flags_copper() {
    let lib = Library::builtin();
    let mut project = two_connector_project(&lib);
    sync_board(&mut project, &lib);
    move_footprint(&mut project, "J1", Some(10.0), Some(10.0), Some(0.0), None, None).unwrap();
    move_footprint(&mut project, "J2", Some(30.0), Some(10.0), Some(0.0), None, None).unwrap();
    add_track(
        &mut project,
        "N1",
        "F.Cu",
        Some(0.25),
        vec![Point2::new(10.0, 7.46), Point2::new(30.0, 7.46)],
    )
    .unwrap();
    let rect = vec![
        Point2::new(18.0, 6.0),
        Point2::new(24.0, 6.0),
        Point2::new(24.0, 9.0),
        Point2::new(18.0, 9.0),
    ];
    add_zone(&mut project, "", vec!["F.Cu".into()], false, None, rect.clone()).unwrap();
    let with_zone = run_drc(&project, &lib);
    assert!(with_zone.ok, "{:?}", with_zone.checks.iter().filter(|c| !c.ok).collect::<Vec<_>>());
    assert!(with_zone.warnings.iter().any(|w| w.contains("zone")));
    let kz = run_drc(&project, &lib);
    let kcheck = kz.checks.iter().find(|c| c.name == "keepout").unwrap();
    assert!(kcheck.ok, "{}", kcheck.detail);
    // Add a keepout over the N1 track: copper track overlaps it.
    add_zone(&mut project, "", vec!["F.Cu".into()], true, None, rect).unwrap();
    let bad = run_drc(&project, &lib);
    assert!(!bad.ok);
    let kbad = bad.checks.iter().find(|c| c.name == "keepout").unwrap();
    assert!(!kbad.ok, "{}", kbad.detail);
    assert!(kbad.items.iter().any(|i| i.contains("keepout")), "{:?}", kbad.items);
}

#[test]
fn import_spcb_plans_updates_placement_tracks_and_vias() {
    let lib = Library::builtin();
    let mut project = two_connector_project(&lib);
    sync_board(&mut project, &lib);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("seda-plan-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let placement = dir.join("p.json");
    let route = dir.join("r.json");
    seda_core::write_text_atomic(
        &placement,
        r#"{"schema":"spcb/1","moves":[{"reference":"J1","x":11.5,"y":12.5,"rotation":90.0,"side":"top"},{"reference":"J2","x":33.0,"y":14.0,"rotation":0.0,"side":"top"}],"fixed":["J2"]}"#,
    )
    .unwrap();
    seda_core::write_text_atomic(
        &route,
        r#"{"schema":"spcb/1","tracks":[{"net":"N1","layer":0,"width":0.25,"points":[{"x":11.5,"y":10.0},{"x":33.0,"y":11.5}],"uuid":"t1"}],"vias":[{"net":"N1","x":20.0,"y":10.0,"diameter":0.8,"drill":0.4,"layers":[0,1],"uuid":"v1"}],"unrouted":[]}"#,
    )
    .unwrap();
    let report = import_spcb_plans(&mut project, Some(&placement), Some(&route)).unwrap();
    assert_eq!(report.applied_placement, 2);
    assert_eq!(report.applied_tracks, 1);
    assert_eq!(report.applied_vias, 1);
    assert!(report.unrouted.is_empty());
    let j1 = project.board.footprints.iter().find(|f| f.reference == "J1").unwrap();
    assert_eq!((j1.x, j1.y, j1.rotation), (11.5, 12.5, 90.0));
    let j2 = project.board.footprints.iter().find(|f| f.reference == "J2").unwrap();
    assert!(j2.locked);
    assert_eq!(project.board.tracks.len(), 1);
    assert_eq!(project.board.tracks[0].id, "t1");
    assert_eq!(project.board.vias[0].layers, vec![0, 1]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn footprint_field_updates_mirror_value_and_remove_requires_unlock() {
    let lib = Library::builtin();
    let mut project = Project::new("fields");
    add_symbol(&mut project, &lib, "R_0603", "R1", 25.0, 40.0);
    sync_board(&mut project, &lib);
    set_footprint_fields(&mut project, "R1", Some(" 4.7k "), Some("RC0603-4K7")).unwrap();
    let fp = project.board.footprints.iter().find(|f| f.reference == "R1").unwrap();
    assert_eq!(fp.value, "4.7k");
    assert_eq!(fp.mpn, "RC0603-4K7");
    let sym = project.schematic.symbols.iter().find(|s| s.reference == "R1").unwrap();
    assert_eq!(sym.value, "4.7k");
    assert!(set_footprint_fields(&mut project, "R1", Some("   "), None).is_err());
    assert!(set_footprint_fields(&mut project, "NOPE", Some("x"), None).is_err());
    // Clear MPN with an empty string.
    set_footprint_fields(&mut project, "R1", None, Some("")).unwrap();
    let fp = project.board.footprints.iter().find(|f| f.reference == "R1").unwrap();
    assert_eq!(fp.mpn, "");
    assert_eq!(fp.value, "4.7k");
    // Locked footprints cannot be removed.
    move_footprint(&mut project, "R1", None, None, None, None, Some(true)).unwrap();
    let err = remove_footprint(&mut project, "R1").unwrap_err();
    assert!(err.contains("locked"), "{err}");
    move_footprint(&mut project, "R1", None, None, None, None, Some(false)).unwrap();
    remove_footprint(&mut project, "R1").unwrap();
    assert!(project.board.footprints.is_empty());
    assert!(remove_footprint(&mut project, "R1").is_err());
    // Schematic symbol remains after board footprint removal.
    assert!(project.schematic.symbols.iter().any(|s| s.reference == "R1"));
    // A fresh sync restores the footprint with the mirrored value.
    sync_board(&mut project, &lib);
    let fp = project.board.footprints.iter().find(|f| f.reference == "R1").unwrap();
    assert_eq!(fp.value, "4.7k");
}

#[test]
fn bottom_side_remaps_smd_pad_layers() {
    let lib = Library::builtin();
    let mut project = Project::new("bottom");
    add_symbol(&mut project, &lib, "R_0603", "R1", 25.0, 40.0);
    // No NC needed; only board footprint layer mapping is tested.
    sync_board(&mut project, &lib);
    move_footprint(&mut project, "R1", Some(20.0), Some(20.0), None, Some(Side::Bottom), None).unwrap();
    let fp = &project.board.footprints[0];
    assert_eq!(fp.side, Side::Bottom);
    assert!(fp.pads.iter().all(|p| p.layers == vec![1]));
}
