use seda_bom::{bom_to_csv, bom_to_jlc_csv, bom_to_markdown, build_bom, BomOptions};
use seda_core::{Project, SchSymbol};
use seda_library::Library;

fn add(project: &mut Project, lib: &Library, part_id: &str, reference: &str, value: &str, dnp: bool) {
    let part = lib.get(part_id).unwrap();
    project.schematic.symbols.push(SchSymbol {
        id: format!("sym-{reference}"),
        part_id: part.id.clone(),
        reference: reference.into(),
        value: value.into(),
        footprint_id: part.default_footprint().map(|f| f.id.clone()).unwrap_or_default(),
        x: 10.0,
        y: 10.0,
        rotation: 0.0,
        unit: 1,
        dnp,
        locked: false,
    });
}

#[test]
fn bom_groups_by_mpn_value_package_and_handles_dnp() {
    let lib = Library::builtin();
    let mut project = Project::new("bom");
    add(&mut project, &lib, "C_0603", "C1", "100nF", false);
    add(&mut project, &lib, "C_0603", "C2", "100nF", false);
    add(&mut project, &lib, "C_0603", "C3", "100nF", true);
    add(&mut project, &lib, "R_0603", "R1", "10k", false);
    add(&mut project, &lib, "PWR_FLAG", "#FLG1", "", false);
    let report = build_bom(&project, &lib, &BomOptions::default());
    assert!(report.ok);
    assert_eq!(report.total_components, 4);
    assert_eq!(report.dnp_components, 1);
    assert_eq!(report.rows.len(), 2);
    let c = report.rows.iter().find(|r| r.mpn == "CL10B104KB8NNNC").unwrap();
    assert_eq!(c.quantity, 2);
    assert_eq!(c.refs, vec!["C1", "C2"]);
    assert_eq!(c.dnp_refs, vec!["C3"]);
    assert!(!c.sourcing_verified);
    assert!(report.warnings >= 2);
    let csv = bom_to_csv(&report);
    assert!(csv.starts_with("Item,Quantity,References"));
    assert!(csv.contains("C1 C2"));
    assert!(csv.contains("CL10B104KB8NNNC"));
    let md = bom_to_markdown(&report);
    assert!(md.contains("| Item | Qty | Refs |"));
    assert!(md.contains("CL10B104KB8NNNC"));
}

#[test]
fn bom_carries_lcsc_and_exports_jlc_csv() {
    let lib = Library::builtin();
    let mut project = Project::new("bom_lcsc");
    add(&mut project, &lib, "DFC_0402WGF1003TCE", "R1", "100k", false);
    add(&mut project, &lib, "DFC_0402WGF1003TCE", "R2", "100k", true);
    let report = build_bom(&project, &lib, &BomOptions::default());
    assert_eq!(report.rows.len(), 1);
    let row = &report.rows[0];
    assert_eq!(row.lcsc, "C25741");
    assert!(row.sourcing_verified == false, "LCSC entry alone does not count as DigiKey verification");
    let csv = bom_to_csv(&report);
    assert!(csv.starts_with("Item,Quantity,References,Value,MPN,LCSC,Manufacturer"));
    assert!(csv.contains("C25741"));
    let jlc = bom_to_jlc_csv(&report);
    assert!(jlc.starts_with("Comment,Designator,Footprint,LCSC Part #"));
    assert!(jlc.contains("100k,R1,"));
    assert!(jlc.contains("C25741"));
    assert!(!jlc.contains("R2"), "DNP refs must be omitted from JLC BOM");
    // Markdown table includes the LCSC column.
    let md = bom_to_markdown(&report);
    assert!(md.contains("| MPN | LCSC |"));
    assert!(md.contains("C25741"));
}

#[test]
fn require_verified_turns_sourcing_warnings_into_errors() {
    let lib = Library::builtin();
    let mut project = Project::new("bom2");
    add(&mut project, &lib, "R_0603", "R1", "10k", false);
    let report = build_bom(&project, &lib, &BomOptions { require_verified: true });
    assert!(!report.ok);
    assert!(report.errors >= 1);
    assert!(report.issues.iter().any(|i| i.code == "unverified_sourcing" && i.severity == "error"));
}
