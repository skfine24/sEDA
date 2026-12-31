//! `seda-routing` command line interface for sEDA-Routing.
#![recursion_limit = "256"]

mod mcp;
mod serve;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use clap::{Args, Parser, Subcommand};
use serde::de::DeserializeOwned;
use serde::Serialize;
use seda_routing_core::{
    compile_rules, polygon_area, width_feasibility_warnings, Board, PlacementPlan, Requirements,
    RoutePlan, RouteRules,
};
use seda_routing_kicad::kicad_cli::{discover_kicad_cli, DrcSummary};
use seda_routing_kicad::{export_and_compare_netlist, parse_board_file};
use seda_routing_place::{place_board, PlaceOptions};
use seda_routing_route::{route_board, RouteOptions};
use seda_routing_validate::{check_connectivity, validate_plan, ValidationReport};

const APPLY_SCRIPT: &str = include_str!("../../../scripts/apply_plan.py");

/// True when the parent sEDA process requested streamed progress events.
fn routing_progress_enabled() -> bool {
    std::env::var("SEDA_ROUTING_PROGRESS")
        .map(|v| {
            let t = v.trim();
            t == "1" || t.eq_ignore_ascii_case("true") || t.eq_ignore_ascii_case("yes")
        })
        .unwrap_or(false)
}

/// Format one `@@SEDA_PROGRESS@@` line understood by `seda serve`'s `/api/route` stream.
fn routing_progress_line(stage: &str, detail: &str, current: usize, total: usize) -> String {
    let ev = serde_json::json!({
        "type": "progress",
        "stage": stage,
        "detail": detail,
        "current": current,
        "total": total,
        "elapsed_ms": 0,
    });
    format!("@@SEDA_PROGRESS@@ {ev}")
}

fn emit_routing_progress(stage: &str, detail: &str, current: usize, total: usize) {
    if !routing_progress_enabled() {
        return;
    }
    eprintln!("{}", routing_progress_line(stage, detail, current, total));
}

#[derive(Parser)]
#[command(name = "seda-routing", version, about = "sEDA-Routing: Rust 3D placement and routing engine for KiCad 9/10/11")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Step 1-2: board outline, fixed parts, stackup, nets and schematic parity.
    Inspect(InspectArgs),
    /// Step 3: compile per-net width/clearance/via rules.
    Rules(RulesArgs),
    /// Steps 4-6: produce placement and routing plans (never edits the board).
    Plan(PlanArgs),
    /// Multi-strategy routing: try full-width and neck-down/grid candidates, pick the best.
    Optimize(OptimizeArgs),
    /// Markdown before/after comparison report from plan JSON files.
    Report(ReportArgs),
    /// Step 8: validate plans in-engine, with optional KiCad DRC.
    Verify(VerifyArgs),
    /// Step 7: apply plans to the real board via KiCad's pcbnew (confirm required).
    Apply(ApplyArgs),
    /// Write the parsed `Board3D` JSON (schema seda-routing/1) for inspection/tests.
    Dump(DumpArgs),
    /// Serve the embedded 3D WebGL viewer (smooth orbit/zoom, layer explosion, route reveal).
    Serve(serve::ServeArgs),
    /// Run the dedicated sEDA-Routing MCP server on stdio (JSON-RPC, tools capability).
    Mcp,
    /// Show detected KiCad CLI / pcbnew Python and embedded assets.
    Doctor,
}

#[derive(Args)]
struct DumpArgs {
    board: PathBuf,
    #[arg(long)]
    out: PathBuf,
}

#[derive(Args)]
struct InspectArgs {
    board: PathBuf,
    #[arg(long)]
    schematic: Option<PathBuf>,
    #[arg(long)]
    fixed: Option<String>,
    #[arg(long)]
    out: Option<PathBuf>,
}

#[derive(Args)]
struct RulesArgs {
    board: PathBuf,
    #[arg(long)]
    requirements: Option<PathBuf>,
    #[arg(long)]
    plane_layers: Option<String>,
    #[arg(long)]
    out: Option<PathBuf>,
}

#[derive(Args)]
struct PlanArgs {
    board: PathBuf,
    #[arg(long)]
    rules: Option<PathBuf>,
    #[arg(long)]
    requirements: Option<PathBuf>,
    #[arg(long)]
    plane_layers: Option<String>,
    #[arg(long)]
    schematic: Option<PathBuf>,
    #[arg(long)]
    fixed: Option<String>,
    /// Plan stage: all | place | route. Omitted = all for unrouted boards,
    /// route only for boards that already contain tracks/vias.
    #[arg(long)]
    stage: Option<String>,
    #[arg(long, default_value = "plans")]
    out_dir: PathBuf,
    #[arg(long)]
    grid: Option<f64>,
    /// Grid lattice offset in grid-cell fractions, e.g. "0.5,0" or "0.5,0.5".
    #[arg(long)]
    grid_offset_cells: Option<String>,
    /// Extra cost factor for moves perpendicular to a layer's preferred direction (1.0 = off).
    #[arg(long)]
    direction_penalty: Option<f64>,
    /// Allow free layer changes inside own through-hole pads (fewer vias, experimental).
    #[arg(long)]
    pth_transitions: bool,
    #[arg(long, default_value_t = 1)]
    seed: u64,
    #[arg(long)]
    place_iterations: Option<usize>,
    #[arg(long)]
    max_height: Option<f64>,
    /// Courtyard gap in mm (default 0.25, or project.json placement.margin_mm).
    #[arg(long)]
    margin: Option<f64>,
    /// HPWL cost per mm a footprint is displaced (default 0.05).
    #[arg(long)]
    place_displacement_weight: Option<f64>,
    /// Per-net placement HPWL weight multiplier, repeatable: --net-weight RF=4.0
    #[arg(long = "net-weight", value_name = "NET=WEIGHT")]
    net_weights: Vec<String>,
    /// Congestion passes (default 12, or project.json routing.route_passes).
    #[arg(long)]
    route_passes: Option<usize>,
    /// Via cost in grid steps (default 12.0, or project.json routing.via_cost).
    #[arg(long)]
    via_cost: Option<f64>,
    /// Soft obstruction cost (default 40.0, or project.json routing.soft_penalty).
    #[arg(long)]
    soft_penalty: Option<f64>,
    /// History cost added to conflicting nodes per pass.
    #[arg(long, default_value_t = 1.0)]
    history_increment: f64,
    /// Multiplier applied to accumulated history cost in A*.
    #[arg(long, default_value_t = 0.5)]
    history_weight: f64,
    /// Present-congestion penalty growth per pass.
    #[arg(long, default_value_t = 0.35)]
    present_growth: f64,
    /// Seeded net-order attempts (default 3, or project.json routing.attempts).
    #[arg(long)]
    attempts: Option<usize>,
    #[arg(long)]
    max_cells: Option<usize>,
    #[arg(long)]
    max_expansions: Option<usize>,
    #[arg(long)]
    no_skip_existing: bool,
    /// Incremental routing: comma-separated net names or glob patterns to
    /// (re-)route; matching nets replace their existing copper, all other
    /// existing copper is preserved.
    #[arg(long)]
    include_nets: Option<String>,
    /// Comma-separated net names or glob patterns to exclude from routing.
    #[arg(long)]
    exclude_nets: Option<String>,
    /// After routing, retry still-unrouted nets on a half-size grid around the kept copper.
    #[arg(long)]
    fine_retry: bool,
    /// Optional neck-down floor in mm: still-unrouted nets are retried at this
    /// width (validation accepts the floor and reports the affected nets).
    #[arg(long)]
    neck_down_width: Option<f64>,
    /// Apply the neck-down width to every net from the start (global width cap).
    #[arg(long)]
    neck_down_all: bool,
    /// Automatically retry unrouted nets at a narrower width (60% of netclass,
    /// at least 0.15 mm) without needing --neck-down-width.
    #[arg(long)]
    auto_neck_down: bool,
    /// Optional JSON map { "REF": height_mm } used for footprints without a
    /// readable STEP 3D model (placement 3D collision / height limits).
    #[arg(long)]
    height_map: Option<PathBuf>,
    /// Leave nets with copper zones to the pour instead of routing them as tracks.
    #[arg(long)]
    skip_zone_nets: bool,
    /// Disable automatic plane-net return/stitching vias near critical-net vias.
    #[arg(long)]
    no_stitch_vias: bool,
    /// Experimental: allow soft pad-escape anchors during congestion passes
    /// (more dense-board completion at higher runtime).
    #[arg(long)]
    soft_pad_escape: bool,
    /// When nets remain unrouted, retry a full-board route with a global
    /// neck-down width cap (auto floor, then board minimum track width) and
    /// keep the candidate with fewer unrouted nets.
    #[arg(long)]
    auto_neck_down_all: bool,
    /// Allow adjacent-layer microvia transitions (laser microvias).
    #[arg(long)]
    microvias: bool,
    /// Optional microvia diameter override in mm (default derived from rule).
    #[arg(long)]
    microvia_diameter: Option<f64>,
    /// Optional microvia drill override in mm (default derived from rule).
    #[arg(long)]
    microvia_drill: Option<f64>,
    /// Additional blind/buried via layer pairs, comma-separated LAYER:LAYER
    /// (e.g. "F.Cu:In1.Cu,B.Cu:In3.Cu").
    #[arg(long)]
    via_pairs: Option<String>,
    /// Do not keep impedance/diff-pair tracks off uncovered reference-plane voids.
    #[arg(long)]
    no_avoid_plane_voids: bool,
    /// Allow placing vias inside SMD pads (default avoids via-in-pad to prevent
    /// solder wicking during reflow; enable only for filled/capped via processes).
    #[arg(long)]
    allow_via_in_pad: bool,
}

#[derive(Args)]
struct ReportArgs {
    board: PathBuf,
    /// Directory containing <stem>.placement.json / .route.json / .validation.json.
    #[arg(long, default_value = ".")]
    plans: PathBuf,
    #[arg(long)]
    out: Option<PathBuf>,
    /// Include kicad-cli DRC summary of the on-disk board.
    #[arg(long)]
    drc: bool,
}

