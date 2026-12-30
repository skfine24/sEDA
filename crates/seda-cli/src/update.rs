//! sEDA release update check, download and apply.
//!
//! The release server exposes `seda-release/1` JSON (SYUBEA `/seda/version`):
//! `{schema, name, latest, releases:[{version, published_at, notes, files:[{name, kind,
//! size, sha256, url}]}]}`. `seda update --check` compares the running version against
//! `latest`; `seda update` downloads the portable ZIP, verifies size/SHA-256 and extracts
//! it under the local updates directory; `seda update --installer --apply` downloads the
//! Windows setup executable, verifies it and runs it silently.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

use clap::Args;
use serde_json::{json, Value};

use crate::print_json;

pub const DEFAULT_UPDATE_URL: &str = "http://192.168.0.25:9000/seda";
pub const UPDATE_SCHEMA: &str = "seda-release/1";

#[derive(Args, Debug, Clone)]
pub struct UpdateArgs {
    /// Only check the release server; do not download anything.
    #[arg(long)]
    pub check: bool,
    /// List published releases from the release server and exit.
    #[arg(long)]
    pub list: bool,
    /// Download a specific published release (e.g. 0.1.70) instead of the latest.
    #[arg(long)]
    pub release: Option<String>,
    /// Release server base URL (default: SEDA_UPDATE_URL or http://192.168.0.25:9000/seda).
    #[arg(long)]
    pub server: Option<String>,
    /// Download the Windows installer (.exe) instead of the portable zip.
    #[arg(long)]
    pub installer: bool,
    /// Download and silently run the Windows installer (implies --installer).
    #[arg(long)]
    pub apply: bool,
    /// Output directory for downloaded updates (default: SEDA_HOME/updates or ~/sEDA/updates).
    #[arg(long)]
    pub out: Option<PathBuf>,
    /// Compare against this version instead of the running version.
    #[arg(long)]
    pub current: Option<String>,
}

/// Default release server URL (`--server` overrides; `SEDA_UPDATE_URL` env overrides the built-in).
pub fn default_update_url() -> String {
    if let Ok(v) = std::env::var("SEDA_UPDATE_URL") {
        let t = v.trim();
        if !t.is_empty() {
            return normalize_base_url(t);
        }
    }
    DEFAULT_UPDATE_URL.to_string()
}

pub fn normalize_base_url(raw: &str) -> String {
    raw.trim().trim_end_matches('/').to_string()
}

fn update_base_url(arg: Option<&str>) -> String {
    match arg {
        Some(v) if !v.trim().is_empty() => normalize_base_url(v),
        _ => default_update_url(),
    }
}

