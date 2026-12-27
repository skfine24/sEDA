//! Shared KiCad import orchestration used by CLI (`import-kicad`, `import-kicad-sch`)
//! and MCP (`seda_kicad_import`, `seda_kicad_import_sch`).

use std::path::Path;

use serde_json::{json, Value};
use seda_schematic::{extract_netlist, run_erc};

use crate::project::{load_library, safe_stem, save_project, ProjectCtx};

fn has_existing_project(dir: &Path) -> bool {
    std::fs::read_dir(dir)
        .map(|entries| {
            entries.flatten().any(|e| {
                e.path()
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.ends_with(".seda.json"))
                    .unwrap_or(false)
            })
        })
        .unwrap_or(false)
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

/// Import a KiCad `.kicad_pcb` (+ optional/sibling `.kicad_pro`) into a new board-only project.
pub fn import_pcb(
    pcb: &Path,
    dir: &Path,
    name: Option<String>,
    pro: Option<&Path>,
    force: bool,
) -> Result<Value, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    if !force && has_existing_project(dir) {
        return Err(format!(
            "sEDA project already exists in {} (use --force to replace it)",
            dir.display()
        ));
    }
    let name = name.unwrap_or_else(|| {
        pcb.file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("project")
            .to_string()
    });
    let stem = safe_stem(&name);
    let target_pcb = dir.join(format!("{stem}.kicad_pcb"));
    if same_file(pcb, &target_pcb) {
        return Err(format!(
            "refusing to overwrite the source KiCad board {}; choose a different --dir or --name",
            pcb.display()
        ));
    }
    let pro_owned = pro
        .map(|p| p.to_path_buf())
        .or_else(|| seda_kicad::sibling_pro_path(pcb));
    let import = seda_kicad::import_kicad_pcb(pcb, pro_owned.as_deref(), &name)?;
    std::fs::create_dir_all(dir.join(".seda").join("skills"))
        .map_err(|e| format!("cannot create .seda/skills: {e}"))?;
    let native_path = dir.join(format!("{stem}.seda.json"));
    let mut ctx = ProjectCtx {
        dir: dir.to_path_buf(),
        native_path,
        project: import.project,
    };
    let save = save_project(&mut ctx)?;
    let mut report = serde_json::to_value(&import.report).map_err(|e| e.to_string())?;
    if let Some(obj) = report.as_object_mut() {
        obj.insert("ok".into(), json!(true));
        obj.insert("dir".into(), json!(ctx.dir));
        obj.insert("name".into(), json!(ctx.project.name));
        obj.insert("native_file".into(), json!(ctx.native_path));
        obj.insert("save".into(), json!(save));
    }
    Ok(report)
}

/// Import a flat KiCad `.kicad_sch` into a new schematic-only project with library overlay.
pub fn import_sch(
    sch: &Path,
    dir: &Path,
    name: Option<String>,
    force: bool,
) -> Result<Value, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    if !force && has_existing_project(dir) {
        return Err(format!(
            "sEDA project already exists in {} (use --force to replace it)",
            dir.display()
        ));
    }
    let name = name.unwrap_or_else(|| {
        sch.file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("project")
            .to_string()
    });
    let stem = safe_stem(&name);
    let target_sch = dir.join(format!("{stem}.kicad_sch"));
    if same_file(sch, &target_sch) {
        return Err(format!(
            "refusing to overwrite the source KiCad schematic {}; choose a different --dir or --name",
            sch.display()
        ));
    }
    let import = seda_kicad::import_kicad_sch(sch, &name)?;
    std::fs::create_dir_all(dir.join(".seda").join("skills"))
        .map_err(|e| format!("cannot create .seda/skills: {e}"))?;
    let lib_dir = dir.join("library");
    std::fs::create_dir_all(&lib_dir)
        .map_err(|e| format!("cannot create {}: {e}", lib_dir.display()))?;
    let lib_file = lib_dir.join(format!("kicad_imported_{stem}.json"));
    let parts_json = serde_json::to_string_pretty(&json!({
        "parts": import.parts,
    }))
    .map_err(|e| e.to_string())?;
    std::fs::write(&lib_file, format!("{parts_json}\n"))
        .map_err(|e| format!("cannot write {}: {e}", lib_file.display()))?;
    let native_path = dir.join(format!("{stem}.seda.json"));
    let mut ctx = ProjectCtx {
        dir: dir.to_path_buf(),
        native_path,
        project: import.project,
    };
    let save = save_project(&mut ctx)?;
    let library = load_library(&ctx)?;
    let netlist = extract_netlist(&ctx.project, &library);
    let erc = run_erc(&ctx.project, &library);
    let mut report = serde_json::to_value(&import.report).map_err(|e| e.to_string())?;
    if let Some(obj) = report.as_object_mut() {
        obj.insert("ok".into(), json!(true));
        obj.insert("dir".into(), json!(ctx.dir));
        obj.insert("name".into(), json!(ctx.project.name));
        obj.insert("imported_parts".into(), json!(import.parts.len()));
        obj.insert("library_file".into(), json!(lib_file));
        obj.insert("native_file".into(), json!(ctx.native_path));
        obj.insert("nets".into(), json!(netlist.nets.len()));
        obj.insert("erc".into(), json!({"ok": erc.ok, "errors": erc.errors, "warnings": erc.warnings}));
        obj.insert("save".into(), json!(save));
    }
    Ok(report)
}
