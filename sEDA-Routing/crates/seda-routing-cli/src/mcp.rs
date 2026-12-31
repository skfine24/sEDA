//! Dedicated MCP server for sEDA-Routing (`seda-routing mcp`).
//!
//! Minimal MCP stdio server (newline-delimited JSON-RPC 2.0) with the `tools`
//! capability. Tools wrap the `seda-routing` CLI itself (same executable) so MCP and
//! CLI results are always identical. Nothing is written to stdout except MCP
//! protocol messages; logs go to stderr.

use std::io::{self, BufRead, Write};
use std::process::Command;

use serde_json::{json, Value};

fn schema(properties: Value, required: &[&str]) -> Value {
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
    })
}

fn tools() -> Value {
    let board = json!({"type": "string", "description": "Path to the .kicad_pcb file"});
    json!([
        {
            "name": "seda_routing_inspect",
            "description": "Inspect a KiCad board: outline closure, copper stack (2/4/6/8), fixed/locked footprints, 3D STEP heights, and optional schematic netlist parity.",
            "inputSchema": schema(json!({
                "board_path": board,
                "schematic_path": {"type": "string", "description": "Optional .kicad_sch for netlist comparison"},
                "fixed": {"type": "string", "description": "Optional comma-separated extra fixed references (e.g. BUS1,J1)"}
            }), &["board_path"])
        },
        {
            "name": "seda_routing_rules",
            "description": "Compile the per-net routing rule table: netclass width/clearance/via from .kicad_pro, .seda-routing project config and skill packs, power (IPC-2221), impedance (IPC-2141), overrides, length groups and differential pairs. Reports notes and width feasibility warnings.",
            "inputSchema": schema(json!({
                "board_path": board,
                "requirements_path": {"type": "string", "description": "Optional requirements JSON"},
                "plane_layers": {"type": "string", "description": "Optional comma-separated plane layers, e.g. In1.Cu,In2.Cu"},
                "out_path": {"type": "string", "description": "Optional path to write the RouteRules JSON"}
            }), &["board_path"])
        },
        {
            "name": "seda_routing_plan",
            "description": "Virtual placement/routing plan (never edits the board): runs placement and/or 3D multi-layer routing on the snapshot, writes rules/placement/route/validation JSON to out_dir and returns the summary. Supports neck-down width cap, fine-grid rescue and PTH pad transitions.",
            "inputSchema": schema(json!({
                "board_path": board,
                "out_dir": {"type": "string", "description": "Output directory for plan JSON files (default: plans)"},
                "stage": {"type": "string", "enum": ["all", "place", "route"], "description": "Plan stage (default: all on unrouted boards, route only on boards that already contain tracks/vias)"},
                "requirements_path": {"type": "string"},
                "rules_path": {"type": "string"},
                "schematic_path": {"type": "string"},
                "plane_layers": {"type": "string"},
                "fixed": {"type": "string"},
                "grid": {"type": "number", "description": "Routing grid in mm (default: auto)"},
                "grid_offset_cells": {"type": "string", "description": "Grid lattice offset in cell fractions, e.g. \"0.5,0\""},
                "direction_penalty": {"type": "number", "description": "Layer direction penalty factor (1.0 = off)"},
                "margin": {"type": "number", "description": "Placement courtyard gap in mm (default 0.25)"},
                "place_iterations": {"type": "integer", "description": "Placement SA iterations (0 = auto)"},
                "place_displacement_weight": {"type": "number", "description": "HPWL cost per mm displaced (default 0.05)"},
                "net_weights": {"type": "array", "items": {"type": "string"}, "description": "Per-net placement weight multipliers, e.g. [\"RF=4.0\", \"CLK=2.0\"] (project.json placement.net_weights are merged; CLI wins)"},
                "no_skip_existing": {"type": "boolean", "description": "Re-route nets that already have copper"},
                "include_nets": {"type": "string", "description": "Incremental routing: comma-separated net names or glob patterns to (re-)route; matching nets replace existing copper and all other existing copper is preserved"},
                "exclude_nets": {"type": "string", "description": "Comma-separated net names or glob patterns excluded from routing"},
                "seed": {"type": "integer"},
                "route_passes": {"type": "integer"},
                "attempts": {"type": "integer"},
                "neck_down_width": {"type": "number", "description": "Optional neck-down floor in mm"},
                "neck_down_all": {"type": "boolean", "description": "Apply the neck-down width cap to every net from the start"},
                "auto_neck_down": {"type": "boolean", "description": "Automatically retry unrouted nets at 60% of netclass width (min 0.15 mm)"},
                "height_map": {"type": "string", "description": "Optional JSON map {REF: height_mm} for footprints without STEP models"},
                "fine_retry": {"type": "boolean", "description": "Retry unrouted nets on a half-size grid"},
                "pth_transitions": {"type": "boolean", "description": "Allow free layer changes inside own through-hole pads"},
                "skip_zone_nets": {"type": "boolean", "description": "Leave zone nets to the copper pour"},
                "auto_stitch_vias": {"type": "boolean", "description": "Automatically add plane-net return/stitching vias near critical-net vias (default true; false disables)"},
                "soft_pad_escape": {"type": "boolean", "description": "Experimental: allow soft pad-escape anchors during congestion passes (higher dense completion, slower)"},
                "auto_neck_down_all": {"type": "boolean", "description": "If nets remain unrouted, retry full-board routing with a global neck-down cap (auto floor, then board min track width) and keep the better candidate"},
                "microvias": {"type": "boolean", "description": "Allow adjacent-layer microvia transitions (laser microvias)"},
                "microvia_diameter": {"type": "number", "description": "Optional microvia diameter override in mm"},
                "microvia_drill": {"type": "number", "description": "Optional microvia drill override in mm"},
                "via_pairs": {"type": "string", "description": "Additional blind/buried via layer pairs, comma-separated LAYER:LAYER (e.g. \"F.Cu:In1.Cu,B.Cu:In3.Cu\")"},
                "avoid_plane_voids": {"type": "boolean", "description": "Keep impedance/diff-pair tracks on adjacent reference plane zone copper (default true; false disables)"},
                "allow_via_in_pad": {"type": "boolean", "description": "Allow placing vias inside SMD pads (default false prevents solder wicking; enable only for filled/capped via processes)"}
            }), &["board_path"])
        },
        {
            "name": "seda_routing_optimize",
            "description": "Multi-strategy virtual routing: evaluates full-width / neck-down / grid / seed / rescued candidates in parallel on the unmodified board, validates each, ranks them (completion, width or vias) and writes the best plan plus candidate artifacts.",
            "inputSchema": schema(json!({
                "board_path": board,
                "out_dir": {"type": "string", "description": "Output directory (default: plans-opt)"},
                "requirements_path": {"type": "string"},
                "rules_path": {"type": "string"},
                "plane_layers": {"type": "string"},
                "schematic_path": {"type": "string"},
                "seed": {"type": "integer"},
                "seeds": {"type": "string", "description": "Additional seeds, e.g. \"2,3\""},
                "neck_caps": {"type": "string", "description": "Neck-down width caps, e.g. \"0.3,0.25\" (empty = full width only)"},
                "grids": {"type": "string", "description": "Comma-separated grids, e.g. \"0.2,0.15\""},
                "grid": {"type": "number"},
                "objective": {"type": "string", "enum": ["completion", "width", "vias"]},
                "via_cost": {"type": "number", "description": "Single via cost in grid steps (default 12.0)"},
                "via_costs": {"type": "string", "description": "Comma-separated via costs to sweep, e.g. \"12,30\" (overrides via_cost)"},
                "attempts": {"type": "integer"},
                "passes": {"type": "integer"},
                "rescue": {"type": "boolean", "description": "Also evaluate rescued variants (fine retry + neck-down rescue)"},
                "auto_neck_down_all": {"type": "boolean", "description": "If nets remain unrouted, retry the candidate with a full-board neck-down width cap and keep the better version"},
                "skip_zone_nets": {"type": "boolean", "description": "Leave zone nets to the copper pour"},
                "no_skip_existing": {"type": "boolean", "description": "Re-route nets that already have tracks/vias (needed to optimize an already-routed board)"},
                "include_nets": {"type": "string", "description": "Incremental optimization: comma-separated net names or glob patterns to re-route; matching existing copper is replaced and other nets are preserved"},
                "exclude_nets": {"type": "string", "description": "Comma-separated net names or glob patterns excluded from routing"},
                "auto_stitch_vias": {"type": "boolean", "description": "Automatically add plane-net return/stitching vias near critical-net vias (default true; false disables)"},
                "soft_pad_escape": {"type": "boolean", "description": "Experimental: allow soft pad-escape anchors during congestion passes (higher dense completion, slower)"},
                "microvias": {"type": "boolean", "description": "Allow adjacent-layer microvia transitions (laser microvias)"},
                "microvia_diameter": {"type": "number", "description": "Optional microvia diameter override in mm"},
                "microvia_drill": {"type": "number", "description": "Optional microvia drill override in mm"},
                "via_pairs": {"type": "string", "description": "Additional blind/buried via layer pairs, comma-separated LAYER:LAYER"},
                "avoid_plane_voids": {"type": "boolean", "description": "Keep impedance/diff-pair tracks on adjacent reference plane zone copper (default true; false disables)"},
                "allow_via_in_pad": {"type": "boolean", "description": "Allow placing vias inside SMD pads (default false prevents solder wicking; enable only for filled/capped via processes)"}
            }), &["board_path"])
        },
        {
            "name": "seda_routing_verify",
            "description": "Validate a board and optional placement/route plans: via-in-pad check (via drill holes overlapping SMD pad copper; allow_via_in_pad for filled/capped vias), connectivity, planned clearance/width (neck-down aware), length/skew groups, neck-down report, optional schematic netlist parity and optional KiCad DRC (kicad-cli) on the on-disk board.",
            "inputSchema": schema(json!({
                "board_path": board,
                "rules_path": {"type": "string"},
                "requirements_path": {"type": "string"},
                "plane_layers": {"type": "string"},
                "placement_path": {"type": "string"},
                "route_path": {"type": "string"},
                "schematic_path": {"type": "string"},
                "fixed": {"type": "string"},
                "neck_down_width": {"type": "number"},
                "allow_via_in_pad": {"type": "boolean", "description": "Allow vias whose drill hole overlaps SMD pad copper (filled/capped vias only)"},
                "drc": {"type": "boolean", "description": "Run kicad-cli DRC on the on-disk board"},
                "out_path": {"type": "string"}
            }), &["board_path"])
        },
        {
            "name": "seda_routing_apply",
            "description": "Apply placement/route plan JSON files to the real .kicad_pcb via KiCad pcbnew (staging, backup, revision guard, fixed-footprint verification, rollback on failure). Requires confirm=true. Keep fixed parts and untouched nets preserved.",
            "inputSchema": schema(json!({
                "board_path": board,
                "placement_path": {"type": "string"},
                "route_path": {"type": "string"},
                "confirm": {"type": "boolean", "description": "Must be true to modify the board"},
                "no_refill": {"type": "boolean"},
                "no_backup": {"type": "boolean"},
                "verify": {"type": "boolean", "description": "Run kicad-cli DRC after applying and roll back on errors/unconnected"},
                "clean_islands": {"type": "boolean", "description": "Set zone island removal mode to ALWAYS before refilling (removes isolated copper islands) and report zone_fills"}
            }), &["board_path", "confirm"])
        }
    ])
}