/// Directory where downloaded releases are stored.
fn updates_dir(arg: Option<&Path>) -> PathBuf {
    if let Some(p) = arg {
        return p.to_path_buf();
    }
    if let Some(h) = std::env::var_os("SEDA_HOME") {
        let p = PathBuf::from(h);
        if !p.as_os_str().is_empty() {
            return p.join("updates");
        }
    }
    if let Some(profile) = std::env::var_os("USERPROFILE") {
        let p = PathBuf::from(profile);
        if !p.as_os_str().is_empty() {
            return p.join("sEDA").join("updates");
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        let p = PathBuf::from(home);
        if !p.as_os_str().is_empty() {
            return p.join("sEDA").join("updates");
        }
    }
    std::env::temp_dir().join("sEDA").join("updates")
}

fn version_parts(raw: &str) -> (u64, u64, u64) {
    let s = raw.trim().trim_start_matches(['v', 'V']);
    let mut nums = s
        .split(|c: char| !c.is_ascii_digit())
        .filter(|p| !p.is_empty())
        .map(|p| p.parse::<u64>().unwrap_or(0));
    (
        nums.next().unwrap_or(0),
        nums.next().unwrap_or(0),
        nums.next().unwrap_or(0),
    )
}

/// Compare two dotted versions: negative when `a < b`, zero when equal, positive when `a > b`.
pub fn version_cmp(a: &str, b: &str) -> i8 {
    let pa = version_parts(a);
    let pb = version_parts(b);
    match pa.cmp(&pb) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    }
}

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn fetch_manifest(base: &str) -> Result<Value, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(8))
        .timeout_read(std::time::Duration::from_secs(20))
        .timeout_write(std::time::Duration::from_secs(10))
        .build();
    let candidates = [
        format!("{base}/version"),
        format!("{base}/index.php?action=version"),
    ];
    let mut last_err = String::new();
    for url in candidates {
        match agent.get(&url).call() {
            Ok(resp) => {
                let mut body = String::new();
                resp.into_reader()
                    .read_to_string(&mut body)
                    .map_err(|e| format!("cannot read manifest from {url}: {e}"))?;
                let value: Value = serde_json::from_str(&body)
                    .map_err(|e| format!("invalid JSON from {url}: {e}"))?;
                if value.get("schema").and_then(|v| v.as_str()) != Some(UPDATE_SCHEMA) {
                    last_err = format!("{url} is not an {UPDATE_SCHEMA} manifest");
                    continue;
                }
                return Ok(value);
            }
            Err(ureq::Error::Status(code, resp)) => {
                let text = resp.into_string().unwrap_or_default();
                last_err = format!(
                    "release server returned HTTP {code} for {url}: {}",
                    text.chars().take(180).collect::<String>()
                );
            }
            Err(e) => {
                last_err = format!("cannot reach release server {url}: {e}");
            }
        }
    }
    Err(last_err)
}

fn resolve_url(base: &str, raw: &str) -> Result<String, String> {
    let u = raw.trim();
    if u.is_empty() {
        return Err("manifest file entry has an empty url".into());
    }
    if u.starts_with("http://") || u.starts_with("https://") {
        return Ok(u.to_string());
    }
    let scheme_end = base
        .find("://")
        .ok_or_else(|| format!("release server URL has no scheme: {base}"))?;
    let after = &base[scheme_end + 3..];
    let origin_end = after.find('/').map(|i| scheme_end + 3 + i).unwrap_or(base.len());
    let origin = &base[..origin_end];
    if u.starts_with('/') {
        Ok(format!("{origin}{u}"))
    } else {
        Ok(format!("{}/{}", base.trim_end_matches('/'), u.trim_start_matches("./")))
    }
}

fn find_release<'a>(manifest: &'a Value, version: &str) -> Option<&'a Value> {
    manifest
        .get("releases")?
        .as_array()?
        .iter()
        .find(|r| r.get("version").and_then(|v| v.as_str()) == Some(version))
}

fn pick_artifact<'a>(release: &'a Value, kind: &str) -> Result<&'a Value, String> {
    let files = release
        .get("files")
        .and_then(|v| v.as_array())
        .ok_or("release entry has no files array")?;
    if let Some(f) = files
        .iter()
        .find(|f| f.get("kind").and_then(|v| v.as_str()) == Some(kind))
    {
        return Ok(f);
    }
    if kind == "portable-zip" {
        if let Some(f) = files.first() {
            return Ok(f);
        }
    }
    Err(format!(
        "release has no '{kind}' artifact (available: {})",
        files
            .iter()
            .filter_map(|f| f.get("kind").and_then(|v| v.as_str()))
            .collect::<Vec<_>>()
            .join(", ")
    ))
}

fn safe_rel_path(name: &str) -> Result<PathBuf, String> {
    if name.is_empty() || name.starts_with('/') || name.contains('\\') || name.contains(':') {
        return Err(format!("unsafe update archive entry '{name}'"));
    }
    let mut out = PathBuf::new();
    for comp in name.split('/') {
        if comp.is_empty() || comp == "." || comp == ".." {
            return Err(format!("unsafe update archive entry '{name}'"));
        }
        out.push(comp);
    }
    Ok(out)
}

