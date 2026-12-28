//! Supplier sourcing verification (`seda lib verify`, MCP `seda_library_verify`).
//!
//! Records supplier evidence (distributor, SKU, stock, price, URL) against project
//! library parts, checks the manufacturer part number matches the library MPN, and writes
//! full PartDef overrides with `sourcing[].verified = true` to
//! `<project>/library/sourcing_verified.json` so BOM/conversion warnings clear.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use seda_core::{PartDef, Project, SourcingInfo};
use seda_library::Library;

fn default_currency() -> String {
    "USD".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SupplierRecord {
    #[serde(alias = "part_id")]
    pub part: String,
    pub distributor: String,
    pub sku: String,
    #[serde(default)]
    pub mpn: String,
    #[serde(default)]
    pub stock: Option<u64>,
    #[serde(default, alias = "price")]
    pub unit_price: Option<f64>,
    #[serde(default = "default_currency")]
    pub currency: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub note: String,
}

/// Parse a verification JSON file: an array of records, `{"records":[...]}` or
/// `{"parts":[...]}` (each record uses `part`, `distributor`, `sku`, optional `mpn`,
/// `stock`, `unit_price`/`price`, `currency`, `url`, `note`).
pub fn parse_records_file(text: &str) -> Result<Vec<SupplierRecord>, String> {
    let value: Value =
        serde_json::from_str(text).map_err(|e| format!("invalid sourcing record JSON: {e}"))?;
    let arr = if let Some(a) = value.as_array() {
        a.clone()
    } else if let Some(a) = value.get("records").and_then(|v| v.as_array()) {
        a.clone()
    } else if let Some(a) = value.get("parts").and_then(|v| v.as_array()) {
        a.clone()
    } else if value.is_object() {
        vec![value.clone()]
    } else {
        return Err("sourcing records must be an array or {\"records\": [...]}".into());
    };
    if arr.is_empty() {
        return Err("sourcing record file contains no records".into());
    }
    let mut out = Vec::with_capacity(arr.len());
    for (i, v) in arr.iter().enumerate() {
        out.push(
            serde_json::from_value::<SupplierRecord>(v.clone())
                .map_err(|e| format!("invalid sourcing record #{i}: {e}"))?,
        );
    }
    Ok(out)
}

fn load_existing_overrides(path: &Path) -> BTreeMap<String, PartDef> {
    let mut out = BTreeMap::new();
    let Ok(text) = seda_core::read_text_bom(path) else {
        return out;
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        return out;
    };
    let parts = value
        .get("parts")
        .and_then(|v| v.as_array())
        .cloned()
        .or_else(|| value.as_array().cloned())
        .unwrap_or_default();
    for v in parts {
        if let Ok(part) = serde_json::from_value::<PartDef>(v) {
            out.insert(part.id.clone(), part);
        }
    }
    out
}

/// Verify supplier records and persist overrides to `library/sourcing_verified.json`.
pub fn verify_records(
    project_dir: &Path,
    project: &Project,
    records: &[SupplierRecord],
) -> Result<Value, String> {
    if records.is_empty() {
        return Err("at least one sourcing record is required".into());
    }
    let lib = Library::load_for_project(project_dir, project)?;
    let lib_file = project_dir.join("library").join("sourcing_verified.json");
    let mut stored = load_existing_overrides(&lib_file);
    let mut working: BTreeMap<String, PartDef> = stored.clone();
    let mut verified: Vec<Value> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();

    for (i, rec) in records.iter().enumerate() {
        let part_id = rec.part.trim();
        if part_id.is_empty() {
            return Err(format!("record #{i}: part id is empty"));
        }
        let distributor = rec.distributor.trim();
        let sku = rec.sku.trim();
        if distributor.is_empty() {
            return Err(format!("record #{i} ({part_id}): distributor is empty"));
        }
        if sku.is_empty() {
            return Err(format!("record #{i} ({part_id}): sku is empty"));
        }
        let url = rec.url.trim();
        if !url.is_empty() && !(url.starts_with("http://") || url.starts_with("https://")) {
            return Err(format!(
                "record #{i} ({part_id}): url must start with http:// or https://"
            ));
        }
        if let Some(price) = rec.unit_price {
            if !price.is_finite() || price < 0.0 {
                return Err(format!(
                    "record #{i} ({part_id}): unit_price must be a finite non-negative number"
                ));
            }
        }
        let currency = {
            let c = rec.currency.trim().to_uppercase();
            if c.is_empty() {
                "USD".to_string()
            } else if c.len() != 3 || !c.chars().all(|ch| ch.is_ascii_alphabetic()) {
                return Err(format!(
                    "record #{i} ({part_id}): currency must be a 3-letter code"
                ));
            } else {
                c
            }
        };
        let base = working
            .get(part_id)
            .or_else(|| stored.get(part_id))
            .or_else(|| lib.get(part_id));
        let Some(base_part) = base else {
            return Err(format!(
                "record #{i}: part '{part_id}' not found in the project library"
            ));
        };
        let mut part = base_part.clone();
        let rec_mpn = rec.mpn.trim();
        let lib_mpn = part.mpn.trim().to_string();
        if !lib_mpn.is_empty() && !rec_mpn.is_empty() && !lib_mpn.eq_ignore_ascii_case(rec_mpn) {
            return Err(format!(
                "record #{i} ({part_id}): MPN mismatch — library has '{lib_mpn}', record has '{rec_mpn}'"
            ));
        }
        let mut mpn_filled = false;
        if part.mpn.trim().is_empty() && !rec_mpn.is_empty() {
            part.mpn = rec_mpn.to_string();
            mpn_filled = true;
        }
        let mpn_used = if rec_mpn.is_empty() { lib_mpn.clone() } else { rec_mpn.to_string() };
        let mut replaced = false;
        let entry = if let Some(existing) = part
            .sourcing
            .iter_mut()
            .find(|s| s.distributor.eq_ignore_ascii_case(distributor))
        {
            replaced = true;
            existing
        } else {
            part.sourcing.push(SourcingInfo::default());
            part.sourcing.last_mut().expect("just pushed sourcing entry")
        };
        if replaced && entry.verified {
            warnings.push(format!(
                "{part_id}: existing verified {distributor} sourcing entry replaced"
            ));
        }
        entry.distributor = distributor.to_string();
        entry.sku = sku.to_string();
        entry.url = url.to_string();
        entry.stock = rec.stock;
        entry.unit_price = rec.unit_price;
        entry.currency = currency.clone();
        entry.verified = true;
        entry.note = if rec.note.trim().is_empty() {
            if mpn_filled {
                "verified via supplier record (MPN filled from record)".into()
            } else {
                "verified via supplier record".into()
            }
        } else {
            rec.note.trim().to_string()
        };
        let final_part_mpn = part.mpn.clone();
        working.insert(part.id.clone(), part.clone());
        stored.insert(part.id.clone(), part);
        verified.push(json!({
            "part": part_id,
            "distributor": distributor,
            "sku": sku,
            "mpn": mpn_used,
            "part_mpn": final_part_mpn,
            "stock": rec.stock,
            "unit_price": rec.unit_price,
            "currency": currency,
            "url": url,
        }));
    }

    if let Some(parent) = lib_file.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    let parts: Vec<&PartDef> = stored.values().collect();
    let mut text = serde_json::to_string_pretty(&json!({ "parts": parts }))
        .map_err(|e| e.to_string())?;
    text.push('\n');
    seda_core::write_text_atomic(&lib_file, &text)?;

    Ok(json!({
        "ok": true,
        "file": lib_file,
        "verified": verified,
        "verified_count": verified.len(),
        "library_parts_written": stored.len(),
        "warnings": warnings,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(part: &str, distributor: &str, sku: &str, mpn: &str) -> SupplierRecord {
        SupplierRecord {
            part: part.into(),
            distributor: distributor.into(),
            sku: sku.into(),
            mpn: mpn.into(),
            stock: Some(100),
            unit_price: Some(0.1),
            currency: "USD".into(),
            url: "https://example.invalid/p".into(),
            note: String::new(),
        }
    }

    #[test]
    fn parse_records_accepts_array_wrapped_and_single_object() {
        let arr: Vec<SupplierRecord> =
            parse_records_file(r#"[{"part":"R_0603","distributor":"DigiKey","sku":"X"}]"#)
                .unwrap();
        assert_eq!(arr.len(), 1);
        let wrapped: Vec<SupplierRecord> = parse_records_file(
            r#"{"records":[{"part_id":"R_0603","distributor":"DigiKey","sku":"X","price":0.2}]}"#,
        )
        .unwrap();
        assert_eq!(wrapped[0].part, "R_0603");
        assert_eq!(wrapped[0].unit_price, Some(0.2));
        assert_eq!(wrapped[0].currency, "USD");
        let single = parse_records_file(r#"{"part":"C_0603","distributor":"LCSC","sku":"C1"}"#).unwrap();
        assert_eq!(single.len(), 1);
        assert!(parse_records_file("[]").is_err());
        assert!(parse_records_file("not json").is_err());
    }

    #[test]
    fn verify_records_rejects_bad_mpn_and_url_and_updates_library() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("seda-sourcing-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let project = Project::new("src");
        // MPN mismatch.
        let r = verify_records(&dir, &project, &[rec("R_0603", "DigiKey", "311-1", "WRONG-MPN")]);
        assert!(r.is_err());
        assert!(r.unwrap_err().contains("MPN mismatch"));
        // Bad URL.
        let mut bad_url = rec("R_0603", "DigiKey", "311-1", "RC0603FR-0710KL");
        bad_url.url = "javascript:alert(1)".into();
        assert!(verify_records(&dir, &project, &[bad_url]).is_err());
        // Unknown part.
        assert!(verify_records(&dir, &project, &[rec("NOPE", "DigiKey", "X", "")]).is_err());
        // Valid record persists override with verified=true.
        let mut good = rec("R_0603", "DigiKey", "311-10.0KCRTR-ND", "RC0603FR-0710KL");
        good.stock = Some(5000);
        good.unit_price = Some(0.10);
        good.url = "https://www.digikey.com/en/products/detail/yageo/RC0603FR-0710KL/726470".into();
        let out = verify_records(&dir, &project, &[good]).unwrap();
        assert_eq!(out["verified_count"], 1);
        assert!(dir.join("library").join("sourcing_verified.json").is_file());
        let lib = Library::load_for_project(&dir, &project).unwrap();
        let part = lib.get("R_0603").unwrap();
        assert!(part.sourcing_verified());
        let entry = part
            .sourcing
            .iter()
            .find(|s| s.distributor.eq_ignore_ascii_case("DigiKey"))
            .unwrap();
        assert_eq!(entry.sku, "311-10.0KCRTR-ND");
        assert_eq!(entry.stock, Some(5000));
        assert_eq!(entry.unit_price, Some(0.10));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
