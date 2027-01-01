//! Online lookups against public EasyEDA/LCSC and JLCPCB endpoints:
//! - EasyEDA component API -> SVGNODE 3D model uuid -> STEP download
//!   (`seda lib fetch-model`).
//! - JLCPCB parts search API -> live stock, price breaks and MPN
//!   (`seda lib verify --online`, `seda lib stock-check`).

use std::collections::BTreeSet;
use std::io::Read;
use std::path::Path;
use std::time::Duration;

use serde_json::{json, Value};
use seda_core::{PartDef, Project};
use seda_library::Library;

pub const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";

const EASYEDA_COMPONENT_API: &str = "https://easyeda.com/api/products/{lcsc}/components";
const EASYEDA_STEP_URL: &str = "https://modules.easyeda.com/qAxj6KHrDKw4blvCG8QJPs7Y/{uuid}";
const JLCPCB_PART_SEARCH_API: &str =
    "https://jlcpcb.com/api/overseas-pcb-order/v1/shoppingCart/smtGood/selectSmtComponentList";

/// Build a ureq agent with bounded connect/read timeouts.
pub fn http_agent(read_timeout_secs: u64) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(read_timeout_secs))
        .timeout_write(Duration::from_secs(15))
        .build()
}

fn ureq_error(e: ureq::Error) -> String {
    match e {
        ureq::Error::Status(code, resp) => {
            let body = resp.into_string().unwrap_or_default();
            let snippet: String = body.trim().chars().take(200).collect();
            if snippet.is_empty() {
                format!("HTTP {code}")
            } else {
                format!("HTTP {code}: {snippet}")
            }
        }
        other => other.to_string(),
    }
}

/// True for rate-limit / server-side transient HTTP failures worth retrying.
fn is_transient_error(e: &ureq::Error) -> bool {
    match e {
        ureq::Error::Status(code, _) => *code == 403 || *code == 429 || *code >= 500,
        _ => true,
    }
}

/// GET with retry/backoff on transient failures (EasyEDA rate limits return HTTP 403).
fn get_with_retry(
    agent: &ureq::Agent,
    url: &str,
    accept_json: bool,
) -> Result<ureq::Response, String> {
    let mut last = String::new();
    for attempt in 0..5u32 {
        let mut req = agent
            .get(url)
            .set("User-Agent", USER_AGENT)
            .set("Referer", "https://easyeda.com/");
        if accept_json {
            req = req.set("Accept", "application/json, text/javascript, */*; q=0.01");
        }
        match req.call() {
            Ok(resp) => return Ok(resp),
            Err(e) => {
                let transient = is_transient_error(&e);
                last = ureq_error(e);
                if transient && attempt < 4 {
                    std::thread::sleep(Duration::from_millis(1500 * (1u64 << attempt)));
                    continue;
                }
                break;
            }
        }
    }
    Err(last)
}

/// Extract an LCSC part code (`C` + at least 3 digits) from a SKU or URL, e.g.
/// `C14663`, `https://www.lcsc.com/product-detail/C14663.html`.
pub fn normalize_lcsc_code(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    for (idx, ch) in s.char_indices() {
        if ch != 'C' && ch != 'c' {
            continue;
        }
        let prev_alnum = s[..idx]
            .chars()
            .last()
            .map(|c| c.is_ascii_alphanumeric())
            .unwrap_or(false);
        if prev_alnum {
            continue;
        }
        let digits: String = s[idx + 1..]
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        if digits.len() >= 3 {
            return Some(format!("C{digits}"));
        }
    }
    None
}

/// Resolve the LCSC code of a library part from its sourcing entries (SKU or URL).
pub fn lcsc_code_for_part(part: &PartDef) -> Option<String> {
    for s in &part.sourcing {
        let d = s.distributor.trim().to_ascii_uppercase();
        if d.contains("LCSC") || d.contains("JLCPCB") || d.contains("JLC") {
            if let Some(code) = normalize_lcsc_code(&s.sku) {
                return Some(code);
            }
            if let Some(code) = normalize_lcsc_code(&s.url) {
                return Some(code);
            }
        }
    }
    for s in &part.sourcing {
        if let Some(code) = normalize_lcsc_code(&s.sku) {
            return Some(code);
        }
    }
    for s in &part.sourcing {
        if s.url.to_ascii_lowercase().contains("lcsc.com") {
            if let Some(code) = normalize_lcsc_code(&s.url) {
                return Some(code);
            }
        }
    }
    if part.datasheet.to_ascii_lowercase().contains("lcsc.com") {
        if let Some(code) = normalize_lcsc_code(&part.datasheet) {
            return Some(code);
        }
    }
    None
}

