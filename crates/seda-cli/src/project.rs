//! Native project file handling and combined save (native + KiCad mirrors + reports).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use seda_bom::{bom_to_csv, build_bom, BomOptions};
use seda_core::{
    now_unix, read_text_bom, sha256_hex, write_json_atomic, write_text_atomic, Project,
    SCHEMA_VERSION,
};
use seda_export::{bom_to_xlsx, placement_pdf, pos_to_csv, schematic_pdf};
use seda_kicad::export_kicad;
use seda_library::Library;
use seda_schematic::{extract_netlist, run_erc};

pub struct ProjectCtx {
    pub dir: PathBuf,
    pub native_path: PathBuf,
    pub project: Project,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SaveReport {
    pub ok: bool,
    pub name: String,
    pub revision: String,
    pub files: Vec<String>,
    #[serde(default)]
    pub warnings: Vec<String>,
    #[serde(default)]
    pub erc_errors: usize,
    #[serde(default)]
    pub erc_warnings: usize,
    #[serde(default)]
    pub bom_errors: usize,
    #[serde(default)]
    pub bom_warnings: usize,
    #[serde(default)]
    pub nets: usize,
}

pub fn safe_stem(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let s = s.trim().trim_matches('.').to_string();
    if s.is_empty() {
        "project".into()
    } else {
        s
    }
}

/// Resolve a project reference (directory or `.seda.json` file) to `(dir, native_path)`.
pub fn resolve_native(path: &Path) -> Result<(PathBuf, PathBuf), String> {
    let path = if path.as_os_str().is_empty() { Path::new(".") } else { path };
    if path.is_file() {
        let dir = path.parent().unwrap_or_else(|| Path::new(".")).to_path_buf();
        return Ok((dir, path.to_path_buf()));
    }
    if !path.is_dir() {
        return Err(format!("project path not found: {}", path.display()));
    }
    let mut candidates: Vec<PathBuf> = std::fs::read_dir(path)
        .map_err(|e| format!("cannot read project dir {}: {e}", path.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.ends_with(".seda.json"))
                    .unwrap_or(false)
        })
        .collect();
    candidates.sort();
    match candidates.into_iter().next() {
        Some(p) => Ok((path.to_path_buf(), p)),
        None => Err(format!(
            "no *.seda.json project file in {} (run `seda new` first)",
            path.display()
        )),
    }
}

pub fn load_project(path: &Path) -> Result<ProjectCtx, String> {
    let (dir, native_path) = resolve_native(path)?;
    let text = read_text_bom(&native_path)?;
    let project: Project = serde_json::from_str(&text)
        .map_err(|e| format!("invalid project file {}: {e}", native_path.display()))?;
    if project.schema != SCHEMA_VERSION {
        return Err(format!(
            "unsupported project schema '{}' in {} (expected {})",
            project.schema,
            native_path.display(),
            SCHEMA_VERSION
        ));
    }
    Ok(ProjectCtx {
        dir,
        native_path,
        project,
    })
}

pub fn load_library(ctx: &ProjectCtx) -> Result<Library, String> {
    Library::load_for_project(&ctx.dir, &ctx.project)
}

const HISTORY_LIMIT: usize = 20;

fn history_dir(project_dir: &Path, kind: &str) -> PathBuf {
    project_dir.join(".seda").join("history").join(kind)
}

fn list_snapshots(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.is_file()
                        && p.file_name()
                            .and_then(|n| n.to_str())
                            .map(|n| n.ends_with(".json"))
                            .unwrap_or(false)
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

fn push_snapshot(dir: &Path, text: &str) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let mut stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let mut path = dir.join(format!("{stamp:020}.json"));
    while path.exists() {
        stamp += 1;
        path = dir.join(format!("{stamp:020}.json"));
    }
    write_text_atomic(&path, text)?;
    let snaps = list_snapshots(dir);
    if snaps.len() > HISTORY_LIMIT {
        for old in &snaps[..snaps.len() - HISTORY_LIMIT] {
            let _ = std::fs::remove_file(old);
        }
    }
    Ok(())
}

