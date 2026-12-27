//! Shared KiCad import orchestration used by CLI (`import-kicad`, `import-kicad-sch`)
//! and MCP (`seda_kicad_import`, `seda_kicad_import_sch`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::{json, Value};
use seda_schematic::{extract_netlist, run_erc};

use crate::project::{load_library, safe_stem, save_project, ProjectCtx};
use seda_cad::run_drc;
use seda_core::SchSymbol;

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

fn write_sch_library(dir: &Path, stem: &str, parts: &[seda_core::PartDef]) -> Result<std::path::PathBuf, String> {
    let lib_dir = dir.join("library");
    std::fs::create_dir_all(&lib_dir)
        .map_err(|e| format!("cannot create {}: {e}", lib_dir.display()))?;
    let lib_file = lib_dir.join(format!("kicad_imported_{stem}.json"));
    let parts_json = serde_json::to_string_pretty(&json!({ "parts": parts }))
        .map_err(|e| e.to_string())?;
    std::fs::write(&lib_file, format!("{parts_json}\n"))
        .map_err(|e| format!("cannot write {}: {e}", lib_file.display()))?;
    Ok(lib_file)
}

/// Import a KiCad `.kicad_pcb` (+ optional/sibling `.kicad_pro`) into a new project.
/// When `sch` is given, the flat KiCad schematic is imported too and merged into one
/// editable project: schematic symbols link board footprints by reference
/// (`part_id`/`footprint_id`/`value`), the schematic library overlay provides pin
/// definitions (placeholder footprints preserved by `board sync`), and pad nets resolve
/// from the schematic with the PCB pad nets as fallback.
pub fn import_pcb(
    pcb: &Path,
    dir: &Path,
    name: Option<String>,
    pro: Option<&Path>,
    sch: Option<&Path>,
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
    if let Some(sch_path) = sch {
        let target_sch = dir.join(format!("{stem}.kicad_sch"));
        if same_file(sch_path, &target_sch) {
            return Err(format!(
                "refusing to overwrite the source KiCad schematic {}; choose a different --dir or --name",
                sch_path.display()
            ));
        }
    }
    let pro_owned = pro
        .map(|p| p.to_path_buf())
        .or_else(|| seda_kicad::sibling_pro_path(pcb));
    let pcb_import = seda_kicad::import_kicad_pcb(pcb, pro_owned.as_deref(), &name)?;
    let pcb_report = pcb_import.report;
    let mut project = pcb_import.project;
    let mut sch_report: Option<Value> = None;
    let mut merged_summary: Option<Value> = None;

    if let Some(sch_path) = sch {
        let sch_import = seda_kicad::import_kicad_sch(sch_path, &name)?;
        write_sch_library(dir, &stem, &sch_import.parts)?;
        sch_report = Some(serde_json::to_value(&sch_import.report).map_err(|e| e.to_string())?);

        let mut merged = sch_import.project;
        merged.netclasses = project.netclasses.clone();
        merged.design_rules = project.design_rules.clone();
        merged.board = project.board;
        // Link board footprints to schematic symbols by reference.
        let syms: BTreeMap<String, &SchSymbol> = merged
            .schematic
            .symbols
            .iter()
            .filter(|s| !s.reference.starts_with('#'))
            .map(|s| (s.reference.clone(), s))
            .collect();
        let mut matched = 0usize;
        let mut board_only: Vec<String> = Vec::new();
        let mut cleared_nc_net_pads = 0usize;
        let mut matched_in_bom = 0usize;
        for fp in &mut merged.board.footprints {
            if let Some(sym) = syms.get(&fp.reference) {
                fp.part_id = sym.part_id.clone();
                fp.footprint_id = sym.footprint_id.clone();
                fp.value = sym.value.clone();
                fp.board_only = false;
                matched += 1;
                matched_in_bom += 1;
            } else {
                fp.board_only = true;
                board_only.push(fp.reference.clone());
            }
            // Schematic netlist is authoritative; clear KiCad single-pin NC placeholder nets.
            for pad in &mut fp.pads {
                if pad
                    .net
                    .as_ref()
                    .map(|n| n.starts_with("unconnected-("))
                    .unwrap_or(false)
                {
                    pad.net = None;
                    cleared_nc_net_pads += 1;
                }
            }
        }
        let board_refs: BTreeSet<&str> =
            merged.board.footprints.iter().map(|f| f.reference.as_str()).collect();
        let symbols_without_board: Vec<String> = syms
            .keys()
            .filter(|r| !board_refs.contains(r.as_str()))
            .cloned()
            .collect();
        merged.notes.push(format!(
            "Merged KiCad PCB + schematic import: {matched} footprint(s) linked to schematic symbols, {} board-only footprint(s).",
            board_only.len()
        ));
        project = merged;
        merged_summary = Some(json!({
            "matched_symbols": matched,
            "matched_in_bom": matched_in_bom,
            "board_only": board_only,
            "symbols_without_board": symbols_without_board,
            "cleared_unconnected_net_pads": cleared_nc_net_pads,
            "footprints": project.board.footprints.len(),
            "schematic_symbols": project.schematic.symbols.len(),
        }));
    }

    std::fs::create_dir_all(dir.join(".seda").join("skills"))
        .map_err(|e| format!("cannot create .seda/skills: {e}"))?;
    let native_path = dir.join(format!("{stem}.seda.json"));
    let mut ctx = ProjectCtx {
        dir: dir.to_path_buf(),
        native_path,
        project,
    };
    let save = save_project(&mut ctx)?;
    let mut report = serde_json::to_value(&pcb_report).map_err(|e| e.to_string())?;
    if let Some(obj) = report.as_object_mut() {
        obj.insert("ok".into(), json!(true));
        obj.insert("dir".into(), json!(ctx.dir));
        obj.insert("name".into(), json!(ctx.project.name));
        obj.insert("native_file".into(), json!(ctx.native_path));
        obj.insert("save".into(), json!(save));
        if let Some(sr) = sch_report {
            obj.insert("schematic".into(), sr);
        }
        if let Some(ms) = merged_summary {
            let library = load_library(&ctx)?;
            let netlist = extract_netlist(&ctx.project, &library);
            let erc = run_erc(&ctx.project, &library);
            let drc = run_drc(&ctx.project, &library);
            let mut ms_obj = ms;
            if let Some(m) = ms_obj.as_object_mut() {
                m.insert("nets".into(), json!(netlist.nets.len()));
                m.insert("netlist_warnings".into(), json!(netlist.warnings.len()));
                m.insert("erc".into(), json!({"ok": erc.ok, "errors": erc.errors, "warnings": erc.warnings}));
                m.insert("drc".into(), json!({"ok": drc.ok, "errors": drc.errors, "warnings": drc.warnings}));
            }
            obj.insert("merged".into(), ms_obj);
        }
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
    let lib_file = write_sch_library(dir, &stem, &import.parts)?;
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
