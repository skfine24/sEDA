//! Bill of Materials generation and validation from the schematic.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use seda_core::Project;
use seda_library::Library;
use seda_schematic::symbol_footprint;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BomRow {
    pub item: usize,
    pub quantity: usize,
    pub refs: Vec<String>,
    #[serde(default)]
    pub dnp_refs: Vec<String>,
    pub value: String,
    pub part_id: String,
    pub mpn: String,
    #[serde(default)]
    pub lcsc: String,
    pub manufacturer: String,
    pub package: String,
    pub footprint_id: String,
    pub description: String,
    pub lifecycle: String,
    #[serde(default)]
    pub alternates: Vec<String>,
    #[serde(default)]
    pub sourcing_verified: bool,
    #[serde(default)]
    pub sourcing_note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BomIssue {
    pub severity: String,
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BomReport {
    pub ok: bool,
    #[serde(default)]
    pub rows: Vec<BomRow>,
    #[serde(default)]
    pub issues: Vec<BomIssue>,
    #[serde(default)]
    pub errors: usize,
    #[serde(default)]
    pub warnings: usize,
    #[serde(default)]
    pub total_components: usize,
    #[serde(default)]
    pub dnp_components: usize,
}

#[derive(Debug, Clone, Default)]
pub struct BomOptions {
    /// Treat unverified sourcing / missing MPN as errors.
    pub require_verified: bool,
}

pub fn build_bom(project: &Project, library: &Library, opts: &BomOptions) -> BomReport {
    let mut issues: Vec<BomIssue> = Vec::new();
    let push_issue = |severity: &str, code: &str, message: String, issues: &mut Vec<BomIssue>| {
        issues.push(BomIssue {
            severity: severity.into(),
            code: code.into(),
            message,
        });
    };

    struct Acc {
        value: String,
        part_id: String,
        mpn: String,
        lcsc: String,
        manufacturer: String,
        package: String,
        footprint_id: String,
        description: String,
        lifecycle: String,
        alternates: Vec<String>,
        sourcing_verified: bool,
        sourcing_note: String,
        refs: Vec<String>,
        dnp_refs: Vec<String>,
    }

    let mut groups: BTreeMap<(String, String, String, String), Acc> = BTreeMap::new();
    let mut total_components = 0usize;
    let mut dnp_components = 0usize;

    for sym in &project.schematic.symbols {
        let Some(part) = library.get(&sym.part_id) else {
            push_issue(
                "error",
                "unknown_part",
                format!("{} uses unknown part '{}'", sym.reference, sym.part_id),
                &mut issues,
            );
            continue;
        };
        if !part.in_bom {
            continue;
        }
        total_components += 1;
        if sym.dnp {
            dnp_components += 1;
        }
        let fp = symbol_footprint(sym, part);
        let (footprint_id, package) = match fp {
            Some(f) => (f.id.clone(), f.package.clone()),
            None => {
                push_issue(
                    "error",
                    "missing_footprint",
                    format!("{} ({}) has no footprint; BOM package cannot be determined", sym.reference, part.id),
                    &mut issues,
                );
                (String::new(), String::new())
            }
        };
        let value = if sym.value.is_empty() {
            part.name.clone()
        } else {
            sym.value.clone()
        };
        let verified = part.sourcing_verified();
        let lcsc = part
            .sourcing
            .iter()
            .find(|s| s.distributor.eq_ignore_ascii_case("LCSC"))
            .map(|s| s.sku.clone())
            .unwrap_or_default();
        let key = (part.mpn.clone(), value.clone(), package.clone(), footprint_id.clone());
        let acc = groups.entry(key).or_insert_with(|| Acc {
            value: value.clone(),
            part_id: part.id.clone(),
            mpn: part.mpn.clone(),
            lcsc: lcsc.clone(),
            manufacturer: part.manufacturer.clone(),
            package: package.clone(),
            footprint_id: footprint_id.clone(),
            description: part.description.clone(),
            lifecycle: part.lifecycle.clone(),
            alternates: part.alternates.clone(),
            sourcing_verified: verified,
            sourcing_note: part
                .sourcing
                .iter()
                .map(|s| s.note.clone())
                .filter(|n| !n.is_empty())
                .collect::<Vec<_>>()
                .join("; "),
            refs: Vec::new(),
            dnp_refs: Vec::new(),
        });
        acc.sourcing_verified = acc.sourcing_verified || verified;
        if sym.dnp {
            acc.dnp_refs.push(sym.reference.clone());
        } else {
            acc.refs.push(sym.reference.clone());
        }
    }

    // Natural-ish reference sort: prefix then numeric suffix.
    let ref_key = |r: &str| -> (String, u64, String) {
        let idx = r.find(|c: char| c.is_ascii_digit()).unwrap_or(r.len());
        let (prefix, digits) = r.split_at(idx);
        let n = digits
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect::<String>()
            .parse::<u64>()
            .unwrap_or(0);
        (prefix.to_string(), n, digits.to_string())
    };

    let mut rows: Vec<BomRow> = groups
        .into_values()
        .map(|mut a| {
            a.refs.sort_by_key(|r| ref_key(r));
            a.dnp_refs.sort_by_key(|r| ref_key(r));
            BomRow {
                item: 0,
                quantity: a.refs.len(),
                refs: a.refs,
                dnp_refs: a.dnp_refs,
                value: a.value,
                part_id: a.part_id,
                mpn: a.mpn,
                lcsc: a.lcsc,
                manufacturer: a.manufacturer,
                package: a.package,
                footprint_id: a.footprint_id,
                description: a.description,
                lifecycle: a.lifecycle,
                alternates: a.alternates,
                sourcing_verified: a.sourcing_verified,
                sourcing_note: a.sourcing_note,
            }
        })
        .collect();
    rows.sort_by(|a, b| {
        a.mpn
            .cmp(&b.mpn)
            .then(a.value.cmp(&b.value))
            .then(a.package.cmp(&b.package))
            .then(a.refs.cmp(&b.refs))
    });
    for (i, row) in rows.iter_mut().enumerate() {
        row.item = i + 1;
    }
    // Report missing MPN / unverified sourcing once per grouped BOM row.
    for row in &rows {
        let refs: Vec<String> = row
            .refs
            .iter()
            .chain(row.dnp_refs.iter())
            .cloned()
            .collect();
        let ref_list = refs.join(" ");
        let sev = if opts.require_verified { "error" } else { "warning" };
        if row.mpn.trim().is_empty() {
            push_issue(
                sev,
                "missing_mpn",
                format!("{} ({}) has no MPN", ref_list, row.part_id),
                &mut issues,
            );
        }
        if !row.sourcing_verified {
            push_issue(
                sev,
                "unverified_sourcing",
                format!(
                    "{} ({}) MPN '{}' has no verified DigiKey stock/price entry",
                    ref_list,
                    row.part_id,
                    if row.mpn.is_empty() { row.part_id.as_str() } else { row.mpn.as_str() }
                ),
                &mut issues,
            );
        }
    }

    issues.sort_by(|a, b| a.severity.cmp(&b.severity).then(a.code.cmp(&b.code)).then(a.message.cmp(&b.message)));
    let errors = issues.iter().filter(|i| i.severity == "error").count();
    let warnings = issues.len() - errors;
    BomReport {
        ok: errors == 0,
        rows,
        issues,
        errors,
        warnings,
        total_components,
        dnp_components,
    }
}

fn csv_escape(s: &str) -> String {
    if s.contains(',') || s.contains('"') || s.contains('\n') || s.contains('\r') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

pub fn bom_to_csv(report: &BomReport) -> String {
    let mut out = String::from(
        "Item,Quantity,References,Value,MPN,LCSC,Manufacturer,Package,Footprint,Description,Lifecycle,SourcingVerified,DNP,Alternates,SourcingNote\n",
    );
    for r in &report.rows {
        let cols = [
            r.item.to_string(),
            r.quantity.to_string(),
            r.refs.join(" "),
            r.value.clone(),
            r.mpn.clone(),
            r.lcsc.clone(),
            r.manufacturer.clone(),
            r.package.clone(),
            r.footprint_id.clone(),
            r.description.clone(),
            r.lifecycle.clone(),
            if r.sourcing_verified { "yes".into() } else { "no".into() },
            r.dnp_refs.join(" "),
            r.alternates.join(" "),
            r.sourcing_note.clone(),
        ];
        out.push_str(&cols.iter().map(|c| csv_escape(c)).collect::<Vec<_>>().join(","));
        out.push('\n');
    }
    out
}

/// JLCPCB-style BOM CSV: `Comment,Designator,Footprint,LCSC Part #`.
/// DNP references are omitted; rows with no remaining references are skipped.
pub fn bom_to_jlc_csv(report: &BomReport) -> String {
    let mut out = String::from("Comment,Designator,Footprint,LCSC Part #\n");
    for r in &report.rows {
        if r.refs.is_empty() {
            continue;
        }
        let comment = if r.value.is_empty() { r.mpn.clone() } else { r.value.clone() };
        let footprint = if r.footprint_id.is_empty() { r.package.clone() } else { r.footprint_id.clone() };
        let cols = [
            comment,
            r.refs.join(","),
            footprint,
            r.lcsc.clone(),
        ];
        out.push_str(&cols.iter().map(|c| csv_escape(c)).collect::<Vec<_>>().join(","));
        out.push('\n');
    }
    out
}

pub fn bom_to_markdown(report: &BomReport) -> String {
    let mut out = String::new();
    out.push_str("# BOM\n\n");
    out.push_str("| Item | Qty | Refs | Value | MPN | LCSC | Manufacturer | Package | Verified |\n|---|---:|---|---|---|---|---|---|---|\n");
    for r in &report.rows {
        out.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {} | {} | {} |\n",
            r.item,
            r.quantity,
            r.refs.join(" "),
            r.value.replace('|', "/"),
            r.mpn.replace('|', "/"),
            r.lcsc.replace('|', "/"),
            r.manufacturer.replace('|', "/"),
            r.package.replace('|', "/"),
            if r.sourcing_verified { "yes" } else { "no" }
        ));
    }
    if !report.issues.is_empty() {
        out.push_str("\n## Issues\n\n");
        for i in &report.issues {
            out.push_str(&format!("- [{}] `{}`: {}\n", i.severity, i.code, i.message));
        }
    }
    out
}