#[derive(Args)]
struct OptimizeArgs {
    board: PathBuf,
    #[arg(long)]
    rules: Option<PathBuf>,
    #[arg(long)]
    requirements: Option<PathBuf>,
    #[arg(long)]
    plane_layers: Option<String>,
    #[arg(long)]
    schematic: Option<PathBuf>,
    #[arg(long, default_value = "plans-opt")]
    out_dir: PathBuf,
    #[arg(long, default_value_t = 1)]
    seed: u64,
    #[arg(long)]
    passes: Option<usize>,
    #[arg(long)]
    attempts: Option<usize>,
    #[arg(long)]
    grid: Option<f64>,
    /// Comma list of grids to try (overrides --grid).
    #[arg(long)]
    grids: Option<String>,
    /// Comma list of neck-down width caps tried in addition to full netclass width.
    #[arg(long, default_value = "0.3,0.25")]
    neck_caps: String,
    /// Additional seeds to try (in addition to --seed), e.g. "2,3".
    #[arg(long)]
    seeds: Option<String>,
    /// Also try a rescued variant per (width, grid, seed): fine-grid retry plus
    /// neck-down rescue of remaining nets.
    #[arg(long)]
    rescue: bool,
    /// When nets remain unrouted, retry the candidate with a full-board global
    /// neck-down width cap (auto floor, then board minimum track width) and keep
    /// the version with fewer unrouted nets.
    #[arg(long)]
    auto_neck_down_all: bool,
    /// completion | width | vias
    #[arg(long, default_value = "completion")]
    objective: String,
    #[arg(long, default_value_t = 12.0)]
    via_cost: f64,
    /// Comma list of via costs in grid steps to sweep, e.g. "12,30" (overrides --via-cost).
    #[arg(long)]
    via_costs: Option<String>,
    #[arg(long, default_value_t = 40.0)]
    soft_penalty: f64,
    #[arg(long)]
    skip_zone_nets: bool,
    /// Re-route nets that already have tracks/vias instead of skipping them.
    #[arg(long)]
    no_skip_existing: bool,
    /// Incremental optimization: comma-separated net names or glob patterns to
    /// re-route; matching existing copper is replaced, other nets are preserved.
    #[arg(long)]
    include_nets: Option<String>,
    /// Comma-separated net names or glob patterns to exclude from routing.
    #[arg(long)]
    exclude_nets: Option<String>,
    /// Disable automatic plane-net return/stitching vias near critical-net vias.
    #[arg(long)]
    no_stitch_vias: bool,
    /// Experimental: allow soft pad-escape anchors during congestion passes.
    #[arg(long)]
    soft_pad_escape: bool,
    /// Allow adjacent-layer microvia transitions (laser microvias).
    #[arg(long)]
    microvias: bool,
    /// Optional microvia diameter override in mm.
    #[arg(long)]
    microvia_diameter: Option<f64>,
    /// Optional microvia drill override in mm.
    #[arg(long)]
    microvia_drill: Option<f64>,
    /// Additional blind/buried via layer pairs, comma-separated LAYER:LAYER.
    #[arg(long)]
    via_pairs: Option<String>,
    /// Do not keep impedance/diff-pair tracks off uncovered reference-plane voids.
    #[arg(long)]
    no_avoid_plane_voids: bool,
    /// Allow placing vias inside SMD pads (default avoids via-in-pad to prevent
    /// solder wicking during reflow; enable only for filled/capped via processes).
    #[arg(long)]
    allow_via_in_pad: bool,
}

#[derive(Serialize, Clone)]
struct OptimizeCandidate {
    name: String,
    width_cap_mm: Option<f64>,
    grid_mm: f64,
    via_cost: f64,
    dir: String,
    routed: usize,
    unrouted: usize,
    tracks: usize,
    vias: usize,
    length_mm: f64,
    neck_nets: usize,
    width_loss_mm2: f64,
    validation_ok: bool,
    hard_ok: bool,
    passes: usize,
}

/// Copper metrics for the existing board restricted to the nets a plan
/// replaces, comparable with candidate route stats.
#[derive(Serialize, Clone)]
struct OptimizeBaseline {
    scope_nets: usize,
    routed: usize,
    unrouted: usize,
    tracks: usize,
    vias: usize,
    length_mm: f64,
}

#[derive(Serialize, Clone)]
struct OptimizeComparison {
    objective: String,
    existing: OptimizeBaseline,
    candidate: OptimizeBaseline,
    delta_unrouted: i64,
    delta_vias: i64,
    delta_tracks: i64,
    delta_length_mm: f64,
    existing_better: bool,
    recommendation: String,
}

fn compare_existing_plan(
    board: &Board,
    plan: &RoutePlan,
    best_candidate: &OptimizeCandidate,
    objective: &str,
) -> Option<OptimizeComparison> {
    use std::collections::BTreeSet;
    let mut scope: BTreeSet<&str> = plan
        .replaced_nets
        .iter()
        .map(|s| s.as_str())
        .collect();
    if scope.is_empty() {
        scope.extend(plan.tracks.iter().map(|t| t.net.as_str()));
        scope.extend(plan.vias.iter().map(|v| v.net.as_str()));
    }
    if scope.is_empty() {
        return None;
    }
    let conn = check_connectivity(board, true);
    let mut routed = 0usize;
    let mut scoped_conn_nets = 0usize;
    for c in &conn {
        if scope.contains(c.net.as_str()) {
            scoped_conn_nets += 1;
            if c.connected {
                routed += 1;
            }
        }
    }
    let scope_nets = if scoped_conn_nets > 0 {
        scoped_conn_nets
    } else {
        scope.len()
    };
    let existing_tracks: Vec<&seda_routing_core::Track> = board
        .tracks
        .iter()
        .filter(|t| scope.contains(t.net.as_str()))
        .collect();
    let existing_vias = board
        .vias
        .iter()
        .filter(|v| scope.contains(v.net.as_str()))
        .count();
    let existing_len: f64 = existing_tracks
        .iter()
        .flat_map(|t| t.segments())
        .map(|(a, b)| seda_routing_core::dist(a, b))
        .sum();
    let existing_len_mm = if existing_len.abs() < 5e-4 {
        0.0
    } else {
        (existing_len * 1000.0).round() / 1000.0
    };
    let existing = OptimizeBaseline {
        scope_nets,
        routed,
        unrouted: scope_nets.saturating_sub(routed),
        tracks: existing_tracks.len(),
        vias: existing_vias,
        length_mm: existing_len_mm,
    };
    let candidate = OptimizeBaseline {
        scope_nets: plan.replaced_nets.len().max(best_candidate.routed + best_candidate.unrouted),
        routed: best_candidate.routed,
        unrouted: best_candidate.unrouted,
        tracks: best_candidate.tracks,
        vias: best_candidate.vias,
        length_mm: best_candidate.length_mm,
    };
    let existing_cand = OptimizeCandidate {
        name: "existing".into(),
        width_cap_mm: None,
        grid_mm: plan.grid_mm,
        via_cost: 0.0,
        dir: String::new(),
        routed: existing.routed,
        unrouted: existing.unrouted,
        tracks: existing.tracks,
        vias: existing.vias,
        length_mm: existing.length_mm,
        neck_nets: 0,
        width_loss_mm2: 0.0,
        validation_ok: true,
        hard_ok: true,
        passes: 0,
    };
    let existing_better = optimize_score(&existing_cand, objective)
        < optimize_score(best_candidate, objective);
    let delta_unrouted = candidate.unrouted as i64 - existing.unrouted as i64;
    let delta_vias = candidate.vias as i64 - existing.vias as i64;
    let delta_tracks = candidate.tracks as i64 - existing.tracks as i64;
    let delta_length_mm =
        ((candidate.length_mm - existing.length_mm) * 1000.0).round() / 1000.0;
    Some(OptimizeComparison {
        objective: objective.to_string(),
        existing,
        candidate,
        delta_unrouted,
        delta_vias,
        delta_tracks,
        delta_length_mm,
        existing_better,
        recommendation: if existing_better {
            "keep_existing_or_review_candidates".into()
        } else {
            "candidate_improves_existing".into()
        },
    })
}

#[derive(Serialize)]
struct OptimizeSummary {
    ok: bool,
    objective: String,
    board: String,
    out_dir: String,
    best: String,
    best_files: Vec<String>,
    candidates: Vec<OptimizeCandidate>,
    validation: Option<ValidationReport>,
    netlist: Option<seda_routing_kicad::netlist::NetlistComparison>,
    #[serde(default)]
    include_nets: Vec<String>,
    #[serde(default)]
    exclude_nets: Vec<String>,
    /// Existing-copper baseline restricted to the plan's replaced nets (present
    /// when the board already had copper on those nets).
    #[serde(default)]
    comparison: Option<OptimizeComparison>,
}

#[derive(Args)]
struct VerifyArgs {
    board: PathBuf,
    #[arg(long)]
    rules: Option<PathBuf>,
    #[arg(long)]
    requirements: Option<PathBuf>,
    #[arg(long)]
    plane_layers: Option<String>,
    #[arg(long)]
    placement: Option<PathBuf>,
    #[arg(long)]
    route: Option<PathBuf>,
    #[arg(long)]
    schematic: Option<PathBuf>,
    #[arg(long)]
    fixed: Option<String>,
    /// Run kicad-cli DRC on the on-disk board (use after `apply`).
    #[arg(long)]
    drc: bool,
    /// Optional neck-down floor in mm (must match the value used for the plan).
    #[arg(long)]
    neck_down_width: Option<f64>,
    /// Allow vias whose drill hole overlaps SMD pad copper (filled/capped vias only).
    #[arg(long)]
    allow_via_in_pad: bool,
    #[arg(long)]
    out: Option<PathBuf>,
}

#[derive(Args)]
struct ApplyArgs {
    board: PathBuf,
    #[arg(long)]
    placement: Option<PathBuf>,
    #[arg(long)]
    route: Option<PathBuf>,
    #[arg(long)]
    confirm: bool,
    #[arg(long)]
    no_refill: bool,
    #[arg(long)]
    no_backup: bool,
    /// Run kicad-cli DRC right after applying; roll back from the backup if
    /// DRC errors/unconnected/parity items are found.
    #[arg(long)]
    verify: bool,
    /// Set every zone's island removal mode to ALWAYS before refilling so
    /// isolated copper islands are removed (reported in zone_fills).
    #[arg(long)]
    clean_islands: bool,
}