fn str_arg(args: &Value, key: &str) -> Option<String> {
    args.get(key).and_then(|v| v.as_str()).map(|s| s.to_string())
}
fn num_arg(args: &Value, key: &str) -> Option<f64> {
    args.get(key).and_then(|v| v.as_f64())
}
fn int_arg(args: &Value, key: &str) -> Option<i64> {
    args.get(key).and_then(|v| v.as_i64())
}
fn bool_arg(args: &Value, key: &str) -> bool {
    args.get(key).and_then(|v| v.as_bool()).unwrap_or(false)
}

/// Accept a JSON array of strings, a JSON object map, or a comma-separated string.
fn list_arg(args: &Value, key: &str) -> Vec<String> {
    match args.get(key) {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|v| v.as_str().map(|s| s.to_string()))
            .collect(),
        Some(Value::Object(map)) => map
            .iter()
            .map(|(k, v)| match v {
                Value::String(s) => format!("{k}={s}"),
                other => format!("{k}={other}"),
            })
            .collect(),
        Some(Value::String(s)) => s
            .split(',')
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

fn push_opt(args: &mut Vec<String>, key: &str, value: Option<String>) {
    if let Some(v) = value {
        args.push(key.to_string());
        args.push(v);
    }
}

fn run_cli(args: &[String]) -> Value {
    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            return json!({
                "content": [{"type": "text", "text": format!("cannot locate seda-routing executable: {e}")}],
                "isError": true
            });
        }
    };
    let output = Command::new(exe).args(args).output();
    match output {
        Ok(out) => {
            let code = out.status.code().unwrap_or(-1);
            let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let parsed: Option<Value> = serde_json::from_str(&stdout).ok();
            let mut text = match &parsed {
                Some(v) => serde_json::to_string_pretty(v).unwrap_or(stdout.clone()),
                None => stdout.clone(),
            };
            let is_error = !out.status.success();
            if is_error && !stderr.is_empty() {
                if text.is_empty() {
                    text = stderr.clone();
                } else {
                    text.push_str("\n\n[stderr]\n");
                    text.push_str(&stderr);
                }
            }
            let mut result = json!({
                "content": [{"type": "text", "text": text}],
                "isError": is_error
            });
            if let Some(v) = parsed {
                result["structuredContent"] = json!({"ok": !is_error, "exit_code": code, "output": v});
            }
            result
        }
        Err(e) => json!({
            "content": [{"type": "text", "text": format!("failed to run seda-routing: {e}")}],
            "isError": true
        }),
    }
}

