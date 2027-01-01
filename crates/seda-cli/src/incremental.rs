//! Incremental rerouting of affected nets (used by CLI `route --incremental` and the Web
//! editor's `move_and_reroute` real-time placement workflow).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value};
use seda_cad::{import_routing_incremental, pad_net_map};
use seda_core::Project;
use seda_kicad::{write_kicad_pcb, write_kicad_pro};
use seda_library::Library;

use crate::progress;
use crate::route_req::build_routing_requirements;

#[derive(Debug, Clone)]
pub struct IncrementalConfig {
    pub routing_bin: PathBuf,
    pub work_dir: PathBuf,
    pub plans_dir: PathBuf,
    pub stem: String,
    pub grid: Option<f64>,
    pub passes: Option<usize>,
    pub attempts: Option<usize>,
    pub via_cost: Option<f64>,
    pub soft_penalty: Option<f64>,
    pub plane_layers: Vec<String>,
    pub auto_neck_down_all: bool,
    pub microvias: bool,
    pub microvia_diameter: Option<f64>,
    pub microvia_drill: Option<f64>,
    pub via_pairs: Option<String>,
    pub soft_pad_escape: bool,
    pub no_stitch_vias: bool,
    pub no_avoid_plane_voids: bool,
    pub objective: Option<String>,
    pub rescue: bool,
    pub skip_zone_nets: bool,
    pub allow_via_in_pad: bool,
}

/// Find nets whose copper (tracks or vias) blocks the failed pads named in an incomplete
/// incremental route plan (reasons such as `no path to pad U2.10`). Used by
/// `route --incremental --repair` to rip up nearby copper and retry the reroute.
pub fn blocking_nets_near_unrouted(
    project: &Project,
    plan_path: &Path,
    exclude: &BTreeSet<String>,
    radius_mm: f64,
) -> Vec<String> {
    let Ok(rows) = read_plan_unrouted(plan_path) else {
        return Vec::new();
    };
    let mut targets: Vec<(seda_core::Point2, f64)> = Vec::new();
    for (_net, reason) in &rows {
        let lower = reason.to_ascii_lowercase();
        let Some(pos) = lower.find("pad ") else { continue };
        let token: String = reason[pos + 4..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '_' || *c == '-')
            .collect();
        let Some((rref, pin)) = token.rsplit_once('.') else { continue };
        let Some(fp) = project.board.footprints.iter().find(|f| f.reference == rref) else { continue };
        let wanted: Vec<String> = fp
            .pin_map
            .get(pin)
            .cloned()
            .unwrap_or_else(|| vec![pin.to_string()]);
        for pad in &fp.pads {
            if wanted.iter().any(|w| w == &pad.number) {
                let c = fp.pad_world_center(pad);
                let r = 0.5 * pad.width.max(pad.height);
                targets.push((c, r));
            }
        }
    }
    let mut out: BTreeSet<String> = BTreeSet::new();
    for (c, pad_r) in &targets {
        let reach = radius_mm + *pad_r;
        for t in &project.board.tracks {
            if t.net.trim().is_empty() || exclude.contains(&t.net) {
                continue;
            }
            if t
                .segments()
                .into_iter()
                .any(|(a, b)| seda_core::point_seg_distance(*c, a, b) <= reach + t.width / 2.0)
            {
                out.insert(t.net.clone());
            }
        }
        for v in &project.board.vias {
            if v.net.trim().is_empty() || exclude.contains(&v.net) {
                continue;
            }
            if seda_core::dist(*c, seda_core::Point2::new(v.x, v.y)) <= reach + v.diameter / 2.0 {
                out.insert(v.net.clone());
            }
        }
    }
    out.into_iter().collect()
}

/// All non-empty net names on a footprint's pads (schematic netlist + imported pad nets).
pub fn footprint_net_names(project: &Project, library: &Library, reference: &str) -> Vec<String> {
    let map = pad_net_map(project, library);
    let mut nets: BTreeSet<String> = BTreeSet::new();
    if let Some(fp) = project.board.footprints.iter().find(|f| f.reference == reference) {
        for pad in &fp.pads {
            if let Some(n) = map.get(&(fp.reference.clone(), pad.number.clone())) {
                if !n.trim().is_empty() {
                    nets.insert(n.clone());
                }
            } else if let Some(n) = &pad.net {
                if !n.trim().is_empty() {
                    nets.insert(n.clone());
                }
            }
        }
    }
    nets.into_iter().collect()
}