fn clear_snapshots(dir: &Path) {
    for p in list_snapshots(dir) {
        let _ = std::fs::remove_file(p);
    }
}

fn record_history(project_dir: &Path, old_native: &str) -> Result<(), String> {
    push_snapshot(&history_dir(project_dir, "undo"), old_native)?;
    // A new content-changing save starts a new redo branch.
    clear_snapshots(&history_dir(project_dir, "redo"));
    Ok(())
}

/// Number of available undo and redo snapshots for a project directory.
pub fn history_counts(project_dir: &Path) -> (usize, usize) {
    (
        list_snapshots(&history_dir(project_dir, "undo")).len(),
        list_snapshots(&history_dir(project_dir, "redo")).len(),
    )
}

fn restore_snapshot(
    ctx: &ProjectCtx,
    from_dir: &Path,
    to_dir: &Path,
    action: &str,
) -> Result<Value, String> {
    let snaps = list_snapshots(from_dir);
    let Some(snap) = snaps.last().cloned() else {
        return Err(format!("nothing to {action} (history is empty)"));
    };
    let current = read_text_bom(&ctx.native_path)?;
    let target = read_text_bom(&snap)?;
    push_snapshot(to_dir, &current)?;
    std::fs::remove_file(&snap).map_err(|e| format!("cannot remove {}: {e}", snap.display()))?;
    write_text_atomic(&ctx.native_path, &target)?;
    let mut restored = load_project(&ctx.native_path)?;
    let save = save_project_no_history(&mut restored)?;
    let (undo, redo) = history_counts(&ctx.dir);
    Ok(json!({
        "ok": true,
        "action": action,
        "save": save,
        "history": {"undo": undo, "redo": redo},
    }))
}

/// Undo the latest content-changing save: restore the snapshot, regenerate outputs/mirrors
/// without recording a new history entry, and push the current state onto the redo stack.
pub fn undo_project(ctx: &ProjectCtx) -> Result<Value, String> {
    restore_snapshot(
        ctx,
        &history_dir(&ctx.dir, "undo"),
        &history_dir(&ctx.dir, "redo"),
        "undo",
    )
}

/// Redo the most recently undone change.
pub fn redo_project(ctx: &ProjectCtx) -> Result<Value, String> {
    restore_snapshot(
        ctx,
        &history_dir(&ctx.dir, "redo"),
        &history_dir(&ctx.dir, "undo"),
        "redo",
    )
}

/// Save the project: native `.seda.json`, KiCad-compatible `.kicad_pcb`,
/// `.kicad_sch`, `.kicad_pro`, plus derived `out/netlist.json`, `out/erc.json`,
/// `out/bom.csv`.
pub fn save_project(ctx: &mut ProjectCtx) -> Result<SaveReport, String> {
    save_project_inner(ctx, true)
}

/// Save without recording undo history (used when restoring an undo/redo snapshot).
pub fn save_project_no_history(ctx: &mut ProjectCtx) -> Result<SaveReport, String> {
    save_project_inner(ctx, false)
}

