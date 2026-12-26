//! Native project file handling and combined save (native + KiCad mirrors + reports).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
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

/// Save the project: native `.seda.json`, KiCad-compatible `.kicad_pcb`,
/// `.kicad_sch`, `.kicad_pro`, plus derived `out/netlist.json`, `out/erc.json`,
/// `out/bom.csv`.
pub fn save_project(ctx: &mut ProjectCtx) -> Result<SaveReport, String> {
    let library = load_library(ctx)?;
    let stem = safe_stem(&ctx.project.name);
    ctx.project.updated_unix = now_unix();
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
