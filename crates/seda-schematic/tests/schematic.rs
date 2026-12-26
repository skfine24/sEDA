use seda_core::{
    LabelKind, NetLabel, Point2, Project, SchSymbol, SchWire,
};
use seda_library::Library;
use seda_schematic::{extract_netlist, find_pin_position, placed_pins, run_erc};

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

fn add_wire(project: &mut Project, id: &str, points: Vec<Point2>) {
    project.schematic.wires.push(SchWire {
        id: id.into(),
        points,
    });
}

fn add_label(project: &mut Project, name: &str, at: &str, lib: &Library, kind: LabelKind) {
    let p = find_pin_position(project, lib, at).unwrap();
    let n = project.schematic.labels.len();
    project.schematic.labels.push(NetLabel {
        id: format!("lbl-{n}"),
        name: name.into(),
        x: p.x,
        y: p.y,
        rotation: 0.0,
        kind,
    });
}

#[test]
fn pin_world_positions_follow_kicad_y_flip() {
    let lib = Library::builtin();
    let mut project = Project::new("pins");
    add_symbol(&mut project, &lib, "Conn_01x02", "J1", 25.0, 40.0);
    let pins = placed_pins(&project, &lib);
    let p1 = pins.iter().find(|p| p.pin.number == "1").unwrap();
    let p2 = pins.iter().find(|p| p.pin.number == "2").unwrap();
    // Library pin1 y=-2.54 -> sheet +2.54; pin2 y=+2.54 -> sheet -2.54.
    assert!((p1.pin.x - 31.35).abs() < 1e-9 && (p1.pin.y - 42.54).abs() < 1e-9);
    assert!((p2.pin.x - 31.35).abs() < 1e-9 && (p2.pin.y - 37.46).abs() < 1e-9);
}

#[test]
fn wire_netlist_and_erc_clean_with_no_connects() {
    let lib = Library::builtin();
    let mut project = Project::new("rc");
    add_symbol(&mut project, &lib, "R_0603", "R1", 50.0, 50.0);
    add_symbol(&mut project, &lib, "LED_0603", "D1", 70.0, 50.0);
    let r2 = find_pin_position(&project, &lib, "R1.2").unwrap();
    let d2 = find_pin_position(&project, &lib, "D1.2").unwrap();
    // L-shaped wire avoids passing through D1.1.
    add_wire(
        &mut project,
        "w1",
        vec![r2, Point2::new(r2.x, r2.y + 10.0), Point2::new(d2.x, d2.y + 10.0), d2],
    );
    let r1 = find_pin_position(&project, &lib, "R1.1").unwrap();
    let d1 = find_pin_position(&project, &lib, "D1.1").unwrap();
    project.schematic.no_connects = vec![r1, d1];

    let netlist = extract_netlist(&project, &lib);
    assert_eq!(netlist.nets.len(), 1);
    let net = &netlist.nets[0];
    assert_eq!(net.name, "Net-(D1-A)");
    let keys: Vec<&str> = net.pins.iter().map(|p| p.key.as_str()).collect();
    assert_eq!(keys, vec!["D1.2", "R1.2"]);
    let erc = run_erc(&project, &lib);
    assert!(erc.ok, "{:?}", erc.violations);
    assert_eq!(erc.errors, 0);
    assert_eq!(erc.warnings, 0);
}

#[test]
fn labels_join_nets_and_same_name_labels_connect() {
    let lib = Library::builtin();
    let mut project = Project::new("labels");
    add_symbol(&mut project, &lib, "R_0603", "R1", 50.0, 50.0);
    add_symbol(&mut project, &lib, "C_0603", "C1", 70.0, 50.0);
    add_label(&mut project, "SIG", "R1.2", &lib, LabelKind::Local);
    add_label(&mut project, "SIG", "C1.1", &lib, LabelKind::Local);
    add_label(&mut project, "GND", "R1.1", &lib, LabelKind::Power);
    add_label(&mut project, "GND", "C1.2", &lib, LabelKind::Power);
    let netlist = extract_netlist(&project, &lib);
    let sig = netlist.net("SIG").unwrap();
    assert_eq!(sig.pins.len(), 2);
    let gnd = netlist.net("GND").unwrap();
    assert_eq!(gnd.pins.len(), 2);
    let erc = run_erc(&project, &lib);
    assert!(erc.ok, "{:?}", erc.violations);
}

#[test]
fn erc_detects_unconnected_floating_and_power_errors() {
    let lib = Library::builtin();
    let mut project = Project::new("errors");
    add_symbol(&mut project, &lib, "R_0603", "R1", 50.0, 50.0);
    // No no-connects -> both pins unconnected.
    project.schematic.labels.push(NetLabel {
        id: "floating".into(),
        name: "FLOAT".into(),
        x: 10.0,
        y: 10.0,
        rotation: 0.0,
        kind: LabelKind::Local,
    });
    let erc = run_erc(&project, &lib);
    assert!(!erc.ok);
    assert!(erc.violations.iter().any(|v| v.code == "unconnected_pin"));
    assert!(erc.violations.iter().any(|v| v.code == "floating_label"));
    let floating = erc.violations.iter().find(|v| v.code == "floating_label").unwrap();
    assert_eq!(floating.points, vec![Point2::new(10.0, 10.0)]);

    // Power input without a power source -> power_not_driven.
    let mut p2 = Project::new("power");
    add_symbol(&mut p2, &lib, "AMS1117-3.3", "U1", 60.0, 40.0);
    add_symbol(&mut p2, &lib, "R_0603", "R1", 90.0, 40.0);
    add_label(&mut p2, "VIN", "U1.3", &lib, LabelKind::Power);
    add_label(&mut p2, "VIN", "R1.1", &lib, LabelKind::Power);
    let r2 = find_pin_position(&p2, &lib, "R1.2").unwrap();
    let u1 = find_pin_position(&p2, &lib, "U1.1").unwrap();
    let u2 = find_pin_position(&p2, &lib, "U1.2").unwrap();
    p2.schematic.no_connects = vec![r2, u1, u2];
    let erc2 = run_erc(&p2, &lib);
    assert!(!erc2.ok);
    assert!(
        erc2.violations.iter().any(|v| v.code == "power_not_driven"),
        "{:?}",
        erc2.violations
    );
}