fn call_tool(name: &str, args: &Value) -> Result<Value, String> {
    let Some(board) = str_arg(args, "board_path") else {
        return Err("missing required argument: board_path".into());
    };
    let mut cli: Vec<String> = Vec::new();
    match name {
        "seda_routing_inspect" => {
            cli.extend(["inspect".into(), board]);
            push_opt(&mut cli, "--schematic", str_arg(args, "schematic_path"));
            push_opt(&mut cli, "--fixed", str_arg(args, "fixed"));
        }
        "seda_routing_rules" => {
            cli.extend(["rules".into(), board]);
            push_opt(&mut cli, "--requirements", str_arg(args, "requirements_path"));
            push_opt(&mut cli, "--plane-layers", str_arg(args, "plane_layers"));
            push_opt(&mut cli, "--out", str_arg(args, "out_path"));
        }
        "seda_routing_plan" => {
            cli.extend(["plan".into(), board]);
            let out_dir = str_arg(args, "out_dir").unwrap_or_else(|| "plans".into());
            cli.extend(["--out-dir".into(), out_dir]);
            push_opt(&mut cli, "--stage", str_arg(args, "stage"));
            push_opt(&mut cli, "--requirements", str_arg(args, "requirements_path"));
            push_opt(&mut cli, "--rules", str_arg(args, "rules_path"));
            push_opt(&mut cli, "--schematic", str_arg(args, "schematic_path"));
            push_opt(&mut cli, "--plane-layers", str_arg(args, "plane_layers"));
            push_opt(&mut cli, "--fixed", str_arg(args, "fixed"));
            push_opt(&mut cli, "--grid", num_arg(args, "grid").map(|v| v.to_string()));
            push_opt(&mut cli, "--grid-offset-cells", str_arg(args, "grid_offset_cells"));
            push_opt(&mut cli, "--direction-penalty", num_arg(args, "direction_penalty").map(|v| v.to_string()));
            push_opt(&mut cli, "--margin", num_arg(args, "margin").map(|v| v.to_string()));
            push_opt(&mut cli, "--place-iterations", int_arg(args, "place_iterations").map(|v| v.to_string()));
            push_opt(&mut cli, "--place-displacement-weight", num_arg(args, "place_displacement_weight").map(|v| v.to_string()));
            for weight in list_arg(args, "net_weights") {
                cli.push("--net-weight".into());
                cli.push(weight);
            }
            push_opt(&mut cli, "--seed", int_arg(args, "seed").map(|v| v.to_string()));
            push_opt(&mut cli, "--route-passes", int_arg(args, "route_passes").map(|v| v.to_string()));
            push_opt(&mut cli, "--attempts", int_arg(args, "attempts").map(|v| v.to_string()));
            push_opt(&mut cli, "--neck-down-width", num_arg(args, "neck_down_width").map(|v| v.to_string()));
            push_opt(&mut cli, "--include-nets", str_arg(args, "include_nets"));
            push_opt(&mut cli, "--exclude-nets", str_arg(args, "exclude_nets"));
            push_opt(&mut cli, "--height-map", str_arg(args, "height_map"));
            push_opt(&mut cli, "--microvia-diameter", num_arg(args, "microvia_diameter").map(|v| v.to_string()));
            push_opt(&mut cli, "--microvia-drill", num_arg(args, "microvia_drill").map(|v| v.to_string()));
            push_opt(&mut cli, "--via-pairs", str_arg(args, "via_pairs"));
            for flag in ["neck_down_all", "auto_neck_down", "auto_neck_down_all", "fine_retry", "pth_transitions", "skip_zone_nets", "no_skip_existing", "soft_pad_escape", "microvias", "allow_via_in_pad"] {
                if bool_arg(args, flag) {
                    cli.push(format!("--{}", flag.replace('_', "-")));
                }
            }
            if args.get("auto_stitch_vias").and_then(|v| v.as_bool()) == Some(false) {
                cli.push("--no-stitch-vias".into());
            }
            if args.get("avoid_plane_voids").and_then(|v| v.as_bool()) == Some(false) {
                cli.push("--no-avoid-plane-voids".into());
            }
        }
        "seda_routing_optimize" => {
            cli.extend(["optimize".into(), board]);
            let out_dir = str_arg(args, "out_dir").unwrap_or_else(|| "plans-opt".into());
            cli.extend(["--out-dir".into(), out_dir]);
            push_opt(&mut cli, "--requirements", str_arg(args, "requirements_path"));
            push_opt(&mut cli, "--rules", str_arg(args, "rules_path"));
            push_opt(&mut cli, "--plane-layers", str_arg(args, "plane_layers"));
            push_opt(&mut cli, "--schematic", str_arg(args, "schematic_path"));
            push_opt(&mut cli, "--seed", int_arg(args, "seed").map(|v| v.to_string()));
            push_opt(&mut cli, "--seeds", str_arg(args, "seeds"));
            push_opt(&mut cli, "--neck-caps", str_arg(args, "neck_caps"));
            push_opt(&mut cli, "--grids", str_arg(args, "grids"));
            push_opt(&mut cli, "--grid", num_arg(args, "grid").map(|v| v.to_string()));
            push_opt(&mut cli, "--objective", str_arg(args, "objective"));
            push_opt(&mut cli, "--via-cost", num_arg(args, "via_cost").map(|v| v.to_string()));
            push_opt(&mut cli, "--via-costs", str_arg(args, "via_costs"));
            push_opt(&mut cli, "--attempts", int_arg(args, "attempts").map(|v| v.to_string()));
            push_opt(&mut cli, "--passes", int_arg(args, "passes").map(|v| v.to_string()));
            push_opt(&mut cli, "--include-nets", str_arg(args, "include_nets"));
            push_opt(&mut cli, "--exclude-nets", str_arg(args, "exclude_nets"));
            push_opt(&mut cli, "--microvia-diameter", num_arg(args, "microvia_diameter").map(|v| v.to_string()));
            push_opt(&mut cli, "--microvia-drill", num_arg(args, "microvia_drill").map(|v| v.to_string()));
            push_opt(&mut cli, "--via-pairs", str_arg(args, "via_pairs"));
            if bool_arg(args, "microvias") {
                cli.push("--microvias".into());
            }
            if bool_arg(args, "rescue") {
                cli.push("--rescue".into());
            }
            if bool_arg(args, "auto_neck_down_all") {
                cli.push("--auto-neck-down-all".into());
            }
            if bool_arg(args, "skip_zone_nets") {
                cli.push("--skip-zone-nets".into());
            }
            if bool_arg(args, "no_skip_existing") {
                cli.push("--no-skip-existing".into());
            }
            if args.get("auto_stitch_vias").and_then(|v| v.as_bool()) == Some(false) {
                cli.push("--no-stitch-vias".into());
            }
            if bool_arg(args, "soft_pad_escape") {
                cli.push("--soft-pad-escape".into());
            }
            if args.get("avoid_plane_voids").and_then(|v| v.as_bool()) == Some(false) {
                cli.push("--no-avoid-plane-voids".into());
            }
            if bool_arg(args, "allow_via_in_pad") {
                cli.push("--allow-via-in-pad".into());
            }
        }
        "seda_routing_verify" => {
            cli.extend(["verify".into(), board]);
            push_opt(&mut cli, "--rules", str_arg(args, "rules_path"));
            push_opt(&mut cli, "--requirements", str_arg(args, "requirements_path"));
            push_opt(&mut cli, "--plane-layers", str_arg(args, "plane_layers"));
            push_opt(&mut cli, "--placement", str_arg(args, "placement_path"));
            push_opt(&mut cli, "--route", str_arg(args, "route_path"));
            push_opt(&mut cli, "--schematic", str_arg(args, "schematic_path"));
            push_opt(&mut cli, "--fixed", str_arg(args, "fixed"));
            push_opt(&mut cli, "--neck-down-width", num_arg(args, "neck_down_width").map(|v| v.to_string()));
            push_opt(&mut cli, "--out", str_arg(args, "out_path"));
            if bool_arg(args, "allow_via_in_pad") {
                cli.push("--allow-via-in-pad".into());
            }
            if bool_arg(args, "drc") {
                cli.push("--drc".into());
            }
        }
        "seda_routing_apply" => {
            if !bool_arg(args, "confirm") {
                return Err("pass confirm=true to modify the board".into());
            }
            cli.extend(["apply".into(), board, "--confirm".into()]);
            push_opt(&mut cli, "--placement", str_arg(args, "placement_path"));
            push_opt(&mut cli, "--route", str_arg(args, "route_path"));
            if bool_arg(args, "no_refill") {
                cli.push("--no-refill".into());
            }
            if bool_arg(args, "no_backup") {
                cli.push("--no-backup".into());
            }
            if bool_arg(args, "verify") {
                cli.push("--verify".into());
            }
            if bool_arg(args, "clean_islands") {
                cli.push("--clean-islands".into());
            }
        }
        other => return Err(format!("unknown tool: {other}")),
    }
    Ok(run_cli(&cli))
}

