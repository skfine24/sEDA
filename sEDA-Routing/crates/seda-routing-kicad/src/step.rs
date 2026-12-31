//! STEP 3D-model bounding box extraction for component height and body volume.
//!
//! KiCad's official libraries often reference a `.wrl` model while the STEP
//! variant with the same stem sits next to it; both are resolved.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Extract the Z extent (mm) of a STEP file from its CARTESIAN_POINT entities.
pub fn step_z_range(path: &Path) -> Option<(f64, f64)> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut zmin = f64::INFINITY;
    let mut zmax = f64::NEG_INFINITY;
    let mut count = 0usize;
    let mut search = 0usize;
    while let Some(rel) = text[search..].find("CARTESIAN_POINT") {
        let start = search + rel + "CARTESIAN_POINT".len();
        let Some(after) = text[start..].find("((") else {
            search = start;
            continue;
        };
        let coords_start = start + after + 2;
        let Some(end_rel) = text[coords_start..].find("))") else {
            break;
        };
        let coords = &text[coords_start..coords_start + end_rel];
        let nums: Vec<f64> = coords
            .split(',')
            .filter_map(|s| s.trim().parse::<f64>().ok())
            .collect();
        if nums.len() == 3 {
            zmin = zmin.min(nums[2]);
            zmax = zmax.max(nums[2]);
            count += 1;
        }
        search = coords_start + end_rel + 2;
    }
    if count == 0 || !zmin.is_finite() || !zmax.is_finite() {
        None
    } else {
        Some((zmin, zmax))
    }
}

pub fn model_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for key in [
        "KICAD11_3DMODEL_DIR",
        "KICAD10_3DMODEL_DIR",
        "KICAD9_3DMODEL_DIR",
        "KICAD8_3DMODEL_DIR",
        "KISYS3DMOD",
    ] {
        if let Ok(v) = std::env::var(key) {
            if !v.trim().is_empty() {
                roots.push(PathBuf::from(v));
            }
        }
    }
    let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".to_string());
    let kicad_root = Path::new(&pf).join("KiCad");
    if let Ok(entries) = std::fs::read_dir(&kicad_root) {
        let mut versions: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_dir())
            .collect();
        versions.sort();
        versions.reverse(); // prefer KiCad 11, then 10, then 9
        for v in versions {
            let candidate = v.join("share").join("kicad").join("3dmodels");
            if candidate.is_dir() {
                roots.push(candidate);
            }
        }
    }
    for candidate in [
        "/usr/share/kicad/3dmodels",
        "/usr/local/share/kicad/3dmodels",
        "/Applications/KiCad/KiCad.app/Contents/SharedSupport/3dmodels",
    ] {
        let p = PathBuf::from(candidate);
        if p.is_dir() {
            roots.push(p);
        }
    }
    roots
}

/// Resolve a KiCad `${KICADxx_3DMODEL_DIR}` / `${KIPRJMOD}` model path and
/// prefer the STEP variant when the referenced model is a VRML file.
pub fn resolve_model_path(model: &str, project_dir: &Path) -> Option<PathBuf> {
    let mut expanded = model.trim().to_string();
    if expanded.is_empty() {
        return None;
    }
    if expanded.contains("${KIPRJMOD}") {
        expanded = expanded.replace("${KIPRJMOD}", &project_dir.to_string_lossy());
    }
    let mut path = PathBuf::from(&expanded);
    if expanded.contains("${") || path.is_absolute() {
        if !path.is_file() {
            return None;
        }
    } else {
        path = project_dir.join(&path);
        if !path.is_file() {
            return None;
        }
    }
    Some(prefer_step(path))
}

fn prefer_step(path: PathBuf) -> PathBuf {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if matches!(ext.as_str(), "step" | "stp") {
        return path;
    }
    for alt in ["step", "stp", "STEP", "STP"] {
        let candidate = path.with_extension(alt);
        if candidate.is_file() {
            return candidate;
        }
    }
    path
}

/// Resolve `model` and return its Z height in mm (max - min over the STEP bbox),
/// applying scale/offset/rotation from the footprint model block.
pub fn model_height_mm(
    model: &str,
    project_dir: &Path,
    offset: [f64; 3],
    scale: [f64; 3],
    rotate_deg: [f64; 3],
    cache: &mut HashMap<String, Option<f64>>,
) -> Option<f64> {
    let resolved = resolve_model_path(model, project_dir)?;
    let key = resolved.to_string_lossy().to_string();
    if !cache.contains_key(&key) {
        let ext = resolved
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let value = if matches!(ext.as_str(), "step" | "stp") {
            step_z_range(&resolved).map(|(zmin, zmax)| zmax - zmin)
        } else {
            None
        };
        cache.insert(key.clone(), value);
    }
    let raw = (*cache.get(&key)?)?;
    // Axis-aligned bounding height after the model rotation: rotating an
    // extent along Z by rx/ry mixes in the X/Y extents, which we do not have
    // separately, so scale Z and add the offset only when rotation is zero.
    let rotated = rotate_deg.iter().any(|a| a.abs() > 1e-6);
    let scaled = raw * scale[2].abs();
    if rotated {
        // Conservative: report the scaled raw height; caller records a note.
        Some((scaled + offset[2]).abs().max(scaled))
    } else {
        Some((scaled + offset[2]).abs())
    }
}

/// Resolve a model path relative to a project directory and index roots.
pub fn resolve_model(model: &str, project_dir: &Path) -> Option<PathBuf> {
    let trimmed = model.trim();
    if trimmed.contains("${KIPRJMOD}") {
        return resolve_model_path(trimmed, project_dir);
    }
    if trimmed.contains("${") {
        // Replace any ${KICAD*_3DMODEL_DIR}/${KISYS3DMOD} token by stripping it
        // and resolving against discovered model roots.
        let relative = trimmed
            .split_once('}')
            .map(|(_, rest)| rest.trim_start_matches('/'))
            .unwrap_or(trimmed);
        for root in model_roots() {
            let candidate = root.join(relative);
            if candidate.is_file() {
                return Some(prefer_step(candidate));
            }
        }
        return None;
    }
    resolve_model_path(trimmed, project_dir)
}
