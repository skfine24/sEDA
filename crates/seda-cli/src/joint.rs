//! Joint placement + routing with routing-driven placement feedback.
//!
//! 1. Candidate placements are produced by sEDA-Routing (`seda-routing plan --stage place`) with different
//!    seeds and each candidate is fully routed by `seda-routing optimize`; candidates are scored by
//!    the ACTUAL routing result (completion first, then via count, then copper length).
//! 2. The best placed+routed candidate is refined: high-wirelength footprints are moved to
//!    nearby candidate positions (towards the centroid of their connected pads or compass
//!    neighbours) and only the affected nets are incrementally re-routed with
//!    `seda-routing optimize --include-nets`; a move is accepted only when the full-board routing
//!    score improves. All other copper is preserved.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::{json, Value};
use seda_cad::{collect_pads, import_routing_plans, import_routing_incremental, pad_net_map, run_drc};
use seda_core::{dist, Project};
use seda_kicad::{write_kicad_pcb, write_kicad_pro};
use seda_library::Library;

use crate::incremental::{
    read_plan_metrics, read_plan_unrouted_details, routed_footprint_nets, routing_score,
    track_length, PlanMetrics,
};
use crate::progress;
use crate::project::{save_project, ProjectCtx};
use crate::route_req::build_routing_requirements;