/// Routed traces in `project` touching `reference` (nets with existing tracks).
pub fn routed_footprint_nets(project: &Project, library: &Library, reference: &str) -> Vec<String> {
    let routed: BTreeSet<&str> = project
        .board
        .tracks
        .iter()
        .map(|t| t.net.as_str())
        .filter(|n| !n.is_empty())
        .collect();
    footprint_net_names(project, library, reference)
        .into_iter()
        .filter(|n| routed.contains(n.as_str()))
        .collect()
}

pub fn track_length(project: &Project) -> f64 {
    project
        .board
        .tracks
        .iter()
        .flat_map(|t| t.segments())
        .map(|(a, b)| seda_core::dist(a, b))
        .sum()
}

pub fn parse_net_list(value: Option<&str>) -> Vec<String> {
    value
        .map(|s| {
            s.split(',')
                .map(|x| x.trim().to_string())
                .filter(|x| !x.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// Route only `nets` on the current board placement, preserving all other existing copper.
/// Exports a board WITH existing tracks, runs `seda-routing optimize --include-nets`, merges the plan.
pub fn run_incremental_route(
    project: &mut Project,
    library: &Library,
    cfg: &IncrementalConfig,
    nets: &[String],
) -> Result<Value, String> {
    if nets.is_empty() {
        return Err("no nets selected for incremental routing".into());
    }
    std::fs::create_dir_all(&cfg.work_dir)
        .map_err(|e| format!("cannot create {}: {e}", cfg.work_dir.display()))?;
    let inc_dir = cfg.plans_dir.join("incremental");
    std::fs::create_dir_all(&inc_dir)
        .map_err(|e| format!("cannot create {}: {e}", inc_dir.display()))?;
    let work_pcb = cfg.work_dir.join(format!("{}.kicad_pcb", cfg.stem));
    let work_pro = cfg.work_dir.join(format!("{}.kicad_pro", cfg.stem));
    let req_path = cfg.work_dir.join(format!("{}.requirements.json", cfg.stem));
    let plan_path = inc_dir.join(format!("{}.route.json", cfg.stem));
    if plan_path.is_file() {
        let _ = std::fs::remove_file(&plan_path);
    }
    // Export the CURRENT board with existing tracks/vias for incremental routing.
    let mut warnings = write_kicad_pcb(project, library, &work_pcb, true)?;
    write_kicad_pro(project, &work_pro, &cfg.stem)?;
    let (req, req_summary) = build_routing_requirements(project, library);
    let mut req_text = serde_json::to_string_pretty(&req).map_err(|e| e.to_string())?;
    req_text.push('\n');
    std::fs::write(&req_path, req_text)
        .map_err(|e| format!("cannot write {}: {e}", req_path.display()))?;

    let mut args: Vec<String> = vec![
        "optimize".into(),
        work_pcb.to_string_lossy().to_string(),
        "--out-dir".into(),
        inc_dir.to_string_lossy().to_string(),
        "--requirements".into(),
        req_path.to_string_lossy().to_string(),
        "--include-nets".into(),
        nets.join(","),
        "--attempts".into(),
        cfg.attempts.unwrap_or(3).to_string(),
    ];
    if let Some(g) = cfg.grid {
        args.extend(["--grid".into(), g.to_string()]);
    }
    if let Some(p) = cfg.passes {
        args.extend(["--passes".into(), p.to_string()]);
    }
    if let Some(v) = cfg.via_cost {
        args.extend(["--via-cost".into(), v.to_string()]);
    }
    if let Some(sp) = cfg.soft_penalty {
        args.extend(["--soft-penalty".into(), sp.to_string()]);
    }
    if !cfg.plane_layers.is_empty() {
        args.extend(["--plane-layers".into(), cfg.plane_layers.join(",")]);
    }
    if let Some(ob) = &cfg.objective {
        if !ob.trim().is_empty() {
            args.extend(["--objective".into(), ob.clone()]);
        }
    }
    if cfg.rescue {
        args.push("--rescue".into());
    }
    if cfg.skip_zone_nets {
        args.push("--skip-zone-nets".into());
    }
    if cfg.auto_neck_down_all {
        args.push("--auto-neck-down-all".into());
    }
    if cfg.microvias {
        args.push("--microvias".into());
    }
    if let Some(d) = cfg.microvia_diameter {
        args.extend(["--microvia-diameter".into(), d.to_string()]);
    }
    if let Some(d) = cfg.microvia_drill {
        args.extend(["--microvia-drill".into(), d.to_string()]);
    }
    if let Some(p) = &cfg.via_pairs {
        args.extend(["--via-pairs".into(), p.clone()]);
    }
    if cfg.soft_pad_escape {
        args.push("--soft-pad-escape".into());
    }
    if cfg.no_stitch_vias {
        args.push("--no-stitch-vias".into());
    }
    if cfg.no_avoid_plane_voids {
        args.push("--no-avoid-plane-voids".into());
    }
    if cfg.allow_via_in_pad {
        args.push("--allow-via-in-pad".into());
    }
    progress::emit("incremental", "Incremental rerouting");
    let mut cmd = Command::new(&cfg.routing_bin);
    cmd.args(&args);
    let output = progress::run_command(&mut cmd)
        .map_err(|e| format!("failed to run seda-routing {}: {e}", cfg.routing_bin.display()))?;
    let exit_code = output.status.code().unwrap_or(1);
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let stdout_summary: Option<Value> =
        serde_json::from_str(String::from_utf8_lossy(&output.stdout).trim()).ok();
    if !plan_path.is_file() {
        return Err(format!(
            "seda-routing incremental routing produced no plan (exit {exit_code}): {}",
            if stderr.is_empty() { stdout_summary.map(|v| v.to_string()).unwrap_or_default() } else { stderr }
        ));
    }
    let metrics = read_plan_metrics(&plan_path)?;
    if metrics.unrouted > 0 {
        // Never replace existing copper with an incomplete incremental route.
        return incomplete_incremental_report(
            &plan_path,
            nets,
            &args,
            exit_code,
            &stderr,
            stdout_summary,
            metrics,
            &req_summary,
            &warnings,
        );
    }
    progress::check_cancelled()?;
    progress::emit("import", "Applying incremental route");
    let import = import_routing_incremental(project, &plan_path, nets)?;
    warnings.extend(import.warnings.clone());
    Ok(json!({
        "ok": import.unrouted.is_empty(),
        "nets": nets,
        "routing_args": args,
        "routing_exit_code": exit_code,
        "routing_stderr": if stderr.is_empty() { Value::Null } else { json!(stderr) },
        "routing_summary": stdout_summary,
        "plan": plan_path,
        "imported": import,
        "tracks": metrics.tracks,
        "vias": metrics.vias,
        "length_mm": metrics.length_mm,
        "unrouted": metrics.unrouted,
        "requirements_summary": req_summary,
        "warnings": warnings,
    }))
}

/// Build the incomplete incremental routing report without modifying the project:
/// the plan stays on disk for diagnostics and existing copper is untouched.
#[allow(clippy::too_many_arguments)]
fn incomplete_incremental_report(
    plan_path: &Path,
    nets: &[String],
    args: &[String],
    exit_code: i32,
    stderr: &str,
    stdout_summary: Option<Value>,
    metrics: PlanMetrics,
    req_summary: &Value,
    warnings: &[String],
) -> Result<Value, String> {
    let details = read_plan_unrouted_details(plan_path)?;
    let names: Vec<String> = details
        .iter()
        .filter_map(|d| d.get("net").and_then(|n| n.as_str()).map(|s| s.to_string()))
        .collect();
    let display = if names.is_empty() { nets.join(",") } else { names.join(",") };
    let message = format!(
        "incremental routing incomplete ({} unrouted net(s): {display}); existing copper kept",
        metrics.unrouted
    );
    Ok(json!({
        "ok": false,
        "incomplete": true,
        "existing_copper_kept": true,
        "error": message,
        "nets": nets,
        "routing_args": args,
        "routing_exit_code": exit_code,
        "routing_stderr": if stderr.is_empty() { Value::Null } else { json!(stderr) },
        "routing_summary": stdout_summary,
        "plan": plan_path,
        "tracks": metrics.tracks,
        "vias": metrics.vias,
        "length_mm": metrics.length_mm,
        "unrouted": metrics.unrouted,
        "unrouted_details": details,
        "requirements_summary": req_summary,
        "warnings": warnings,
    }))
}

/// Unrouted net names and reasons from an sEDA-Routing route plan JSON.
pub fn read_plan_unrouted(plan_path: &Path) -> Result<Vec<(String, String)>, String> {
    let text = seda_core::read_text_bom(plan_path)?;
    let plan: Value = serde_json::from_str(&text)
        .map_err(|e| format!("invalid sEDA-Routing route plan {}: {e}", plan_path.display()))?;
    let mut out: Vec<(String, String)> = Vec::new();
    if let Some(list) = plan.get("unrouted").and_then(|u| u.as_array()) {
        for u in list {
            let net = u
                .get("net")
                .and_then(|n| n.as_str())
                .or_else(|| u.as_str())
                .unwrap_or("")
                .to_string();
            if net.is_empty() {
                continue;
            }
            let reason = u
                .get("reason")
                .and_then(|r| r.as_str())
                .unwrap_or("")
                .to_string();
            if !out.iter().any(|(n, _)| n == &net) {
                out.push((net, reason));
            }
        }
    }
    Ok(out)
}

/// Classify an sEDA-Routing unrouted reason into a stable diagnostic kind and English hint.
/// Kinds: `pad_access`, `congestion`, `layer_restriction`, `generic`.
pub fn diagnose_unrouted_reason(reason: &str) -> (&'static str, &'static str) {
    let r = reason.to_ascii_lowercase();
    if r.contains("congestion") || r.contains("ripped up") {
        (
            "congestion",
            "Increase passes/attempts or enable fine retry / neck-down rescue, or adjust placement to reduce congestion.",
        )
    } else if r.contains("no path to pad") {
        (
            "pad_access",
            "Try fine retry or auto neck-down, use a smaller grid, or move nearby footprints blocking the pad.",
        )
    } else if r.contains("no pad on")
        || r.contains("no signal-layer access")
        || r.contains("no layer accessible")
        || r.contains("routing layer")
        || r.contains("plane layers")
    {
        (
            "layer_restriction",
            "Check the signal-layer stackup and plane layers, or exclude this net from signal routing.",
        )
    } else {
        (
            "generic",
            "Review placement and routing options, then retry the unrouted nets.",
        )
    }
}

/// Unrouted net diagnostics from an sEDA-Routing route plan JSON:
/// `[{net, reason, kind, hint}]` with deduplicated nets (same order as `read_plan_unrouted`).
pub fn read_plan_unrouted_details(plan_path: &Path) -> Result<Vec<Value>, String> {
    let rows = read_plan_unrouted(plan_path)?;
    Ok(rows
        .into_iter()
        .map(|(net, reason)| {
            let (kind, hint) = diagnose_unrouted_reason(&reason);
            json!({"net": net, "reason": reason, "kind": kind, "hint": hint})
        })
        .collect())
}

/// Metrics parsed from an sEDA-Routing route plan JSON.
#[derive(Debug, Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
pub struct PlanMetrics {
    pub tracks: usize,
    pub vias: usize,
    pub unrouted: usize,
    pub length_mm: f64,
}

pub fn point_xy(v: &Value) -> Option<(f64, f64)> {
    if let Some(arr) = v.as_array() {
        if arr.len() >= 2 {
            return Some((arr[0].as_f64()?, arr[1].as_f64()?));
        }
        return None;
    }
    let o = v.as_object()?;
    Some((
        o.get("x").and_then(|x| x.as_f64())?,
        o.get("y").and_then(|y| y.as_f64())?,
    ))
}

pub fn read_plan_metrics(plan_path: &Path) -> Result<PlanMetrics, String> {
    let text = seda_core::read_text_bom(plan_path)?;
    let plan: Value = serde_json::from_str(&text)
        .map_err(|e| format!("invalid sEDA-Routing route plan {}: {e}", plan_path.display()))?;
    let mut m = PlanMetrics::default();
    if let Some(tracks) = plan.get("tracks").and_then(|t| t.as_array()) {
        m.tracks = tracks.len();
        for t in tracks {
            if let Some(pts) = t.get("points").and_then(|p| p.as_array()) {
                let xy: Vec<(f64, f64)> = pts.iter().filter_map(point_xy).collect();
                for w in xy.windows(2) {
                    let dx = w[1].0 - w[0].0;
                    let dy = w[1].1 - w[0].1;
                    m.length_mm += (dx * dx + dy * dy).sqrt();
                }
            }
        }
    }
    m.vias = plan
        .get("vias")
        .and_then(|v| v.as_array())
        .map(|a| a.len())
        .unwrap_or(0);
    m.unrouted = plan
        .get("unrouted")
        .and_then(|v| v.as_array())
        .map(|a| a.len())
        .unwrap_or(0);
    // Prefer the engine's rounded sum when present.
    if let Some(stats_len) = plan
        .get("stats")
        .and_then(|s| s.get("routed_length_mm"))
        .and_then(|v| v.as_f64())
    {
        if m.unrouted == 0 || plan.get("routes").is_some() {
            m.length_mm = stats_len;
        }
    }
    Ok(m)
}

/// Cost used for joint placement+routing and incremental refinement:
/// completion dominates, then via count, then copper length.
pub fn routing_score(m: &PlanMetrics) -> f64 {
    m.unrouted as f64 * 1_000_000.0 + m.vias as f64 * 5.0 + m.length_mm
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_plan_unrouted_extracts_nets_and_reasons() {
        let dir = std::env::temp_dir().join(format!("seda-unrouted-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("plan.route.json");
        std::fs::write(
            &p,
            r#"{"tracks":[],"vias":[],"unrouted":[{"net":"A","reason":"congestion"},{"net":"B","reason":""},{"net":"A","reason":"dup"}]}"#,
        )
        .unwrap();
        let list = read_plan_unrouted(&p).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0], ("A".to_string(), "congestion".to_string()));
        assert_eq!(list[1].0, "B");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn diagnose_unrouted_reason_classifies_kinds() {
        assert_eq!(
            diagnose_unrouted_reason("congestion cleanup: no path to pad U1.22").0,
            "congestion"
        );
        assert_eq!(
            diagnose_unrouted_reason("ripped up by congestion arbitration").0,
            "congestion"
        );
        assert_eq!(diagnose_unrouted_reason("no path to pad U1.22").0, "pad_access");
        assert_eq!(
            diagnose_unrouted_reason("no pad on a signal layer (pads only on plane layers)").0,
            "layer_restriction"
        );
        assert_eq!(
            diagnose_unrouted_reason(
                "no pad on an allowed routing layer (impedance target layer restriction)"
            )
            .0,
            "layer_restriction"
        );
        assert_eq!(diagnose_unrouted_reason("unknown failure").0, "generic");
    }

    #[test]
    fn read_plan_unrouted_details_adds_kind_and_hint() {
        let dir = std::env::temp_dir().join(format!("seda-unrouted-detail-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("plan.route.json");
        std::fs::write(
            &p,
            r#"{"tracks":[],"vias":[],"unrouted":[{"net":"NRF_IRQ","reason":"congestion cleanup: no path to pad U1.22"},{"net":"X","reason":"no path to pad U2.1"}]}"#,
        )
        .unwrap();
        let details = read_plan_unrouted_details(&p).unwrap();
        assert_eq!(details.len(), 2);
        assert_eq!(details[0]["net"], "NRF_IRQ");
        assert_eq!(details[0]["kind"], "congestion");
        assert!(details[0]["hint"].as_str().unwrap().contains("passes/attempts"));
        assert_eq!(details[1]["kind"], "pad_access");
        assert!(details[1]["hint"].as_str().unwrap().contains("fine retry"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn incomplete_incremental_report_keeps_copper_and_exposes_diagnostics() {
        let dir = std::env::temp_dir().join(format!("seda-inc-report-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let plan = dir.join("inc.route.json");
        std::fs::write(
            &plan,
            r#"{"tracks":[{"net":"NRF_IRQ","layer":0,"width":0.2,"points":[{"x":0,"y":0},{"x":1,"y":0}]}],"vias":[],"unrouted":[{"net":"NRF_IRQ","reason":"congestion cleanup: no path to pad U1.22"}]}"#,
        )
        .unwrap();
        let report = incomplete_incremental_report(
            &plan,
            &["NRF_IRQ".to_string()],
            &["optimize".to_string(), "--include-nets".to_string()],
            0,
            "",
            None,
            PlanMetrics { tracks: 1, vias: 0, unrouted: 1, length_mm: 1.0 },
            &json!({"ok": true}),
            &[],
        )
        .unwrap();
        assert_eq!(report["ok"], false);
        assert_eq!(report["incomplete"], true);
        assert_eq!(report["existing_copper_kept"], true);
        assert!(report["error"].as_str().unwrap().contains("NRF_IRQ"));
        assert!(report["error"].as_str().unwrap().contains("existing copper kept"));
        assert_eq!(report["unrouted_details"][0]["net"], "NRF_IRQ");
        assert_eq!(report["unrouted_details"][0]["kind"], "congestion");
        assert_eq!(report["routing_args"][0], "optimize");
        assert_eq!(report["tracks"], 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