fn parse_list(value: &Option<String>) -> Vec<String> {
    value
        .as_deref()
        .map(|s| {
            s.split(',')
                .map(|part| part.trim().to_string())
                .filter(|part| !part.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    // Tolerate a UTF-8 BOM produced by Windows editors / PowerShell.
    let text = text.trim_start_matches('\u{feff}');
    serde_json::from_str(text).map_err(|e| format!("invalid JSON in {}: {e}", path.display()))
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    std::fs::write(path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// Remove exact duplicate planned vias (same net/location/size/layers) that can
/// arise when rescue passes merge with an existing plan.
fn dedup_plan_vias(plan: &mut RoutePlan) {
    let mut seen = std::collections::BTreeSet::new();
    plan.vias.retain(|v| {
        seen.insert((
            v.net.clone(),
            (v.x * 1e6).round() as i64,
            (v.y * 1e6).round() as i64,
            (v.diameter * 1e6).round() as i64,
            (v.drill * 1e6).round() as i64,
            v.layers.clone(),
        ))
    });
}

/// Merge a rescue routing pass (fine retry / neck-down) into the main plan and
/// recompute statistics. Returns the number of rescued nets.
fn merge_extra_plan(plan: &mut RoutePlan, extra: RoutePlan) -> usize {
    let rescued = extra.stats.nets_routed;
    if rescued == 0 {
        return 0;
    }
    plan.tracks.extend(extra.tracks);
    plan.vias.extend(extra.vias);
    dedup_plan_vias(plan);
    plan.unrouted = extra.unrouted;
    plan.stats.nets_routed += rescued;
    plan.stats.nets_unrouted = plan.unrouted.len();
    plan.stats.tracks = plan.tracks.len();
    plan.stats.vias = plan.vias.len();
    plan.stats.routed_length_mm = plan
        .tracks
        .iter()
        .flat_map(|t| t.segments())
        .map(|(a, b)| seda_routing_core::dist(a, b))
        .sum();
    plan.stats.net_lengths_mm.clear();
    for t in &plan.tracks {
        let len: f64 = t
            .segments()
            .into_iter()
            .map(|(a, b)| seda_routing_core::dist(a, b))
            .sum();
        *plan
            .stats
            .net_lengths_mm
            .entry(t.net.clone())
            .or_insert(0.0) += len;
    }
    for v in plan.stats.net_lengths_mm.values_mut() {
        *v = (*v * 1000.0).round() / 1000.0;
    }
    rescued
}

fn plan_unrouted_score(plan: &RoutePlan) -> (usize, usize, i64) {
    (
        plan.unrouted.len(),
        plan.vias.len(),
        (plan.stats.routed_length_mm * 1000.0).round() as i64,
    )
}

/// When nets remain unrouted, try full-board routing passes with a global
/// neck-down width cap (starting at the auto floor and stepping down to the
/// board minimum track width). Protected nets keep their full width in the
/// router. A candidate replaces the current plan only when it has fewer
/// unrouted nets (then fewer vias, then shorter length).
fn auto_neck_down_all_retry(
    effective: &Board,
    rules: &mut RouteRules,
    ropts: &RouteOptions,
    plan: &mut RoutePlan,
) -> bool {
    if plan.unrouted.is_empty() {
        return false;
    }
    let auto_floor = rules.neck_down_width_mm.unwrap_or_else(|| {
        let raw = ((rules.default.width_mm * 0.6).max(0.15)).min(rules.default.width_mm);
        (((raw * 20.0).round() / 20.0).max(0.05)).min(rules.default.width_mm)
    });
    let auto_floor = ((auto_floor * 100.0).round() / 100.0).max(0.05);
    let min_floor = ((effective.rules.min_track_width.max(0.05)) * 100.0).ceil() / 100.0;
    let mut floors = vec![auto_floor];
    if (min_floor - auto_floor).abs() > 1e-6 {
        floors.push(min_floor);
    }
    let mut best_score = plan_unrouted_score(plan);
    let mut changed = false;
    for floor in floors {
        let mut cand_rules = rules.clone();
        cand_rules.neck_down_width_mm = Some(floor);
        cand_rules.notes.push(format!(
            "auto neck-down-all candidate: global width cap {:.3} mm",
            floor
        ));
        let mut cand_opts = ropts.clone();
        cand_opts.max_width_mm = Some(floor);
        cand_opts.attempts = 1;
        match route_board(effective, &cand_rules, &cand_opts) {
            Ok(mut cand) => {
                let score = plan_unrouted_score(&cand);
                eprintln!(
                    "auto neck-down-all candidate ({:.3} mm): {}/{} nets routed, {} unrouted, {} vias",
                    floor,
                    cand.stats.nets_routed,
                    cand.stats.nets_total,
                    cand.unrouted.len(),
                    cand.vias.len()
                );
                if score < best_score {
                    cand.warnings.push(format!(
                        "auto neck-down-all: global width cap {:.3} mm selected ({} unrouted -> {})",
                        floor,
                        plan.unrouted.len(),
                        cand.unrouted.len()
                    ));
                    best_score = score;
                    *plan = cand;
                    *rules = cand_rules;
                    changed = true;
                    if plan.unrouted.is_empty() {
                        break;
                    }
                }
            }
            Err(e) => {
                eprintln!(
                    "note: auto neck-down-all candidate ({:.3} mm) failed: {e}",
                    floor
                );
            }
        }
    }
    changed
}

/// Board state after the kept plan is applied: old copper of nets replaced by
/// the plan is removed and the plan copper is added (same semantics as apply
/// and validation), so rescue passes see the kept plan without stale copper.
fn board_with_kept_plan(base: &Board, plan: &RoutePlan) -> Board {
    let mut out = base.clone();
    let mut replaced: std::collections::BTreeSet<String> =
        plan.replaced_nets.iter().cloned().collect();
    replaced.extend(plan.tracks.iter().map(|t| t.net.clone()));
    replaced.extend(plan.vias.iter().map(|v| v.net.clone()));
    out.tracks.retain(|t| !replaced.contains(&t.net));
    out.vias.retain(|v| !replaced.contains(&v.net));
    out.tracks.extend(plan.tracks.iter().cloned());
    out.vias.extend(plan.vias.iter().cloned());
    out
}

/// Retry still-unrouted nets at the neck-down width, keeping all existing plan
/// copper as committed obstacles.
fn neck_down_rescue(
    effective: &Board,
    rules: &RouteRules,
    plan: &mut RoutePlan,
    ropts: &RouteOptions,
    nw: f64,
) -> bool {
    if plan.unrouted.is_empty() {
        return false;
    }
    let missing: Vec<String> = plan.unrouted.iter().map(|u| u.net.clone()).collect();
    let protected: Vec<&String> = missing
        .iter()
        .filter(|n| rules.is_neck_down_protected(n))
        .collect();
    if !protected.is_empty() {
        let names: Vec<&str> = protected.iter().map(|n| n.as_str()).collect();
        plan.warnings.push(format!(
            "neck-down skipped protected net(s): {}",
            names.join(", ")
        ));
    }
    let mut narrow_rules = rules.clone();
    let mut any = false;
    for name in &missing {
        if rules.is_neck_down_protected(name) {
            continue;
        }
        if let Some(r) = narrow_rules.nets.get_mut(name) {
            if r.width_mm > nw + 1e-9 {
                r.width_mm = nw;
                any = true;
            }
        }
    }
    if !any {
        return false;
    }
    let augmented = board_with_kept_plan(effective, plan);
    let mut o = ropts.clone();
    o.attempts = 1;
    o.seed = ropts.seed.wrapping_add(211);
    // Route only the still-missing nets; the kept plan copper of other nets
    // must not be re-routed (that would duplicate vias/tracks after merge).
    o.include_nets = missing;
    o.skip_existing = true;
    match route_board(&augmented, &narrow_rules, &o) {
        Ok(extra) => {
            let rescued = merge_extra_plan(plan, extra);
            if rescued > 0 {
                plan.warnings.push(format!(
                    "neck-down (floor {:.3} mm) rescued {rescued} net(s)",
                    nw
                ));
                true
            } else {
                false
            }
        }
        Err(_) => false,
    }
}

fn load_rules(
    board: &Board,
    rules_path: &Option<PathBuf>,
    requirements_path: &Option<PathBuf>,
    plane_layers: &[String],
    skip_zone_nets: Option<bool>,
    project: Option<&seda_routing_kicad::config::ProjectPaths>,
) -> Result<(RouteRules, Vec<String>), String> {
    use seda_routing_kicad::config;

    if let Some(path) = rules_path {
        let rules: RouteRules = read_json(path)?;
        if !rules.board_revision.is_empty() && rules.board_revision != board.revision {
            return Err(
                "rule table board_revision does not match the board; regenerate rules".into(),
            );
        }
        let feasibility = width_feasibility_warnings(board, &rules);
        return Ok((rules, feasibility));
    }
    // Base requirements: CLI file wins, else the project config's requirements_file.
    let mut req: Requirements = match requirements_path {
        Some(path) => read_json(path)?,
        None => match project {
            Some(pp) => match &pp.config.requirements_file {
                Some(rel) => {
                    let p = pp.config_dir.join(rel);
                    if !p.is_file() {
                        return Err(format!(
                            "project requirements file not found: {}",
                            p.display()
                        ));
                    }
                    read_json(&p)?
                }
                None => Requirements::default(),
            },
            None => Requirements::default(),
        },
    };
    if let Some(flag) = skip_zone_nets {
        req.skip_zone_nets = flag;
    }

    // Skill packs listed in .seda-routing/skills/index.json (filtered by board layers).
    let (packs, applied, skill_warnings) = match project {
        Some(pp) => config::load_skill_packs(pp, board.copper_layers.len())?,
        None => (Vec::new(), Vec::new(), Vec::new()),
    };
    let mut extra_notes = config::merge_skill_rules(&mut req, &packs);

    // Plane layers: CLI override, else project config + skill declarations.
    let plane_names: Vec<String> = if plane_layers.is_empty() {
        config::collect_plane_layers(project.map(|p| &p.config), &packs)
    } else {
        plane_layers.to_vec()
    };
    let mut rules = compile_rules(board, &req, &plane_names);
    extra_notes.extend(config::apply_skill_checks(&mut rules, &packs));
    rules.applied_skills = applied;
    rules.notes.extend(skill_warnings);
    rules.notes.extend(extra_notes);
    if let Some(pp) = project {
        rules.notes.push(format!(
            "project config applied: {}",
            pp.config_dir.join("project.json").display()
        ));
    }
    for w in &board.warnings {
        if w.starts_with("kicad_pro") {
            rules.notes.push(w.clone());
        }
    }
    rules.notes.push(format!(
        "skip_zone_nets = {} ({})",
        req.skip_zone_nets,
        if skip_zone_nets.is_some() {
            "CLI flag overrides requirements file"
        } else {
            "from requirements file or default"
        }
    ));
    let feasibility = width_feasibility_warnings(board, &rules);
    Ok((rules, feasibility))
}

fn cmd_inspect(args: InspectArgs) -> i32 {
    let board = match parse_board_file(&args.board) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("error: {e}");
            return 1;
        }
    };
    let fixed_explicit = parse_list(&args.fixed);
    let fixed: Vec<FixedInfo> = board
        .footprints
        .iter()
        .filter(|f| f.locked || fixed_explicit.iter().any(|r| r == &f.reference))
        .map(|f| FixedInfo {
            reference: f.reference.clone(),
            x: f.x,
            y: f.y,
            rotation: f.rotation,
            side: format!("{:?}", f.side).to_lowercase(),
            locked: f.locked,
            height_mm: f.body.height_mm,
            height_source: f.body.source.clone(),
        })
        .collect();
    let netlist = match &args.schematic {
        Some(sch) => match export_and_compare_netlist(sch, &board) {
            Ok(c) => Some(c),
            Err(e) => {
                eprintln!("warning: netlist compare skipped: {e}");
                None
            }
        },
        None => None,
    };
    let area = board
        .outline
        .first()
        .map(|poly| (polygon_area(poly) * 100.0).round() / 100.0);
    let heights = board
        .footprints
        .iter()
        .filter(|f| f.body.source == "step_bbox")
        .count();
    let multi_nets = board
        .nets
        .iter()
        .filter(|n| {
            board
                .pads
                .iter()
                .filter(|p| p.net == n.name)
                .count()
                >= 2
        })
        .count();
    let cli = discover_kicad_cli();
    let summary = InspectSummary {
        ok: board.outline_closed && !board.outline.is_empty(),
        board: board.source.clone(),
        revision: board.revision.clone(),
        kicad_board_version: board.kicad_version,
        kicad_generator_version: board.generator_version.clone(),
        detected_kicad_cli: cli.as_ref().map(|c| format!("{} ({})", c.version, c.path.display())),
        thickness_mm: board.thickness_mm,
        copper_layers: board.copper_layers.len(),
        copper_layer_names: board.copper_names(),
        plane_layer_roles: board
            .copper_layers
            .iter()
            .filter(|l| l.role != seda_routing_core::LayerRole::Signal)
            .map(|l| l.name.clone())
            .collect(),
        stackup_items: board.stackup.len(),
        outline_loops: board.outline.len(),
        outline_closed: board.outline_closed,
        board_area_mm2: area,
        footprints: board.footprints.len(),
        fixed_footprints: fixed,
        pads: board.pads.len(),
        nets: board.nets.len(),
        multi_pad_nets: multi_nets,
        tracks: board.tracks.len(),
        vias: board.vias.len(),
        zones: board.zones.len(),
        keepout_zones: board.zones.iter().filter(|z| z.keepout).count(),
        footprints_with_step_height: heights,
        footprint_heights_missing: board.footprints.len() - heights,
        netlist,
        warnings: board.warnings.clone(),
    };
    let text = serde_json::to_string_pretty(&summary).unwrap_or_default();
    println!("{text}");
    if let Some(out) = &args.out {
        if let Err(e) = write_json(out, &summary) {
            eprintln!("error: {e}");
            return 1;
        }
    }
    if summary.ok { 0 } else { 2 }
}

fn cmd_rules(args: RulesArgs) -> i32 {
    let board = match parse_board_file(&args.board) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("error: {e}");
            return 1;
        }
    };
    let project = match seda_routing_kicad::config::find_project_config(Path::new(&board.source)) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("error: {e}");
            return 1;
        }
    };
    let (rules, feasibility) = match load_rules(
        &board,
        &None,
        &args.requirements,
        &parse_list(&args.plane_layers),
        None,
        project.as_ref(),
    ) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("error: {e}");
            return 1;
        }
    };
    let summary = RulesSummary {
        ok: true,
        board_revision: rules.board_revision.clone(),
        plane_layers: rules.plane_layers.clone(),
        zone_nets: rules.zone_nets.clone(),
        net_count: rules.nets.len(),
        default: rules.default.clone(),
        nets: rules.nets.clone(),
        length_groups: rules.length_groups.clone(),
        diff_pairs: rules.diff_pairs.clone(),
        applied_skills: rules.applied_skills.clone(),
        notes: rules.notes.clone(),
        feasibility_warnings: feasibility,
    };
    let text = serde_json::to_string_pretty(&summary).unwrap_or_default();
    println!("{text}");
    if let Some(out) = &args.out {
        if let Err(e) = write_json(out, &rules) {
            eprintln!("error: {e}");
            return 1;
        }
    }
    0
}

