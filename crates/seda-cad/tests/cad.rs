use seda_cad::{
    add_board_footprint, add_track, add_via, add_zone, collect_pads, import_routing_plans,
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
fn drc_via_in_pad_flags_smd_overlap_and_clears_off_pad() {
    let lib = Library::builtin();
    let mut project = Project::new("vip");
    set_outline_rect(&mut project, 0.0, 0.0, 60.0, 40.0).unwrap();
    add_symbol(&mut project, &lib, "R_0603", "R1", 25.0, 20.0);
    sync_board(&mut project, &lib);
    let pads = collect_pads(&project, &lib);
    let p1 = pads
        .iter()
        .find(|p| p.reference == "R1" && p.number == "1")
        .unwrap()
        .center;
    add_via(&mut project, "N1", p1.x, p1.y, Some(0.45), Some(0.25)).unwrap();
    let bad = run_drc(&project, &lib);
    let vip = bad.checks.iter().find(|c| c.name == "via_in_pad").unwrap();
    assert!(!vip.ok, "via at SMD pad center must fail via_in_pad");
    assert!(vip.items.iter().any(|i| i.contains("R1.1")), "{:?}", vip.items);
    // Move the via 2 mm away from the pad (keep the same via coordinates by editing it).
    let via = project.board.vias.last_mut().unwrap();
    via.x = p1.x + 5.0;
    let clean = run_drc(&project, &lib);
    let vip2 = clean.checks.iter().find(|c| c.name == "via_in_pad").unwrap();
    assert!(vip2.ok, "via off SMD pad should pass via_in_pad: {}", vip2.detail);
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
    let zfill = with_zone
        .checks
        .iter()
        .find(|c| c.name == "zone_fill")
        .expect("zone_fill check");
    assert!(zfill.ok, "{}", zfill.detail);
    assert!(zfill.detail.contains("copper zone"), "{}", zfill.detail);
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
fn drc_dangling_track_endpoints_detected() {
    let lib = Library::builtin();
    let mut project = two_connector_project(&lib);
    sync_board(&mut project, &lib);
    move_footprint(&mut project, "J1", Some(10.0), Some(10.0), Some(0.0), None, None).unwrap();
    move_footprint(&mut project, "J2", Some(30.0), Some(10.0), Some(0.0), None, None).unwrap();
    let pads = collect_pads(&project, &lib);
    let p1 = pads.iter().find(|p| p.reference == "J1" && p.number == "1").unwrap().center;
    let p2 = pads.iter().find(|p| p.reference == "J2" && p.number == "1").unwrap().center;
    // No tracks: no dangling endpoints.
    let d0 = run_drc(&project, &lib);
    assert!(d0.checks.iter().find(|c| c.name == "dangling_tracks").unwrap().ok);
    // Proper pad-to-pad track: no dangling endpoints.
    add_track(&mut project, "N1", "F.Cu", Some(0.25), vec![p1, p2]).unwrap();
    let d1 = run_drc(&project, &lib);
    let dang = d1.checks.iter().find(|c| c.name == "dangling_tracks").unwrap();
    assert!(dang.ok, "{}: {:?}", dang.detail, dang.items);
    // Stub starting on the main track with a free end is reported.
    add_track(
        &mut project,
        "N1",
        "F.Cu",
        Some(0.25),
        vec![Point2::new(20.0, p1.y), Point2::new(20.0, p1.y + 4.0)],
    )
    .unwrap();
    let d2 = run_drc(&project, &lib);
    let dang = d2.checks.iter().find(|c| c.name == "dangling_tracks").unwrap();
    assert!(!dang.ok, "{}", dang.detail);
    assert!(dang.items.iter().any(|i| i.contains("is dangling")), "{:?}", dang.items);
    let dangling_count = dang.items.len();
    assert_eq!(d2.waived_count, 0);
    // A matching waiver suppresses the dangling item and is recorded in the report.
    project.drc_waivers.push(seda_core::DrcWaiver {
        id: "w-test".into(),
        check: "dangling_tracks".into(),
        contains: "is dangling".into(),
        reason: "waiver test".into(),
    });
    let d2w = run_drc(&project, &lib);
    let dang = d2w.checks.iter().find(|c| c.name == "dangling_tracks").unwrap();
    assert!(dang.ok, "{}: {:?}", dang.detail, dang.items);
    assert!(dang.items.is_empty());
    assert!(dang.detail.contains("waived"), "{}", dang.detail);
    assert_eq!(d2w.waived_count, dangling_count);
    assert_eq!(d2w.waived.len(), dangling_count);
    assert!(d2w
        .waived
        .iter()
        .all(|w| w.check == "dangling_tracks" && w.waiver_id == "w-test" && w.reason == "waiver test"));
    assert!(d2w.ok, "{:?}", d2w.checks.iter().filter(|c| !c.ok).collect::<Vec<_>>());
    // A non-matching waiver leaves the check failing.
    project.drc_waivers[0].contains = "no-such-text".into();
    let d2n = run_drc(&project, &lib);
    assert!(!d2n.ok);
    assert_eq!(d2n.waived_count, 0);
    project.drc_waivers.clear();
    // A branch whose both ends lie on the main track is connected at both ends.
    project.board.tracks.clear();
    add_track(&mut project, "N1", "F.Cu", Some(0.25), vec![p1, p2]).unwrap();
    add_track(
        &mut project,
        "N1",
        "F.Cu",
        Some(0.25),
        vec![Point2::new(20.0, p1.y), Point2::new(23.0, p1.y)],
    )
    .unwrap();
    let d3 = run_drc(&project, &lib);
    let dang = d3.checks.iter().find(|c| c.name == "dangling_tracks").unwrap();
    assert!(dang.ok, "{}: {:?}", dang.detail, dang.items);
}

#[test]
fn board_stats_reports_net_lengths_and_layers() {
    let lib = Library::builtin();
    let mut project = two_connector_project(&lib);
    sync_board(&mut project, &lib);
    move_footprint(&mut project, "J1", Some(10.0), Some(10.0), Some(0.0), None, None).unwrap();
    move_footprint(&mut project, "J2", Some(30.0), Some(10.0), Some(0.0), None, None).unwrap();
    let pads = collect_pads(&project, &lib);
    let p1 = pads.iter().find(|p| p.reference == "J1" && p.number == "1").unwrap().center;
    let p2 = pads.iter().find(|p| p.reference == "J2" && p.number == "1").unwrap().center;
    add_track(&mut project, "N1", "F.Cu", Some(0.25), vec![p1, p2]).unwrap();
    add_via(
        &mut project,
        "N1",
        (p1.x + p2.x) / 2.0,
        p1.y,
        Some(0.8),
        Some(0.4),
    )
    .unwrap();
    let stats = seda_cad::board_stats(&project, &lib);
    assert_eq!(stats["board"]["layers"], 2);
    assert_eq!(stats["board"]["outline_area_mm2"], 2400.0);
    assert_eq!(stats["board"]["net_area_mm2"], 2400.0);
    assert_eq!(stats["components"]["footprints"], 2);
    assert_eq!(stats["components"]["top"], 2);
    assert_eq!(stats["components"]["bottom"], 0);
    assert_eq!(stats["components"]["tht_pads"], 4);
    assert!(stats["components"]["courtyard_area_mm2"].as_f64().unwrap() > 0.0);
    assert!(stats["components"]["courtyard_utilization_pct"].as_f64().unwrap() > 0.0);
    let copper = &stats["copper"];
    assert_eq!(copper["tracks"], 1);
    assert_eq!(copper["track_segments"], 1);
    assert_eq!(copper["vias"], 1);
    assert_eq!(copper["min_track_width_mm"], 0.25);
    let len = copper["track_length_mm"].as_f64().unwrap();
    assert!((len - 20.0).abs() < 0.01, "track length {len}");
    let by_layer = copper["by_layer"].as_array().unwrap();
    assert_eq!(by_layer[0]["name"], "F.Cu");
    assert_eq!(by_layer[0]["tracks"], 1);
    assert!((by_layer[0]["track_length_mm"].as_f64().unwrap() - 20.0).abs() < 0.01);
    assert_eq!(by_layer[1]["name"], "B.Cu");
    assert_eq!(by_layer[1]["tracks"], 0);
    let nets = stats["nets"].as_array().unwrap();
    let n1 = nets.iter().find(|n| n["name"] == "N1").expect("N1 in nets");
    assert_eq!(n1["pads"], 2);
    assert_eq!(n1["tracks"], 1);
    assert_eq!(n1["track_segments"], 1);
    assert!((n1["track_length_mm"].as_f64().unwrap() - 20.0).abs() < 0.01);
    assert_eq!(n1["vias"], 1);
    assert_eq!(n1["layers"][0], "F.Cu");
    assert_eq!(stats["drc"]["ok"], true, "{}", stats["drc"]);
    assert_eq!(stats["drc"]["errors"], 0);
    assert!(stats["drc"]["total_checks"].as_u64().unwrap() >= 14);
}

#[test]
fn zone_fill_thermal_relief_on_same_net_plated_tht_pad() {
    let lib = Library::builtin();
    let mut project = two_connector_project(&lib);
    sync_board(&mut project, &lib);
    move_footprint(&mut project, "J1", Some(10.0), Some(10.0), Some(0.0), None, None).unwrap();
    move_footprint(&mut project, "J2", Some(30.0), Some(10.0), Some(0.0), None, None).unwrap();
    let zone_poly = vec![
        Point2::new(2.0, 2.0),
        Point2::new(58.0, 2.0),
        Point2::new(58.0, 38.0),
        Point2::new(2.0, 38.0),
    ];
    add_zone(&mut project, "N1", vec!["F.Cu".into()], false, Some(0.3), zone_poly).unwrap();
    let pads = collect_pads(&project, &lib);
    let p1 = pads
        .iter()
        .find(|p| p.reference == "J1" && p.number == "1")
        .unwrap()
        .clone();
    assert!(!p1.smd && p1.plated);
    let zone = project.board.zones.iter().find(|z| z.net == "N1").unwrap().clone();
    let step = 0.25;
    let runs = seda_cad::zone_fill_runs(&project, &lib, &pads, 0, &zone, step).unwrap();
    assert!(!runs.is_empty());
    let half = step / 2.0;
    let covered = |pt: Point2| -> bool {
        runs.iter().any(|(y, x0, x1)| {
            (pt.y - *y).abs() <= half + 1e-6
                && pt.x >= x0 - half - 1e-6
                && pt.x <= x1 + half + 1e-6
        })
    };
    // Diagonal point 0.15 mm outside the 1.7 mm pad lies in the thermal clearance gap -> empty.
    let diag = Point2::new(p1.center.x + 1.0, p1.center.y + 1.0);
    assert!(!covered(diag), "diagonal thermal gap around J1.1 should not be filled");
    // Points along the orthogonal spoke axes bridge the gap (spokes).
    let axis_x = Point2::new(p1.center.x + 1.0, p1.center.y);
    let axis_y = Point2::new(p1.center.x, p1.center.y + 1.0);
    assert!(covered(axis_x), "horizontal thermal spoke should be filled");
    assert!(covered(axis_y), "vertical thermal spoke should be filled");
    // Far from the pad the pour is still solid.
    assert!(covered(Point2::new(p1.center.x + 5.0, p1.center.y + 5.0)));
}

#[test]
fn drc_zone_fill_connects_same_net_pads_and_reports_empty_fill() {
    let lib = Library::builtin();
    let mut project = two_connector_project(&lib);
    sync_board(&mut project, &lib);
    move_footprint(&mut project, "J1", Some(10.0), Some(10.0), Some(0.0), None, None).unwrap();
    move_footprint(&mut project, "J2", Some(30.0), Some(10.0), Some(0.0), None, None).unwrap();
    // Without copper: net N1 pads are disconnected.
    let before = run_drc(&project, &lib);
    assert!(!before.ok);
    let conn = before.checks.iter().find(|c| c.name == "connectivity").unwrap();
    assert!(!conn.ok, "{}", conn.detail);
    let zf = before.checks.iter().find(|c| c.name == "zone_fill").unwrap();
    assert!(zf.ok, "{}", zf.detail);
    assert!(zf.detail.contains("no copper zones"), "{}", zf.detail);
    // Add a full-board F.Cu zone for N1; the pour must connect J1.1 and J2.1.
    let zone = vec![
        Point2::new(2.0, 2.0),
        Point2::new(58.0, 2.0),
        Point2::new(58.0, 38.0),
        Point2::new(2.0, 38.0),
    ];
    add_zone(&mut project, "N1", vec!["F.Cu".into()], false, Some(0.3), zone).unwrap();
    let after = run_drc(&project, &lib);
    let zf = after.checks.iter().find(|c| c.name == "zone_fill").unwrap();
    assert!(zf.ok, "{}", zf.detail);
    assert!(zf.detail.contains("pour region"), "{}", zf.detail);
    let conn = after.checks.iter().find(|c| c.name == "connectivity").unwrap();
    assert!(conn.ok, "{}: {:?}", conn.detail, conn.items);
    assert!(conn.detail.contains("zone fill layer"), "{}", conn.detail);
    assert!(after.ok, "{:?}", after.checks.iter().filter(|c| !c.ok).collect::<Vec<_>>());
    assert!(after.warnings.iter().all(|w| !w.contains("does not audit zone")), "{:?}", after.warnings);

    // A copper zone fully covered by a keepout on its layer cannot fill -> zone_fill error.
    let mut p2 = two_connector_project(&lib);
    sync_board(&mut p2, &lib);
    move_footprint(&mut p2, "J1", Some(10.0), Some(10.0), Some(0.0), None, None).unwrap();
    move_footprint(&mut p2, "J2", Some(30.0), Some(10.0), Some(0.0), None, None).unwrap();
    let blocked = vec![
        Point2::new(20.0, 20.0),
        Point2::new(30.0, 20.0),
        Point2::new(30.0, 30.0),
        Point2::new(20.0, 30.0),
    ];
    add_zone(&mut p2, "N1", vec!["F.Cu".into()], false, Some(0.3), blocked.clone()).unwrap();
    add_zone(&mut p2, "", vec!["F.Cu".into()], true, None, blocked).unwrap();
    let bad = run_drc(&p2, &lib);
    let zf = bad.checks.iter().find(|c| c.name == "zone_fill").unwrap();
    assert!(!zf.ok, "blocked zone should fail fill audit: {}", zf.detail);
    assert!(
        zf.items.iter().any(|i| i.contains("no copper fill possible")),
        "{:?}",
        zf.items
    );
}

#[test]
fn drc_schematic_parity_and_outline_geometry_checks() {
    let lib = Library::builtin();
    let mut project = Project::new("parity");
    set_outline_rect(&mut project, 0.0, 0.0, 60.0, 40.0).unwrap();
    add_symbol(&mut project, &lib, "R_0603", "R1", 25.0, 40.0);
    // Symbol not synced yet -> parity reports missing footprint.
    let d0 = run_drc(&project, &lib);
    let p0 = d0.checks.iter().find(|c| c.name == "schematic_parity").unwrap();
    assert!(!p0.ok, "{}", p0.detail);
    assert!(
        p0.items.iter().any(|i| i.contains("R1") && i.contains("missing")),
        "{:?}",
        p0.items
    );
    // After sync parity passes.
    sync_board(&mut project, &lib);
    let d1 = run_drc(&project, &lib);
    let p1 = d1.checks.iter().find(|c| c.name == "schematic_parity").unwrap();
    assert!(p1.ok, "{}: {:?}", p1.detail, p1.items);
    // Stale board value (schematic changed without sync) -> parity issue.
    project.schematic.symbols[0].value = "22k".into();
    let d2 = run_drc(&project, &lib);
    let p2 = d2.checks.iter().find(|c| c.name == "schematic_parity").unwrap();
    assert!(!p2.ok);
    assert!(
        p2.items.iter().any(|i| i.contains("value") && i.contains("22k")),
        "{:?}",
        p2.items
    );
    sync_board(&mut project, &lib);
    // Extra non-board-only footprint not in schematic -> parity issue.
    let mut extra = project.board.footprints[0].clone();
    extra.reference = "R2".into();
    extra.board_only = false;
    project.board.footprints.push(extra);
    let d3 = run_drc(&project, &lib);
    let p3 = d3.checks.iter().find(|c| c.name == "schematic_parity").unwrap();
    assert!(!p3.ok);
    assert!(
        p3.items.iter().any(|i| i.contains("R2") && i.contains("not in schematic")),
        "{:?}",
        p3.items
    );
    project.board.footprints.retain(|f| f.reference != "R2");
    // Board-only footprints are ignored by parity.
    add_board_footprint(&mut project, &lib, "MountingHole_3.2mm", Some("H1"), 50.0, 30.0, 0.0, None, false).unwrap();
    let d4 = run_drc(&project, &lib);
    let p4 = d4.checks.iter().find(|c| c.name == "schematic_parity").unwrap();
    assert!(p4.ok, "{}: {:?}", p4.detail, p4.items);

    // Self-intersecting outline (bow-tie) is reported.
    project.board.outline = vec![
        Point2::new(0.0, 0.0),
        Point2::new(60.0, 40.0),
        Point2::new(60.0, 0.0),
        Point2::new(0.0, 40.0),
    ];
    let d5 = run_drc(&project, &lib);
    let o5 = d5.checks.iter().find(|c| c.name == "outline").unwrap();
    assert!(!o5.ok, "{}", o5.detail);
    assert!(o5.items.iter().any(|i| i.contains("intersects")), "{:?}", o5.items);
    // Cutout extending outside outline is reported.
    set_outline_rect(&mut project, 0.0, 0.0, 60.0, 40.0).unwrap();
    project.board.cutouts = vec![vec![
        Point2::new(50.0, 30.0),
        Point2::new(70.0, 30.0),
        Point2::new(70.0, 36.0),
        Point2::new(50.0, 36.0),
    ]];
    let d6 = run_drc(&project, &lib);
    let o6 = d6.checks.iter().find(|c| c.name == "outline").unwrap();
    assert!(!o6.ok, "{}", o6.detail);
    assert!(
        o6.items.iter().any(|i| i.contains("cutout") && i.contains("outside")),
        "{:?}",
        o6.items
    );
}

#[test]
fn import_routing_plans_updates_placement_tracks_and_vias() {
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
        r#"{"schema":"seda-routing/1","moves":[{"reference":"J1","x":11.5,"y":12.5,"rotation":90.0,"side":"top"},{"reference":"J2","x":33.0,"y":14.0,"rotation":0.0,"side":"top"}],"fixed":["J2"]}"#,
    )
    .unwrap();
    seda_core::write_text_atomic(
        &route,
        r#"{"schema":"seda-routing/1","tracks":[{"net":"N1","layer":0,"width":0.25,"points":[{"x":11.5,"y":10.0},{"x":33.0,"y":11.5}],"uuid":"t1"}],"vias":[{"net":"N1","x":20.0,"y":10.0,"diameter":0.8,"drill":0.4,"layers":[0,1],"uuid":"v1"}],"unrouted":[]}"#,
    )
    .unwrap();
    let report = import_routing_plans(&mut project, Some(&placement), Some(&route)).unwrap();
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

#[test]
fn drc_board_edge_pad_hole_and_annular_ring_checks() {
    let lib = Library::builtin();
    let mut project = Project::new("edge");
    add_symbol(&mut project, &lib, "R_0603", "R1", 25.0, 40.0);
    set_outline_rect(&mut project, 0.0, 0.0, 60.0, 40.0).unwrap();
    sync_board(&mut project, &lib);
    move_footprint(&mut project, "R1", Some(58.5), Some(20.0), Some(0.0), None, None).unwrap();
    let d1 = run_drc(&project, &lib);
    let edge = d1.checks.iter().find(|c| c.name == "board_edge_clearance").unwrap();
    assert!(!edge.ok, "SMD pad near edge should fail: {}", edge.detail);
    assert!(
        edge.items.iter().any(|i| i.contains("pad R1.2") && i.contains("copper-to-edge")),
        "{:?}",
        edge.items
    );
    move_footprint(&mut project, "R1", Some(30.0), Some(20.0), Some(0.0), None, None).unwrap();
    let d2 = run_drc(&project, &lib);
    let edge = d2.checks.iter().find(|c| c.name == "board_edge_clearance").unwrap();
    assert!(edge.ok, "{}: {:?}", edge.detail, edge.items);
    // Track fully inside a cutout is reported.
    project.board.cutouts = vec![vec![
        Point2::new(40.0, 15.0),
        Point2::new(45.0, 15.0),
        Point2::new(45.0, 25.0),
        Point2::new(40.0, 25.0),
    ]];
    add_track(
        &mut project,
        "N",
        "F.Cu",
        Some(0.25),
        vec![Point2::new(42.0, 20.0), Point2::new(42.5, 20.0)],
    )
    .unwrap();
    let d3 = run_drc(&project, &lib);
    let edge = d3.checks.iter().find(|c| c.name == "board_edge_clearance").unwrap();
    assert!(!edge.ok, "track inside cutout should fail: {}", edge.detail);
    assert!(
        edge.items.iter().any(|i| i.contains("inside a cutout")),
        "{:?}",
        edge.items
    );
    project.board.tracks.clear();
    // NPTH mounting hole too close to the board edge fails hole_to_board_edge.
    add_board_footprint(&mut project, &lib, "MountingHole_3.2mm", Some("H1"), 1.5, 20.0, 0.0, None, false).unwrap();
    let d4 = run_drc(&project, &lib);
    let hedge = d4.checks.iter().find(|c| c.name == "hole_to_board_edge").unwrap();
    assert!(!hedge.ok, "mounting hole near edge should fail: {}", hedge.detail);
    assert!(
        hedge.items.iter().any(|i| i.contains("H1") && i.contains("hole-to-edge")),
        "{:?}",
        hedge.items
    );
    // Moving the hole inside clears hole_to_board_edge.
    move_footprint(&mut project, "H1", Some(15.0), Some(20.0), None, None, None).unwrap();
    let d5 = run_drc(&project, &lib);
    let hedge = d5.checks.iter().find(|c| c.name == "hole_to_board_edge").unwrap();
    assert!(hedge.ok, "{}: {:?}", hedge.detail, hedge.items);
    project.board.cutouts.clear();
    // Pad annular ring: reduce a THT pad ring below min_annular_ring (0.13 mm).
    let mut p = Project::new("padring");
    set_outline_rect(&mut p, 0.0, 0.0, 60.0, 40.0).unwrap();
    add_symbol(&mut p, &lib, "Conn_01x02", "J1", 25.0, 40.0);
    sync_board(&mut p, &lib);
    let d0 = run_drc(&p, &lib);
    let ring0 = d0.checks.iter().find(|c| c.name == "pad_annular_ring").unwrap();
    assert!(ring0.ok, "{}: {:?}", ring0.detail, ring0.items);
    let j1 = p.board.footprints.iter_mut().find(|f| f.reference == "J1").unwrap();
    let pad = j1.pads.iter_mut().find(|pd| pd.number == "1").unwrap();
    pad.width = 0.9;
    pad.height = 0.9;
    pad.drill_mm = 0.8;
    let d1 = run_drc(&p, &lib);
    let ring1 = d1.checks.iter().find(|c| c.name == "pad_annular_ring").unwrap();
    assert!(!ring1.ok, "{}", ring1.detail);
    assert!(
        ring1.items.iter().any(|i| i.contains("J1.1") && i.contains("annular ring")),
        "{:?}",
        ring1.items
    );
}

#[test]
fn drc_net_length_and_diff_pair_skew_limits() {
    let lib = Library::builtin();
    let mut project = two_connector_project(&lib);
    // Rename the signal to USB_DP and add USB_DM on the second pins.
    for lbl in project.schematic.labels.iter_mut() {
        if lbl.name == "N1" {
            lbl.name = "USB_DP".into();
        }
    }
    project.schematic.no_connects.clear();
    add_label(&mut project, &lib, "USB_DM", "J1.2");
    add_label(&mut project, &lib, "USB_DM", "J2.2");
    sync_board(&mut project, &lib);
    move_footprint(&mut project, "J1", Some(15.0), Some(15.0), Some(0.0), None, Some(true)).unwrap();
    move_footprint(&mut project, "J2", Some(35.0), Some(15.0), Some(0.0), None, Some(true)).unwrap();
    let pads = collect_pads(&project, &lib);
    let center = |r: &str, n: &str| {
        let p = pads.iter().find(|p| p.reference == r && p.number == n).unwrap();
        (p.center, p.width, p.height)
    };
    let (a1, _, _) = center("J1", "1");
    let (b1, _, _) = center("J2", "1");
    let (a2, _, _) = center("J1", "2");
    let (b2, _, _) = center("J2", "2");
    // USB_DP: straight ~20 mm. USB_DM: detour ~2.5 mm longer.
    add_track(&mut project, "USB_DP", "F.Cu", Some(0.2), vec![a1, b1]).unwrap();
    let up = Point2::new((a2.x + b2.x) / 2.0, a2.y - 4.0);
    add_track(&mut project, "USB_DM", "F.Cu", Some(0.2), vec![a2, up, b2]).unwrap();
    let report = run_drc(&project, &lib);
    let net_len = report.checks.iter().find(|c| c.name == "net_length").unwrap();
    assert!(net_len.ok, "no length limits configured: {}", net_len.detail);
    let diff = report.checks.iter().find(|c| c.name == "diff_pair").unwrap();
    assert!(diff.ok);
    assert!(diff.detail.contains("no max_skew_mm"), "{}", diff.detail);

    // Configure limits on a USB wildcard class.
    project.netclasses.push(seda_core::NetClass {
        name: "USB".into(),
        clearance: 0.15,
        width: 0.2,
        via_diameter: 0.45,
        via_drill: 0.25,
        nets: Vec::new(),
        patterns: vec!["USB_*".into()],
        max_length_mm: Some(5.0),
        max_skew_mm: Some(0.5),
        impedance_ohm: None,
        impedance_tolerance_pct: None,
        max_current_a: None,
    });
    let report = run_drc(&project, &lib);
    let net_len = report.checks.iter().find(|c| c.name == "net_length").unwrap();
    assert!(!net_len.ok);
    assert!(net_len.items.iter().any(|i| i.contains("USB_DP") && i.contains("max_length_mm")));
    let diff = report.checks.iter().find(|c| c.name == "diff_pair").unwrap();
    assert!(!diff.ok);
    assert!(diff.items.iter().any(|i| i.contains("pair USB_DP/USB_DM")), "{:?}", diff.items);
    // Relaxing limits clears both checks.
    for c in project.netclasses.iter_mut() {
        if c.name == "USB" {
            c.max_length_mm = None;
            c.max_skew_mm = Some(50.0);
        }
    }
    let report = run_drc(&project, &lib);
    assert!(report.checks.iter().find(|c| c.name == "net_length").unwrap().ok);
    let diff = report.checks.iter().find(|c| c.name == "diff_pair").unwrap();
    assert!(diff.ok);
    assert!(diff.detail.contains("1 of 1 candidate pair(s)"));
}

#[test]
fn drc_solder_mask_web_check_is_opt_in() {
    let lib = Library::builtin();
    let mut project = two_connector_project(&lib);
    sync_board(&mut project, &lib);
    // Replace J2 with two closely spaced SMD pads on different nets (0.5 mm gap).
    let fp = project
        .board
        .footprints
        .iter_mut()
        .find(|f| f.reference == "J2")
        .unwrap();
    fp.reference = "U9".into();
    fp.pads = vec![
        seda_core::BoardPad {
            number: "1".into(),
            name: String::new(),
            x: -0.75,
            y: 0.0,
            width: 1.0,
            height: 1.0,
            shape: seda_core::PadShape::Rect,
            smd: true,
            drill_mm: 0.0,
            plated: true,
            layers: vec![0],
            rotation: 0.0,
            net: Some("A".into()),
            roundrect_ratio: None,
        },
        seda_core::BoardPad {
            number: "2".into(),
            name: String::new(),
            x: 0.75,
            y: 0.0,
            width: 1.0,
            height: 1.0,
            shape: seda_core::PadShape::Rect,
            smd: true,
            drill_mm: 0.0,
            plated: true,
            layers: vec![0],
            rotation: 0.0,
            net: Some("B".into()),
            roundrect_ratio: None,
        },
    ];
    let check = |p: &Project| {
        run_drc(p, &lib)
            .checks
            .into_iter()
            .find(|c| c.name == "solder_mask_web")
            .unwrap()
    };
    let c = check(&project);
    assert!(c.ok, "default 0 disables the check");
    assert!(c.detail.contains("disabled"));
    project.design_rules.solder_mask_web_mm = 0.6;
    let c = check(&project);
    assert!(!c.ok);
    assert!(c.items.iter().any(|i| i.contains("U9.1") && i.contains("U9.2")), "{:?}", c.items);
    project.design_rules.solder_mask_web_mm = 0.4;
    assert!(check(&project).ok);
}

#[test]
fn drc_via_smd_clearance_is_opt_in() {
    let lib = Library::builtin();
    let mut project = two_connector_project(&lib);
    sync_board(&mut project, &lib);
    let (wx, wy) = {
        let fp = project
            .board
            .footprints
            .iter_mut()
            .find(|f| f.reference == "J2")
            .unwrap();
        fp.reference = "U9".into();
        fp.pads = vec![seda_core::BoardPad {
            number: "1".into(),
            name: String::new(),
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
            shape: seda_core::PadShape::Rect,
            smd: true,
            drill_mm: 0.0,
            plated: true,
            layers: vec![0],
            rotation: 0.0,
            net: Some("A".into()),
            roundrect_ratio: None,
        }];
        (fp.x, fp.y)
    };
    // Pad edge at y+0.5; via radius 0.3 centered at y+1.0 -> edge gap 0.2 mm.
    add_via(&mut project, "A", wx, wy + 1.0, Some(0.6), Some(0.3)).unwrap();
    let check = |p: &Project| {
        run_drc(p, &lib)
            .checks
            .into_iter()
            .find(|c| c.name == "via_smd_clearance")
            .unwrap()
    };
    let c = check(&project);
    assert!(c.ok, "default 0 disables the check");
    assert!(c.detail.contains("disabled"));
    project.design_rules.via_smd_clearance_mm = 0.25;
    let c = check(&project);
    assert!(!c.ok);
    assert!(
        c.items.iter().any(|i| i.contains("U9.1") && i.contains("0.200")),
        "{:?}",
        c.items
    );
    project.design_rules.via_smd_clearance_mm = 0.15;
    assert!(check(&project).ok);
}

#[test]
fn incremental_route_import_replaces_only_selected_nets() {
    let lib = Library::builtin();
    let mut project = two_connector_project(&lib);
    sync_board(&mut project, &lib);
    add_track(&mut project, "N1", "F.Cu", Some(0.25), vec![Point2::new(5.0, 5.0), Point2::new(10.0, 5.0)]).unwrap();
    add_track(&mut project, "OTHER", "F.Cu", Some(0.25), vec![Point2::new(5.0, 8.0), Point2::new(10.0, 8.0)]).unwrap();
    add_via(&mut project, "N1", 10.0, 5.0, None, None).unwrap();
    add_via(&mut project, "OTHER", 10.0, 8.0, None, None).unwrap();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("seda-inc-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let plan_path = dir.join("route.json");
    std::fs::write(
        &plan_path,
        r#"{"schema":"seda-routing/1","seed":1,"grid_mm":0.25,
            "replaced_nets":["N1"],
            "tracks":[
              {"net":"N1","layer":0,"width":0.25,"points":[{"x":6,"y":6},{"x":11,"y":6},{"x":11,"y":9}]},
              {"net":"N1","layer":1,"width":0.25,"points":[{"x":11,"y":9},{"x":14,"y":9}]}
            ],
            "vias":[{"net":"N1","x":11,"y":9,"diameter":0.8,"drill":0.4,"layers":[0,1]}],
            "unrouted":[]}"#,
    )
    .unwrap();
    let other_before: Vec<_> = project.board.tracks.iter().filter(|t| t.net == "OTHER").cloned().collect();
    let other_vias_before: Vec<_> = project.board.vias.iter().filter(|v| v.net == "OTHER").cloned().collect();
    let report = seda_cad::import_routing_incremental(&mut project, &plan_path, &["N1".to_string()]).unwrap();
    assert_eq!(report.applied_tracks, 2);
    assert_eq!(report.applied_vias, 1);
    assert!(report.unrouted.is_empty());
    assert_eq!(project.board.tracks.iter().filter(|t| t.net == "N1").count(), 2);
    assert_eq!(project.board.vias.iter().filter(|v| v.net == "N1").count(), 1);
    assert!(project.board.tracks.iter().all(|t| t.points != vec![Point2::new(5.0, 5.0), Point2::new(10.0, 5.0)]));
    assert_eq!(project.board.tracks.iter().filter(|t| t.net == "OTHER").count(), other_before.len());
    assert_eq!(project.board.vias.iter().filter(|v| v.net == "OTHER").count(), other_vias_before.len());
    // All ids remain unique.
    let ids: std::collections::BTreeSet<&str> = project
        .board
        .tracks
        .iter()
        .map(|t| t.id.as_str())
        .chain(project.board.vias.iter().map(|v| v.id.as_str()))
        .collect();
    assert_eq!(ids.len(), project.board.tracks.len() + project.board.vias.len());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn drc_detects_isolated_zone_copper_island() {
    let lib = Library::builtin();
    let mut project = two_connector_project(&lib);
    sync_board(&mut project, &lib);
    // A zone on a net with no pads/tracks: fill exists but touches no same-net copper.
    add_zone(
        &mut project,
        "ORPHAN",
        vec!["F.Cu".into()],
        false,
        Some(0.3),
        vec![
            Point2::new(35.0, 25.0),
            Point2::new(50.0, 25.0),
            Point2::new(50.0, 35.0),
            Point2::new(35.0, 35.0),
        ],
    )
    .unwrap();
    let report = run_drc(&project, &lib);
    let iso = report.checks.iter().find(|c| c.name == "isolated_copper").unwrap();
    assert!(!iso.ok, "orphan zone fill must be reported: {}", iso.detail);
    assert!(iso.items.iter().any(|i| i.contains("ORPHAN") && i.contains("isolated copper")), "{:?}", iso.items);

    // Replacing the orphan zone with one on N1 that touches the N1 connector pads passes.
    project.board.zones.clear();
    add_zone(
        &mut project,
        "N1",
        vec!["F.Cu".into()],
        false,
        Some(0.3),
        vec![
            Point2::new(-5.0, -5.0),
            Point2::new(80.0, -5.0),
            Point2::new(80.0, 60.0),
            Point2::new(-5.0, 60.0),
        ],
    )
    .unwrap();
    // Outline for two_connector_project is 60 x 40; clamp the zone inside it.
    project.board.zones[0].polygon = vec![
        Point2::new(0.2, 0.2),
        Point2::new(59.8, 0.2),
        Point2::new(59.8, 39.8),
        Point2::new(0.2, 39.8),
    ];
    let report = run_drc(&project, &lib);
    let iso = report.checks.iter().find(|c| c.name == "isolated_copper").unwrap();
    assert!(iso.ok, "connected zone must pass: {} {:?}", iso.detail, iso.items);
}

#[test]
fn drc_starved_thermal_flags_pad_with_three_blocked_spokes() {
    let lib = Library::builtin();
    let mut project = two_connector_project(&lib);
    sync_board(&mut project, &lib);
    move_footprint(&mut project, "J1", Some(10.0), Some(10.0), Some(0.0), None, None).unwrap();
    move_footprint(&mut project, "J2", Some(30.0), Some(10.0), Some(0.0), None, None).unwrap();
    add_zone(
        &mut project,
        "N1",
        vec!["F.Cu".into()],
        false,
        Some(0.3),
        vec![Point2::new(2.0, 2.0), Point2::new(58.0, 2.0), Point2::new(58.0, 38.0), Point2::new(2.0, 38.0)],
    )
    .unwrap();
    let check = |p: &Project| {
        run_drc(p, &lib).checks.into_iter().find(|c| c.name == "starved_thermal").unwrap()
    };
    let c = check(&project);
    assert!(c.ok, "unblocked thermal should pass: {} {:?}", c.detail, c.items);

    let pads = collect_pads(&project, &lib);
    let p1 = pads.iter().find(|p| p.reference == "J1" && p.number == "1").unwrap();
    let (cx, cy) = (p1.center.x, p1.center.y);
    // Block east (+X), west (-X) and north (-Y) thermal spokes; leave south (+Y) open.
    for rect in [
        vec![Point2::new(cx + 0.15, cy - 0.8), Point2::new(cx + 4.0, cy - 0.8), Point2::new(cx + 4.0, cy + 0.8), Point2::new(cx + 0.15, cy + 0.8)],
        vec![Point2::new(cx - 4.0, cy - 0.8), Point2::new(cx - 0.15, cy - 0.8), Point2::new(cx - 0.15, cy + 0.8), Point2::new(cx - 4.0, cy + 0.8)],
        vec![Point2::new(cx - 0.8, cy - 4.0), Point2::new(cx + 0.8, cy - 4.0), Point2::new(cx + 0.8, cy - 0.15), Point2::new(cx - 0.8, cy - 0.15)],
    ] {
        add_zone(&mut project, "", vec!["F.Cu".into()], true, None, rect).unwrap();
    }
    let c = check(&project);
    assert!(!c.ok, "blocked spokes must fail: {} {:?}", c.detail, c.items);
    assert!(
        c.items.iter().any(|i| i.contains("pad J1.1") && i.contains("thermal spoke")),
        "{:?}",
        c.items
    );
}

#[test]
fn drc_reference_plane_flags_outer_track_over_inner_plane_void() {
    let lib = Library::builtin();
    let mut project = two_connector_project(&lib);
    seda_cad::set_copper_layers(&mut project, 4).unwrap();
    sync_board(&mut project, &lib);
    add_zone(
        &mut project,
        "GND",
        vec!["In1.Cu".into()],
        false,
        Some(0.3),
        vec![Point2::new(1.0, 1.0), Point2::new(59.0, 1.0), Point2::new(59.0, 39.0), Point2::new(1.0, 39.0)],
    )
    .unwrap();
    add_track(
        &mut project,
        "N1",
        "F.Cu",
        Some(0.2),
        vec![Point2::new(20.0, 30.0), Point2::new(40.0, 30.0)],
    )
    .unwrap();
    let check = |p: &Project| {
        run_drc(p, &lib).checks.into_iter().find(|c| c.name == "reference_plane").unwrap()
    };
    let c = check(&project);
    assert!(c.ok, "continuous In1 plane should pass: {} {:?}", c.detail, c.items);
    // Carve a wide In1 keepout under the middle of the F.Cu track.
    add_zone(
        &mut project,
        "",
        vec!["In1.Cu".into()],
        true,
        None,
        vec![Point2::new(25.0, 25.0), Point2::new(35.0, 25.0), Point2::new(35.0, 35.0), Point2::new(25.0, 35.0)],
    )
    .unwrap();
    let c = check(&project);
    assert!(!c.ok, "track over plane void must fail: {} {:?}", c.detail, c.items);
    assert!(
        c.items.iter().any(|i| i.contains("reference-plane void on In1.Cu") && i.contains("(net N1)")),
        "{:?}",
        c.items
    );
}

#[test]
fn drc_impedance_check_uses_stackup_dielectrics_and_netclass_target() {
    // Formula sanity checks (IPC-2141 approximations).
    let z = seda_cad::microstrip_z0(0.25, 0.035, 0.28, 4.5).unwrap();
    assert!(z > 60.0 && z < 80.0, "microstrip z={z}");
    let zs = seda_cad::stripline_z0(0.2, 0.035, 0.56, 4.5).unwrap();
    assert!(zs > 20.0 && zs < 120.0, "stripline z={zs}");
    assert!(seda_cad::microstrip_z0(0.0, 0.035, 0.28, 4.5).is_none());
    assert!(seda_cad::stripline_z0(0.2, 0.035, 0.0, 4.5).is_none());

    let lib = Library::builtin();
    let mut project = two_connector_project(&lib);
    seda_cad::set_copper_layers(&mut project, 4).unwrap();
    for after in 0..3usize {
        project.board.dielectrics.push(seda_core::DielectricLayer {
            after_layer: after,
            thickness_mm: 0.28,
            epsilon_r: 4.5,
            material: "FR4".into(),
        });
    }
    sync_board(&mut project, &lib);
    add_zone(
        &mut project,
        "GND",
        vec!["In1.Cu".into()],
        false,
        Some(0.3),
        vec![Point2::new(1.0, 1.0), Point2::new(59.0, 1.0), Point2::new(59.0, 39.0), Point2::new(1.0, 39.0)],
    )
    .unwrap();
    add_track(&mut project, "N1", "F.Cu", Some(0.25), vec![Point2::new(20.0, 30.0), Point2::new(40.0, 30.0)]).unwrap();
    let mk_imp = |target: f64, tol: f64| seda_core::NetClass {
        name: "IMP".into(),
        width: 0.25,
        clearance: 0.2,
        via_diameter: 0.8,
        via_drill: 0.4,
        nets: vec!["N1".into()],
        patterns: Vec::new(),
        max_length_mm: None,
        max_skew_mm: None,
        impedance_ohm: Some(target),
        impedance_tolerance_pct: Some(tol),
        max_current_a: None,
    };
    project.netclasses.push(mk_imp(z, 5.0));
    let imp_check = |p: &Project| {
        run_drc(p, &lib).checks.into_iter().find(|c| c.name == "impedance").unwrap()
    };
    let c = imp_check(&project);
    assert!(c.ok, "target matches estimated Z0: {} {:?}", c.detail, c.items);
    assert!(c.detail.contains("1 impedance-controlled net"), "{}", c.detail);
    // Target far from estimated Z0 fails with a readable estimated Z0 message.
    *project.netclasses.last_mut().unwrap() = mk_imp(20.0, 10.0);
    let c = imp_check(&project);
    assert!(!c.ok, "{}", c.detail);
    assert!(
        c.items.iter().any(|i| i.contains("net N1 on F.Cu") && i.contains("estimated Z0") && i.contains("target 20.0")),
        "{:?}",
        c.items
    );
    // Missing stackup produces a clear finding instead of a bogus impedance number.
    project.board.dielectrics.clear();
    *project.netclasses.last_mut().unwrap() = mk_imp(50.0, 10.0);
    let c = imp_check(&project);
    assert!(!c.ok);
    assert!(c.items.iter().any(|i| i.contains("no dielectric stackup")), "{:?}", c.items);
    // No impedance targets -> pass (disabled).
    project.netclasses.clear();
    project.netclasses.push(seda_core::NetClass::default());
    let c = imp_check(&project);
    assert!(c.ok, "{}", c.detail);
    assert!(c.detail.contains("no impedance_ohm limits configured"));
}

#[test]
fn plan_import_uses_replaced_nets_and_via_kind() {
    let lib = Library::builtin();
    let mut project = two_connector_project(&lib);
    sync_board(&mut project, &lib);
    add_track(&mut project, "N1", "F.Cu", Some(0.25), vec![Point2::new(5.0, 5.0), Point2::new(10.0, 5.0)]).unwrap();
    add_track(&mut project, "OTHER", "F.Cu", Some(0.25), vec![Point2::new(5.0, 8.0), Point2::new(10.0, 8.0)]).unwrap();
    add_via(&mut project, "N1", 10.0, 5.0, None, None).unwrap();
    add_via(&mut project, "OTHER", 10.0, 8.0, None, None).unwrap();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("seda-replace-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let route = dir.join("route.json");
    std::fs::write(
        &route,
        r#"{"schema":"seda-routing/1","replaced_nets":["N1"],
            "tracks":[{"net":"N1","layer":1,"width":0.25,"points":[{"x":6,"y":6},{"x":11,"y":6},{"x":11,"y":9}]}],
            "vias":[{"net":"N1","x":11,"y":9,"diameter":0.45,"drill":0.15,"layers":[0,1],"kind":"micro"}],
            "unrouted":[]}"#,
    )
    .unwrap();
    let other_tracks_before = project.board.tracks.iter().filter(|t| t.net == "OTHER").count();
    let other_vias_before = project.board.vias.iter().filter(|v| v.net == "OTHER").count();
    let report = import_routing_plans(&mut project, None, Some(&route)).unwrap();
    assert_eq!(report.applied_tracks, 1);
    assert_eq!(report.applied_vias, 1);
    assert_eq!(project.board.tracks.iter().filter(|t| t.net == "N1").count(), 1);
    assert_eq!(project.board.vias.iter().filter(|v| v.net == "N1").count(), 1);
    assert_eq!(project.board.tracks.iter().filter(|t| t.net == "OTHER").count(), other_tracks_before);
    assert_eq!(project.board.vias.iter().filter(|v| v.net == "OTHER").count(), other_vias_before);
    let via = project.board.vias.iter().find(|v| v.net == "N1").unwrap();
    assert_eq!(via.kind, seda_core::ViaKind::Micro);
    assert_eq!(via.layers, vec![0, 1]);
    let drc = run_drc(&project, &lib);
    let via_size = drc.checks.iter().find(|c| c.name == "via_size").unwrap();
    assert!(via_size.ok, "microvia below through-via minimum should pass microvia DRC: {}", via_size.detail);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn drc_footprint_edge_overhang_allows_courtyard_but_flags_pads_outside() {
    let lib = Library::builtin();
    let mut project = two_connector_project(&lib);
    sync_board(&mut project, &lib);
    // Put J1 inside the board but give it a courtyard rectangle that overhangs the left edge.
    let j1 = project.board.footprints.iter_mut().find(|f| f.reference == "J1").unwrap();
    j1.x = 8.0;
    j1.y = 10.0;
    j1.rotation = 0.0;
    j1.courtyard = vec![
        Point2::new(-12.0, -4.0),
        Point2::new(4.0, -4.0),
        Point2::new(4.0, 4.0),
        Point2::new(-12.0, 4.0),
    ];
    let d = run_drc(&project, &lib);
    let fc = d.checks.iter().find(|c| c.name == "footprints_inside_outline").unwrap();
    assert!(fc.ok, "courtyard-only overhang must pass: {} {:?}", fc.detail, fc.items);
    assert!(fc.detail.contains("edge overhang"), "{}", fc.detail);
    assert!(
        d.warnings.iter().any(|w| w.contains("footprint J1 courtyard extends outside")),
        "{:?}",
        d.warnings
    );
    // Move J1 so its copper pads cross the left board edge -> hard failure.
    let j1 = project.board.footprints.iter_mut().find(|f| f.reference == "J1").unwrap();
    j1.x = 0.0;
    let d2 = run_drc(&project, &lib);
    let fc2 = d2.checks.iter().find(|c| c.name == "footprints_inside_outline").unwrap();
    assert!(!fc2.ok, "{}", fc2.detail);
    assert!(
        fc2.items.iter().any(|i| i.contains("pad(s)") && i.contains("outside")),
        "{:?}",
        fc2.items
    );
}

#[test]
fn drc_reference_plane_reports_all_items_and_waives_all() {
    let lib = Library::builtin();
    let mut project = two_connector_project(&lib);
    seda_cad::set_copper_layers(&mut project, 4).unwrap();
    sync_board(&mut project, &lib);
    add_zone(
        &mut project,
        "GND",
        vec!["In1.Cu".into()],
        false,
        Some(0.3),
        vec![Point2::new(1.0, 1.0), Point2::new(59.0, 1.0), Point2::new(59.0, 39.0), Point2::new(1.0, 39.0)],
    )
    .unwrap();
    add_zone(
        &mut project,
        "",
        vec!["In1.Cu".into()],
        true,
        None,
        vec![Point2::new(25.0, 15.0), Point2::new(35.0, 15.0), Point2::new(35.0, 35.0), Point2::new(25.0, 35.0)],
    )
    .unwrap();
    for i in 0..45 {
        let y = 16.0 + i as f64 * 0.4;
        add_track(
            &mut project,
            "N1",
            "F.Cu",
            Some(0.2),
            vec![Point2::new(20.0, y), Point2::new(40.0, y)],
        )
        .unwrap();
    }
    let c = run_drc(&project, &lib)
        .checks
        .into_iter()
        .find(|c| c.name == "reference_plane")
        .unwrap();
    assert!(!c.ok, "{}", c.detail);
    assert_eq!(c.items.len(), 45, "{}", c.detail);
    assert!(c.detail.contains("45 outer-layer"), "{}", c.detail);
    // One broad waiver must cover all 45 findings, not just a capped first 40.
    project.drc_waivers.push(seda_core::DrcWaiver {
        id: "w-ref".into(),
        check: "reference_plane".into(),
        contains: "crosses a reference-plane void".into(),
        reason: "test".into(),
    });
    let d = run_drc(&project, &lib);
    let c2 = d.checks.iter().find(|c| c.name == "reference_plane").unwrap();
    assert!(c2.ok, "{} {:?}", c2.detail, c2.items);
    assert!(c2.items.is_empty());
    assert_eq!(d.waived_count, 45);
    assert_eq!(d.waived.len(), 45);
    assert!(c2.detail.contains("45 item(s) waived"), "{}", c2.detail);
}