fn write_download(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    let tmp = path.with_extension(format!(
        "{}.part",
        path.extension().and_then(|e| e.to_str()).unwrap_or("tmp")
    ));
    std::fs::write(&tmp, bytes).map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("cannot move {} -> {}: {e}", tmp.display(), path.display()))
}

/// Extract the portable release zip under `dest`, stripping a single common top-level folder.
pub fn extract_portable_zip(bytes: &[u8], dest: &Path) -> Result<(usize, PathBuf), String> {
    let entries = seda_export::read_zip(bytes)?;
    if entries.is_empty() {
        return Err("update zip is empty".into());
    }
    // Strip a shared top-level folder (e.g. `seda-0.1.70-win64/`).
    let first = entries
        .iter()
        .find_map(|(name, _)| name.strip_suffix('/').or(Some(name.as_str())))
        .ok_or("update zip has no entries")?;
    let shared_prefix = first
        .split('/')
        .next()
        .filter(|p| !p.is_empty() && first.contains('/'))
        .map(|p| format!("{p}/"));
    let strip_prefix = shared_prefix.filter(|prefix| {
        entries.iter().all(|(name, _)| name.starts_with(prefix.as_str()) || name == prefix.trim_end_matches('/'))
    });
    let mut files = 0usize;
    for (name, data) in entries {
        if name.ends_with('/') {
            continue;
        }
        let rel_name = match &strip_prefix {
            Some(prefix) => name.strip_prefix(prefix.as_str()).unwrap_or(&name),
            None => name.as_str(),
        };
        let rel = safe_rel_path(rel_name)?;
        let out_path = dest.join(rel);
        if let Some(parent) = out_path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
        std::fs::write(&out_path, &data)
            .map_err(|e| format!("cannot write {}: {e}", out_path.display()))?;
        files += 1;
    }
    if files == 0 {
        return Err("update zip contains no files".into());
    }
    Ok((files, dest.to_path_buf()))
}

fn release_notes(release: Option<&Value>) -> Vec<String> {
    release
        .and_then(|r| r.get("notes"))
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default()
}

fn release_summaries(manifest: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    let Some(releases) = manifest.get("releases").and_then(|v| v.as_array()) else {
        return out;
    };
    for r in releases {
        let Some(version) = r
            .get("version")
            .and_then(|v| v.as_str())
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let files: Vec<Value> = r
            .get("files")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|f| {
                        let name = f.get("name")?.as_str()?;
                        let kind = f.get("kind").and_then(|v| v.as_str()).unwrap_or("");
                        let size = f.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
                        Some(json!({"name": name, "kind": kind, "size": size}))
                    })
                    .collect()
            })
            .unwrap_or_default();
        out.push(json!({
            "version": version,
            "published_at": r.get("published_at").cloned().unwrap_or(Value::Null),
            "notes": release_notes(Some(r)),
            "files": files,
        }));
    }
    out
}

fn release_versions(manifest: &Value) -> Vec<String> {
    manifest
        .get("releases")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|r| r.get("version").and_then(|v| v.as_str()).map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default()
}

/// Resolve the target release: explicit `--release`/`release` value (leading `v` stripped)
/// or the manifest `latest` version.
fn resolve_target<'a>(
    manifest: &'a Value,
    latest: &str,
    wanted: Option<&str>,
) -> Result<(String, &'a Value), String> {
    let target = match wanted
        .map(|s| s.trim().trim_start_matches(['v', 'V']).to_string())
        .filter(|s| !s.is_empty())
    {
        Some(v) => v,
        None => latest.to_string(),
    };
    let release = find_release(manifest, &target).ok_or_else(|| {
        let avail = release_versions(manifest);
        if avail.is_empty() {
            format!("release version {target} not found in manifest")
        } else {
            format!(
                "release version {target} not found (available: {})",
                avail.join(", ")
            )
        }
    })?;
    Ok((target, release))
}

fn direction(current: &str, target: &str) -> &'static str {
    match version_cmp(target, current) {
        x if x > 0 => "upgrade",
        x if x < 0 => "downgrade",
        _ => "same",
    }
}

