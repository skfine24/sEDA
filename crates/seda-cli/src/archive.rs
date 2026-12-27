//! Portable project archive export/import (stored ZIP, no external tools).
//!
//! Exports the editable project sources (native `.seda.json`, KiCad mirrors, `.seda/skills`,
//! project `library/`, other project files) plus an `archive.json` manifest with SHA-256
//! hashes. Excludes `out/`, `target/`, `.git/`, `.seda/history/` and `.seda/ai.json` (API keys
//! must never be archived).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use seda_core::{now_unix, sha256_hex};

use crate::project::{load_project, safe_stem, save_project};

pub const ARCHIVE_SCHEMA: &str = "seda-archive/1";

fn excluded_rel(rel: &str) -> bool {
    let r = rel.replace('\\', "/");
    r == ".seda/ai.json"
        || r.starts_with(".seda/history/")
        || r.starts_with("out/")
        || r.starts_with("target/")
        || r.starts_with(".git/")
        || r.ends_with(".seda.zip")
}

fn collect_dir(root: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) -> Result<(), String> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .map_err(|e| format!("cannot read {}: {e}", dir.display()))?
        .flatten()
        .collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        let ft = entry
            .file_type()
            .map_err(|e| format!("cannot stat {}: {e}", path.display()))?;
        if ft.is_symlink() {
            continue; // never follow links outside the project
        }
        let rel = path
            .strip_prefix(root)
            .map_err(|e| e.to_string())?
            .to_string_lossy()
            .replace('\\', "/");
        if excluded_rel(&rel) {
            continue;
        }
        if ft.is_dir() {
            collect_dir(root, &path, out)?;
        } else if ft.is_file() {
            let bytes = std::fs::read(&path)
                .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
            out.push((rel, bytes));
        }
    }
    Ok(())
}

/// Build a portable project archive. Returns `{ok, out, name, revision, files, bytes}`.
pub fn export_archive(project_path: &Path, out: &Path) -> Result<Value, String> {
    let ctx = load_project(project_path)?;
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    collect_dir(&ctx.dir, &ctx.dir, &mut files)?;
    files.sort_by(|a, b| a.0.cmp(&b.0));
    if !files
        .iter()
        .any(|(rel, _)| !rel.contains('/') && rel.ends_with(".seda.json"))
    {
        return Err("project has no root *.seda.json file to archive".into());
    }
    let meta: Vec<Value> = files
        .iter()
        .map(|(rel, bytes)| {
            json!({
                "path": rel,
                "bytes": bytes.len(),
                "sha256": sha256_hex(bytes),
            })
        })
        .collect();
    let manifest = json!({
        "schema": ARCHIVE_SCHEMA,
        "tool_version": env!("CARGO_PKG_VERSION"),
        "created_unix": now_unix(),
        "project": ctx.project.name,
        "revision": ctx.project.revision,
        "files": meta,
    });
    let mut manifest_text = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
    manifest_text.push('\n');
    let file_count = files.len();
    let mut zip_entries = files;
    zip_entries.push(("archive.json".to_string(), manifest_text.into_bytes()));
    let zip = seda_export::deflated_zip(&zip_entries)?;
    if let Some(parent) = out.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
    }
    std::fs::write(out, &zip).map_err(|e| format!("cannot write {}: {e}", out.display()))?;
    Ok(json!({
        "ok": true,
        "out": out,
        "name": ctx.project.name,
        "revision": ctx.project.revision,
        "files": file_count,
        "bytes": zip.len(),
    }))
}

fn safe_relative(rel: &str) -> Result<PathBuf, String> {
    if rel.is_empty()
        || rel.starts_with('/')
        || rel.ends_with('/')
        || rel.contains('\\')
        || rel.contains(':')
    {
        return Err(format!("unsafe archive path '{rel}'"));
    }
    let mut out = PathBuf::new();
    for comp in rel.split('/') {
        if comp.is_empty() || comp == "." || comp == ".." {
            return Err(format!("unsafe archive path '{rel}'"));
        }
        out.push(comp);
    }
    Ok(out)
}