#[derive(Serialize)]
struct PlanSummary {
    ok: bool,
    board: String,
    out_dir: String,
    rules: String,
    placement: Option<String>,
    route: Option<String>,
    validation_file: Option<String>,
    validation: ValidationReport,
    netlist: Option<seda_routing_kicad::netlist::NetlistComparison>,
    feasibility_warnings: Vec<String>,
    placement_warnings: Vec<String>,
    route_warnings: Vec<String>,
    tracked_files: Vec<String>,
}

fn cmd_plan(args: PlanArgs) -> i32 {
    let mut board = match parse_board_file(&args.board) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("error: {e}");
            return 1;
        }
    };
    // Optional external height map for footprints without a readable STEP model.
    if let Some(hm) = &args.height_map {
        match read_json::<std::collections::BTreeMap<String, f64>>(hm) {
            Ok(map) => {
                let mut applied = 0usize;
                for fp in &mut board.footprints {
                    if fp.body.height_mm <= 0.0 {
                        if let Some(h) = map.get(&fp.reference) {
                            if *h > 0.0 && h.is_finite() {
                                fp.body.height_mm = *h;
                                fp.body.source = "height_map".into();
                                applied += 1;
                            }
                        }
                    }
                }
                board.warnings.push(format!(
                    "height map {}: {applied} footprint height(s) filled",
                    hm.display()
                ));
            }
            Err(e) => {
                eprintln!("error: invalid height map: {e}");
                return 1;
            }
        }
    }
    let stage_default = if board.tracks.is_empty() && board.vias.is_empty() {
        "all"
    } else {
        "route"
    };
    let stage_owned = args
        .stage
        .clone()
        .unwrap_or_else(|| stage_default.to_string());
    let stage = stage_owned.as_str();
    if !matches!(stage, "all" | "place" | "route") {
        eprintln!("error: --stage must be all, place or route");
        return 1;
    }
    if args.stage.is_none() && stage == "route" {
        eprintln!(
            "plan: stage omitted on an already-routed board; using route stage only (no placement moves)"
        );
    }
    let project = match seda_routing_kicad::config::find_project_config(Path::new(&board.source)) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("error: {e}");
            return 1;
        }
    };
    let (mut rules, feasibility) = match load_rules(
        &board,
        &args.rules,
        &args.requirements,
        &parse_list(&args.plane_layers),
        if args.skip_zone_nets { Some(true) } else { None },
        project.as_ref(),
    ) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("error: {e}");
            return 1;
        }
    };
    if args.allow_via_in_pad {
        rules.allow_via_in_pad = true;
        rules.notes.push(
            "via-in-pad allowed by --allow-via-in-pad (requires filled/capped vias)".into(),
        );
    }
    if args.neck_down_all && args.neck_down_width.is_none() {
        eprintln!("error: --neck-down-all requires --neck-down-width W");
        return 1;
    }
    if let Some(nw) = args.neck_down_width {
        if !(nw > 0.0 && nw.is_finite()) {
            eprintln!("error: --neck-down-width must be > 0");
            return 1;
        }
        rules.neck_down_width_mm = Some(nw);
        rules
            .notes
            .push(format!("neck-down floor {:.3} mm enabled", nw));
    } else if args.auto_neck_down {
        // 60% of the netclass width (min 0.15 mm), snapped to 0.05 mm and never
        // wider than the netclass itself (0.40 -> 0.25 mm).
        let raw = ((rules.default.width_mm * 0.6).max(0.15)).min(rules.default.width_mm);
        let floor = (((raw * 20.0).round() / 20.0).max(0.05)).min(rules.default.width_mm);
        rules.neck_down_width_mm = Some(floor);
        rules.notes.push(format!(
            "auto neck-down floor {:.3} mm enabled for still-unrouted nets",
            floor
        ));
    }
    // Precedence: explicit CLI flag > .seda-routing/project.json > built-in default.
    let cfg = project
        .as_ref()
        .map(|p| p.config.clone())
        .unwrap_or_default();
    let mut fixed = parse_list(&args.fixed);
    for f in &cfg.fixed {
        if !fixed.iter().any(|x| x == f) {
            fixed.push(f.clone());
        }
    }
    let place_iterations = args.place_iterations.or(cfg.placement.iterations).unwrap_or(0);
    let margin = args.margin.or(cfg.placement.margin_mm).unwrap_or(0.25);
    let max_height = args.max_height.or(cfg.placement.max_height_mm);
    let displacement_weight = args
        .place_displacement_weight
        .or(cfg.placement.displacement_weight)
        .unwrap_or(0.05);
    // Placement net weights: project config defaults, overridden per net by CLI.
    let cli_net_weights = match parse_net_weights(&args.net_weights) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("error: {e}");
            return 1;
        }
    };
    let mut net_weights: BTreeMap<String, f64> = cfg
        .placement
        .net_weights
        .iter()
        .filter(|(_, w)| w.is_finite() && **w > 0.0)
        .map(|(k, w)| (k.clone(), *w))
        .collect();
    for (net, weight) in cli_net_weights {
        net_weights.insert(net, weight);
    }
    if !net_weights.is_empty() {
        let summary: Vec<String> = net_weights
            .iter()
            .map(|(net, w)| format!("{net} x{w:.2}"))
            .collect();
        rules
            .notes
            .push(format!("placement net weights: {}", summary.join(", ")));
    }
    let grid_mm = args.grid.or(cfg.routing.grid_mm);
    let route_passes = args.route_passes.or(cfg.routing.route_passes).unwrap_or(12);
    let via_cost = args.via_cost.or(cfg.routing.via_cost).unwrap_or(12.0);
    let soft_penalty = args.soft_penalty.or(cfg.routing.soft_penalty).unwrap_or(40.0);
    let attempts = args.attempts.or(cfg.routing.attempts).unwrap_or(3);
    if let Err(e) = std::fs::create_dir_all(&args.out_dir) {
        eprintln!("error: cannot create out dir: {e}");
        return 1;
    }
    let stem = args
        .board
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("board")
        .to_string();
    let rules_file = args.out_dir.join(format!("{stem}.rules.json"));
    if let Err(e) = write_json(&rules_file, &rules) {
        eprintln!("error: {e}");
        return 1;
    }

    let mut placement_plan: Option<PlacementPlan> = None;
    let mut route_plan: Option<RoutePlan> = None;
    let mut effective = board.clone();
    let mut placement_warnings = Vec::new();
    let mut route_warnings = Vec::new();
    let mut tracked_files = vec![rules_file.to_string_lossy().to_string()];

    if stage == "all" || stage == "place" {
        let popts = PlaceOptions {
            seed: args.seed,
            iterations: place_iterations,
            margin_mm: margin,
            max_height_mm: max_height,
            displacement_weight,
            net_weights: net_weights.clone(),
        };
        match place_board(&board, &rules, &fixed, &popts) {
            Ok((plan, eff)) => {
                let path = args.out_dir.join(format!("{stem}.placement.json"));
                if let Err(e) = write_json(&path, &plan) {
                    eprintln!("error: {e}");
                    return 1;
                }
                tracked_files.push(path.to_string_lossy().to_string());
                placement_warnings = plan.warnings.clone();
                eprintln!(
                    "placement: moved {} of {} movable footprints ({} fixed), HPWL {:.1} -> {:.1} mm",
                    plan.metrics.moved,
                    plan.metrics.movable,
                    plan.metrics.fixed,
                    plan.metrics.hpwl_before_mm,
                    plan.metrics.hpwl_after_mm
                );
                effective = eff;
                placement_plan = Some(plan);
            }
            Err(e) => {
                eprintln!("error: placement failed: {e}");
                return 1;
            }
        }
    }

    if stage == "all" || stage == "route" {
        let via_pairs = match parse_via_pairs(&board, &args.via_pairs) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("error: {e}");
                return 1;
            }
        };
        let defaults = RouteOptions::default();
        let ropts = RouteOptions {
            grid_mm,
            seed: args.seed,
            max_iterations: route_passes,
            via_cost,
            soft_penalty,
            skip_existing: !args.no_skip_existing,
            include_nets: parse_list(&args.include_nets),
            exclude_nets: parse_list(&args.exclude_nets),
            skip_zone_nets: args.skip_zone_nets,
            max_cells: args.max_cells.unwrap_or(defaults.max_cells),
            max_expansions: args.max_expansions.unwrap_or(defaults.max_expansions),
            history_increment: args.history_increment,
            history_weight: args.history_weight,
            present_growth: args.present_growth,
            attempts,
            grid_offset_cells: match &args.grid_offset_cells {
                Some(s) => {
                    let parts: Vec<&str> = s.split(',').collect();
                    if parts.len() != 2 {
                        eprintln!("error: --grid-offset-cells expects X,Y");
                        return 1;
                    }
                    match (parts[0].trim().parse::<f64>(), parts[1].trim().parse::<f64>()) {
                        (Ok(x), Ok(y)) => [x, y],
                        _ => {
                            eprintln!("error: --grid-offset-cells expects numeric X,Y");
                            return 1;
                        }
                    }
                }
                None => defaults.grid_offset_cells,
            },
            direction_penalty: args.direction_penalty.unwrap_or(defaults.direction_penalty),
            pth_transitions: args.pth_transitions,
            max_width_mm: if args.neck_down_all {
                args.neck_down_width
            } else {
                None
            },
            auto_stitch_vias: !args.no_stitch_vias,
            soft_pad_escape: args.soft_pad_escape,
            microvias: args.microvias,
            microvia_diameter_mm: args.microvia_diameter,
            microvia_drill_mm: args.microvia_drill,
            microvia_cost_factor: defaults.microvia_cost_factor,
            via_pairs: via_pairs.clone(),
            avoid_plane_voids: !args.no_avoid_plane_voids,
            allow_via_in_pad: args.allow_via_in_pad,
        };
        match route_board(&effective, &rules, &ropts) {
            Ok(mut plan) => {
                // Optional fine-grid rescue: treat the kept copper as committed
                // board copper and retry only the still-unrouted nets on a
                // half-size grid. Useful for fine-pitch escape / edge channels.
                if args.fine_retry && !plan.unrouted.is_empty() && plan.grid_mm > 0.06 {
                    let augmented = board_with_kept_plan(&effective, &plan);
                    let mut fine = ropts.clone();
                    fine.grid_mm = Some(plan.grid_mm * 0.5);
                    fine.attempts = 1;
                    fine.seed = ropts.seed.wrapping_add(101);
                    // Retry only the still-unrouted nets: kept plan copper for
                    // other selected nets is committed board copper now.
                    fine.include_nets = plan.unrouted.iter().map(|u| u.net.clone()).collect();
                    fine.skip_existing = true;
                    if let Ok(extra) = route_board(&augmented, &rules, &fine) {
                        let rescued = extra.stats.nets_routed;
                        if rescued > 0 {
                            plan.tracks.extend(extra.tracks);
                            plan.vias.extend(extra.vias);
                            dedup_plan_vias(&mut plan);
                            plan.unrouted = extra.unrouted;
                            plan.stats.nets_routed += rescued;
                            plan.stats.nets_unrouted = plan.unrouted.len();
                            plan.stats.tracks = plan.tracks.len();
                            plan.stats.vias = plan.vias.len();
                            plan.stats.routed_length_mm = plan
                                .tracks
                                .iter()
                                .flat_map(|t| t.segments())
                                .map(|(a, b)| seda_routing_core::dist(a, b))
                                .sum();
                            plan.stats.net_lengths_mm.clear();
                            for t in &plan.tracks {
                                let len: f64 = t
                                    .segments()
                                    .into_iter()
                                    .map(|(a, b)| seda_routing_core::dist(a, b))
                                    .sum();
                                *plan
                                    .stats
                                    .net_lengths_mm
                                    .entry(t.net.clone())
                                    .or_insert(0.0) += len;
                            }
                            for v in plan.stats.net_lengths_mm.values_mut() {
                                *v = (*v * 1000.0).round() / 1000.0;
                            }
                            plan.warnings.push(format!(
                                "fine-grid retry ({:.3} mm) rescued {rescued} net(s)",
                                fine.grid_mm.unwrap_or(0.0)
                            ));
                        }
                    }
                }
                if let Some(nw) = args.neck_down_width {
                    neck_down_rescue(&effective, &rules, &mut plan, &ropts, nw);
                } else if args.auto_neck_down {
                    if let Some(floor) = rules.neck_down_width_mm {
                        neck_down_rescue(&effective, &rules, &mut plan, &ropts, floor);
                    }
                }
                if args.auto_neck_down_all
                    && auto_neck_down_all_retry(&effective, &mut rules, &ropts, &mut plan)
                {
                    if let Err(e) = write_json(&rules_file, &rules) {
                        eprintln!("error: {e}");
                        return 1;
                    }
                }
                let path = args.out_dir.join(format!("{stem}.route.json"));
                if let Err(e) = write_json(&path, &plan) {
                    eprintln!("error: {e}");
                    return 1;
                }
                tracked_files.push(path.to_string_lossy().to_string());
                route_warnings = plan.warnings.clone();
                eprintln!(
                    "route: {}/{} nets routed ({} skipped existing, {} filtered, {} zone), {} tracks, {} vias, {} unrouted, grid {:.3} mm, {} passes",
                    plan.stats.nets_routed,
                    plan.stats.nets_total,
                    plan.stats.nets_skipped_existing,
                    plan.stats.nets_skipped_filter,
                    plan.stats.nets_skipped_zone,
                    plan.stats.tracks,
                    plan.stats.vias,
                    plan.unrouted.len(),
                    plan.grid_mm,
                    plan.stats.passes
                );
                let t = &plan.stats.timings;
                if t.total_ms > 0.0 {
                    eprintln!(
                        "timing: total {:.2} s, selected attempt {:.2} s (congestion {:.2} s, legalization {:.2} s, repair {:.2} s, cleanup {:.2} s, length tuning {:.2} s)",
                        t.total_ms / 1000.0,
                        t.attempt_ms / 1000.0,
                        t.congestion_ms / 1000.0,
                        t.legalization_ms / 1000.0,
                        t.repair_ms / 1000.0,
                        t.cleanup_ms / 1000.0,
                        t.length_tuning_ms / 1000.0
                    );
                }
                for u in &plan.unrouted {
                    eprintln!("  unrouted {}: {}", u.net, u.reason);
                }
                route_plan = Some(plan);
            }
            Err(e) => {
                eprintln!("error: routing failed: {e}");
                return 1;
            }
        }
    }

    let validation = validate_plan(
        &board,
        &rules,
        placement_plan.as_ref(),
        route_plan.as_ref(),
        &fixed,
    );
    let validation_path = args.out_dir.join(format!("{stem}.validation.json"));
    if let Err(e) = write_json(&validation_path, &validation) {
        eprintln!("error: {e}");
        return 1;
    }
    tracked_files.push(validation_path.to_string_lossy().to_string());

    let netlist = match &args.schematic {
        Some(sch) => match export_and_compare_netlist(sch, &board) {
            Ok(c) => Some(c),
            Err(e) => {
                eprintln!("warning: netlist compare skipped: {e}");
                None
            }
        },
        None => None,
    };

    let ok = validation.ok && netlist.as_ref().map(|n| n.ok).unwrap_or(true);
    let summary = PlanSummary {
        ok,
        board: board.source.clone(),
        out_dir: args.out_dir.to_string_lossy().to_string(),
        rules: rules_file.to_string_lossy().to_string(),
        placement: placement_plan
            .as_ref()
            .map(|_| args.out_dir.join(format!("{stem}.placement.json")).to_string_lossy().to_string()),
        route: route_plan
            .as_ref()
            .map(|_| args.out_dir.join(format!("{stem}.route.json")).to_string_lossy().to_string()),
        validation_file: Some(validation_path.to_string_lossy().to_string()),
        validation,
        netlist,
        feasibility_warnings: feasibility,
        placement_warnings,
        route_warnings,
        tracked_files,
    };
    let text = serde_json::to_string_pretty(&summary).unwrap_or_default();
    println!("{text}");
    if ok { 0 } else { 2 }
}