#[derive(Debug, Clone)]
pub struct JointConfig {
    pub routing_bin: std::path::PathBuf,
    pub work_dir: std::path::PathBuf,
    pub plans_dir: std::path::PathBuf,
    pub stem: String,
    pub grid: Option<f64>,
    pub passes: Option<usize>,
    pub attempts: Option<usize>,
    pub seed: u64,
    pub place_candidates: usize,
    pub place_iterations: Option<usize>,
    pub refine_budget: usize,
    pub via_cost: Option<f64>,
    pub soft_penalty: Option<f64>,
    pub net_weights: BTreeMap<String, f64>,
    pub fixed: Vec<String>,
    pub plane_layers: Vec<String>,
    pub auto_neck_down: bool,
    pub auto_neck_down_all: bool,
    pub microvias: bool,
    pub microvia_diameter: Option<f64>,
    pub microvia_drill: Option<f64>,
    pub via_pairs: Option<String>,
    pub soft_pad_escape: bool,
    pub no_stitch_vias: bool,
    pub no_avoid_plane_voids: bool,
    pub skip_zone_nets: bool,
    pub objective: String,
    pub allow_via_in_pad: bool,
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn export_work(
    project: &Project,
    library: &Library,
    cfg: &JointConfig,
    include_tracks: bool,
) -> Result<(std::path::PathBuf, String), String> {
    std::fs::create_dir_all(&cfg.work_dir)
        .map_err(|e| format!("cannot create {}: {e}", cfg.work_dir.display()))?;
    let work_pcb = cfg.work_dir.join(format!("{}.kicad_pcb", cfg.stem));
    let work_pro = cfg.work_dir.join(format!("{}.kicad_pro", cfg.stem));
    let req_path = cfg.work_dir.join(format!("{}.requirements.json", cfg.stem));
    write_kicad_pcb(project, library, &work_pcb, include_tracks)?;
    write_kicad_pro(project, &work_pro, &cfg.stem)?;
    let (req, _) = build_routing_requirements(project, library);
    let mut text = serde_json::to_string_pretty(&req).map_err(|e| e.to_string())?;
    text.push('\n');
    std::fs::write(&req_path, text)
        .map_err(|e| format!("cannot write {}: {e}", req_path.display()))?;
    Ok((work_pcb, req_path.to_string_lossy().to_string()))
}

fn run_routing_bin(routing_bin: &Path, args: &[String]) -> Result<(i32, String, Option<Value>), String> {
    let mut cmd = std::process::Command::new(routing_bin);
    cmd.args(args);
    let output = progress::run_command(&mut cmd)
        .map_err(|e| format!("failed to run seda-routing {}: {e}", routing_bin.display()))?;
    let code = output.status.code().unwrap_or(1);
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let summary = serde_json::from_str::<Value>(stdout.trim()).ok();
    Ok((code, stderr, summary))
}

fn clear_plan(path: &Path) {
    if path.is_file() {
        let _ = std::fs::remove_file(path);
    }
}

fn net_track_lengths(project: &Project) -> BTreeMap<String, f64> {
    let mut out: BTreeMap<String, f64> = BTreeMap::new();
    for t in &project.board.tracks {
        if t.net.is_empty() {
            continue;
        }
        let len: f64 = t.segments().iter().map(|(a, b)| dist(*a, *b)).sum();
        *out.entry(t.net.clone()).or_insert(0.0) += len;
    }
    out
}

fn inside_outline_bbox(project: &Project, x: f64, y: f64) -> bool {
    match seda_core::polygon_bbox(&project.board.outline) {
        Some(b) => x >= b[0] && x <= b[2] && y >= b[1] && y <= b[3],
        None => true,
    }
}

/// Run the closed-loop joint place-and-route flow on `ctx.project`, save, run native DRC.
pub fn run_joint(
    ctx: &mut ProjectCtx,
    library: &Library,
    cfg: &JointConfig,
) -> Result<(Value, bool), String> {
    let candidates = cfg.place_candidates.max(1);
    let base = ctx.project.clone();
    let mut candidate_reports: Vec<Value> = Vec::new();
    let mut best: Option<(Project, PlanMetrics, f64, usize, Value)> = None;
    let joint_dir = cfg.plans_dir.join("joint");
    std::fs::create_dir_all(&joint_dir)
        .map_err(|e| format!("cannot create {}: {e}", joint_dir.display()))?;

    // Phase A: placement candidates -> full route -> routing score.
    for idx in 0..candidates {
        let mut trial = base.clone();
        let (work_pcb, _) = export_work(&trial, library, cfg, false)?;
        let place_dir = joint_dir.join(format!("place_{idx}"));
        std::fs::create_dir_all(&place_dir)
            .map_err(|e| format!("cannot create {}: {e}", place_dir.display()))?;
        let place_plan = place_dir.join(format!("{}.placement.json", cfg.stem));
        let route_plan = joint_dir
            .join(format!("route_{idx}"))
            .join(format!("{}.route.json", cfg.stem));
        clear_plan(&place_plan);
        clear_plan(&route_plan);
        let mut pargs: Vec<String> = vec![
            "plan".into(),
            work_pcb.to_string_lossy().to_string(),
            "--stage".into(),
            "place".into(),
            "--out-dir".into(),
            place_dir.to_string_lossy().to_string(),
            "--seed".into(),
            (cfg.seed + idx as u64).to_string(),
        ];
        if let Some(g) = cfg.grid {
            pargs.extend(["--grid".into(), g.to_string()]);
        }
        if let Some(pi) = cfg.place_iterations {
            pargs.extend(["--place-iterations".into(), pi.to_string()]);
        }
        for (net, w) in &cfg.net_weights {
            pargs.extend(["--net-weight".into(), format!("{net}={w}")]);
        }
        if !cfg.fixed.is_empty() {
            pargs.extend(["--fixed".into(), cfg.fixed.join(",")]);
        }
        if !cfg.plane_layers.is_empty() {
            pargs.extend(["--plane-layers".into(), cfg.plane_layers.join(",")]);
        }
        if cfg.allow_via_in_pad {
            pargs.push("--allow-via-in-pad".into());
        }
        progress::emit_counts("place", "Placement candidate", idx + 1, candidates);
        let (pexit, perr, psum) = run_routing_bin(&cfg.routing_bin, &pargs)?;
        if !place_plan.is_file() {
            candidate_reports.push(json!({
                "candidate": idx, "ok": false,
                "stage": "place", "routing_exit_code": pexit, "routing_stderr": perr,
                "routing_summary": psum, "routing_args": pargs,
            }));
            continue;
        }
        progress::check_cancelled()?;
        import_routing_plans(&mut trial, Some(&place_plan), None)?;
        // Re-export the placed board (clean) and fully route it.
        let (work_pcb, req_path) = export_work(&trial, library, cfg, false)?;
        let route_dir = joint_dir.join(format!("route_{idx}"));
        std::fs::create_dir_all(&route_dir)
            .map_err(|e| format!("cannot create {}: {e}", route_dir.display()))?;
        let mut rargs: Vec<String> = vec![
            "optimize".into(),
            work_pcb.to_string_lossy().to_string(),
            "--out-dir".into(),
            route_dir.to_string_lossy().to_string(),
            "--seed".into(),
            (cfg.seed + idx as u64).to_string(),
            "--objective".into(),
            if cfg.objective.trim().is_empty() { "completion".into() } else { cfg.objective.clone() },
            "--requirements".into(),
            req_path,
        ];
        if cfg.skip_zone_nets {
            rargs.push("--skip-zone-nets".into());
        }
        if let Some(g) = cfg.grid {
            rargs.extend(["--grid".into(), g.to_string()]);
        }
        if let Some(p) = cfg.passes {
            rargs.extend(["--passes".into(), p.to_string()]);
        }
        if let Some(a) = cfg.attempts {
            rargs.extend(["--attempts".into(), a.to_string()]);
        }
        if let Some(v) = cfg.via_cost {
            rargs.extend(["--via-cost".into(), v.to_string()]);
        }
        if let Some(sp) = cfg.soft_penalty {
            rargs.extend(["--soft-penalty".into(), sp.to_string()]);
        }
        if !cfg.plane_layers.is_empty() {
            rargs.extend(["--plane-layers".into(), cfg.plane_layers.join(",")]);
        }
        if cfg.auto_neck_down {
            rargs.push("--rescue".into());
        }
        if cfg.auto_neck_down_all {
            rargs.push("--auto-neck-down-all".into());
        }
        if cfg.microvias {
            rargs.push("--microvias".into());
        }
        if let Some(d) = cfg.microvia_diameter {
            rargs.extend(["--microvia-diameter".into(), d.to_string()]);
        }
        if let Some(d) = cfg.microvia_drill {
            rargs.extend(["--microvia-drill".into(), d.to_string()]);
        }
        if let Some(p) = &cfg.via_pairs {
            rargs.extend(["--via-pairs".into(), p.clone()]);
        }
        if cfg.soft_pad_escape {
            rargs.push("--soft-pad-escape".into());
        }
        if cfg.no_stitch_vias {
            rargs.push("--no-stitch-vias".into());
        }
        if cfg.no_avoid_plane_voids {
            rargs.push("--no-avoid-plane-voids".into());
        }
        if cfg.allow_via_in_pad {
            rargs.push("--allow-via-in-pad".into());
        }
        progress::emit_counts("route", "Routing candidate", idx + 1, candidates);
        let (rexit, rerr, rsum) = run_routing_bin(&cfg.routing_bin, &rargs)?;
        let route_plan = route_dir.join(format!("{}.route.json", cfg.stem));
        if !route_plan.is_file() {
            candidate_reports.push(json!({
                "candidate": idx, "ok": false,
                "stage": "route", "routing_exit_code": rexit, "routing_stderr": rerr,
                "routing_summary": rsum, "routing_args": rargs,
            }));
            continue;
        }
        let metrics = read_plan_metrics(&route_plan)?;
        let score = routing_score(&metrics);
        progress::check_cancelled()?;
        import_routing_plans(&mut trial, None, Some(&route_plan))?;
        let summary = json!({
            "candidate": idx, "ok": true,
            "seed": cfg.seed + idx as u64,
            "placement_plan": place_plan,
            "route_plan": route_plan,
            "metrics": metrics,
            "score": score,
            "routing_exit_code": rexit,
            "routing_stderr": rerr,
            "routing_summary": rsum,
            "routing_args": rargs,
            "placement_routing_exit_code": pexit,
        });
        candidate_reports.push(summary.clone());
        let better = match &best {
            None => true,
            Some((_, _, bscore, _, _)) => score + 1e-6 < *bscore,
        };
        if better {
            best = Some((trial, metrics, score, idx, summary));
        }
    }
    let Some((best_project, best_metrics, best_score, best_idx, best_summary)) = best else {
        return Err(format!(
            "joint place-and-route: all {candidates} placement candidate(s) failed to produce a route plan"
        ));
    };
    ctx.project = best_project;
    let score_before = best_score;

    // Phase B: routing-driven placement refinement using incremental rerouting.
    let mut eval_count = 0usize;
    let mut accepted_moves = 0usize;
    let mut history: Vec<Value> = Vec::new();
    let mut current_score = best_score;
    let mut current_metrics = best_metrics;
    let mut current_unrouted = best_metrics.unrouted;
    let mut pass_no = 0usize;
    'passes: while cfg.refine_budget > 0 && eval_count < cfg.refine_budget {
        pass_no += 1;
        let net_lengths = net_track_lengths(&ctx.project);
        let pad_net = pad_net_map(&ctx.project, library);
        let mut priorities: Vec<(f64, String)> = Vec::new();
        for fp in &ctx.project.board.footprints {
            if fp.locked || cfg.fixed.iter().any(|f| f == &fp.reference) {
                continue;
            }
            let mut nets: BTreeSet<String> = BTreeSet::new();
            for pad in &fp.pads {
                if let Some(n) = pad_net.get(&(fp.reference.clone(), pad.number.clone())) {
                    if net_lengths.contains_key(n) {
                        nets.insert(n.clone());
                    }
                }
                if let Some(n) = &pad.net {
                    if net_lengths.contains_key(n) {
                        nets.insert(n.clone());
                    }
                }
            }
            let weight: f64 = nets.iter().filter_map(|n| net_lengths.get(n)).sum();
            if weight > 0.0 {
                priorities.push((weight, fp.reference.clone()));
            }
        }
        priorities.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        let mut improved_any = false;
        for (_, reference) in priorities {
            if eval_count >= cfg.refine_budget {
                break 'passes;
            }
            let affected = routed_footprint_nets(&ctx.project, library, &reference);
            if affected.is_empty() {
                continue;
            }
            let Some(fp) = ctx
                .project
                .board
                .footprints
                .iter()
                .find(|f| f.reference == reference)
            else {
                continue;
            };
            let (fx, fy) = (fp.x, fp.y);
            // Connected pad centroid (excluding this footprint).
            let pads = collect_pads(&ctx.project, library);
            let (mut sx, mut sy, mut cn) = (0.0f64, 0.0f64, 0usize);
            for p in &pads {
                if p.reference != reference && affected.contains(&p.net) {
                    sx += p.center.x;
                    sy += p.center.y;
                    cn += 1;
                }
            }
            let step = cfg.grid.map(|g| (g * 2.0).max(0.5)).unwrap_or(1.0);
            let mut offsets: Vec<(f64, f64)> = Vec::new();
            if cn > 0 {
                let cx = sx / cn as f64;
                let cy = sy / cn as f64;
                let dx = cx - fx;
                let dy = cy - fy;
                let d = (dx * dx + dy * dy).sqrt();
                if d > 0.05 {
                    let s = d.min(1.0);
                    offsets.push((round3(dx / d * s), round3(dy / d * s)));
                }
            }
            for (ox, oy) in [
                (step, 0.0),
                (-step, 0.0),
                (0.0, step),
                (0.0, -step),
                (step, step),
                (step, -step),
                (-step, step),
                (-step, -step),
            ] {
                offsets.push((round3(ox), round3(oy)));
            }
            let mut accepted_here = false;
            for (dx, dy) in offsets {
                if eval_count >= cfg.refine_budget {
                    break;
                }
                let nx = round3(fx + dx);
                let ny = round3(fy + dy);
                if !inside_outline_bbox(&ctx.project, nx, ny) {
                    continue;
                }
                let mut trial = ctx.project.clone();
                if let Some(tfp) = trial.board.footprints.iter_mut().find(|f| f.reference == reference) {
                    tfp.x = nx;
                    tfp.y = ny;
                }
                let (work_pcb, req_path) = export_work(&trial, library, cfg, true)?;
                let refine_dir = joint_dir.join(format!("refine_{eval_count}"));
                std::fs::create_dir_all(&refine_dir)
                    .map_err(|e| format!("cannot create {}: {e}", refine_dir.display()))?;
                let refine_plan = refine_dir.join(format!("{}.route.json", cfg.stem));
                clear_plan(&refine_plan);
                let mut args: Vec<String> = vec![
                    "optimize".into(),
                    work_pcb.to_string_lossy().to_string(),
                    "--out-dir".into(),
                    refine_dir.to_string_lossy().to_string(),
                    "--include-nets".into(),
                    affected.join(","),
                    "--requirements".into(),
                    req_path,
                    "--seed".into(),
                    (cfg.seed + eval_count as u64).to_string(),
                    "--attempts".into(),
                    cfg.attempts.unwrap_or(3).max(2).to_string(),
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
                if cfg.auto_neck_down {
                    args.push("--rescue".into());
                }
                if cfg.auto_neck_down_all {
                    args.push("--auto-neck-down-all".into());
                }
                if cfg.skip_zone_nets {
                    args.push("--skip-zone-nets".into());
                }
                args.extend([
                    "--objective".into(),
                    if cfg.objective.trim().is_empty() { "completion".into() } else { cfg.objective.clone() },
                ]);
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
                progress::emit_counts(
                    "refine",
                    "Refinement evaluation",
                    eval_count + 1,
                    cfg.refine_budget.max(1),
                );
                let (_exit, _err, _sum) = run_routing_bin(&cfg.routing_bin, &args)?;
                eval_count += 1;
                if !refine_plan.is_file() {
                    continue;
                }
                let inc_metrics = read_plan_metrics(&refine_plan)?;
                let affected_set: BTreeSet<&str> = affected.iter().map(|s| s.as_str()).collect();
                let kept_len: f64 = trial
                    .board
                    .tracks
                    .iter()
                    .filter(|t| !affected_set.contains(t.net.as_str()))
                    .flat_map(|t| t.segments())
                    .map(|(a, b)| dist(a, b))
                    .sum();
                let kept_tracks = trial
                    .board
                    .tracks
                    .iter()
                    .filter(|t| !affected_set.contains(t.net.as_str()))
                    .count();
                let kept_vias = trial
                    .board
                    .vias
                    .iter()
                    .filter(|v| !affected_set.contains(v.net.as_str()))
                    .count();
                let merged = PlanMetrics {
                    tracks: kept_tracks + inc_metrics.tracks,
                    vias: kept_vias + inc_metrics.vias,
                    unrouted: inc_metrics.unrouted + current_unrouted,
                    length_mm: kept_len + inc_metrics.length_mm,
                };
                let new_score = routing_score(&merged);
                if new_score + 1e-6 < current_score {
                    progress::check_cancelled()?;
                    import_routing_incremental(&mut trial, &refine_plan, &affected)?;
                    // Reject moves that would introduce native DRC errors (overlap, clearance, ...).
                    if !run_drc(&trial, library).ok {
                        continue;
                    }
                    ctx.project = trial;
                    history.push(json!({
                        "pass": pass_no,
                        "reference": reference,
                        "from": [fx, fy],
                        "to": [nx, ny],
                        "nets": affected,
                        "score_before": current_score,
                        "score_after": new_score,
                        "metrics_before": current_metrics,
                        "metrics_after": merged,
                        "plan": refine_plan,
                        "routing_args": args,
                    }));
                    current_score = new_score;
                    current_metrics = merged;
                    current_unrouted = merged.unrouted;
                    accepted_moves += 1;
                    improved_any = true;
                    accepted_here = true;
                    break;
                }
            }
            let _ = accepted_here;
        }
        if !improved_any {
            break;
        }
    }

    // Save native + KiCad mirrors, run native DRC on the final joint result.
    progress::check_cancelled()?;
    progress::emit("import", "Saving and running DRC");
    let save = save_project(ctx)?;
    let drc = run_drc(&ctx.project, library);
    let final_metrics = PlanMetrics {
        tracks: ctx.project.board.tracks.len(),
        vias: ctx.project.board.vias.len(),
        unrouted: current_unrouted,
        length_mm: track_length(&ctx.project),
    };
    let ok = current_unrouted == 0 && drc.ok;
    // Unrouted diagnostics come from the best routed candidate plan; accepted refinement
    // moves only re-route already routed nets (the unrouted count carries over unchanged).
    let unrouted_details: Vec<Value> = best_summary
        .get("route_plan")
        .and_then(|p| p.as_str())
        .map(std::path::PathBuf::from)
        .and_then(|p| read_plan_unrouted_details(&p).ok())
        .unwrap_or_default();
    let report = json!({
        "ok": ok,
        "mode": "joint",
        "placement": {
            "candidates_requested": candidates,
            "best_candidate": best_idx,
            "candidates": candidate_reports,
            "best": best_summary,
        },
        "refinement": {
            "budget": cfg.refine_budget,
            "evaluated": eval_count,
            "accepted": accepted_moves,
            "score_before": score_before,
            "score_after": current_score,
            "score_delta": current_score - score_before,
            "history": history,
        },
        "final": {
            "metrics": final_metrics,
            "score": routing_score(&final_metrics),
            "unrouted_details": unrouted_details,
        },
        "drc": {
            "ok": drc.ok,
            "errors": drc.errors,
            "checks": drc.checks.iter().map(|c| json!({"name": c.name, "ok": c.ok, "detail": c.detail})).collect::<Vec<_>>(),
            "warnings": drc.warnings,
        },
        "save": save,
    });
    Ok((report, ok))
}