/// Reference to the EasyEDA 3D model of an LCSC component.
#[derive(Debug, Clone)]
pub struct EasyedaModelRef {
    pub uuid: String,
    pub title: Option<String>,
}

/// Look up the EasyEDA component JSON for `lcsc` and return the SVGNODE 3D model uuid.
pub fn easyeda_3d_model_ref(
    agent: &ureq::Agent,
    lcsc: &str,
) -> Result<Option<EasyedaModelRef>, String> {
    let url = EASYEDA_COMPONENT_API.replace("{lcsc}", lcsc);
    let resp = get_with_retry(agent, &url, true)
        .map_err(|e| format!("EasyEDA API request failed: {e}"))?;
    let mut body = String::new();
    resp.into_reader()
        .read_to_string(&mut body)
        .map_err(|e| format!("cannot read EasyEDA API response: {e}"))?;
    let root: Value = serde_json::from_str(body.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("invalid JSON from EasyEDA API: {e}"))?;
    if root.get("success").and_then(Value::as_bool) == Some(false) {
        return Err(format!(
            "EasyEDA API reported failure for {lcsc}: {}",
            root.get("code").cloned().unwrap_or(Value::Null)
        ));
    }
    let data_str = root
        .get("result")
        .and_then(|r| r.get("packageDetail"))
        .and_then(|p| p.get("dataStr"));
    let owned: Value;
    let data_str = match data_str {
        Some(Value::String(s)) => {
            owned = serde_json::from_str(s).unwrap_or(Value::Null);
            &owned
        }
        Some(v) => v,
        None => return Ok(None),
    };
    let Some(shapes) = data_str.get("shape").and_then(|s| s.as_array()) else {
        return Ok(None);
    };
    for shape in shapes {
        let Some(text) = shape.as_str() else {
            continue;
        };
        let Some(rest) = text.strip_prefix("SVGNODE~") else {
            continue;
        };
        let Ok(node) = serde_json::from_str::<Value>(rest) else {
            continue;
        };
        let attrs = node.get("attrs");
        let uuid = attrs
            .and_then(|a| a.get("uuid"))
            .and_then(|u| u.as_str())
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        if uuid.is_empty() {
            continue;
        }
        let title = attrs
            .and_then(|a| a.get("title").or_else(|| a.get("name")))
            .and_then(|t| t.as_str())
            .map(|s| s.to_string());
        return Ok(Some(EasyedaModelRef { uuid, title }));
    }
    Ok(None)
}

/// True when the bytes look like an ISO-10303-21 STEP file.
pub fn looks_like_step_bytes(bytes: &[u8]) -> bool {
    let head: Vec<u8> = bytes
        .iter()
        .copied()
        .skip_while(|b| b.is_ascii_whitespace() || *b == 0xEF || *b == 0xBB || *b == 0xBF)
        .take(64)
        .collect();
    let head = String::from_utf8_lossy(&head);
    if !head.contains("ISO-10303-21") {
        return false;
    }
    // Must contain the END marker somewhere in the tail.
    let tail_start = bytes.len().saturating_sub(4096);
    let tail = String::from_utf8_lossy(&bytes[tail_start..]);
    tail.contains("END-ISO-10303-21")
}

/// Download the EasyEDA STEP model for a 3D model uuid.
pub fn download_easyeda_step(agent: &ureq::Agent, uuid: &str) -> Result<Vec<u8>, String> {
    let url = EASYEDA_STEP_URL.replace("{uuid}", uuid);
    let resp = get_with_retry(agent, &url, false)
        .map_err(|e| format!("EasyEDA STEP download failed: {e}"))?;
    let mut bytes: Vec<u8> = Vec::new();
    resp.into_reader()
        .read_to_end(&mut bytes)
        .map_err(|e| format!("cannot read EasyEDA STEP response: {e}"))?;
    if !looks_like_step_bytes(&bytes) {
        return Err(format!(
            "EasyEDA response for model {uuid} is not a STEP file ({} bytes)",
            bytes.len()
        ));
    }
    Ok(bytes)
}

/// Live part information from the JLCPCB/LCSC parts search API.
#[derive(Debug, Clone)]
pub struct LivePartInfo {
    pub lcsc: String,
    pub mpn: String,
    pub package: String,
    pub stock: u64,
    pub library_type: String,
    pub unit_price: Option<f64>,
    pub price_breaks: Vec<(f64, f64)>,
    pub url: String,
    pub datasheet: String,
}

