//! Discovery and wrappers for the KiCad CLI (`kicad-cli`) on KiCad 9/10/11.

use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone)]
pub struct KicadCli {
    pub path: PathBuf,
    pub version: String,
}

fn version_key(name: &str) -> (u32, u32) {
    let mut it = name.split(|c: char| !c.is_ascii_digit());
    let major = it.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let minor = it.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    (major, minor)
}

fn exe_name() -> &'static str {
    if cfg!(windows) {
        "kicad-cli.exe"
    } else {
        "kicad-cli"
    }
}

fn probe(path: &Path) -> Option<String> {
    let out = Command::new(path).arg("version").output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    Some(text)
}

/// Locate kicad-cli: `KICAD_CLI` override, PATH, then standard install roots
/// (newest KiCad major first, so KiCad 11 wins over 10 over 9).
pub fn discover_kicad_cli() -> Option<KicadCli> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(v) = std::env::var("KICAD_CLI") {
        if !v.trim().is_empty() {
            candidates.push(PathBuf::from(v));
        }
    }
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let p = dir.join(exe_name());
            if p.is_file() {
                candidates.push(p);
            }
        }
    }
    if cfg!(windows) {
        let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".to_string());
        let root = Path::new(&pf).join("KiCad");
        if let Ok(entries) = std::fs::read_dir(&root) {
            let mut dirs: Vec<PathBuf> = entries
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.is_dir())
                .collect();
            dirs.sort_by(|a, b| {
                let na = a.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                let nb = b.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                version_key(&nb).cmp(&version_key(&na))
            });
            for dir in dirs {
                let p = dir.join("bin").join(exe_name());
                if p.is_file() {
                    candidates.push(p);
                }
            }
        }
    }
    for p in [
        "/usr/bin/kicad-cli",
        "/usr/local/bin/kicad-cli",
        "/Applications/KiCad/KiCad.app/Contents/MacOS/kicad-cli",
    ] {
        let path = PathBuf::from(p);
        if path.is_file() {
            candidates.push(path);
        }
    }
    for candidate in candidates {
        if let Some(version) = probe(&candidate) {
            return Some(KicadCli {
                path: candidate,
                version,
            });
        }
    }
    None
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DrcItem {
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub severity: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DrcSummary {
    pub cli: String,
    pub errors: usize,
    pub warnings: usize,
    pub other_severity: usize,
    pub violations: usize,
    pub unconnected_items: usize,
    pub schematic_parity_items: usize,
    pub items: Vec<DrcItem>,
}

impl KicadCli {
    pub fn export_netlist(&self, schematic: &Path, out: &Path) -> Result<(), String> {
        let output = Command::new(&self.path)
            .arg("sch")
            .arg("export")
            .arg("netlist")
            .arg("--format")
            .arg("kicadsexpr")
            .arg("-o")
            .arg(out)
            .arg(schematic)
            .output()
            .map_err(|e| format!("failed to run kicad-cli: {e}"))?;
        if !output.status.success() {
            return Err(format!(
                "kicad-cli sch export netlist failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        if !out.is_file() {
            return Err("kicad-cli did not write the netlist".into());
        }
        Ok(())
    }

    pub fn run_drc(&self, pcb: &Path, out_json: &Path) -> Result<DrcSummary, String> {
        if out_json.exists() {
            let _ = std::fs::remove_file(out_json);
        }
        let output = Command::new(&self.path)
            .arg("pcb")
            .arg("drc")
            .arg("--format")
            .arg("json")
            .arg("-o")
            .arg(out_json)
            .arg(pcb)
            .output()
            .map_err(|e| format!("failed to run kicad-cli: {e}"))?;
        if !out_json.is_file() {
            return Err(format!(
                "kicad-cli pcb drc did not produce JSON (exit {:?}): {}",
                output.status.code(),
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        let text = std::fs::read_to_string(out_json).map_err(|e| e.to_string())?;
        parse_drc_json(&text, &self.version)
    }

    /// Path to the Python interpreter shipped with this KiCad install, used
    /// by the embedded `pcbnew` apply script.
    pub fn pcbnew_python(&self) -> Option<PathBuf> {
        let bin = self.path.parent()?;
        let name = if cfg!(windows) { "python.exe" } else { "python3" };
        let candidate = bin.join(name);
        if candidate.is_file() {
            Some(candidate)
        } else {
            let alt = bin.join("python");
            if alt.is_file() {
                Some(alt)
            } else {
                None
            }
        }
    }
}

pub fn parse_drc_json(text: &str, cli: &str) -> Result<DrcSummary, String> {
    let root: serde_json::Value =
        serde_json::from_str(text).map_err(|e| format!("invalid DRC JSON: {e}"))?;
    let arr = |key: &str| -> Vec<serde_json::Value> {
        root.get(key)
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default()
    };
    let violations = arr("violations");
    let unconnected = arr("unconnected_items");
    let parity = arr("schematic_parity");
    let mut errors = 0usize;
    let mut warnings = 0usize;
    let mut other = 0usize;
    let mut items = Vec::new();
    for v in &violations {
        let severity = v
            .get("severity")
            .and_then(|s| s.as_str())
            .unwrap_or("other")
            .to_ascii_lowercase();
        match severity.as_str() {
            "error" => errors += 1,
            "warning" => warnings += 1,
            _ => other += 1,
        }
        items.push(DrcItem {
            kind: v.get("type").and_then(|s| s.as_str()).unwrap_or("").to_string(),
            description: v
                .get("description")
                .and_then(|s| s.as_str())
                .unwrap_or("")
                .to_string(),
            severity,
        });
    }
    Ok(DrcSummary {
        cli: cli.to_string(),
        errors,
        warnings,
        other_severity: other,
        violations: violations.len(),
        unconnected_items: unconnected.len(),
        schematic_parity_items: parity.len(),
        items,
    })
}