/// Parse `--via-pairs` entries like `"F.Cu:In1.Cu,B.Cu:In3.Cu"` into sorted
/// copper stack-index pairs `(lo, hi)`.
fn parse_via_pairs(board: &Board, raw: &Option<String>) -> Result<Vec<(usize, usize)>, String> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for spec in parse_list(raw) {
        let Some((a, b)) = spec.split_once(':') else {
            return Err(format!(
                "invalid --via-pairs entry '{spec}' (expected LAYER:LAYER)"
            ));
        };
        let la = board
            .layer_index(a.trim())
            .ok_or_else(|| format!("via pair layer '{}' not found in copper stack", a.trim()))?;
        let lb = board
            .layer_index(b.trim())
            .ok_or_else(|| format!("via pair layer '{}' not found in copper stack", b.trim()))?;
        if la == lb {
            return Err(format!(
                "invalid --via-pairs entry '{spec}' (layers must differ)"
            ));
        }
        let pair = (la.min(lb), la.max(lb));
        if !out.contains(&pair) {
            out.push(pair);
        }
    }
    Ok(out)
}

fn parse_f64_list(s: &str) -> Vec<f64> {
    s.split(',')
        .filter_map(|p| p.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v > 0.0)
        .collect()
}

/// Parse repeatable `NET=WEIGHT` placement weights; the last `=` separates the
/// value so net names may contain `=` themselves.
fn parse_net_weights(entries: &[String]) -> Result<BTreeMap<String, f64>, String> {
    let mut map = BTreeMap::new();
    for entry in entries {
        let Some((net, weight)) = entry.rsplit_once('=') else {
            return Err(format!("invalid --net-weight '{entry}' (expected NET=WEIGHT)"));
        };
        let net = net.trim();
        if net.is_empty() {
            return Err(format!("invalid --net-weight '{entry}' (empty net name)"));
        }
        let weight: f64 = weight
            .trim()
            .parse()
            .map_err(|_| format!("invalid --net-weight '{entry}' (bad weight)"))?;
        if !(weight.is_finite() && weight > 0.0) {
            return Err(format!("invalid --net-weight '{entry}' (weight must be > 0)"));
        }
        map.insert(net.to_string(), weight);
    }
    Ok(map)
}

/// Ranking key for virtual routing candidates (smaller is better).
fn optimize_score(c: &OptimizeCandidate, objective: &str) -> (u8, usize, usize, usize, i64) {
    let hard = if c.hard_ok { 0 } else { 1 };
    let len_milli = (c.length_mm * 1000.0).round() as i64;
    match objective {
        // Max completion, then prefer full-width nets, then fewer vias/length.
        "width" => (
            hard,
            if c.neck_nets > 0 { 1 } else { 0 },
            c.unrouted,
            c.vias,
            len_milli,
        ),
        "vias" => (hard, c.unrouted, c.vias, c.neck_nets, len_milli),
        // Default: completion first, then fewer necked-down nets, vias and length.
        _ => (hard, c.unrouted, c.neck_nets, c.vias, len_milli),
    }
}