/// Query the JLCPCB parts search API for `lcsc` and return live stock / pricing / MPN.
pub fn lookup_lcsc_live(
    agent: &ureq::Agent,
    lcsc: &str,
) -> Result<Option<LivePartInfo>, String> {
    let payload = json!({
        "keyword": lcsc,
        "currentPage": 1,
        "pageSize": 10
    });
    let resp = agent
        .post(JLCPCB_PART_SEARCH_API)
        .set("User-Agent", USER_AGENT)
        .set("Content-Type", "application/json")
        .set("Accept", "application/json, text/plain, */*")
        .set("Origin", "https://jlcpcb.com")
        .set("Referer", "https://jlcpcb.com/parts")
        .send_string(&payload.to_string())
        .map_err(|e| format!("JLCPCB parts API request failed: {}", ureq_error(e)))?;
    let mut body = String::new();
    resp.into_reader()
        .read_to_string(&mut body)
        .map_err(|e| format!("cannot read JLCPCB parts API response: {e}"))?;
    let root: Value = serde_json::from_str(body.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("invalid JSON from JLCPCB parts API: {e}"))?;
    let list = root
        .get("data")
        .and_then(|d| d.get("componentPageInfo"))
        .and_then(|p| p.get("list"))
        .and_then(|l| l.as_array());
    let Some(list) = list else {
        return Ok(None);
    };
    for item in list {
        let code = item
            .get("componentCode")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if !code.eq_ignore_ascii_case(lcsc) {
            continue;
        }
        let mut breaks: Vec<(f64, f64)> = item
            .get("componentPrices")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|p| {
                        let start = p.get("startNumber").and_then(|v| v.as_f64())?;
                        let price = p.get("productPrice").and_then(|v| v.as_f64())?;
                        Some((start, price))
                    })
                    .collect()
            })
            .unwrap_or_default();
        breaks.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        let unit_price = breaks.first().map(|(_, p)| *p);
        let lib_type = match item
            .get("componentLibraryType")
            .and_then(|v| v.as_str())
            .unwrap_or("")
        {
            "base" => "Basic",
            _ => "Extended",
        };
        let url = item
            .get("lcscGoodsUrl")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("https://www.lcsc.com/product-detail/{}.html", lcsc.to_ascii_uppercase()));
        return Ok(Some(LivePartInfo {
            lcsc: code.to_string(),
            mpn: item
                .get("componentModelEn")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            package: item
                .get("componentSpecificationEn")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            stock: item.get("stockCount").and_then(|v| v.as_u64()).unwrap_or(0),
            library_type: lib_type.to_string(),
            unit_price,
            price_breaks: breaks,
            url,
            datasheet: item
                .get("dataManualUrl")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
        }));
    }
    Ok(None)
}

/// Compare manufacturer part numbers ignoring case, whitespace and separators.
pub fn mpn_matches(a: &str, b: &str) -> bool {
    let norm = |s: &str| -> String {
        s.chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .map(|c| c.to_ascii_uppercase())
            .collect()
    };
    let a = norm(a);
    let b = norm(b);
    if a.is_empty() || b.is_empty() {
        return a == b;
    }
    a == b
}

fn sanitize_model_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect();
    cleaned.trim_matches('.').to_string()
}

#[derive(Debug, Clone, Default)]
pub struct FetchModelOptions {
    /// Library part ids to fetch models for. Empty = all board footprints.
    pub parts: Vec<String>,
    /// Footprint references to fetch models for.
    pub references: Vec<String>,
    /// Explicit LCSC code override (only valid when a single part is selected).
    pub lcsc: Option<String>,
    /// Re-download existing files and replace existing footprint model assignments.
    pub force: bool,
    /// Plan only; no network requests, writes or footprint changes.
    pub dry_run: bool,
}

