use std::time::{SystemTime, UNIX_EPOCH};

use seda_core::{write_json_atomic, Project};
use seda_library::Library;

#[test]
fn builtin_library_loads_and_lints_without_errors() {
    let lib = Library::builtin();
    assert!(lib.warnings.is_empty(), "{:?}", lib.warnings);
    for id in [
        "R_0603",
        "C_0603",
        "LED_0603",
        "Conn_01x02",
        "Conn_01x04",
        "AMS1117-3.3",
        "ATtiny85-20SU",
        "STM32F103C8T6",
        "USB_C_16P",
        "MountingHole_3.2mm",
        "PWR_FLAG",
    ] {
        assert!(lib.get(id).is_some(), "missing builtin part {id}");
    }
    let issues = lib.lint();
    let errors: Vec<_> = issues.iter().filter(|i| i.severity == "error").collect();
    assert!(errors.is_empty(), "lint errors: {errors:?}");
    assert!(issues.iter().any(|i| i.severity == "warning" && i.message.contains("sourcing")));
}

#[test]
fn search_and_pin_pad_mapping() {
    let lib = Library::builtin();
    let found = lib.search("attiny");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].id, "ATtiny85-20SU");
    let passives: Vec<&str> = lib.search("0603").iter().map(|p| p.id.as_str()).collect();
    assert!(passives.contains(&"R_0603"));
    assert!(passives.contains(&"C_0603"));
    let ldo = lib.get("AMS1117-3.3").unwrap();
    let fp = ldo.default_footprint().unwrap();
    assert_eq!(fp.pads_for_pin("2"), vec!["2".to_string(), "4".to_string()]);
    assert!(fp.pads_for_pin("1") == vec!["1".to_string()]);
    assert!(fp.pads_for_pin("99").is_empty());
    // Larger multi-pin parts: LQFP-48 MCU and USB-C 16P with multi-pad pin map.
    let mcu = lib.get("STM32F103C8T6").unwrap();
    assert_eq!(mcu.symbol.pins.len(), 48);
    assert_eq!(mcu.default_footprint().unwrap().pads.len(), 48);
    let usb = lib.get("USB_C_16P").unwrap();
    assert_eq!(usb.symbol.pins.len(), 9);
    let ufp = usb.default_footprint().unwrap();
    assert_eq!(ufp.pads.len(), 16);
    assert_eq!(ufp.pads_for_pin("2"), vec!["3", "4"]);
    assert_eq!(ufp.pads_for_pin("9"), vec!["13", "14", "15", "16"]);
    // Board-only mechanical mounting hole: NPTH pad, no schematic pins, not in BOM.
    let hole = lib.get("MountingHole_3.2mm").unwrap();
    assert!(hole.on_board && !hole.in_bom);
    assert!(hole.symbol.pins.is_empty());
    let hfp = hole.default_footprint().unwrap();
    assert_eq!(hfp.pads.len(), 1);
    assert!(!hfp.pads[0].smd && !hfp.pads[0].plated && hfp.pads[0].drill_mm == 3.2);
    assert!(lib.lint().iter().all(|i| i.part_id != "MountingHole_3.2mm"));
}

#[test]
fn project_library_overlay_overrides_builtin() {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("seda-lib-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(dir.join("library")).unwrap();
    let mut lib = Library::builtin();
    let mut part = lib.get("R_0603").unwrap().clone();
    part.mpn = "CUSTOM-R-10K".into();
    part.name = "Custom 10k".into();
    write_json_atomic(&dir.join("library").join("r_custom.json"), &part).unwrap();
    let project = Project::new("libtest");
    let loaded = Library::load_for_project(&dir, &project).unwrap();
    let p = loaded.get("R_0603").unwrap();
    assert_eq!(p.mpn, "CUSTOM-R-10K");
    assert!(loaded.origin.get("R_0603").unwrap().contains("library"));
    let _ = std::fs::remove_dir_all(&dir);
}