fn save_project_inner(ctx: &mut ProjectCtx, record_undo: bool) -> Result<SaveReport, String> {
    let library = load_library(ctx)?;
    // Preserve the existing native file stem (e.g. a renamed/imported project file).
    // Deriving it from project.name would create a second `<name>.seda.json` beside it.
    let stem = ctx
        .native_path
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_suffix(".seda.json"))
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| safe_stem(&ctx.project.name));
    ctx.project.updated_unix = now_unix();
    let previous_revision = ctx.project.revision.clone();
    // Revision hash over content excluding revision/timestamp.
    let mut content = ctx.project.clone();
    content.revision.clear();
    content.updated_unix = 0;
    content.created_unix = 0;
    let canonical = serde_json::to_vec(&content).map_err(|e| e.to_string())?;
    let rev = sha256_hex(&canonical);
    ctx.project.revision = rev[..16].to_string();
    let native_path = ctx.dir.join(format!("{stem}.seda.json"));
    ctx.native_path = native_path.clone();
    if record_undo && previous_revision != ctx.project.revision && native_path.is_file() {
        if let Ok(old_text) = read_text_bom(&native_path) {
            record_history(&ctx.dir, &old_text)?;
        }
    }
    write_json_atomic(&native_path, &ctx.project)?;

    let mut report = SaveReport {
        ok: true,
        name: ctx.project.name.clone(),
        revision: ctx.project.revision.clone(),
        files: vec![native_path.to_string_lossy().to_string()],
        warnings: Vec::new(),
        erc_errors: 0,
        erc_warnings: 0,
        bom_errors: 0,
        bom_warnings: 0,
        nets: 0,
    };

    // KiCad-compatible mirrors
    let kicad = export_kicad(&ctx.project, &library, &ctx.dir, &stem, true)?;
    report.files.extend(kicad.files);
    report.warnings.extend(kicad.warnings);

    // Derived artifacts under out/
    let out_dir = ctx.dir.join("out");
    std::fs::create_dir_all(&out_dir)
        .map_err(|e| format!("cannot create {}: {e}", out_dir.display()))?;
    let netlist = extract_netlist(&ctx.project, &library);
    report.nets = netlist.nets.len();
    let netlist_path = out_dir.join("netlist.json");
    write_json_atomic(&netlist_path, &netlist)?;
    report.files.push(netlist_path.to_string_lossy().to_string());

    let erc = run_erc(&ctx.project, &library);
    report.erc_errors = erc.errors;
    report.erc_warnings = erc.warnings;
    let erc_path = out_dir.join("erc.json");
    write_json_atomic(&erc_path, &erc)?;
    report.files.push(erc_path.to_string_lossy().to_string());

    let bom = build_bom(&ctx.project, &library, &BomOptions::default());
    report.bom_errors = bom.errors;
    report.bom_warnings = bom.warnings;
    let bom_path = out_dir.join("bom.csv");
    write_text_atomic(&bom_path, &bom_to_csv(&bom))?;
    report.files.push(bom_path.to_string_lossy().to_string());

    // Additional human/manufacturing deliverables: A4 landscape PDFs + Excel BOM.
    let sch_pdf_path = out_dir.join("schematic.pdf");
    let sch_pdf = schematic_pdf(&ctx.project, &library)?;
    std::fs::write(&sch_pdf_path, &sch_pdf)
        .map_err(|e| format!("cannot write {}: {e}", sch_pdf_path.display()))?;
    report.files.push(sch_pdf_path.to_string_lossy().to_string());

    let place_pdf_path = out_dir.join("placement.pdf");
    let place_pdf = placement_pdf(&ctx.project, &library)?;
    std::fs::write(&place_pdf_path, &place_pdf)
        .map_err(|e| format!("cannot write {}: {e}", place_pdf_path.display()))?;
    report.files.push(place_pdf_path.to_string_lossy().to_string());

    let xlsx_path = out_dir.join("bom.xlsx");
    let xlsx = bom_to_xlsx(&bom)?;
    std::fs::write(&xlsx_path, &xlsx)
        .map_err(|e| format!("cannot write {}: {e}", xlsx_path.display()))?;
    report.files.push(xlsx_path.to_string_lossy().to_string());

    // Pick-and-place / CPL CSV (detailed columns; excluded board-only holes).
    let cpl_path = out_dir.join("cpl.csv");
    let cpl = pos_to_csv(&ctx.project, &library, false, false);
    std::fs::write(&cpl_path, &cpl)
        .map_err(|e| format!("cannot write {}: {e}", cpl_path.display()))?;
    report.files.push(cpl_path.to_string_lossy().to_string());

    // dedupe file list preserving order
    let mut seen = std::collections::BTreeSet::new();
    report.files.retain(|f| seen.insert(f.clone()));
    Ok(report)
}

pub fn save_if_enabled(ctx: &mut ProjectCtx, no_save: bool) -> Result<Option<SaveReport>, String> {
    if no_save {
        Ok(None)
    } else {
        Ok(Some(save_project(ctx)?))
    }
}