/// Fetch EasyEDA/LCSC STEP models for selected parts/footprints, save them under
/// `<project>/libs/3dmodels/lcsc_<code>.step` and assign them to board footprints
/// that have no model yet (or all when `force` is set). Returns `(report, changed)`.
pub fn fetch_easyeda_models(
    project: &mut Project,
    library: &Library,
    project_dir: &Path,
    opts: &FetchModelOptions,
) -> Result<(Value, bool), String> {
    let mut skipped: Vec<Value> = Vec::new();
    let mut errors: Vec<Value> = Vec::new();
    let mut fetched: Vec<Value> = Vec::new();
    let mut changed = false;

    // Resolve selected footprints and parts.
    let mut selected_refs: Vec<String> = Vec::new();
    let mut target_parts: Vec<String> = Vec::new();
    let push_part = |list: &mut Vec<String>, p: &str| {
        if !p.trim().is_empty() && !list.iter().any(|x| x == p) {
            list.push(p.to_string());
        }
    };
    if !opts.references.is_empty() {
        for r in &opts.references {
            let r = r.trim();
            let Some(fp) = project.board.footprints.iter().find(|f| f.reference == r) else {
                return Err(format!("footprint '{r}' not found on board"));
            };
            selected_refs.push(fp.reference.clone());
            push_part(&mut target_parts, &fp.part_id);
        }
    } else if !opts.parts.is_empty() {
        for p in &opts.parts {
            let p = p.trim();
            if library.get(p).is_none() {
                return Err(format!("part '{p}' not found in library"));
            }
            push_part(&mut target_parts, p);
        }
    } else {
        for fp in &project.board.footprints {
            selected_refs.push(fp.reference.clone());
            push_part(&mut target_parts, &fp.part_id);
        }
    }

    let lcsc_override = match opts.lcsc.as_deref() {
        Some(raw) => {
            let Some(code) = normalize_lcsc_code(raw) else {
                return Err(format!("invalid LCSC code '{raw}' (expected C + digits)"));
            };
            if target_parts.len() != 1 {
                return Err(format!(
                    "--lcsc requires exactly one selected part (selected: {})",
                    target_parts.len()
                ));
            }
            Some(code)
        }
        None => None,
    };

    let models_dir = project_dir.join("libs").join("3dmodels");
    let agent = http_agent(120);

    for part_id in &target_parts {
        let Some(part) = library.get(part_id) else {
            skipped.push(json!({"part": part_id, "reason": "unknown_part"}));
            continue;
        };
        let footprints_for_part: Vec<String> = if selected_refs.is_empty() {
            project
                .board
                .footprints
                .iter()
                .filter(|f| &f.part_id == part_id)
                .filter(|f| f.model.is_none() || opts.force)
                .map(|f| f.reference.clone())
                .collect()
        } else {
            project
                .board
                .footprints
                .iter()
                .filter(|f| &f.part_id == part_id && selected_refs.contains(&f.reference))
                .filter(|f| f.model.is_none() || opts.force)
                .map(|f| f.reference.clone())
                .collect()
        };
        if footprints_for_part.is_empty() {
            skipped.push(json!({
                "part": part_id,
                "reason": "no_footprint_needs_model",
            }));
            continue;
        }
        let lcsc = lcsc_override
            .clone()
            .or_else(|| lcsc_code_for_part(part));
        let Some(lcsc) = lcsc else {
            skipped.push(json!({
                "part": part_id,
                "reason": "no_lcsc_code",
                "footprints": footprints_for_part,
            }));
            continue;
        };
        let file_name = sanitize_model_name(&format!("lcsc_{}.step", lcsc.to_ascii_lowercase()));
        let model_rel = format!("libs/3dmodels/{file_name}");
        let dest = models_dir.join(&file_name);

        if opts.dry_run {
            let plan = if dest.is_file() { "would_reuse_file" } else { "would_download" };
            fetched.push(json!({
                "part": part_id,
                "lcsc": lcsc,
                "file": file_name,
                "model": model_rel,
                "footprints": footprints_for_part,
                "status": plan,
            }));
            continue;
        }

        let mut reused_file = false;
        let mut bytes_written = 0usize;
        let mut model_uuid: Option<String> = None;
        let mut model_title: Option<String> = None;
        if !opts.force && dest.is_file() {
            if let Ok(existing) = std::fs::read(&dest) {
                if looks_like_step_bytes(&existing) {
                    reused_file = true;
                    bytes_written = existing.len();
                }
            }
        }
        if !reused_file {
            // Pace network requests so public EasyEDA endpoints do not return HTTP 403.
            std::thread::sleep(Duration::from_millis(300));
            match easyeda_3d_model_ref(&agent, &lcsc) {
                Ok(Some(mref)) => {
                    match download_easyeda_step(&agent, &mref.uuid) {
                        Ok(bytes) => {
                            if let Some(parent) = dest.parent() {
                                std::fs::create_dir_all(parent).map_err(|e| {
                                    format!("cannot create {}: {e}", parent.display())
                                })?;
                            }
                            let tmp = dest.with_extension("step.part");
                            std::fs::write(&tmp, &bytes)
                                .map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
                            std::fs::rename(&tmp, &dest)
                                .map_err(|e| format!("cannot finalize {}: {e}", dest.display()))?;
                            bytes_written = bytes.len();
                            model_uuid = Some(mref.uuid);
                            model_title = mref.title;
                        }
                        Err(e) => {
                            errors.push(json!({
                                "part": part_id,
                                "lcsc": lcsc,
                                "error": e,
                            }));
                            continue;
                        }
                    }
                }
                Ok(None) => {
                    errors.push(json!({
                        "part": part_id,
                        "lcsc": lcsc,
                        "error": "no 3D model on EasyEDA",
                    }));
                    continue;
                }
                Err(e) => {
                    errors.push(json!({
                        "part": part_id,
                        "lcsc": lcsc,
                        "error": e,
                    }));
                    continue;
                }
            }
        }
        // Assign the model to the selected footprints.
        let mut assigned: Vec<String> = Vec::new();
        for fp in project.board.footprints.iter_mut() {
            if fp.part_id == *part_id && footprints_for_part.contains(&fp.reference) {
                fp.model = Some(model_rel.clone());
                assigned.push(fp.reference.clone());
            }
        }
        if !assigned.is_empty() {
            changed = true;
        }
        fetched.push(json!({
            "part": part_id,
            "lcsc": lcsc,
            "uuid": model_uuid,
            "title": model_title,
            "file": file_name,
            "model": model_rel,
            "bytes": bytes_written,
            "reused_existing_file": reused_file,
            "footprints": assigned,
            "status": if reused_file { "reused_file" } else { "downloaded" },
        }));
    }

    let assigned_total: usize = fetched
        .iter()
        .filter_map(|f| f.get("footprints").and_then(|v| v.as_array()))
        .map(|a| a.len())
        .sum();
    let downloaded_total = fetched
        .iter()
        .filter(|f| f.get("status").and_then(|v| v.as_str()) == Some("downloaded"))
        .count();
    let report = json!({
        "ok": errors.is_empty(),
        "dry_run": opts.dry_run,
        "changed": changed,
        "models_dir": "libs/3dmodels",
        "assigned_footprints": assigned_total,
        "downloaded_files": downloaded_total,
        "fetched": fetched,
        "skipped": skipped,
        "errors": errors,
    });
    Ok((report, changed))
}