/// Multi-strategy virtual routing: runs several routing candidates in memory
/// on the unmodified board (full-width and neck-down width caps x grids),
/// validates each, ranks them by the chosen objective and writes the best plan.
fn cmd_optimize(args: OptimizeArgs) -> i32 {
    let board = match parse_board_file(&args.board) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("error: {e}");
            return 1;
        }
    };
    let objective = args.objective.as_str();
    if !matches!(objective, "completion" | "width" | "vias") {
        eprintln!("error: --objective must be completion, width or vias");
        return 1;
    }
    let project = match seda_routing_kicad::config::find_project_config(Path::new(&board.source)) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("error: {e}");
            return 1;
        }
    };
    let (mut base_rules, _feas) = match load_rules(
        &board,
        &args.rules,
        &args.requirements,
        &parse_list(&args.plane_layers),
        if args.skip_zone_nets { Some(true) } else { None },
        project.as_ref(),
    ) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("error: {e}");
            return 1;
        }
    };
    if args.allow_via_in_pad {
        base_rules.allow_via_in_pad = true;
        base_rules.notes.push(
            "via-in-pad allowed by --allow-via-in-pad (requires filled/capped vias)".into(),
        );
    }
    let include_nets = parse_list(&args.include_nets);
    let exclude_nets = parse_list(&args.exclude_nets);
    if !args.no_skip_existing && board.tracks.iter().any(|t| !t.net.is_empty()) {
        if include_nets.is_empty() {
            eprintln!(
                "note: board already contains routed copper; candidates skip existing nets (pass --no-skip-existing to re-route them, or --include-nets for incremental optimization)"
            );
        } else {
            eprintln!(
                "note: incremental optimization: --include-nets re-routes [{}]; other existing copper is preserved",
                include_nets.join(",")
            );
        }
    }
    let no_skip_existing = args.no_skip_existing;
    let cfg = project.as_ref().map(|p| p.config.clone()).unwrap_or_default();
    let passes = args.passes.or(cfg.routing.route_passes).unwrap_or(12);
    let attempts = args.attempts.or(cfg.routing.attempts).unwrap_or(1);
    let mut caps: Vec<Option<f64>> = vec![None];
    for c in parse_f64_list(&args.neck_caps) {
        caps.push(Some(c));
    }
    let grids: Vec<Option<f64>> = if let Some(gs) = &args.grids {
        let v = parse_f64_list(gs);
        if v.is_empty() {
            eprintln!("error: --grids has no valid grid sizes");
            return 1;
        }
        v.into_iter().map(Some).collect()
    } else {
        vec![args.grid.or(cfg.routing.grid_mm)]
    };
    if let Err(e) = std::fs::create_dir_all(&args.out_dir) {
        eprintln!("error: cannot create out dir: {e}");
        return 1;
    }
    let stem = args
        .board
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("board")
        .to_string();
    let mut seeds: Vec<u64> = vec![args.seed];
    if let Some(list) = &args.seeds {
        for s in list.split(',').filter_map(|p| p.trim().parse::<u64>().ok()) {
            if !seeds.contains(&s) {
                seeds.push(s);
            }
        }
    }
    let via_costs: Vec<f64> = if let Some(list) = &args.via_costs {
        let mut vals = Vec::new();
        for part in list.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            match part.parse::<f64>() {
                Ok(v) if v.is_finite() && v > 0.0 => {
                    if !vals.iter().any(|x: &f64| (x - v).abs() < 1e-9) {
                        vals.push(v);
                    }
                }
                _ => {
                    eprintln!("error: --via-costs entry '{part}' must be a number > 0");
                    return 1;
                }
            }
        }
        if vals.is_empty() {
            eprintln!("error: --via-costs has no via costs");
            return 1;
        }
        vals
    } else {
        if !(args.via_cost.is_finite() && args.via_cost > 0.0) {
            eprintln!("error: --via-cost must be a number > 0");
            return 1;
        }
        vec![args.via_cost]
    };
    let multi_via = via_costs.len() > 1;
    let rescue_modes: Vec<bool> = if args.rescue { vec![false, true] } else { vec![false] };
    let mut jobs: Vec<(Option<f64>, Option<f64>, u64, bool, f64)> = Vec::new();
    for g in &grids {
        for c in &caps {
            for s in &seeds {
                for r in &rescue_modes {
                    for vc in &via_costs {
                        jobs.push((*c, *g, *s, *r, *vc));
                    }
                }
            }
        }
    }
    // Candidates are independent virtual routings: evaluate them in parallel.
    let via_pairs = match parse_via_pairs(&board, &args.via_pairs) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("error: {e}");
            return 1;
        }
    };
    let total_jobs = jobs.len();
    let done_jobs = std::sync::atomic::AtomicUsize::new(0);
    emit_routing_progress("engine", "Starting candidates", 0, total_jobs);
    let results: Vec<Option<(String, RouteRules, RoutePlan, ValidationReport, OptimizeCandidate)>> = {
        use rayon::prelude::*;
        jobs.par_iter()
            .map(|(cap, grid, seed, rescue, via_cost)| {
                let mut crules = base_rules.clone();
                let via_tag = if multi_via {
                    let v = if (*via_cost - via_cost.round()).abs() < 1e-9 {
                        format!("{via_cost:.0}")
                    } else {
                        format!("{via_cost:.2}")
                    };
                    format!("_v{v}")
                } else {
                    String::new()
                };
                let label = format!(
                    "{}_{}_s{}{}{}",
                    match cap {
                        Some(c) => format!("w{:.3}", c),
                        None => "full".to_string(),
                    },
                    match grid {
                        Some(g) => format!("g{:.3}", g),
                        None => "gauto".to_string(),
                    },
                    seed,
                    if *rescue { "_r" } else { "" },
                    via_tag
                );
                if let Some(c) = cap {
                    crules.neck_down_width_mm = Some(*c);
                    crules
                        .notes
                        .push(format!("optimizer candidate: neck-down cap {:.3} mm", c));
                }
                let ropts = RouteOptions {
                    grid_mm: *grid,
                    seed: *seed,
                    max_iterations: passes,
                    via_cost: *via_cost,
                    soft_penalty: args.soft_penalty,
                    attempts,
                    skip_existing: !no_skip_existing,
                    include_nets: include_nets.clone(),
                    exclude_nets: exclude_nets.clone(),
                    skip_zone_nets: args.skip_zone_nets,
                    max_width_mm: *cap,
                    auto_stitch_vias: !args.no_stitch_vias,
                    soft_pad_escape: args.soft_pad_escape,
                    microvias: args.microvias,
                    microvia_diameter_mm: args.microvia_diameter,
                    microvia_drill_mm: args.microvia_drill,
                    via_pairs: via_pairs.clone(),
                    avoid_plane_voids: !args.no_avoid_plane_voids,
                    allow_via_in_pad: args.allow_via_in_pad,
                    ..RouteOptions::default()
                };
                let mut plan = match route_board(&board, &crules, &ropts) {
                    Ok(p) => p,
                    Err(e) => {
                        let done = done_jobs.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                        emit_routing_progress("engine", &label, done, total_jobs);
                        eprintln!("candidate {label}: routing error: {e}");
                        return None;
                    }
                };
                if *rescue && !plan.unrouted.is_empty() {
                    // Fine-grid retry around the kept copper.
                    let augmented = board_with_kept_plan(&board, &plan);
                    let mut fo = ropts.clone();
                    fo.grid_mm = Some(plan.grid_mm * 0.5);
                    fo.attempts = 1;
                    fo.seed = seed.wrapping_add(101);
                    // Retry only the still-unrouted nets against kept plan copper.
                    fo.include_nets = plan.unrouted.iter().map(|u| u.net.clone()).collect();
                    fo.skip_existing = true;
                    if let Ok(extra) = route_board(&augmented, &crules, &fo) {
                        let n = merge_extra_plan(&mut plan, extra);
                        if n > 0 {
                            plan.warnings
                                .push(format!("fine-grid retry rescued {n} net(s)"));
                        }
                    }
                    // Neck-down rescue of whatever is still unrouted.
                    let floor = crules.neck_down_width_mm.unwrap_or(0.25);
                    if crules.neck_down_width_mm.is_none() {
                        crules.neck_down_width_mm = Some(floor);
                        crules
                            .notes
                            .push(format!("rescue: neck-down floor {:.3} mm", floor));
                    }
                    neck_down_rescue(&board, &crules, &mut plan, &ropts, floor);
                }
                if args.auto_neck_down_all && !plan.unrouted.is_empty() {
                    auto_neck_down_all_retry(&board, &mut crules, &ropts, &mut plan);
                }
                let validation = validate_plan(&board, &crules, None, Some(&plan), &[]);
                let mut neck_nets: std::collections::BTreeSet<String> = Default::default();
                let mut width_loss = 0.0f64;
                for t in &plan.tracks {
                    if t.pad_entry {
                        continue;
                    }
                    let rw = crules.rule(&t.net).width_mm;
                    if t.width + 1e-6 < rw {
                        neck_nets.insert(t.net.clone());
                        let len: f64 = t
                            .segments()
                            .into_iter()
                            .map(|(a, b)| seda_routing_core::dist(a, b))
                            .sum();
                        width_loss += (rw - t.width) * len;
                    }
                }
                let hard_ok = validation
                    .checks
                    .iter()
                    .all(|c| c.ok || c.name == "connectivity" || c.name == "route_plan_unrouted");
                let cand = OptimizeCandidate {
                    name: label.clone(),
                    width_cap_mm: *cap,
                    grid_mm: plan.grid_mm,
                    via_cost: *via_cost,
                    dir: String::new(),
                    routed: plan.stats.nets_routed,
                    unrouted: plan.unrouted.len(),
                    tracks: plan.stats.tracks,
                    vias: plan.stats.vias,
                    length_mm: (plan.stats.routed_length_mm * 1000.0).round() / 1000.0,
                    neck_nets: neck_nets.len(),
                    width_loss_mm2: (width_loss * 1000.0).round() / 1000.0,
                    validation_ok: validation.ok,
                    hard_ok,
                    passes: plan.stats.passes,
                };
                let done = done_jobs.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                emit_routing_progress("engine", &label, done, total_jobs);
                Some((label, crules, plan, validation, cand))
            })
            .collect()
    };
    let mut candidates: Vec<OptimizeCandidate> = Vec::new();
    let mut best: Option<((u8, usize, usize, usize, i64), String, RouteRules, RoutePlan, ValidationReport)> = None;
    for res in results.into_iter().flatten() {
        let (label, crules, plan, validation, mut cand) = res;
        let cand_dir = args
            .out_dir
            .join("candidates")
            .join(format!("{:02}_{}", candidates.len(), label));
        for (file, res) in [
            (
                cand_dir.join(format!("{stem}.rules.json")),
                write_json(&cand_dir.join(format!("{stem}.rules.json")), &crules),
            ),
            (
                cand_dir.join(format!("{stem}.route.json")),
                write_json(&cand_dir.join(format!("{stem}.route.json")), &plan),
            ),
            (
                cand_dir.join(format!("{stem}.validation.json")),
                write_json(&cand_dir.join(format!("{stem}.validation.json")), &validation),
            ),
        ] {
            if let Err(e) = res {
                eprintln!("error: {e} (writing {})", file.display());
                return 1;
            }
        }
        cand.dir = cand_dir.to_string_lossy().to_string();
        eprintln!(
            "candidate {label}: routed {}/{} vias {} tracks {} neck_nets {} hard_ok {} validation_ok {}",
            cand.routed, cand.routed + cand.unrouted, cand.vias, cand.tracks, cand.neck_nets, cand.hard_ok, cand.validation_ok
        );
        let key = optimize_score(&cand, objective);
        let is_better = match &best {
            None => true,
            Some((bk, ..)) => key < *bk,
        };
        if is_better {
            best = Some((key, label, crules, plan, validation));
        }
        candidates.push(cand);
    }
    let Some((_, best_name, best_rules, best_plan, best_validation)) = best else {
        eprintln!("error: no routing candidate succeeded");
        return 1;
    };

    let rules_file = args.out_dir.join(format!("{stem}.rules.json"));
    let route_file = args.out_dir.join(format!("{stem}.route.json"));
    let val_file = args.out_dir.join(format!("{stem}.validation.json"));
    for (_path, res) in [
        (&rules_file, write_json(&rules_file, &best_rules)),
        (&route_file, write_json(&route_file, &best_plan)),
        (&val_file, write_json(&val_file, &best_validation)),
    ] {
        if let Err(e) = res {
            eprintln!("error: {e}");
            return 1;
        }
    }
    let netlist = match &args.schematic {
        Some(sch) => match export_and_compare_netlist(sch, &board) {
            Ok(c) => Some(c),
            Err(e) => {
                eprintln!("warning: netlist compare skipped: {e}");
                None
            }
        },
        None => None,
    };
    let ok = best_validation.ok
        && netlist.as_ref().map(|n| n.ok || !n.checked).unwrap_or(true);
    let comparison = candidates
        .iter()
        .find(|c| c.name == best_name)
        .and_then(|c| compare_existing_plan(&board, &best_plan, c, objective));
    if let Some(cmp) = &comparison {
        eprintln!(
            "baseline existing on replaced nets: routed {}/{} vias {} tracks {} length {:.1} mm; candidate: routed {}/{} vias {} tracks {} length {:.1} mm -> {} ({:+} unrouted, {:+} vias, {:+} tracks, {:+.1} mm)",
            cmp.existing.routed,
            cmp.existing.scope_nets,
            cmp.existing.vias,
            cmp.existing.tracks,
            cmp.existing.length_mm,
            cmp.candidate.routed,
            cmp.candidate.scope_nets,
            cmp.candidate.vias,
            cmp.candidate.tracks,
            cmp.candidate.length_mm,
            cmp.recommendation,
            cmp.delta_unrouted,
            cmp.delta_vias,
            cmp.delta_tracks,
            cmp.delta_length_mm
        );
    }
    let summary = OptimizeSummary {
        ok,
        objective: objective.to_string(),
        board: board.source.clone(),
        out_dir: args.out_dir.to_string_lossy().to_string(),
        best: best_name,
        best_files: vec![
            rules_file.to_string_lossy().to_string(),
            route_file.to_string_lossy().to_string(),
            val_file.to_string_lossy().to_string(),
        ],
        candidates,
        validation: Some(best_validation),
        netlist,
        include_nets,
        exclude_nets,
        comparison,
    };
    let text = serde_json::to_string_pretty(&summary).unwrap_or_default();
    println!("{text}");
    if ok { 0 } else { 2 }
}

