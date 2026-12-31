//! Project-scoped external configuration and skill packs (`.seda-routing/`).
//!
//! Layout (all relative to the `.seda-routing` directory next to the board or an
//! ancestor project directory):
//!
//! ```text
//! .seda-routing/project.json        project defaults (requirements file, skills index, options)
//! .seda-routing/skills/index.json   { "skills": [ { "id": "...", "version": "...", "file": "x.json" } ] }
//! .seda-routing/skills/x.json       declarative skill pack (rules + checks)
//! .seda-routing/rules/*.json        normal Requirements JSON referenced by project.json
//! ```
//!
//! Editing these files updates rules/skills without rebuilding the binary.
//! CLI arguments always take precedence over project.json values.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use seda_routing_core::{
    AppliedSkill, CrosstalkRequirement, DiffPairSpec, ImpedanceRequirement, LengthGroup,
    PowerRequirement, Requirements, RouteRules, RuleOverride,
};

fn default_project_schema() -> String {
    "seda-routing-project/1".into()
}
fn default_skills_index() -> String {
    "skills/index.json".into()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PlacementConfig {
    #[serde(default)]
    pub displacement_weight: Option<f64>,
    #[serde(default)]
    pub margin_mm: Option<f64>,
    #[serde(default)]
    pub max_height_mm: Option<f64>,
    #[serde(default)]
    pub iterations: Option<usize>,
    /// Per-net HPWL weight multipliers for critical nets (RF, clocks, ...).
    #[serde(default)]
    pub net_weights: std::collections::BTreeMap<String, f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RoutingConfig {
    #[serde(default)]
    pub grid_mm: Option<f64>,
    #[serde(default)]
    pub route_passes: Option<usize>,
    #[serde(default)]
    pub attempts: Option<usize>,
    #[serde(default)]
    pub via_cost: Option<f64>,
    #[serde(default)]
    pub soft_penalty: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectConfig {
    #[serde(default = "default_project_schema")]
    pub schema: String,
    /// Optional Requirements JSON path, relative to the `.seda-routing` directory.
    #[serde(default)]
    pub requirements_file: Option<String>,
    #[serde(default = "default_skills_index")]
    pub skills_index: String,
    #[serde(default)]
    pub plane_layers: Vec<String>,
    #[serde(default)]
    pub fixed: Vec<String>,
    #[serde(default)]
    pub placement: PlacementConfig,
    #[serde(default)]
    pub routing: RoutingConfig,
}

impl Default for ProjectConfig {
    fn default() -> Self {
        Self {
            schema: default_project_schema(),
            requirements_file: None,
            skills_index: default_skills_index(),
            plane_layers: Vec::new(),
            fixed: Vec::new(),
            placement: PlacementConfig::default(),
            routing: RoutingConfig::default(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ProjectPaths {
    /// Directory containing project.json (normally `<project>/.seda-routing`).
    pub config_dir: PathBuf,
    pub config: ProjectConfig,
}

fn read_json_text(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let text = String::from_utf8_lossy(&bytes);
    Ok(text.trim_start_matches('\u{feff}').to_string())
}

/// Search the board directory and up to four ancestors for `.seda-routing/project.json`
/// (legacy `.spcb/project.json` is still accepted when the new directory is absent).
pub fn find_project_config(board_path: &Path) -> Result<Option<ProjectPaths>, String> {
    let abs = std::fs::canonicalize(board_path).unwrap_or_else(|_| board_path.to_path_buf());
    let mut dir = abs.parent().map(|p| p.to_path_buf());
    let mut levels = 0;
    while let Some(d) = dir {
        for dir_name in [".seda-routing", ".spcb"] {
            let cfg_dir = d.join(dir_name);
            let cfg_file = cfg_dir.join("project.json");
            if !cfg_file.is_file() {
                continue;
            }
            let text = read_json_text(&cfg_file)?;
            let config: ProjectConfig = serde_json::from_str(&text)
                .map_err(|e| format!("invalid project config {}: {e}", cfg_file.display()))?;
            if config.schema != "seda-routing-project/1" && config.schema != "spcb-project/1" {
                return Err(format!(
                    "unsupported project config schema '{}' in {}",
                    config.schema,
                    cfg_file.display()
                ));
            }
            return Ok(Some(ProjectPaths {
                config_dir: cfg_dir,
                config,
            }));
        }
        levels += 1;
        if levels >= 5 {
            break;
        }
        dir = d.parent().map(|p| p.to_path_buf());
    }
    Ok(None)
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SkillAppliesTo {
    /// Exact copper layer count this skill applies to.
    #[serde(default)]
    pub layers: Option<usize>,
    /// Allowed copper layer counts (alternative to `layers`).
    #[serde(default)]
    pub layers_in: Vec<usize>,
    /// Informational tags (for humans/agents; not used for filtering).
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SkillRules {
    #[serde(default)]
    pub power: Vec<PowerRequirement>,
    #[serde(default)]
    pub impedance: Vec<ImpedanceRequirement>,
    #[serde(default)]
    pub overrides: Vec<RuleOverride>,
    #[serde(default)]
    pub length_groups: Vec<LengthGroup>,
    #[serde(default)]
    pub diff_pairs: Vec<DiffPairSpec>,
    #[serde(default)]
    pub crosstalk: Vec<CrosstalkRequirement>,
    #[serde(default)]
    pub auto_diff_pairs: Option<bool>,
    #[serde(default)]
    pub exclude_diff_pairs: Vec<String>,
    /// Copper layer names reserved as planes when not overridden by the CLI.
    #[serde(default)]
    pub plane_layers: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillCheck {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub value_mm: Option<f64>,
    #[serde(default)]
    pub value: Option<f64>,
}

impl SkillCheck {
    pub fn mm(&self) -> Option<f64> {
        self.value_mm.or(self.value)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillPack {
    #[serde(default)]
    pub schema: String,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub applies_to: SkillAppliesTo,
    #[serde(default)]
    pub rules: SkillRules,
    #[serde(default)]
    pub checks: Vec<SkillCheck>,
    #[serde(default)]
    pub notes: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct SkillIndex {
    #[serde(default)]
    skills: Vec<SkillIndexEntry>,
}

#[derive(Debug, Deserialize)]
struct SkillIndexEntry {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    version: Option<String>,
    file: String,
}

/// Load skill packs listed in the project's skills index. Packs whose
/// `applies_to.layers` / `layers_in` do not match the board are skipped.
/// A missing index file simply means no skills.
pub fn load_skill_packs(
    paths: &ProjectPaths,
    copper_layers: usize,
) -> Result<(Vec<SkillPack>, Vec<AppliedSkill>, Vec<String>), String> {
    let mut packs = Vec::new();
    let mut applied = Vec::new();
    let mut warnings = Vec::new();
    let index_path = paths.config_dir.join(&paths.config.skills_index);
    if !index_path.is_file() {
        return Ok((packs, applied, warnings));
    }
    let index_text = read_json_text(&index_path)?;
    let index: SkillIndex = serde_json::from_str(&index_text)
        .map_err(|e| format!("invalid skill index {}: {e}", index_path.display()))?;
    // Skill file paths are relative to the index file's directory (normally .seda-routing/skills).
    let index_dir = index_path
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| paths.config_dir.clone());
    let rel_dir = Path::new(&paths.config.skills_index)
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_default();
    for entry in index.skills {
        let skill_path = index_dir.join(&entry.file);
        let recorded_file = rel_dir
            .join(&entry.file)
            .to_string_lossy()
            .replace('\\', "/");
        if !skill_path.is_file() {
            warnings.push(format!("skill file missing: {}", skill_path.display()));
            continue;
        }
        let bytes = std::fs::read(&skill_path)
            .map_err(|e| format!("cannot read {}: {e}", skill_path.display()))?;
        let mut hasher = Sha256::new();
        hasher.update(&bytes);
        let sha = hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        let text = String::from_utf8_lossy(&bytes);
        let text = text.trim_start_matches('\u{feff}');
        let pack: SkillPack = match serde_json::from_str(text) {
            Ok(p) => p,
            Err(e) => {
                warnings.push(format!("skill {} skipped: invalid JSON ({e})", entry.file));
                continue;
            }
        };
        if pack.schema != "seda-routing-skill/1" && pack.schema != "spcb-skill/1" {
            warnings.push(format!(
                "skill {} skipped: unsupported schema '{}'",
                entry.file, pack.schema
            ));
            continue;
        }
        let id = pack
            .id
            .clone()
            .or(entry.id.clone())
            .unwrap_or_else(|| entry.file.clone());
        if let Some(expected) = &entry.id {
            if &id != expected {
                warnings.push(format!(
                    "skill {} skipped: id '{}' does not match index id '{}'",
                    entry.file, id, expected
                ));
                continue;
            }
        }
        let version = pack
            .version
            .clone()
            .or(entry.version.clone())
            .unwrap_or_else(|| "0.0.0".into());
        if let Some(exact) = pack.applies_to.layers {
            if exact != copper_layers {
                continue;
            }
        }
        if !pack.applies_to.layers_in.is_empty()
            && !pack.applies_to.layers_in.contains(&copper_layers)
        {
            continue;
        }
        packs.push(pack);
        applied.push(AppliedSkill {
            id,
            version,
            file: recorded_file,
            sha256: sha,
        });
    }
    Ok((packs, applied, warnings))
}

/// Merge skill rules into the requirements that are about to be compiled.
/// Order is preserved; later overrides win (same as a single requirements file).
pub fn merge_skill_rules(req: &mut Requirements, packs: &[SkillPack]) -> Vec<String> {
    let mut notes = Vec::new();
    for pack in packs {
        let name = pack.id.clone().unwrap_or_else(|| "skill".into());
        req.power.extend(pack.rules.power.iter().cloned());
        req.impedance.extend(pack.rules.impedance.iter().cloned());
        req.overrides.extend(pack.rules.overrides.iter().cloned());
        for group in &pack.rules.length_groups {
            if req.length_groups.iter().any(|g| g.name == group.name) {
                notes.push(format!(
                    "skill {}: length group '{}' already defined; skill entry skipped",
                    name, group.name
                ));
            } else {
                req.length_groups.push(group.clone());
            }
        }
        for pair in &pack.rules.diff_pairs {
            let exists = req
                .diff_pairs
                .iter()
                .any(|p| p.p_net == pair.p_net && p.n_net == pair.n_net);
            if !exists {
                req.diff_pairs.push(pair.clone());
            }
        }
        req.crosstalk.extend(pack.rules.crosstalk.iter().cloned());
        if let Some(v) = pack.rules.auto_diff_pairs {
            req.auto_diff_pairs = Some(v);
        }
        req.exclude_diff_pairs
            .extend(pack.rules.exclude_diff_pairs.iter().cloned());
    }
    notes
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

/// Apply declarative skill checks as floors on the compiled rules.
/// Supported types: `min_track_width`, `min_clearance`. Unknown types are
/// reported in the returned notes (never silently ignored).
pub fn apply_skill_checks(rules: &mut RouteRules, packs: &[SkillPack]) -> Vec<String> {
    let mut notes = Vec::new();
    for pack in packs {
        let name = pack.id.clone().unwrap_or_else(|| "skill".into());
        for check in &pack.checks {
            match check.kind.as_str() {
                "min_track_width" | "min_clearance" => {
                    let Some(value) = check.mm() else {
                        notes.push(format!(
                            "skill {}: check {} without value_mm ignored",
                            name, check.kind
                        ));
                        continue;
                    };
                    let is_width = check.kind == "min_track_width";
                    let mut changed = 0usize;
                    let mut apply = |rule: &mut seda_routing_core::RouteRule| {
                        let current = if is_width {
                            rule.width_mm
                        } else {
                            rule.clearance_mm
                        };
                        if current + 1e-9 < value {
                            if is_width {
                                rule.width_mm = round3(value);
                            } else {
                                rule.clearance_mm = round3(value);
                            }
                            rule.source
                                .push_str(&format!("; skill:{}:{}={}", name, check.kind, value));
                            changed += 1;
                        }
                    };
                    apply(&mut rules.default);
                    for rule in rules.nets.values_mut() {
                        apply(rule);
                    }
                    notes.push(format!(
                        "skill {}: {} floor {:.3} mm raised {} rule(s)",
                        name, check.kind, value, changed
                    ));
                }
                other => notes.push(format!(
                    "skill {}: unsupported check type '{}' ignored",
                    name, other
                )),
            }
        }
    }
    notes
}

/// Collect plane layer names declared by project config and applied skills.
pub fn collect_plane_layers(config: Option<&ProjectConfig>, packs: &[SkillPack]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut push = |name: &str| {
        let n = name.trim().to_string();
        if !n.is_empty() && seen.insert(n.clone()) {
            out.push(n);
        }
    };
    if let Some(cfg) = config {
        for n in &cfg.plane_layers {
            push(n);
        }
    }
    for pack in packs {
        for n in &pack.rules.plane_layers {
            push(n);
        }
    }
    out
}