/// Referenced part ids across board footprints and schematic symbols, sorted and unique.
pub fn referenced_part_ids(project: &Project) -> Vec<String> {
    let mut set: BTreeSet<String> = BTreeSet::new();
    for fp in &project.board.footprints {
        if !fp.part_id.trim().is_empty() {
            set.insert(fp.part_id.clone());
        }
    }
    for sym in &project.schematic.symbols {
        if !sym.part_id.trim().is_empty() {
            set.insert(sym.part_id.clone());
        }
    }
    set.into_iter().collect()
}

#[derive(Debug, Clone, Default)]
pub struct StockCheckOptions {
    /// Library part ids to check. Empty = every part referenced by the project.
    pub parts: Vec<String>,
    /// Persist live stock/price to library/sourcing_verified.json (marks entries verified).
    pub update: bool,
    /// Return ok=false when any part is out of stock or its MPN does not match.
    pub strict: bool,
}

/// Check current LCSC stock and pricing for project library parts via the
/// JLCPCB parts API. Optionally writes the live values to
/// `library/sourcing_verified.json` through the existing sourcing verifier.
pub fn stock_check(
    project: &Project,
    library: &Library,
    project_dir: &Path,
    opts: &StockCheckOptions,
) -> Result<Value, String> {
    let part_ids: Vec<String> = if !opts.parts.is_empty() {
        for p in &opts.parts {
            if library.get(p.trim()).is_none() {
                return Err(format!("part '{}' not found in library", p.trim()));
            }
        }
        let mut out: Vec<String> = Vec::new();
        for p in &opts.parts {
            let p = p.trim().to_string();
            if !out.contains(&p) {
                out.push(p);
            }
        }
        out
    } else {
        referenced_part_ids(project)
    };

    let agent = http_agent(30);
    let mut parts: Vec<Value> = Vec::new();
    let mut skipped: Vec<Value> = Vec::new();
    let mut errors: Vec<Value> = Vec::new();
    let mut out_of_stock: Vec<String> = Vec::new();
    let mut mpn_mismatches: Vec<String> = Vec::new();
    let mut records: Vec<crate::sourcing::SupplierRecord> = Vec::new();

    for part_id in &part_ids {
        let Some(part) = library.get(part_id) else {
            skipped.push(json!({"part": part_id, "reason": "unknown_part"}));
            continue;
        };
        let Some(lcsc) = lcsc_code_for_part(part) else {
            skipped.push(json!({"part": part_id, "reason": "no_lcsc_code"}));
            continue;
        };
        let live = match lookup_lcsc_live(&agent, &lcsc) {
            Ok(Some(v)) => v,
            Ok(None) => {
                errors.push(json!({
                    "part": part_id,
                    "lcsc": lcsc,
                    "error": "not found in JLCPCB parts API",
                }));
                continue;
            }
            Err(e) => {
                errors.push(json!({"part": part_id, "lcsc": lcsc, "error": e}));
                continue;
            }
        };
        let has_lib_mpn = !part.mpn.trim().is_empty();
        let mpn_match = !has_lib_mpn || mpn_matches(&part.mpn, &live.mpn);
        let in_stock = live.stock > 0;
        if !in_stock {
            out_of_stock.push(part_id.clone());
        }
        if !mpn_match {
            mpn_mismatches.push(part_id.clone());
        }
        parts.push(json!({
            "part": part_id,
            "lcsc": live.lcsc,
            "library_mpn": part.mpn,
            "live_mpn": live.mpn,
            "mpn_match": mpn_match,
            "stock": live.stock,
            "in_stock": in_stock,
            "unit_price": live.unit_price,
            "currency": "USD",
            "price_breaks": live.price_breaks.iter().map(|(q, p)| json!({"qty": q, "price": p})).collect::<Vec<_>>(),
            "package": live.package,
            "library_type": live.library_type,
            "url": live.url,
            "datasheet": live.datasheet,
        }));
        if opts.update && mpn_match {
            records.push(crate::sourcing::SupplierRecord {
                part: part_id.clone(),
                distributor: "LCSC".into(),
                sku: lcsc.clone(),
                mpn: part.mpn.clone(),
                stock: Some(live.stock),
                unit_price: live.unit_price,
                currency: "USD".into(),
                url: live.url.clone(),
                note: format!(
                    "live stock/price check via JLCPCB parts API ({} {})",
                    live.stock, live.library_type
                ),
            });
        }
    }

    let mut update_report = Value::Null;
    if opts.update && !records.is_empty() {
        update_report = crate::sourcing::verify_records(project_dir, project, &records)?;
    }
    let updated_count = update_report
        .get("verified_count")
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as usize;
    let ok = errors.is_empty()
        && (!opts.strict || (out_of_stock.is_empty() && mpn_mismatches.is_empty()));
    let report = json!({
        "ok": ok,
        "strict": opts.strict,
        "checked_count": parts.len(),
        "in_stock_count": parts.iter().filter(|p| p.get("in_stock").and_then(|v| v.as_bool()) == Some(true)).count(),
        "out_of_stock": out_of_stock,
        "mpn_mismatches": mpn_mismatches,
        "parts": parts,
        "skipped": skipped,
        "errors": errors,
        "updated_count": updated_count,
        "update": update_report,
    });
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_lcsc_code_variants() {
        assert_eq!(normalize_lcsc_code("C14663"), Some("C14663".into()));
        assert_eq!(normalize_lcsc_code(" c14663 "), Some("C14663".into()));
        assert_eq!(
            normalize_lcsc_code("https://www.lcsc.com/product-detail/C14663.html"),
            Some("C14663".into())
        );
        assert_eq!(
            normalize_lcsc_code("https://www.lcsc.com/product-detail/C45678.html"),
            Some("C45678".into())
        );
        assert_eq!(normalize_lcsc_code("CC0603KRX7R9BB104"), None);
        assert_eq!(normalize_lcsc_code("RC0603FR-0710KL"), None);
        assert_eq!(normalize_lcsc_code(""), None);
    }

    #[test]
    fn mpn_compare_ignores_case_and_separators() {
        assert!(mpn_matches("TPS63031DSKR", "tps63031dskr"));
        assert!(mpn_matches("SRN4018-2R2M", "SRN4018 2R2M"));
        assert!(!mpn_matches("TPS63031DSKR", "TPS63031DSKT"));
        assert!(!mpn_matches("", "ABC"));
    }
}