fn cmd_report(args: ReportArgs) -> i32 {
    use std::fmt::Write as _;
    let board = match parse_board_file(&args.board) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("error: {e}");
            return 1;
        }
    };
    let stem = args
        .board
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("board")
        .to_string();
    let load_opt = |kind: &str| -> Option<PathBuf> {
        let p = args.plans.join(format!("{stem}.{kind}.json"));
        if p.is_file() {
            Some(p)
        } else {
            None
        }
    };
    let placement: Option<PlacementPlan> =
        load_opt("placement").and_then(|p| read_json(&p).ok());
    let route: Option<RoutePlan> = load_opt("route").and_then(|p| read_json(&p).ok());
    let validation: Option<ValidationReport> =
        load_opt("validation").and_then(|p| read_json(&p).ok());

    let mut md = String::new();
    let _ = writeln!(md, "# sEDA-Routing report — {stem}\n");
    let _ = writeln!(
        md,
        "- Board: `{}` (revision `{}`)",
        board.source,
        &board.revision[..board.revision.len().min(12)]
    );
    let _ = writeln!(
        md,
        "- Stack: {} copper layers ({}), {} footprints, {} pads, {} nets, {} zones",
        board.copper_layers.len(),
        board.copper_names().join(", "),
        board.footprints.len(),
        board.pads.len(),
        board.nets.len(),
        board.zones.len()
    );
    let _ = writeln!(md);
    if let Some(pl) = &placement {
        let m = &pl.metrics;
        let _ = writeln!(md, "## Placement\n");
        let _ = writeln!(
            md,
            "- HPWL: {:.2} mm → **{:.2} mm** ({:+.1}%)",
            m.hpwl_before_mm,
            m.hpwl_after_mm,
            if m.hpwl_before_mm > 0.0 {
                (m.hpwl_after_mm - m.hpwl_before_mm) / m.hpwl_before_mm * 100.0
            } else {
                0.0
            }
        );
        let _ = writeln!(
            md,
            "- Movable parts: {}, moved: {}, fixed anchors: {}, SA iterations: {}",
            m.movable, m.moved, m.fixed, m.iterations
        );
        for w in &pl.warnings {
            let _ = writeln!(md, "- Warning: {w}");
        }
        let _ = writeln!(md);
    }
    if let Some(rt) = &route {
        let s = &rt.stats;
        let _ = writeln!(md, "## Routing\n");
        let _ = writeln!(
            md,
            "| Metric | Value |\n|---|---|\n| Routed nets | {} / {} |\n| Unrouted | {} |\n| Tracks / vias | {} / {} |\n| Routed length | {:.1} mm |\n| Grid / passes | {:.3} mm / {} |\n| Layers used | {} |",
            s.nets_routed,
            s.nets_total,
            rt.unrouted.len(),
            s.tracks,
            s.vias,
            s.routed_length_mm,
            rt.grid_mm,
            s.passes,
            rt.signal_layers.len()
        );
        let t = &s.timings;
        if t.total_ms > 0.0 {
            let _ = writeln!(
                md,
                "\nTiming: total {:.2} s, selected attempt {:.2} s (congestion {:.2} s, legalization {:.2} s, repair {:.2} s, cleanup {:.2} s, length tuning {:.2} s)",
                t.total_ms / 1000.0,
                t.attempt_ms / 1000.0,
                t.congestion_ms / 1000.0,
                t.legalization_ms / 1000.0,
                t.repair_ms / 1000.0,
                t.cleanup_ms / 1000.0,
                t.length_tuning_ms / 1000.0
            );
        }
        if !rt.warnings.is_empty() {
            let _ = writeln!(md, "\nNotes:");
            for w in &rt.warnings {
                let _ = writeln!(md, "- {w}");
            }
        }
        if !rt.unrouted.is_empty() {
            let _ = writeln!(md, "\nUnrouted nets:");
            for u in &rt.unrouted {
                let _ = writeln!(md, "- `{}`: {}", u.net, u.reason);
            }
        }
        if !s.net_lengths_mm.is_empty() {
            let mut lens: Vec<(&String, &f64)> = s.net_lengths_mm.iter().collect();
            lens.sort_by(|a, b| b.1.partial_cmp(a.1).unwrap_or(std::cmp::Ordering::Equal));
            let _ = writeln!(md, "\n### Longest nets\n\n| Net | Length (mm) |\n|---|---|");
            for (n, l) in lens.iter().take(15) {
                let _ = writeln!(md, "| `{n}` | {:.2} |", l);
            }
        }
        let _ = writeln!(md);
    }
    if let Some(v) = &validation {
        let _ = writeln!(md, "## Validation ({})\n", if v.ok { "OK" } else { "FAILED" });
        let _ = writeln!(md, "| Check | OK | Detail |\n|---|---|---|");
        for c in &v.checks {
            let _ = writeln!(
                md,
                "| {} | {} | {} |",
                c.name,
                if c.ok { "yes" } else { "NO" },
                c.detail.replace('|', "/")
            );
            for item in c.items.iter().take(8) {
                let _ = writeln!(md, "|  |  | - {} |", item.replace('|', "/"));
            }
        }
        let _ = writeln!(md);
    }
    if args.drc {
        let _ = writeln!(md, "## KiCad DRC (on-disk board)\n");
        match discover_kicad_cli() {
            Some(cli) => {
                let out_json = std::env::temp_dir()
                    .join("seda-routing")
                    .join(format!("report-drc-{}.json", std::process::id()));
                if let Some(p) = out_json.parent() {
                    let _ = std::fs::create_dir_all(p);
                }
                match cli.run_drc(&args.board, &out_json) {
                    Ok(d) => {
                        let _ = writeln!(
                            md,
                            "- kicad-cli {}: errors **{}**, warnings {}, unconnected {}, schematic parity {}",
                            cli.version, d.errors, d.warnings, d.unconnected_items, d.schematic_parity_items
                        );
                    }
                    Err(e) => {
                        let _ = writeln!(md, "- DRC failed: {e}");
                    }
                }
            }
            None => {
                let _ = writeln!(md, "- kicad-cli not found");
            }
        }
    }
    print!("{md}");
    if let Some(out) = &args.out {
        if let Err(e) = std::fs::write(out, &md) {
            eprintln!("error: cannot write {}: {e}", out.display());
            return 1;
        }
    }
    0
}

#[derive(Serialize)]
struct VerifyReport {
    ok: bool,
    board: String,
    kicad_cli: Option<String>,
    engine: ValidationReport,
    netlist: Option<seda_routing_kicad::netlist::NetlistComparison>,
    kicad_drc: Option<DrcSummary>,
    drc_note: String,
}