fn handle_request(method: &str, req: &Value) -> Result<Value, (i64, String)> {
    match method {
        "initialize" => {
            let version = req
                .pointer("/params/protocolVersion")
                .and_then(|v| v.as_str())
                .unwrap_or("2024-11-05");
            Ok(json!({
                "protocolVersion": version,
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "seda-routing", "version": env!("CARGO_PKG_VERSION")},
                "instructions": "sEDA-Routing: 3D multi-layer placement and routing for KiCad. Workflow: seda_routing_inspect -> seda_routing_rules -> seda_routing_plan/seda_routing_optimize -> seda_routing_verify -> seda_routing_apply(confirm=true). Plans never modify the board; apply requires confirm=true. Honor plan.replaced_nets (authoritative replacement scope when non-empty) and via kind/layer span; treat non-empty unrouted[] or validation.ok=false as incomplete. Via-in-pad is blocked by default and the via_in_pad check fails on via drill holes overlapping SMD pad copper; set allow_via_in_pad=true only for filled/capped via processes. Use auto_neck_down_all for dense boards, microvias/via_pairs for HDI, include_nets/exclude_nets for incremental routing. Run seda_routing_verify with drc=true (kicad-cli) before release."
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": tools()})),
        "tools/call" => {
            let name = req.pointer("/params/name").and_then(|v| v.as_str()).unwrap_or("");
            let args = req.pointer("/params/arguments").cloned().unwrap_or_else(|| json!({}));
            match call_tool(name, &args) {
                Ok(result) => Ok(result),
                Err(msg) => Ok(json!({
                    "content": [{"type": "text", "text": format!("error: {msg}")}],
                    "isError": true
                })),
            }
        }
        other => Err((-32601, format!("method not found: {other}"))),
    }
}

/// Run the MCP stdio server loop until stdin closes.
pub fn cmd_mcp() -> i32 {
    let stdin = io::stdin();
    let mut stdout = io::stdout();
    eprintln!("seda-routing mcp server ready (stdio, tools: 6)");
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("seda-routing mcp: invalid JSON request: {e}");
                continue;
            }
        };
        let Some(id) = req.get("id").cloned() else {
            continue; // notification (e.g. notifications/initialized)
        };
        let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");
        let response = match handle_request(method, &req) {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err((code, message)) => {
                json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
            }
        };
        if writeln!(stdout, "{}", response).is_err() {
            break;
        }
        let _ = stdout.flush();
    }
    0
}
