//! Independent component library: built-in parts plus external JSON libraries.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use seda_core::{read_text_bom, PartDef, Project};

pub mod builtin;
pub mod builtin_models;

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

    /// Normalize KiCad/EasyEDA import artefacts so every footprint behaves consistently:
    /// - SMD pads are always authored on the top side (`layer: top`); sEDA flips them when
    ///   the footprint is placed on the bottom side (prevents `layer: bottom` parts from
    ///   landing on B.Cu when placed on top).
    /// - Unnamed SMD pads (thermal-paste windows inside exposed pads) are dropped so they
    ///   no longer generate zero-clearance DRC findings against the exposed pad.
    pub fn normalize_part(part: &mut PartDef) {
        for fp in &mut part.footprints {
            fp.pads.retain(|p| !(p.smd && p.number.trim().is_empty()));
            for p in &mut fp.pads {
                if p.smd {
                    p.layer = seda_core::FootprintPadSide::Top;
                }
            }
        }
    }

    pub fn insert(&mut self, mut part: PartDef, origin: String) {
        Self::normalize_part(&mut part);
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
                if !pad.smd && pad.plated && pad.drill_mm > 0.0 {
                    let ring = (pad.width.min(pad.height) - pad.drill_mm) / 2.0;
                    if ring + 1e-9 < 0.05 {
                        push(
                            "warning",
                            format!(
                                "footprint '{}' pad '{}' annular ring {:.3} mm < 0.05 mm",
                                fp.id,
                                pad.number,
                                ring.max(0.0)
                            ),
                        );
                    }
                }
            }
            // Different-numbered pads that overlap (rotation-aware bounding boxes).
            // Identical pad geometry at the same position (e.g. USB-C A/B row ties) is allowed.
            let boxes: Vec<(usize, f64, f64, f64, f64)> = fp
                .pads
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    let r = p.rotation.rem_euclid(180.0);
                    let (mut w, mut h) = if (r - 90.0).abs() < 1e-6 {
                        (p.height, p.width)
                    } else {
                        (p.width, p.height)
                    };
                    if p.shape == seda_core::PadShape::Circle {
                        let d = p.width.max(p.height);
                        w = d;
                        h = d;
                    }
                    (i, p.x - w / 2.0, p.y - h / 2.0, p.x + w / 2.0, p.y + h / 2.0)
                })
                .collect();
            for a in 0..boxes.len() {
                for b in (a + 1)..boxes.len() {
                    let (ia, ax0, ay0, ax1, ay1) = boxes[a];
                    let (ib, bx0, by0, bx1, by1) = boxes[b];
                    let pa = &fp.pads[ia];
                    let pb = &fp.pads[ib];
                    if pa.number == pb.number {
                        continue;
                    }
                    let overlap = !(ax1 <= bx0 + 1e-9
                        || bx1 <= ax0 + 1e-9
                        || ay1 <= by0 + 1e-9
                        || by1 <= ay0 + 1e-9);
                    if !overlap {
                        continue;
                    }
                    let identical = (pa.x - pb.x).abs() < 1e-9
                        && (pa.y - pb.y).abs() < 1e-9
                        && (pa.width - pb.width).abs() < 1e-9
                        && (pa.height - pb.height).abs() < 1e-9
                        && (pa.rotation - pb.rotation).abs() < 1e-9
                        && pa.shape == pb.shape;
                    if identical {
                        continue;
                    }
                    push(
                        "warning",
                        format!("footprint '{}' pads '{}' and '{}' overlap", fp.id, pa.number, pb.number),
                    );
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_catalogs_have_no_overlapping_pads_or_bad_annular_rings() {
        let lib = Library::builtin();
        let mut bad = Vec::new();
        for part in lib.list() {
            for issue in lint_part(part) {
                if issue.severity == "warning"
                    && (issue.message.contains(" overlap") || issue.message.contains("annular ring"))
                {
                    bad.push(issue.message);
                }
            }
        }
        assert!(bad.is_empty(), "builtin footprint issues: {:?}", bad);
    }

    #[test]
    fn builtin_catalog_models_are_embedded() {
        let lib = Library::builtin();
        let mut referenced = 0usize;
        for part in lib.list() {
            for fp in &part.footprints {
                if let Some(model) = fp.model.as_deref().map(str::trim).filter(|m| !m.is_empty()) {
                    referenced += 1;
                    assert!(
                        builtin_models::contains(model),
                        "part {} footprint {} model '{}' is not embedded",
                        part.id,
                        fp.id,
                        model
                    );
                }
            }
        }
        assert!(
            referenced >= 41,
            "expected built-in catalog model references, got {referenced}"
        );
        let (files, blobs) = builtin_models::stats();
        assert!(files >= 63, "expected at least 63 embedded model file aliases, got {files}");
        assert_eq!(blobs, 38);
    }
}