/// Import a project archive into a new (or empty) directory, verify manifest hashes, regenerate
/// KiCad mirrors/outputs and return `{ok, dir, name, revision, native, files, manifest, save}`.
pub fn import_archive(file: &Path, dest: &Path) -> Result<Value, String> {
    let bytes = std::fs::read(file).map_err(|e| format!("cannot read {}: {e}", file.display()))?;
    let entries = seda_export::read_zip(&bytes)?;
    let mut manifest: Option<Value> = None;
    let mut writes: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for (name, data) in entries {
        if name == "archive.json" {
            let m: Value = serde_json::from_slice(&data)
                .map_err(|e| format!("invalid archive.json: {e}"))?;
            manifest = Some(m);
            continue;
        }
        let rel = safe_relative(&name)?;
        let key = rel.to_string_lossy().replace('\\', "/");
        if !seen.insert(key) {
            return Err(format!("duplicate archive entry '{name}'"));
        }
        writes.push((rel, data));
    }
    if let Some(m) = &manifest {
        if m.get("schema").and_then(|v| v.as_str()) != Some(ARCHIVE_SCHEMA) {
            return Err(format!(
                "unsupported archive schema (expected {ARCHIVE_SCHEMA})"
            ));
        }
        if let Some(files) = m.get("files").and_then(|v| v.as_array()) {
            for f in files {
                let path = f
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or("manifest file entry missing path")?;
                let rel = safe_relative(path)?;
                let data = writes
                    .iter()
                    .find(|(r, _)| r == &rel)
                    .map(|(_, d)| d)
                    .ok_or_else(|| format!("manifest lists missing file '{path}'"))?;
                if let Some(sha) = f.get("sha256").and_then(|v| v.as_str()) {
                    if sha.len() == 64 && sha256_hex(data) != sha {
                        return Err(format!("archive checksum mismatch for '{path}'"));
                    }
                }
            }
        }
    }
    let has_native = writes.iter().any(|(rel, _)| {
        rel.parent().map(|p| p.as_os_str().is_empty()).unwrap_or(true)
            && rel
                .file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.ends_with(".seda.json"))
                .unwrap_or(false)
    });
    if !has_native {
        return Err("archive has no root *.seda.json project file".into());
    }
    if dest.exists() {
        if !dest.is_dir() {
            return Err(format!("{} exists and is not a directory", dest.display()));
        }
        let mut rd = std::fs::read_dir(dest)
            .map_err(|e| format!("cannot read {}: {e}", dest.display()))?;
        if rd.next().is_some() {
            return Err(format!(
                "target directory {} is not empty (import requires a new or empty directory)",
                dest.display()
            ));
        }
    } else {
        std::fs::create_dir_all(dest)
            .map_err(|e| format!("cannot create {}: {e}", dest.display()))?;
    }
    let file_count = writes.len();
    let had_manifest = manifest.is_some();
    for (rel, data) in &writes {
        let path = dest.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
        std::fs::write(&path, data).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    }
    let mut ctx = load_project(dest)?;
    let save = save_project(&mut ctx)?;
    Ok(json!({
        "ok": true,
        "dir": ctx.dir,
        "name": ctx.project.name,
        "revision": ctx.project.revision,
        "native": ctx.native_path,
        "files": file_count,
        "manifest": had_manifest,
        "save": save,
    }))
}

/// Default archive path for a project: `<project>/out/<stem>.seda.zip`.
pub fn default_archive_path(project_path: &Path) -> Result<PathBuf, String> {
    let ctx = load_project(project_path)?;
    Ok(ctx
        .dir
        .join("out")
        .join(format!("{}.seda.zip", safe_stem(&ctx.project.name))))
}