fn cmd_verify(args: VerifyArgs) -> i32 {
    let board = match parse_board_file(&args.board) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("error: {e}");
            return 1;
        }
    };
    let project = match seda_routing_kicad::config::find_project_config(Path::new(&board.source)) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("error: {e}");
            return 1;
        }
    };
    let (mut rules, _feasibility) = match load_rules(
        &board,
        &args.rules,
        &args.requirements,
        &parse_list(&args.plane_layers),
        None,
        project.as_ref(),
    ) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("error: {e}");
            return 1;
        }
    };
    if let Some(nw) = args.neck_down_width {
        rules.neck_down_width_mm = Some(nw);
    }
    if args.allow_via_in_pad {
        rules.allow_via_in_pad = true;
    }
    let placement: Option<PlacementPlan> = match &args.placement {
        Some(p) => match read_json(p) {
            Ok(v) => Some(v),
            Err(e) => {
                eprintln!("error: {e}");
                return 1;
            }
        },
        None => None,
    };
    let route: Option<RoutePlan> = match &args.route {
        Some(p) => match read_json(p) {
            Ok(v) => Some(v),
            Err(e) => {
                eprintln!("error: {e}");
                return 1;
            }
        },
        None => None,
    };
    let fixed = parse_list(&args.fixed);
    let engine = validate_plan(&board, &rules, placement.as_ref(), route.as_ref(), &fixed);
    let netlist = match &args.schematic {
        Some(sch) => match export_and_compare_netlist(sch, &board) {
            Ok(c) => Some(c),
            Err(e) => {
                eprintln!("warning: netlist compare skipped: {e}");
                None
            }
        },
        None => None,
    };
    let cli = discover_kicad_cli();
    let mut kicad_drc = None;
    let mut drc_note = "DRC not requested (--drc); plan-level validation is in-memory only".to_string();
    if args.drc {
        match &cli {
            Some(cli) => {
                let out_json = std::env::temp_dir()
                    .join("seda-routing")
                    .join(format!("drc-{}.json", std::process::id()));
                if let Some(parent) = out_json.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                match cli.run_drc(&args.board, &out_json) {
                    Ok(summary) => {
                        drc_note = format!(
                            "kicad-cli {} DRC on the on-disk board; a plan that has not been applied is not covered",
                            cli.version
                        );
                        kicad_drc = Some(summary);
                    }
                    Err(e) => drc_note = format!("kicad-cli DRC failed: {e}"),
                }
            }
            None => drc_note = "kicad-cli not found; DRC skipped".into(),
        }
    }
    let drc_ok = kicad_drc
        .as_ref()
        .map(|d| d.errors == 0 && d.unconnected_items == 0 && d.schematic_parity_items == 0)
        .unwrap_or(true);
    let ok = engine.ok
        && netlist.as_ref().map(|n| n.ok || !n.checked).unwrap_or(true)
        && drc_ok
        && !(args.drc && kicad_drc.is_none());
    let report = VerifyReport {
        ok,
        board: board.source.clone(),
        kicad_cli: cli.as_ref().map(|c| format!("{} ({})", c.version, c.path.display())),
        engine,
        netlist,
        kicad_drc,
        drc_note,
    };
    let text = serde_json::to_string_pretty(&report).unwrap_or_default();
    println!("{text}");
    if let Some(out) = &args.out {
        if let Err(e) = write_json(out, &report) {
            eprintln!("error: {e}");
            return 1;
        }
    }
    if ok { 0 } else { 2 }
}

fn cmd_apply(args: ApplyArgs) -> i32 {
    if !args.confirm {
        eprintln!("error: applying a plan modifies {}; pass --confirm to proceed", args.board.display());
        return 1;
    }
    let python = std::env::var("KICAD_PYTHON")
        .ok()
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .or_else(|| discover_kicad_cli().and_then(|c| c.pcbnew_python()));
    let Some(python) = python else {
        eprintln!("error: KiCad's pcbnew Python was not found (set KICAD_PYTHON or install KiCad 10/11)");
        return 1;
    };
    let tmp_dir = std::env::temp_dir().join("seda-routing");
    if let Err(e) = std::fs::create_dir_all(&tmp_dir) {
        eprintln!("error: {e}");
        return 1;
    }
    let script = tmp_dir.join(format!("apply_plan-{}.py", std::process::id()));
    if let Err(e) = std::fs::write(&script, APPLY_SCRIPT) {
        eprintln!("error: cannot write embedded apply script: {e}");
        return 1;
    }
    let mut cmd = Command::new(&python);
    cmd.arg(&script).arg("--board").arg(&args.board);
    if let Some(p) = &args.placement {
        cmd.arg("--placement").arg(p);
    }
    if let Some(r) = &args.route {
        cmd.arg("--route").arg(r);
    }
    if args.no_refill {
        cmd.arg("--no-refill");
    }
    if args.no_backup {
        cmd.arg("--no-backup");
    }
    if args.clean_islands {
        cmd.arg("--clean-islands");
    }
    let output = cmd.output();
    let _ = std::fs::remove_file(&script);
    match output {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            if !stderr.trim().is_empty() {
                eprintln!("{}", stderr.trim());
            }
            let mut report: serde_json::Value = serde_json::from_str(stdout.trim())
                .unwrap_or_else(|_| serde_json::json!({"ok": out.status.success(), "raw": stdout.trim()}));
            if !out.status.success() {
                println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
                return out.status.code().unwrap_or(1);
            }
            if args.verify {
                let Some(cli) = discover_kicad_cli() else {
                    report["verify_error"] = serde_json::json!("kicad-cli not found");
                    println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
                    return 2;
                };
                let out_json = tmp_dir.join(format!("apply-drc-{}.json", std::process::id()));
                match cli.run_drc(&args.board, &out_json) {
                    Ok(drc) => {
                        let drc_ok = drc.errors == 0
                            && drc.unconnected_items == 0
                            && drc.schematic_parity_items == 0;
                        eprintln!(
                            "apply verify: kicad-cli {} DRC errors={} warnings={} unconnected={} schematic_parity={} -> {}",
                            cli.version,
                            drc.errors,
                            drc.warnings,
                            drc.unconnected_items,
                            drc.schematic_parity_items,
                            if drc_ok { "OK" } else { "FAILED" }
                        );
                        report["drc"] = serde_json::to_value(&drc).unwrap_or(serde_json::Value::Null);
                        report["verify_ok"] = serde_json::json!(drc_ok);
                        if !drc_ok {
                            if let Some(backup) = report
                                .get("backup")
                                .and_then(|b| b.as_str())
                                .map(PathBuf::from)
                            {
                                if backup.is_file() {
                                    match std::fs::copy(&backup, &args.board) {
                                        Ok(_) => {
                                            report["rolled_back"] = serde_json::json!(true);
                                            report["ok"] = serde_json::json!(false);
                                        }
                                        Err(e) => {
                                            report["rollback_error"] =
                                                serde_json::json!(format!("{e}"));
                                        }
                                    }
                                } else {
                                    report["rollback_error"] =
                                        serde_json::json!("backup file not found");
                                }
                            } else {
                                report["rollback_error"] =
                                    serde_json::json!("no backup available (--no-backup)");
                            }
                            println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
                            return 2;
                        }
                    }
                    Err(e) => {
                        report["verify_error"] = serde_json::json!(e);
                        println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
                        return 2;
                    }
                }
            }
            println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
            if report.get("ok").and_then(|v| v.as_bool()).unwrap_or(true) {
                0
            } else {
                2
            }
        }
        Err(e) => {
            eprintln!("error: failed to run KiCad Python: {e}");
            1
        }
    }
}

fn cmd_doctor() -> i32 {
    let cli = discover_kicad_cli();
    let python = cli.as_ref().and_then(|c| c.pcbnew_python());
    let report = serde_json::json!({
        "version": env!("CARGO_PKG_VERSION"),
        "kicad_cli": cli.as_ref().map(|c| serde_json::json!({"version": c.version, "path": c.path})),
        "kicad_python_pcbnew": python,
        "embedded_apply_script_bytes": APPLY_SCRIPT.len(),
        "supported_kicad": "9/10.0.x/11 (tolerant parser; tested against KiCad 10.0.9)",
        "single_file": "seda-routing binary embeds the apply script; only KiCad itself is external",
    });
    println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
    0
}

// ---------------------------------------------------------------------------
// Output summaries
// ---------------------------------------------------------------------------

#[derive(Serialize)]
struct FixedInfo {
    reference: String,
    x: f64,
    y: f64,
    rotation: f64,
    side: String,
    locked: bool,
    height_mm: f64,
    height_source: String,
}

#[derive(Serialize)]
struct InspectSummary {
    ok: bool,
    board: String,
    revision: String,
    kicad_board_version: Option<u32>,
    kicad_generator_version: Option<String>,
    detected_kicad_cli: Option<String>,
    thickness_mm: f64,
    copper_layers: usize,
    copper_layer_names: Vec<String>,
    plane_layer_roles: Vec<String>,
    stackup_items: usize,
    outline_loops: usize,
    outline_closed: bool,
    board_area_mm2: Option<f64>,
    footprints: usize,
    fixed_footprints: Vec<FixedInfo>,
    pads: usize,
    nets: usize,
    multi_pad_nets: usize,
    tracks: usize,
    vias: usize,
    zones: usize,
    keepout_zones: usize,
    footprints_with_step_height: usize,
    footprint_heights_missing: usize,
    netlist: Option<seda_routing_kicad::netlist::NetlistComparison>,
    warnings: Vec<String>,
}

#[derive(Serialize)]
struct RulesSummary {
    ok: bool,
    board_revision: String,
    plane_layers: Vec<usize>,
    zone_nets: Vec<String>,
    net_count: usize,
    default: seda_routing_core::RouteRule,
    nets: std::collections::BTreeMap<String, seda_routing_core::RouteRule>,
    length_groups: Vec<seda_routing_core::LengthGroup>,
    diff_pairs: Vec<seda_routing_core::ResolvedDiffPair>,
    applied_skills: Vec<seda_routing_core::AppliedSkill>,
    notes: Vec<String>,
    feasibility_warnings: Vec<String>,
}

fn main() {
    let cli = Cli::parse();
    let code = match cli.command {
        Commands::Inspect(a) => cmd_inspect(a),
        Commands::Rules(a) => cmd_rules(a),
        Commands::Plan(a) => cmd_plan(a),
        Commands::Optimize(a) => cmd_optimize(a),
        Commands::Report(a) => cmd_report(a),
        Commands::Verify(a) => cmd_verify(a),
        Commands::Apply(a) => cmd_apply(a),
        Commands::Dump(a) => cmd_dump(a),
        Commands::Serve(a) => serve::cmd_serve(a),
        Commands::Mcp => mcp::cmd_mcp(),
        Commands::Doctor => cmd_doctor(),
    };
    std::process::exit(code);
}

fn cmd_dump(args: DumpArgs) -> i32 {
    let board = match parse_board_file(&args.board) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("error: {e}");
            return 1;
        }
    };
    match write_json(&args.out, &board) {
        Ok(()) => {
            println!("wrote {}", args.out.display());
            0
        }
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    }
}

#[cfg(test)]
mod progress_tests {
    use super::*;

    #[test]
    fn engine_progress_line_is_valid_prefixed_json() {
        let line = routing_progress_line("engine", "full_g0.250_s1", 2, 5);
        assert!(line.starts_with("@@SEDA_PROGRESS@@ "));
        let ev: serde_json::Value =
            serde_json::from_str(line.strip_prefix("@@SEDA_PROGRESS@@ ").unwrap()).unwrap();
        assert_eq!(ev["type"], "progress");
        assert_eq!(ev["stage"], "engine");
        assert_eq!(ev["detail"], "full_g0.250_s1");
        assert_eq!(ev["current"], 2);
        assert_eq!(ev["total"], 5);
    }
}
