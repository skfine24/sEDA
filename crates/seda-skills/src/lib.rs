//! Declarative design skill packs (`seda-skill/1`): library, project enablement,
//! checks and PCB/routing constraint export.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use seda_core::{
    read_text_bom, sha256_hex, write_json_atomic, AppliedSkill, Project, SKILL_INDEX_SCHEMA,
    SKILL_SCHEMA,
};
use seda_library::Library;
use seda_schematic::extract_netlist;

pub const BUILTIN_SKILL_FILES: &[(&str, &str)] = &[
    ("blinky_basics.json", include_str!("../../../skills/blinky_basics.json")),
    ("usb_c_5v_sink.json", include_str!("../../../skills/usb_c_5v_sink.json")),
    ("rf_short.json", include_str!("../../../skills/rf_short.json")),
    ("drone_fc.json", include_str!("../../../skills/drone_fc.json")),
];

fn skill_schema() -> String {
    SKILL_SCHEMA.to_string()
}
fn index_schema() -> String {
    SKILL_INDEX_SCHEMA.to_string()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SkillAppliesTo {
    #[serde(default)]
    pub layers: Option<usize>,
    #[serde(default)]
    pub layers_in: Vec<usize>,
  }

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PartRule {
    #[serde(default)]
    pub part_id: Option<String>,
    #[serde(default)]
    pub mpn: Option<String>,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub min_qty: Option<usize>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SkillParts {
    #[serde(default)]
    pub required: Vec<PartRule>,
    #[serde(default)]
    pub preferred: Vec<PartRule>,
    #[serde(default)]
    pub forbidden: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SkillCheck {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub part_id: Option<String>,
    #[serde(default)]
    pub net: Option<String>,
    #[serde(default)]
    pub value: Option<usize>,
    #[serde(default)]
    pub message: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SkillPcb {
    #[serde(default)]
    pub fixed: Vec<String>,
    #[serde(default)]
    pub net_weights: BTreeMap<String, f64>,
    #[serde(default)]
    pub via_cost: Option<f64>,
    #[serde(default)]
    pub grid_mm: Option<f64>,
    #[serde(default)]
    pub route_passes: Option<usize>,
    #[serde(default)]
    pub plane_layers: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SkillBom {
    #[serde(default)]
    pub require_verified: bool,
    #[serde(default)]
    pub preferred_mpns: Vec<String>,
    #[serde(default)]
    pub forbidden_mpns: Vec<String>,
    #[serde(default)]
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillPack {
    #[serde(default = "skill_schema")]
    pub schema: String,
    pub id: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub applies_to: SkillAppliesTo,
    #[serde(default)]
    pub parts: SkillParts,
    #[serde(default)]
    pub checks: Vec<SkillCheck>,
    #[serde(default)]
    pub pcb: SkillPcb,
    #[serde(default)]
    pub bom: SkillBom,
    #[serde(default)]
    pub notes: Vec<String>,
    #[serde(default)]
    pub checklist: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillIndexEntry {
    pub id: String,
    #[serde(default)]
    pub version: String,
    pub file: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub sha256: String,
}
fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillIndex {
    #[serde(default = "index_schema")]
    pub schema: String,
    #[serde(default)]
    pub skills: Vec<SkillIndexEntry>,
}

impl Default for SkillIndex {
    fn default() -> Self {
        Self {
            schema: index_schema(),
            skills: Vec::new(),
        }
    }
}

pub fn builtin_skills() -> Vec<SkillPack> {
    let mut out = Vec::new();
    for (name, text) in BUILTIN_SKILL_FILES {
        match serde_json::from_str::<SkillPack>(text) {
            Ok(s) => out.push(s),
            Err(e) => eprintln!("warning: built-in skill {name} invalid: {e}"),
        }
    }
    out
}

pub fn validate_skill(skill: &SkillPack) -> Vec<String> {
    let mut errs = Vec::new();
    if skill.schema != SKILL_SCHEMA {
        errs.push(format!(
            "skill '{}' schema '{}' (expected {})",
            skill.id, skill.schema, SKILL_SCHEMA
        ));
    }
    if skill.id.trim().is_empty() {
        errs.push("skill id is empty".into());
    }
    if skill.version.trim().is_empty() {
        errs.push(format!("skill '{}' has no version", skill.id));
    }
    for c in &skill.checks {
        match c.kind.as_str() {
            "min_part_count" => {
                if c.part_id.is_none() || c.value.is_none() {
                    errs.push(format!("skill '{}': min_part_count needs part_id and value", skill.id));
                }
            }
            "required_net" => {
                if c.net.is_none() {
                    errs.push(format!("skill '{}': required_net needs net", skill.id));
                }
            }
            other => errs.push(format!("skill '{}': unknown check type '{}'", skill.id, other)),
        }
    }
    errs
}

pub fn index_path(project_dir: &Path) -> std::path::PathBuf {
    project_dir.join(".seda").join("skills").join("index.json")
}

pub fn skills_dir(project_dir: &Path) -> std::path::PathBuf {
    project_dir.join(".seda").join("skills")
}

pub fn load_index(project_dir: &Path) -> Result<SkillIndex, String> {
    let p = index_path(project_dir);
    if !p.is_file() {
        return Ok(SkillIndex::default());
    }
    let text = read_text_bom(&p)?;
    let idx: SkillIndex = serde_json::from_str(&text)
        .map_err(|e| format!("invalid skill index {}: {e}", p.display()))?;
    if idx.schema != SKILL_INDEX_SCHEMA {
        return Err(format!(
            "unsupported skill index schema '{}' in {}",
            idx.schema,
            p.display()
        ));
    }
    Ok(idx)
}

pub fn save_index(project_dir: &Path, index: &SkillIndex) -> Result<(), String> {
    write_json_atomic(&index_path(project_dir), index)
}

pub fn load_skill_file(project_dir: &Path, file: &str) -> Result<SkillPack, String> {
    let p = if Path::new(file).is_absolute() {
        std::path::PathBuf::from(file)
    } else {
        skills_dir(project_dir).join(file)
    };
    let text = read_text_bom(&p)?;
    let skill: SkillPack = serde_json::from_str(&text)
        .map_err(|e| format!("invalid skill file {}: {e}", p.display()))?;
    let errs = validate_skill(&skill);
    if !errs.is_empty() {
        return Err(format!("invalid skill {}: {}", p.display(), errs.join("; ")));
    }
    Ok(skill)
}

pub fn load_enabled_skills(
    project_dir: &Path,
    project: &Project,
) -> Result<(Vec<SkillPack>, Vec<String>), String> {
    let idx = load_index(project_dir)?;
    let mut skills = Vec::new();
    let mut warnings = Vec::new();
    let layers = project.board.copper_count();
    for e in &idx.skills {
        if !e.enabled {
            continue;
        }
        let p = skills_dir(project_dir).join(&e.file);
        let text = match read_text_bom(&p) {
            Ok(t) => t,
            Err(err) => {
                warnings.push(format!("skill '{}' not loaded: {err}", e.id));
                continue;
            }
        };
        let actual_hash = sha256_hex(text.as_bytes());
        if !e.sha256.is_empty() && e.sha256 != actual_hash {
            warnings.push(format!(
                "skill '{}' file hash changed since apply (recorded {}..., actual {}...)",
                e.id,
                &e.sha256[..e.sha256.len().min(12)],
                &actual_hash[..actual_hash.len().min(12)]
            ));
        }
        let skill: SkillPack = match serde_json::from_str(&text) {
            Ok(s) => s,
            Err(err) => {
                warnings.push(format!("skill '{}' invalid JSON: {err}", e.id));
                continue;
            }
        };
        let errs = validate_skill(&skill);
        if !errs.is_empty() {
            warnings.push(format!("skill '{}' invalid: {}", e.id, errs.join("; ")));
            continue;
        }
        if let Some(need) = skill.applies_to.layers {
            if need != layers {
                warnings.push(format!(
                    "skill '{}' skipped: applies to {need} layers, board has {layers}",
                    skill.id
                ));
                continue;
            }
        }
        if !skill.applies_to.layers_in.is_empty() && !skill.applies_to.layers_in.contains(&layers) {
            warnings.push(format!(
                "skill '{}' skipped: applies to layers {:?}, board has {layers}",
                skill.id, skill.applies_to.layers_in
            ));
            continue;
        }
        skills.push(skill);
    }
    Ok((skills, warnings))
}

/// Copy a skill pack from a file into the project, enable it and update
/// `project.applied_skills`.
pub fn add_skill_file(project_dir: &Path, project: &mut Project, file: &Path) -> Result<SkillPack, String> {
    let text = read_text_bom(file)?;
    let skill: SkillPack = serde_json::from_str(&text)
        .map_err(|e| format!("invalid skill file {}: {e}", file.display()))?;
    let errs = validate_skill(&skill);
    if !errs.is_empty() {
        return Err(format!("invalid skill: {}", errs.join("; ")));
    }
    activate_skill(project_dir, project, &skill, &text, &format!("file:{}", file.display()))
}

/// Enable a built-in or already-copied skill by id.
pub fn apply_skill(project_dir: &Path, project: &mut Project, id: &str) -> Result<SkillPack, String> {
    // Existing project-local file takes precedence if present.
    let local = skills_dir(project_dir).join(format!("{id}.json"));
    if local.is_file() {
        let text = read_text_bom(&local)?;
        let skill: SkillPack = serde_json::from_str(&text)
            .map_err(|e| format!("invalid skill file {}: {e}", local.display()))?;
        let errs = validate_skill(&skill);
        if !errs.is_empty() {
            return Err(format!("invalid skill: {}", errs.join("; ")));
        }
        return activate_skill(project_dir, project, &skill, &text, &format!("project:{}", local.display()));
    }
    for (name, text) in BUILTIN_SKILL_FILES {
        let skill: SkillPack = serde_json::from_str(text)
            .map_err(|e| format!("built-in skill {name} invalid: {e}"))?;
        if skill.id == id {
            return activate_skill(project_dir, project, &skill, text, &format!("builtin:{name}"));
        }
    }
    Err(format!("skill '{id}' not found (built-in or project skill)"))
}

fn activate_skill(
    project_dir: &Path,
    project: &mut Project,
    skill: &SkillPack,
    text: &str,
    source: &str,
) -> Result<SkillPack, String> {
    let errs = validate_skill(skill);
    if !errs.is_empty() {
        return Err(format!("invalid skill: {}", errs.join("; ")));
    }
    let dir = skills_dir(project_dir);
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let file_name = format!("{}.json", skill.id);
    let dest = dir.join(&file_name);
    // Normalize to pretty JSON for a stable file hash recorded in the index.
    let mut pretty = serde_json::to_string_pretty(skill).map_err(|e| e.to_string())?;
    pretty.push('\n');
    let hash = sha256_hex(pretty.as_bytes());
    seda_core::write_text_atomic(&dest, &pretty)?;
    let _ = text;
    let mut idx = load_index(project_dir)?;
    idx.schema = SKILL_INDEX_SCHEMA.to_string();
    idx.skills.retain(|s| s.id != skill.id);
    idx.skills.push(SkillIndexEntry {
        id: skill.id.clone(),
        version: skill.version.clone(),
        file: file_name,
        enabled: true,
        sha256: hash.clone(),
    });
    save_index(project_dir, &idx)?;
    project.applied_skills.retain(|s| s.id != skill.id);
    project.applied_skills.push(AppliedSkill {
        id: skill.id.clone(),
        version: skill.version.clone(),
        sha256: hash,
        source: source.to_string(),
    });
    Ok(skill.clone())
}

pub fn disable_skill(project_dir: &Path, project: &mut Project, id: &str) -> Result<bool, String> {
    let mut idx = load_index(project_dir)?;
    let mut found = false;
    for e in &mut idx.skills {
        if e.id == id {
            e.enabled = false;
            found = true;
        }
    }
    save_index(project_dir, &idx)?;
    project.applied_skills.retain(|s| s.id != id);
    Ok(found)
}

pub fn remove_skill(project_dir: &Path, project: &mut Project, id: &str) -> Result<bool, String> {
    let mut idx = load_index(project_dir)?;
    let before = idx.skills.len();
    idx.skills.retain(|s| s.id != id);
    let removed = idx.skills.len() != before;
    save_index(project_dir, &idx)?;
    project.applied_skills.retain(|s| s.id != id);
    if removed {
        let p = skills_dir(project_dir).join(format!("{id}.json"));
        let _ = std::fs::remove_file(p);
    }
    Ok(removed)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillIssue {
    pub severity: String,
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillResult {
    pub skill_id: String,
    pub version: String,
    pub ok: bool,
    pub items: Vec<SkillIssue>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SkillCheckReport {
    pub ok: bool,
    pub errors: usize,
    pub warnings: usize,
    pub results: Vec<SkillResult>,
}

fn symbol_count(project: &Project, library: &Library, part_id: Option<&str>, mpn: Option<&str>) -> usize {
    let mut count = 0usize;
    for sym in &project.schematic.symbols {
        if sym.dnp {
            continue;
        }
        let Some(part) = library.get(&sym.part_id) else {
            continue;
        };
        let id_ok = part_id.map(|p| p == part.id).unwrap_or(false);
        let mpn_ok = mpn
            .map(|m| !m.is_empty() && m.eq_ignore_ascii_case(&part.mpn))
            .unwrap_or(false);
        if (part_id.is_some() || mpn.is_some()) && (id_ok || mpn_ok) {
            count += 1;
        }
    }
    count
}

pub fn check_skills(project: &Project, library: &Library, skills: &[SkillPack]) -> SkillCheckReport {
    let netlist = extract_netlist(project, library);
    let mut results = Vec::new();
    let mut errors = 0usize;
    let mut warnings = 0usize;
    for skill in skills {
        let mut items = Vec::new();
        // Required parts
        for rule in &skill.parts.required {
            let count = symbol_count(
                project,
                library,
                rule.part_id.as_deref(),
                rule.mpn.as_deref(),
            );
            let need = rule.min_qty.unwrap_or(1);
            if count < need {
                items.push(SkillIssue {
                    severity: "error".into(),
                    code: "missing_part".into(),
                    message: format!(
                        "required {} {} (need at least {need}, found {count})",
                        rule.part_id.as_deref().or(rule.mpn.as_deref()).unwrap_or("part"),
                        rule.role.as_deref().map(|r| format!("[{r}]")).unwrap_or_default()
                    ),
                });
            }
        }
        // Forbidden parts
        for forbidden in &skill.parts.forbidden {
            let count = symbol_count(project, library, Some(forbidden), Some(forbidden));
            if count > 0 {
                items.push(SkillIssue {
                    severity: "error".into(),
                    code: "forbidden_part".into(),
                    message: format!("forbidden part '{forbidden}' is used {count} time(s)"),
                });
            }
        }
        // Skill checks
        for check in &skill.checks {
            match check.kind.as_str() {
                "min_part_count" => {
                    let pid = check.part_id.as_deref().unwrap_or("");
                    let need = check.value.unwrap_or(1);
                    let count = symbol_count(project, library, Some(pid), None);
                    if count < need {
                        items.push(SkillIssue {
                            severity: "error".into(),
                            code: "min_part_count".into(),
                            message: check.message.clone().unwrap_or_else(|| {
                                format!("part '{pid}' count {count} < required {need}")
                            }),
                        });
                    }
                }
                "required_net" => {
                    let net = check.net.as_deref().unwrap_or("");
                    if netlist.net(net).is_none() {
                        items.push(SkillIssue {
                            severity: "error".into(),
                            code: "required_net".into(),
                            message: check.message.clone().unwrap_or_else(|| {
                                format!("required net '{net}' does not exist in the schematic")
                            }),
                        });
                    }
                }
                other => items.push(SkillIssue {
                    severity: "warning".into(),
                    code: "unknown_check".into(),
                    message: format!("unknown check type '{other}' ignored"),
                }),
            }
        }
        // BOM rules
        for forbidden_mpn in &skill.bom.forbidden_mpns {
            let count = symbol_count(project, library, None, Some(forbidden_mpn));
            if count > 0 {
                items.push(SkillIssue {
                    severity: "error".into(),
                    code: "forbidden_mpn".into(),
                    message: format!("forbidden MPN '{forbidden_mpn}' is used {count} time(s)"),
                });
            }
        }
        if skill.bom.require_verified {
            for sym in &project.schematic.symbols {
                if let Some(part) = library.get(&sym.part_id) {
                    if part.in_bom && !part.sourcing_verified() {
                        items.push(SkillIssue {
                            severity: "error".into(),
                            code: "unverified_sourcing".into(),
                            message: format!(
                                "{} ({}) MPN '{}' is not sourcing-verified (skill requires verified BOM)",
                                sym.reference, part.id, part.mpn
                            ),
                        });
                    }
                }
            }
        }
        let skill_errors = items.iter().filter(|i| i.severity == "error").count();
        let skill_warnings = items.len() - skill_errors;
        errors += skill_errors;
        warnings += skill_warnings;
        results.push(SkillResult {
            skill_id: skill.id.clone(),
            version: skill.version.clone(),
            ok: skill_errors == 0,
            items,
        });
    }
    SkillCheckReport {
        ok: errors == 0,
        errors,
        warnings,
        results,
    }
}

#[derive(Debug, Clone, Default)]
pub struct MergedPcb {
    pub fixed: Vec<String>,
    pub net_weights: BTreeMap<String, f64>,
    pub via_cost: Option<f64>,
    pub grid_mm: Option<f64>,
    pub route_passes: Option<usize>,
    pub plane_layers: Vec<String>,
}

/// Merge PCB/routing constraints from enabled skills. Skill order is the index
/// order; later skills override scalar values, maps merge.
pub fn merged_pcb(skills: &[SkillPack]) -> MergedPcb {
    let mut out = MergedPcb::default();
    for s in skills {
        for f in &s.pcb.fixed {
            if !out.fixed.contains(f) {
                out.fixed.push(f.clone());
            }
        }
        for (k, v) in &s.pcb.net_weights {
            out.net_weights.insert(k.clone(), *v);
        }
        if let Some(v) = s.pcb.via_cost {
            out.via_cost = Some(v);
        }
        if let Some(v) = s.pcb.grid_mm {
            out.grid_mm = Some(v);
        }
        if let Some(v) = s.pcb.route_passes {
            out.route_passes = Some(v);
        }
        for l in &s.pcb.plane_layers {
            if !out.plane_layers.contains(l) {
                out.plane_layers.push(l.clone());
            }
        }
    }
    out
}