fn run_update(args: &UpdateArgs, current: &str, base: &str) -> Result<Value, String> {
    let manifest = fetch_manifest(base)?;
    let latest = manifest
        .get("latest")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or("release manifest has no latest version")?;
    let update_available = version_cmp(&latest, current) > 0;
    let summaries = release_summaries(&manifest);
    let versions = release_versions(&manifest);
    let latest_release = find_release(&manifest, &latest);
    let latest_notes = release_notes(latest_release);

    if args.list {
        return Ok(json!({
            "ok": true,
            "action": "list",
            "current": current,
            "latest": latest,
            "update_available": update_available,
            "server": base,
            "versions": versions,
            "releases": summaries,
            "notes": latest_notes,
        }));
    }

    if args.check {
        let mut out = json!({
            "ok": true,
            "action": "check",
            "current": current,
            "latest": latest,
            "update_available": update_available,
            "server": base,
            "releases": versions.len(),
            "versions": versions,
            "release_list": summaries,
            "notes": latest_notes,
        });
        if let Some(wanted) = args.release.as_deref().filter(|s| !s.trim().is_empty()) {
            let (target, release) = resolve_target(&manifest, &latest, Some(wanted))?;
            out["target"] = json!(target);
            out["direction"] = json!(direction(current, &target));
            out["target_notes"] = json!(release_notes(Some(release)));
        }
        return Ok(out);
    }

    if !update_available && args.release.is_none() {
        return Ok(json!({
            "ok": true,
            "action": "check",
            "current": current,
            "latest": latest,
            "update_available": false,
            "server": base,
            "releases": versions.len(),
            "versions": versions,
            "release_list": summaries,
            "notes": latest_notes,
        }));
    }

    let (target, release) = resolve_target(&manifest, &latest, args.release.as_deref())?;
    let notes = release_notes(Some(release));
    let dir = direction(current, &target);
    let want_installer = args.installer || args.apply;
    let kind = if want_installer { "installer" } else { "portable-zip" };
    let artifact = pick_artifact(release, kind)?;
    let file_name = artifact
        .get("name")
        .and_then(|v| v.as_str())
        .ok_or("manifest file entry has no name")?
        .to_string();
    if file_name.contains('/') || file_name.contains('\\') || file_name.contains("..") {
        return Err(format!("unsafe release file name '{file_name}'"));
    }
    let raw_url = artifact
        .get("url")
        .and_then(|v| v.as_str())
        .ok_or("manifest file entry has no url")?;
    let url = resolve_url(base, raw_url)?;
    let expected_sha = artifact
        .get("sha256")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| is_sha256_hex(s))
        .ok_or("manifest file entry has no valid sha256")?;
    let expected_size = artifact.get("size").and_then(|v| v.as_u64());

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(10))
        .timeout_read(std::time::Duration::from_secs(180))
        .timeout_write(std::time::Duration::from_secs(15))
        .build();
    let resp = agent
        .get(&url)
        .call()
        .map_err(|e| format!("download failed from {url}: {e}"))?;
    let mut bytes: Vec<u8> = Vec::new();
    resp.into_reader()
        .read_to_end(&mut bytes)
        .map_err(|e| format!("download read failed from {url}: {e}"))?;
    if let Some(size) = expected_size {
        if bytes.len() as u64 != size {
            return Err(format!(
                "downloaded size mismatch for {file_name}: expected {size}, got {}",
                bytes.len()
            ));
        }
    }
    let actual_sha = seda_core::sha256_hex(&bytes);
    if actual_sha != expected_sha {
        return Err(format!(
            "SHA-256 mismatch for {file_name}: expected {expected_sha}, got {actual_sha}"
        ));
    }

    let out_dir = updates_dir(args.out.as_deref());
    let path = out_dir.join(&file_name);
    write_download(&path, &bytes)?;

    let mut result = json!({
        "ok": true,
        "action": if args.apply { "apply" } else { "download" },
        "current": current,
        "latest": latest,
        "target": target,
        "direction": dir,
        "update_available": update_available,
        "server": base,
        "kind": kind,
        "file": file_name,
        "path": path,
        "size": bytes.len(),
        "sha256": actual_sha,
        "sha256_verified": true,
        "notes": notes,
        "versions": versions,
        "release_list": summaries,
    });

    if want_installer {
        let applied = if args.apply {
            if !cfg!(windows) {
                return Err("--apply is only supported on Windows installers".into());
            }
            let status = Command::new(&path)
                .args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"])
                .status()
                .map_err(|e| format!("cannot start installer {}: {e}", path.display()))?;
            if !status.success() {
                return Err(format!(
                    "installer exited with {}",
                    status.code().unwrap_or(-1)
                ));
            }
            true
        } else {
            false
        };
        result["applied"] = json!(applied);
        if applied {
            result["action"] = json!("apply");
            result["note"] = json!("installer completed; restart sEDA to use the new version");
        } else if !cfg!(windows) {
            result["note"] = json!("downloaded installer; run it manually on Windows");
        }
        return Ok(result);
    }

    // Portable zip: verify archive structure and extract for immediate use.
    let dest = out_dir.join(format!("seda-{target}-win64"));
    let (files, extracted) = extract_portable_zip(&bytes, &dest)?;
    result["extracted_to"] = json!(extracted);
    result["files"] = json!(files);
    Ok(result)
}

