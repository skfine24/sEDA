//! Independent component library: built-in parts plus external JSON libraries.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use seda_core::{read_text_bom, PartDef, Project};

pub mod builtin;

#[derive(Debug, Clone)]
pub struct Library {
    pub parts: BTreeMap<String, PartDef>,
    pub origin: BTreeMap<String, String>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct LintIssue {
    pub part_id: String,
    pub severity: String,
    pub message: String,
}

fn parse_parts_text(text: &str, origin: &str) -> Result<Vec<PartDef>, String> {
    let value: serde_json::Value = serde_json::from_str(text)
        .map_err(|e| format!("invalid library JSON ({origin}): {e}"))?;
    if let Some(arr) = value.as_array() {
        let mut out = Vec::new();
        for v in arr {
            out.push(serde_json::from_value::<PartDef>(v.clone()).map_err(|e| format!("invalid part in {origin}: {e}"))?);
        }
        return Ok(out);
    }
    if value.get("parts").is_some() {
        let arr = value
            .get("parts")
            .and_then(|v| v.as_array())
            .ok_or_else(|| format!("invalid 'parts' array in {origin}"))?;
        let mut out = Vec::new();
        for v in arr {
            out.push(serde_json::from_value::<PartDef>(v.clone()).map_err(|e| format!("invalid part in {origin}: {e}"))?);
        }
        return Ok(out);
    }
    let part: PartDef =
        serde_json::from_value(value).map_err(|e| format!("invalid part in {origin}: {e}"))?;
    Ok(vec![part])
}

impl Library {
    pub fn empty() -> Self {
        Self {
            parts: BTreeMap::new(),
            origin: BTreeMap::new(),
            warnings: Vec::new(),
        }
    }

    pub fn builtin() -> Self {
        let mut lib = Self::empty();
        for (name, text) in builtin::BUILTIN_FILES {
            match parse_parts_text(text, &format!("builtin:{name}")) {
                Ok(parts) => {
                    for p in parts {
                        lib.insert(p, format!("builtin:{name}"));
                    }
                }
                Err(e) => lib.warnings.push(e),
            }
        }
        lib
    }

    pub fn insert(&mut self, part: PartDef, origin: String) {
        self.origin.insert(part.id.clone(), origin);
        self.parts.insert(part.id.clone(), part);
    }

    pub fn add_dir(&mut self, dir: &Path) -> Result<usize, String> {
        if !dir.is_dir() {
            return Ok(0);
        }
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
            .map_err(|e| format!("cannot read library dir {}: {e}", dir.display()))?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("json"))
            .collect();
        files.sort();
        let mut count = 0usize;
        for f in files {
            let text = read_text_bom(&f)?;
            let origin = f.to_string_lossy().to_string();
            let parts = parse_parts_text(&text, &origin)?;
            for p in parts {
                if self.origin.get(&p.id).map(|o| o.starts_with("library:")).unwrap_or(false) {
                    self.warnings.push(format!("library part '{}' overridden by {}", p.id, f.display()));
                }
                self.insert(p, format!("library:{origin}"));
                count += 1;
            }
        }
        Ok(count)
    }

    /// Load built-in parts and project-local/external library overlays.
    pub fn load_for_project(project_dir: &Path, project: &Project) -> Result<Self, String> {
        let mut lib = Self::builtin();
        let local = project_dir.join("library");
        if local.is_dir() {
            lib.add_dir(&local)?;
        }
        let dot_local = project_dir.join(".seda").join("library");
        if dot_local.is_dir() {
            lib.add_dir(&dot_local)?;
        }
        for rel in &project.library_paths {
            let p = if Path::new(rel).is_absolute() {
                PathBuf::from(rel)
            } else {
                project_dir.join(rel)
            };
            if p.is_dir() {
                lib.add_dir(&p)?;
            } else {
                lib.warnings.push(format!("library path not found: {}", p.display()));
            }
        }
        Ok(lib)
    }

    pub fn get(&self, id: &str) -> Option<&PartDef> {
        self.parts.get(id)
    }

    pub fn list(&self) -> Vec<&PartDef> {
        self.parts.values().collect()
    }

    pub fn search(&self, query: &str) -> Vec<&PartDef> {
        let q = query.to_lowercase();
        let mut out: Vec<&PartDef> = self
            .parts
            .values()
            .filter(|p| {
                if q.is_empty() {
                    return true;
                }
                let hay = format!(
                    "{} {} {} {} {} {} {} {}",
                    p.id,
                    p.name,
                    p.mpn,
                    p.manufacturer,
                    p.category,
                    p.description,
                    p.package_summary(),
                    p.tags.join(" ")
                )
                .to_lowercase();
                q.split_whitespace().all(|tok| hay.contains(tok))
            })
            .collect();
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out
    }

    pub fn lint(&self) -> Vec<LintIssue> {
        let mut out = Vec::new();
        for part in self.parts.values() {
            out.extend(lint_part(part));
        }
        out
    }
}

