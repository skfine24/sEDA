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
    // Basic catalog + imported project parts are all present (>= 267 parts after build 24).
    assert!(lib.parts.len() >= 267, "builtin parts: {}", lib.parts.len());
    // Resistor MPNs carry a single L suffix (e.g. RC0603FR-0710KL, not ...10KLL).
    assert_eq!(lib.get("R_0603_10K").unwrap().mpn, "RC0603FR-0710KL");
    assert_eq!(lib.get("R_0402_10R").unwrap().mpn, "RC0402FR-0710RL");
    for id in [
        "R_0402_10K", "R_1206_1M", "R_0402_10R", "R_1206_470K", "C_0805_22u_25V",
        "C_0603_100n_50V", "C_0603_22p_50V", "C_0402_10n_50V", "L_0603_1uH", "L_0805_FB",
        "Diode_SS34", "Transistor_2N7002", "Transistor_AO3400A", "Transistor_AO3401A",
        "Transistor_MMBT3904", "Transistor_MMBT3906", "XC6206P332MR", "LM7805_TO220",
        "NE555DR", "LM393DR", "ATmega328P-PU", "Conn_01x08", "Conn_01x12", "Conn_01x16",
        "Crystal_8MHz_3225", "TactileSwitch_6x6_THT",
        // extracted from the drone_toy_fc project (46 BOM rows)
        "DFC_GD32F303CCT6", "DFC_Si24R1", "DFC_TPS63031DSKR", "DFC_LSM6DS3TR-C",
        "DFC_BMP580", "DFC_DRV8837DSGR", "DFC_AO4407A", "DFC_AO3400A", "DFC_XL-5050RGBW",
        "DFC_A1251WR-S-2P", "DFC_A1251WR-S-4P-LCP", "DFC_PCB-PAD-BAT-P", "DFC_SMF5.0A",
        // extracted from the drone-esp32-2e P3_1.0.1 project (62 BOM rows)
        "DES_CL10A475KO8NNNC", "DES_U.FL-R-SMT-1_80", "DES_ESP32-S3FH4R2", "DES_BMI270",
        "DES_BMP580", "DES_Si24R1", "DES_TPS63802DLAR", "DES_USBLC6-2SC6",
        "DES_INA181A1IDBVR", "DES_TYPE-C-31-M-12", "DES_CL21A226MAQNNNE", "DES_PMEG3020ER-FS",
    ] {
        assert!(lib.get(id).is_some(), "missing builtin part {id}");
    }
    // Extracted complex parts keep real pin/pad counts and 3D bodies.
    let mcu = lib.get("DFC_GD32F303CCT6").unwrap();
    assert_eq!(mcu.symbol.pins.len(), 48);
    assert_eq!(mcu.default_footprint().unwrap().pads.len(), 48);
    assert!(mcu.default_footprint().unwrap().body.is_some());
    let tps = lib.get("DFC_TPS63031DSKR").unwrap();
    assert_eq!(tps.symbol.pins.len(), 11);
    assert!(tps.default_footprint().unwrap().body.is_some());
    let usb = lib.get("DFC_A1251WR-S-2P").unwrap();
    assert_eq!(usb.symbol.pins.len(), 2);
    assert_eq!(usb.default_footprint().unwrap().pads.len(), 4);
    // Every non-mechanical footprint that represents a physical body carries procedural 3D metadata.
    for p in lib.list() {
        if let Some(fp) = p.default_footprint() {
            let bare_pad = fp.id.contains("THTPad") || fp.id.contains("DebugPads") || fp.id.contains("MountingHole");
            if p.on_board && !bare_pad && !p.id.contains("PCB-PAD-") && p.id != "PWR_FLAG" {
                assert!(fp.body.is_some(), "{} footprint {} has no 3D body", p.id, fp.id);
            }
        }
    }
}

#[test]
fn search_and_pin_pad_mapping() {
    let lib = Library::builtin();
    let found = lib.search("attiny");
    assert!(found.iter().any(|p| p.id == "ATtiny85-20SU"), "{:?}", found.iter().map(|p| &p.id).collect::<Vec<_>>());
    assert!(found.len() >= 2, "expected DIP and SOIC ATtiny85 variants");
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