/// Handle the editor Web API request (`POST /api/update`):
/// `{action:"check"}`, `{action:"list"}` or
/// `{action:"download", installer?:bool, release?:string, server?:string}`.
/// The returned value is always a JSON object (`ok:false` + `error` on failure).
pub fn handle_update_request(req: &Value) -> Value {
    let action = req
        .get("action")
        .and_then(|v| v.as_str())
        .unwrap_or("check")
        .trim()
        .to_ascii_lowercase();
    if action != "check" && action != "list" && action != "download" {
        return json!({
            "ok": false,
            "error": format!("unknown update action '{action}' (expected check, list or download)"),
        });
    }
    let server = req
        .get("server")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let release = req
        .get("release")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let installer = req
        .get("installer")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let current = env!("CARGO_PKG_VERSION").to_string();
    let base = update_base_url(server.as_deref());
    let args = UpdateArgs {
        check: action == "check",
        list: action == "list",
        release,
        server,
        installer,
        apply: false,
        out: None,
        current: None,
    };
    match run_update(&args, &current, &base) {
        Ok(v) => v,
        Err(e) => json!({
            "ok": false,
            "action": action,
            "current": current,
            "server": base,
            "error": e,
        }),
    }
}

pub fn cmd_update(args: &UpdateArgs) -> Result<i32, String> {
    let current = args
        .current
        .clone()
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string());
    let base = update_base_url(args.server.as_deref());
    match run_update(args, &current, &base) {
        Ok(v) => {
            print_json(&v)?;
            Ok(0)
        }
        Err(e) => {
            let action = if args.list {
                "list"
            } else if args.check {
                "check"
            } else {
                "update"
            };
            print_json(&json!({
                "ok": false,
                "action": action,
                "current": current,
                "server": base,
                "error": e,
            }))?;
            Ok(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_manifest() -> Value {
        json!({
            "schema": "seda-release/1",
            "name": "sEDA",
            "latest": "0.1.70",
            "releases": [{
                "version": "0.1.70",
                "published_at": "2026-12-30T00:00:00Z",
                "notes": ["update support"],
                "files": [
                    {"name": "seda-0.1.70-win64.zip", "kind": "portable-zip", "size": 10, "sha256": "a".repeat(64), "url": "/seda/download/seda-0.1.70-win64.zip"},
                    {"name": "seda-0.1.70-setup.exe", "kind": "installer", "size": 20, "sha256": "b".repeat(64), "url": "/seda/download/seda-0.1.70-setup.exe"}
                ]
            }]
        })
    }

    #[test]
    fn update_api_rejects_unknown_action() {
        let res = handle_update_request(&json!({"action": "install"}));
        assert_eq!(res["ok"], false);
        assert!(res["error"].as_str().unwrap().contains("unknown update action"));
    }

    #[test]
    fn release_target_resolution_and_direction() {
        let m = sample_manifest();
        let (t, _) = resolve_target(&m, "0.1.70", None).unwrap();
        assert_eq!(t, "0.1.70");
        let (t, _) = resolve_target(&m, "0.1.70", Some("v0.1.70")).unwrap();
        assert_eq!(t, "0.1.70");
        let err = resolve_target(&m, "0.1.70", Some("9.9.9")).unwrap_err();
        assert!(err.contains("not found"));
        assert_eq!(direction("0.1.70", "0.1.71"), "upgrade");
        assert_eq!(direction("0.1.70", "0.1.69"), "downgrade");
        assert_eq!(direction("0.1.70", "0.1.70"), "same");
        let s = release_summaries(&m);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0]["version"], "0.1.70");
        assert_eq!(s[0]["files"].as_array().unwrap().len(), 2);
        assert_eq!(release_versions(&m), vec!["0.1.70"]);
    }

    #[test]
    fn version_comparison_orders_numeric_parts() {
        assert!(version_cmp("0.1.70", "0.1.69") > 0);
        assert!(version_cmp("0.1.9", "0.1.10") < 0);
        assert_eq!(version_cmp("v0.1.70", "0.1.70"), 0);
        assert_eq!(version_cmp("1.0", "1.0.0"), 0);
    }

    #[test]
    fn manifest_release_and_artifact_selection() {
        let m = sample_manifest();
        let rel = find_release(&m, "0.1.70").expect("release");
        assert_eq!(
            pick_artifact(rel, "portable-zip").unwrap()["name"],
            "seda-0.1.70-win64.zip"
        );
        assert_eq!(
            pick_artifact(rel, "installer").unwrap()["name"],
            "seda-0.1.70-setup.exe"
        );
        assert!(pick_artifact(rel, "source-tar").is_err());
    }

    #[test]
    fn release_urls_resolve_against_server_origin() {
        assert_eq!(
            resolve_url("http://192.168.0.25:9000/seda", "/seda/download/a.zip").unwrap(),
            "http://192.168.0.25:9000/seda/download/a.zip"
        );
        assert_eq!(
            resolve_url("http://192.168.0.25:9000/seda", "https://example.com/a.exe").unwrap(),
            "https://example.com/a.exe"
        );
        assert_eq!(
            resolve_url("http://192.168.0.25:9000/seda", "files/a.exe").unwrap(),
            "http://192.168.0.25:9000/seda/files/a.exe"
        );
    }

    #[test]
    fn update_archive_paths_are_contained() {
        assert_eq!(safe_rel_path("seda.exe").unwrap(), PathBuf::from("seda.exe"));
        assert_eq!(
            safe_rel_path("docs/REFERENCE.md").unwrap(),
            PathBuf::from("docs").join("REFERENCE.md")
        );
        assert!(safe_rel_path("../evil.exe").is_err());
        assert!(safe_rel_path("/abs.exe").is_err());
        assert!(safe_rel_path("a\\b.exe").is_err());
    }

    #[test]
    fn portable_zip_extracts_without_top_folder() {
        let zip = seda_export::deflated_zip(&[
            ("seda-0.1.70-win64/seda.exe".into(), b"exe".to_vec()),
            ("seda-0.1.70-win64/docs/README.md".into(), b"doc".to_vec()),
        ])
        .unwrap();
        let dest = std::env::temp_dir().join(format!(
            "seda_update_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dest);
        let (files, out) = extract_portable_zip(&zip, &dest).unwrap();
        assert_eq!(files, 2);
        assert_eq!(std::fs::read(out.join("seda.exe")).unwrap(), b"exe");
        assert_eq!(std::fs::read(out.join("docs").join("README.md")).unwrap(), b"doc");
        let _ = std::fs::remove_dir_all(&dest);
    }
}