pub fn lint_part(part: &PartDef) -> Vec<LintIssue> {
    let mut issues = Vec::new();
    let mut push = |severity: &str, message: String| {
        issues.push(LintIssue {
            part_id: part.id.clone(),
            severity: severity.to_string(),
            message,
        });
    };
    if part.id.trim().is_empty() {
        push("error", "part id is empty".into());
    }
    if part.schema != seda_core::PART_SCHEMA {
        push(
            "error",
            format!("unsupported schema '{}' (expected {})", part.schema, seda_core::PART_SCHEMA),
        );
    }
    let mut pins = std::collections::BTreeSet::new();
    for pin in &part.symbol.pins {
        if pin.number.trim().is_empty() {
            push("error", "symbol has a pin with an empty number".into());
        }
        if !pins.insert(pin.number.clone()) {
            push("error", format!("duplicate symbol pin number '{}'", pin.number));
        }
    }
    if part.on_board {
        if part.footprints.is_empty() {
            push("error", "on_board part has no footprints".into());
        }
        let mut fp_ids = std::collections::BTreeSet::new();
        for fp in &part.footprints {
            if fp.id.trim().is_empty() {
                push("error", "footprint id is empty".into());
            }
            if !fp_ids.insert(fp.id.clone()) {
                push("error", format!("duplicate footprint id '{}'", fp.id));
            }
            let mut pad_nums = std::collections::BTreeSet::new();
            for pad in &fp.pads {
                if !pad_nums.insert(pad.number.clone()) {
                    push("warning", format!("footprint '{}' has duplicate pad '{}'", fp.id, pad.number));
                }
                if pad.width <= 0.0 || pad.height <= 0.0 {
                    push("error", format!("footprint '{}' pad '{}' has non-positive size", fp.id, pad.number));
                }
                if !pad.smd && pad.drill_mm <= 0.0 {
                    push("error", format!("footprint '{}' through-hole pad '{}' has no drill", fp.id, pad.number));
                }
            }
            if let Some(body) = &fp.body {
                if body.size_mm.iter().any(|v| !v.is_finite() || *v <= 0.0) {
                    push(
                        "error",
                        format!("footprint '{}' body size_mm must contain positive finite values", fp.id),
                    );
                }
                if let Some(c) = &body.color {
                    if c.len() != 7 || !c.starts_with('#') || !c[1..].chars().all(|ch| ch.is_ascii_hexdigit()) {
                        push(
                            "warning",
                            format!("footprint '{}' body color '{}' should be #rrggbb", fp.id, c),
                        );
                    }
                }
            }
            if let Some(scale) = fp.model_scale {
                if !(scale.is_finite() && scale > 0.0) {
                    push("error", format!("footprint '{}' model_scale must be > 0", fp.id));
                }
            }
            for (pin, mapped) in &fp.pin_map {
                if !pins.contains(pin) {
                    push("error", format!("footprint '{}' pin_map references unknown pin '{}'", fp.id, pin));
                }
                for pad in mapped {
                    if !pad_nums.contains(pad) {
                        push("error", format!("footprint '{}' pin_map maps pin '{}' to missing pad '{}'", fp.id, pin, pad));
                    }
                }
            }
            for pin in &part.symbol.pins {
                let mapped = fp.pads_for_pin(&pin.number);
                if mapped.is_empty() {
                    push(
                        "error",
                        format!(
                            "footprint '{}' has no pad for pin '{}' (add pin_map or a matching pad)",
                            fp.id, pin.number
                        ),
                    );
                }
            }
        }
        if let Some(def) = &part.default_footprint {
            if !part.footprints.iter().any(|f| &f.id == def) {
                push("error", format!("default_footprint '{}' not found", def));
            }
        }
    }
    if part.in_bom && part.mpn.trim().is_empty() {
        push("warning", "in_bom part has no MPN".into());
    }
    if part.in_bom && !part.sourcing_verified() {
        push("warning", "no verified sourcing entry (DigiKey stock/price not verified)".into());
    }
    issues
}

/// Result of a library lookup suitable for JSON output.
pub fn part_summary(part: &PartDef) -> serde_json::Value {
    serde_json::json!({
        "id": part.id,
        "name": part.name,
        "category": part.category,
        "description": part.description,
        "mpn": part.mpn,
        "manufacturer": part.manufacturer,
        "lifecycle": part.lifecycle,
        "ref_prefix": part.ref_prefix,
        "packages": part.footprints.iter().map(|f| &f.package).collect::<Vec<_>>(),
        "footprints": part.footprints.iter().map(|f| f.id.clone()).collect::<Vec<_>>(),
        "pins": part.symbol.pins.len(),
        "in_bom": part.in_bom,
        "on_board": part.on_board,
        "sourcing_verified": part.sourcing_verified(),
        "tags": part.tags,
    })
}
