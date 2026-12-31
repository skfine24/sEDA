//! Embedded Web editor server (`seda serve`): a small std-only HTTP server
//! that serves the single-file UI and the shared typed command API.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio}; use std::sync::mpsc; use std::time::{Duration, Instant, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::ai;
use crate::ops;
use crate::project::{
    history_counts, load_library, load_project, redo_project, save_project, undo_project,
    ProjectCtx,
};

const EDITOR_HTML: &str = include_str!("../assets/editor.html");

fn native_file_stamp(path: &Path) -> Result<String, String> {
    let meta = std::fs::metadata(path)
        .map_err(|e| format!("cannot stat {}: {e}", path.display()))?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    Ok(format!("{name}:{}:{modified}", meta.len()))
}

/// Cheap project change token for live editor sync with external CLI saves.
fn revision_value(project_dir: &Path) -> Result<Value, String> {
    let (_, native_path) = crate::project::resolve_native(project_dir)?;
    let stamp = native_file_stamp(&native_path)?;
    Ok(json!({
        "ok": true,
        "stamp": stamp,
        "native_file": native_path.to_string_lossy(),
    }))
}

fn load_state(project_dir: &Path) -> Result<Value, String> {
    let ctx = load_project(project_dir)?;
    let file_stamp = native_file_stamp(&ctx.native_path).unwrap_or_default();
    let lib = load_library(&ctx)?;
    let schematic = ops::schematic_describe(&ctx.project, &lib);
    let board = ops::board_describe(&ctx.project, &lib);
    let (undo, redo) = history_counts(&ctx.dir);
    Ok(json!({
        "ok": true,
        "name": ctx.project.name,
        "revision": ctx.project.revision,
        "native_file": ctx.native_path,
        "file_stamp": file_stamp,
        "schematic": schematic,
        "board": board,
        "routing": ctx.project.routing,
        "firmware": ctx.project.firmware,
        "firmware_validation": crate::firmware::validate_doc(&ctx.project, &lib).to_json(),
        "mcu_candidates": crate::firmware::mcu_candidates(&ctx.project, &lib),
        "applied_skills": ctx.project.applied_skills,
        "drc_waivers": ctx.project.drc_waivers,
        "history": {"undo": undo, "redo": redo},
        "library_warnings": lib.warnings,
    }))
}

fn rule_value(req: &Value, key: &str) -> Result<Option<f64>, String> {
    match req.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            let n = v.as_f64().ok_or_else(|| format!("{key} must be a number"))?;
            if !n.is_finite() || n < 0.0 {
                return Err(format!("{key} must be a finite non-negative number"));
            }
            Ok(Some(n))
        }
    }
}

pub(crate) fn points_from_json(v: &Value) -> Result<Vec<seda_core::Point2>, String> {
    if let Some(s) = v.as_str() {
        return ops::parse_points(s);
    }
    let arr = v.as_array().ok_or("points must be an array or string")?;
    let mut out = Vec::new();
    for item in arr {
        if let Some(a) = item.as_array() {
            if a.len() >= 2 {
                let x = a[0].as_f64().ok_or("invalid x")?;
                let y = a[1].as_f64().ok_or("invalid y")?;
                out.push(seda_core::Point2::new(x, y));
                continue;
            }
        }
        if let (Some(x), Some(y)) = (item.get("x").and_then(|x| x.as_f64()), item.get("y").and_then(|y| y.as_f64())) {
            out.push(seda_core::Point2::new(x, y));
            continue;
        }
        return Err("each point must be [x,y] or {x,y}".into());
    }
    if out.is_empty() {
        return Err("no points supplied".into());
    }
    Ok(out)
}

fn req_bool_or(req: &Value, key: &str, default: bool) -> bool {
    req.get(key).and_then(|v| v.as_bool()).unwrap_or(default)
}

fn req_usize_or(req: &Value, key: &str, default: Option<usize>) -> Option<usize> {
    req.get(key)
        .and_then(|v| v.as_u64())
        .map(|v| v as usize)
        .or(default)
}

fn req_f64_or(req: &Value, key: &str, default: Option<f64>) -> Option<f64> {
    req.get(key).and_then(|v| v.as_f64()).or(default)
}

fn req_string_or(req: &Value, key: &str, default: Option<String>) -> Option<String> {
    req.get(key)
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or(default)
}

fn incremental_config_for(ctx: &ProjectCtx, req: &Value) -> Option<crate::incremental::IncrementalConfig> {
    let routing_bin = crate::find_routing_bin(None)?;
    let stem = crate::project::safe_stem(&ctx.project.name);
    let r = &ctx.project.routing;
    Some(crate::incremental::IncrementalConfig {
        routing_bin,
        work_dir: ctx.dir.join("out").join("routing-work"),
        plans_dir: ctx.dir.join("out").join("plans"),
        stem,
        grid: req_f64_or(req, "grid", r.grid_mm).or(Some(0.25)),
        passes: req_usize_or(req, "passes", r.route_passes),
        attempts: req_usize_or(req, "attempts", r.attempts),
        via_cost: r.via_cost,
        soft_penalty: r.soft_penalty,
        plane_layers: Vec::new(),
        objective: req_string_or(req, "objective", r.objective.clone()),
        rescue: req_bool_or(req, "auto_neck_down", r.auto_neck_down),
        skip_zone_nets: req_bool_or(req, "skip_zone_nets", r.skip_zone_nets),
        auto_neck_down_all: req_bool_or(req, "auto_neck_down_all", r.auto_neck_down_all),
        microvias: req_bool_or(req, "microvias", r.microvias),
        microvia_diameter: r.microvia_diameter,
        microvia_drill: r.microvia_drill,
        via_pairs: req_string_or(req, "via_pairs", r.via_pairs.clone()),
        soft_pad_escape: req_bool_or(req, "soft_pad_escape", r.soft_pad_escape),
        no_stitch_vias: req_bool_or(req, "no_stitch_vias", r.no_stitch_vias),
        no_avoid_plane_voids: req_bool_or(req, "no_avoid_plane_voids", r.no_avoid_plane_voids),
        allow_via_in_pad: ctx.project.design_rules.allow_via_in_pad,
    })
}

fn push_num_arg(req: &Value, key: &str, flag: &str, args: &mut Vec<String>) {
    if let Some(v) = req.get(key).and_then(|v| v.as_f64()) {
        if v.is_finite() {
            args.push(flag.into());
            args.push(v.to_string());
        }
    }
}

fn push_int_arg(req: &Value, key: &str, flag: &str, args: &mut Vec<String>) {
    if let Some(v) = req.get(key).and_then(|v| v.as_u64()) {
        args.push(flag.into());
        args.push(v.to_string());
    }
}

fn push_str_arg(req: &Value, key: &str, flag: &str, args: &mut Vec<String>) {
    if let Some(v) = req.get(key).and_then(|v| v.as_str()) {
        let t = v.trim();
        if !t.is_empty() {
            args.push(flag.into());
            args.push(t.to_string());
        }
    }
}

fn push_bool_arg(req: &Value, key: &str, flag: &str, args: &mut Vec<String>) {
    if req.get(key).and_then(|v| v.as_bool()).unwrap_or(false) {
        args.push(flag.into());
    }
}

/// Translate a Web `route` command payload into `seda route` CLI arguments.
///
/// `mode`: `route` (sEDA-Routing plan, routing stage only, keep placement), `optimize`
/// (sEDA-Routing multi-strategy, add `place: true` to run a placement step first), `place`
/// (`seda-routing plan --stage all`), `joint` (placement candidates + routing + refinement),
/// or `incremental` (re-route `nets` / a `footprint`'s nets with other copper preserved).
/// Requests without `mode` keep the legacy boolean mapping (`joint` > `incremental` >
/// `optimize` > `place`).
pub(crate) fn route_cli_args(req: &Value) -> Result<Vec<String>, String> {
    let mode = req
        .get("mode")
        .and_then(|v| v.as_str())
        .map(|m| m.trim().to_ascii_lowercase())
        .filter(|m| !m.is_empty());
    let optimize_req = req_bool_or(req, "optimize", false);
    let joint_req = req_bool_or(req, "joint", false);
    let place_req = req_bool_or(req, "place", false);
    let incremental_req = req_bool_or(req, "incremental", false);
    let mut args: Vec<String> = vec!["route".into()];
    match mode.as_deref() {
        Some("route") | Some("plan") => {}
        Some("optimize") => {
            args.push("--optimize".into());
            if place_req {
                args.push("--place".into());
            }
        }
        Some("place") => args.push("--place".into()),
        Some("joint") => args.push("--joint".into()),
        Some("incremental") => args.push("--incremental".into()),
        Some(other) => {
            return Err(format!(
                "unknown route mode '{other}' (expected route, optimize, place, joint or incremental)"
            ))
        }
        None => {
            if joint_req {
                args.push("--joint".into());
            } else if incremental_req {
                args.push("--incremental".into());
            } else if optimize_req {
                args.push("--optimize".into());
                if place_req {
                    args.push("--place".into());
                }
            } else {
                // Legacy Web UI request ({cmd:"route"}) defaulted to `plan --stage all`.
                args.push("--place".into());
            }
        }
    }
    if req_bool_or(req, "drc", true) {
        args.push("--drc".into());
    }
    push_num_arg(req, "grid", "--grid", &mut args);
    push_str_arg(req, "grids", "--grids", &mut args);
    push_str_arg(req, "seeds", "--seeds", &mut args);
    push_int_arg(req, "passes", "--passes", &mut args);
    push_int_arg(req, "attempts", "--attempts", &mut args);
    push_int_arg(req, "seed", "--seed", &mut args);
    push_num_arg(req, "via_cost", "--via-cost", &mut args);
    push_str_arg(req, "via_costs", "--via-costs", &mut args);
    push_num_arg(req, "soft_penalty", "--soft-penalty", &mut args);
    push_num_arg(req, "neck_down_width", "--neck-down-width", &mut args);
    push_str_arg(req, "neck_caps", "--neck-caps", &mut args);
    push_str_arg(req, "objective", "--objective", &mut args);
    push_str_arg(req, "grid_offset_cells", "--grid-offset-cells", &mut args);
    push_num_arg(req, "direction_penalty", "--direction-penalty", &mut args);
    push_str_arg(req, "via_pairs", "--via-pairs", &mut args);
    push_str_arg(req, "include_nets", "--include-nets", &mut args);
    push_str_arg(req, "exclude_nets", "--exclude-nets", &mut args);
    push_num_arg(req, "microvia_diameter", "--microvia-diameter", &mut args);
    push_num_arg(req, "microvia_drill", "--microvia-drill", &mut args);
    push_bool_arg(req, "auto_neck_down", "--auto-neck-down", &mut args);
    push_bool_arg(req, "auto_neck_down_all", "--auto-neck-down-all", &mut args);
    push_bool_arg(req, "neck_down_all", "--neck-down-all", &mut args);
    push_bool_arg(req, "fine_retry", "--fine-retry", &mut args);
    push_bool_arg(req, "skip_zone_nets", "--skip-zone-nets", &mut args);
    push_bool_arg(req, "no_skip_existing", "--no-skip-existing", &mut args);
    push_bool_arg(req, "pth_transitions", "--pth-transitions", &mut args);
    push_bool_arg(req, "microvias", "--microvias", &mut args);
    push_bool_arg(req, "soft_pad_escape", "--soft-pad-escape", &mut args);
    push_bool_arg(req, "no_stitch_vias", "--no-stitch-vias", &mut args);
    push_bool_arg(req, "no_avoid_plane_voids", "--no-avoid-plane-voids", &mut args);
    let routing_bin = req
        .get("routing_bin")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            req.get("spcb")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        });
    if let Some(p) = routing_bin {
        args.extend(["--routing-bin".into(), p]);
    }
    push_str_arg(req, "nets", "--nets", &mut args);
    push_str_arg(req, "footprint", "--footprint", &mut args);
    push_int_arg(req, "place_candidates", "--place-candidates", &mut args);
    push_int_arg(req, "refine", "--refine", &mut args);
    push_int_arg(req, "place_iterations", "--place-iterations", &mut args);
    if let Some(arr) = req.get("net_weights").and_then(|v| v.as_array()) {
        for w in arr.iter().filter_map(|v| v.as_str()) {
            let t = w.trim();
            if !t.is_empty() {
                args.extend(["--net-weight".into(), t.to_string()]);
            }
        }
    }
    Ok(args)
}

fn run_route_subprocess(project_dir: &Path, route_args: &[String]) -> Result<Value, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = std::fs::canonicalize(project_dir).unwrap_or_else(|_| project_dir.to_path_buf());
    let mut args: Vec<String> = vec![
        "--project".into(),
        dir.to_string_lossy().to_string(),
    ];
    args.extend(route_args.iter().cloned());
    let out = std::process::Command::new(exe)
        .args(&args)
        .output()
        .map_err(|e| format!("failed to run route: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let code = out.status.code().unwrap_or(1);
    match serde_json::from_str::<Value>(stdout.trim()) {
        Ok(v) => Ok(json!({
            "ok": code == 0 && v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false),
            "exit_code": code,
            "route": v,
            "stderr": if stderr.trim().is_empty() { Value::Null } else { json!(stderr.trim()) },
        })),
        Err(_) => Err(format!("route exited {code}: {}", stderr.trim())),
    }
}

/// Validate a Web-generated routing run id used to map a cancel flag file.
fn sanitize_route_run_id(raw: &str) -> Option<String> {
    let t = raw.trim();
    if !t.is_empty()
        && t.len() <= 64
        && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        Some(t.to_string())
    } else {
        None
    }
}

fn route_cancel_path(id: &str) -> PathBuf {
    std::env::temp_dir().join(format!("seda-route-cancel-{id}.flag"))
}

/// Removes the cancel flag file when the stream ends (success, cancel or error).
struct CancelFileGuard(Option<PathBuf>);

impl Drop for CancelFileGuard {
    fn drop(&mut self) {
        if let Some(p) = &self.0 {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// Streaming Web route endpoint (`POST /api/route`): spawns `seda route --progress` and
/// forwards `@@SEDA_PROGRESS@@` stderr lines as NDJSON `progress` events, then emits the
/// same route payload as `POST /api/command {cmd:"route"}` (type `result`) and a `done` event.
fn stream_route(stream: &mut TcpStream, project_dir: &Path, req: &Value) {
    let write_event = |stream: &mut TcpStream, ev: &Value| -> bool {
        let mut line = ev.to_string();
        line.push('\n');
        stream.write_all(line.as_bytes()).is_ok() && stream.flush().is_ok()
    };
    let route_args = match route_cli_args(req) {
        Ok(a) => a,
        Err(e) => {
            let text = json!({"ok": false, "error": e}).to_string();
            respond(stream, 400, "application/json; charset=utf-8", text.as_bytes());
            return;
        }
    };
    let cancel_path = req
        .get("run_id")
        .and_then(|v| v.as_str())
        .and_then(sanitize_route_run_id)
        .map(|id| route_cancel_path(&id));
    if let Some(p) = cancel_path.as_ref() {
        let _ = std::fs::remove_file(p);
    }
    let _cancel_guard = CancelFileGuard(cancel_path.clone());
    let head = "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson; charset=utf-8\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n";
    if stream.write_all(head.as_bytes()).is_err() || stream.flush().is_err() {
        return;
    }
    let started = Instant::now();
    let exe = match cli_executable() {
        Ok(p) => p,
        Err(e) => {
            let _ = write_event(stream, &json!({"type": "error", "message": e}));
            let _ = write_event(stream, &json!({"type": "done", "ok": false, "exit_code": Value::Null, "elapsed_ms": started.elapsed().as_millis() as u64}));
            return;
        }
    };
    let dir = std::fs::canonicalize(project_dir).unwrap_or_else(|_| project_dir.to_path_buf());
    let mut args: Vec<String> = vec!["--project".into(), dir.to_string_lossy().to_string()];
    args.extend(route_args.iter().cloned());
    args.push("--progress".into());
    if let Some(p) = cancel_path.as_ref() {
        args.push("--cancel-file".into());
        args.push(p.to_string_lossy().to_string());
    }
    let mut cmd = Command::new(&exe);
    cmd.args(&args);
    cmd.current_dir(project_dir);
    cmd.stdin(Stdio::null());
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let _ = write_event(stream, &json!({"type": "error", "message": format!("cannot start sEDA CLI: {e}")}));
            let _ = write_event(stream, &json!({"type": "done", "ok": false, "exit_code": Value::Null, "elapsed_ms": started.elapsed().as_millis() as u64}));
            return;
        }
    };
    let _ = write_event(stream, &json!({"type": "start", "mode": req.get("mode"), "elapsed_ms": 0}));
    enum RouteStreamEvent {
        Stdout(String),
        Stderr(String),
    }
    let (tx, rx) = mpsc::channel::<RouteStreamEvent>();
    let out_handle = child.stdout.take().map(|pipe| {
        let tx = tx.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                if tx.send(RouteStreamEvent::Stdout(line)).is_err() {
                    break;
                }
            }
        })
    });
    let err_handle = child.stderr.take().map(|pipe| {
        let tx = tx.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                if tx.send(RouteStreamEvent::Stderr(line)).is_err() {
                    break;
                }
            }
        })
    });
    let mut stdout_lines: Vec<String> = Vec::new();
    let mut stderr_lines: Vec<String> = Vec::new();
    let mut exit_status = None;
    let mut disconnected = false;
    let mut last_beat = Instant::now();
    loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(RouteStreamEvent::Stdout(line)) => stdout_lines.push(line),
            Ok(RouteStreamEvent::Stderr(line)) => {
                if let Some(mut ev) = crate::progress::parse_line(&line) {
                    if let Some(o) = ev.as_object_mut() {
                        o.insert(
                            "elapsed_ms".into(),
                            json!(started.elapsed().as_millis() as u64),
                        );
                    }
                    if !write_event(stream, &ev) {
                        disconnected = true;
                        break;
                    }
                } else if !line.trim().is_empty() {
                    stderr_lines.push(line);
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if exit_status.is_none() {
                    if let Ok(Some(status)) = child.try_wait() {
                        exit_status = Some(status);
                        break;
                    }
                }
                if last_beat.elapsed() >= Duration::from_millis(500) && !disconnected {
                    if !write_event(stream, &json!({"type": "heartbeat", "elapsed_ms": started.elapsed().as_millis() as u64})) {
                        disconnected = true;
                        break;
                    }
                    last_beat = Instant::now();
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                if exit_status.is_none() {
                    if let Ok(Some(status)) = child.try_wait() {
                        exit_status = Some(status);
                    }
                }
                break;
            }
        }
    }
    if disconnected {
        let _ = child.kill();
    }
    let final_status = if let Some(s) = exit_status {
        Some(s)
    } else {
        child.wait().ok()
    };
    if let Some(h) = out_handle {
        let _ = h.join();
    }
    if let Some(h) = err_handle {
        let _ = h.join();
    }
    while let Ok(ev) = rx.try_recv() {
        match ev {
            RouteStreamEvent::Stdout(line) => stdout_lines.push(line),
            RouteStreamEvent::Stderr(line) => {
                if let Some(mut pev) = crate::progress::parse_line(&line) {
                    if let Some(o) = pev.as_object_mut() {
                        o.insert(
                            "elapsed_ms".into(),
                            json!(started.elapsed().as_millis() as u64),
                        );
                    }
                    if !disconnected && !write_event(stream, &pev) {
                        disconnected = true;
                    }
                } else if !line.trim().is_empty() {
                    stderr_lines.push(line);
                }
            }
        }
    }
    if disconnected {
        return;
    }
    let code = final_status.and_then(|s| s.code()).unwrap_or(1);
    let stdout = stdout_lines.join("\n");
    let stderr = stderr_lines.join("\n");
    let cancelled = format!("{stdout}\n{stderr}")
        .to_ascii_lowercase()
        .contains("routing cancelled");
    let mut result = match serde_json::from_str::<Value>(stdout.trim()) {
        Ok(v) => json!({
            "ok": code == 0 && v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false),
            "exit_code": code,
            "route": v,
            "stderr": if stderr.trim().is_empty() { Value::Null } else { json!(stderr.trim()) },
        }),
        Err(_) => json!({"ok": false, "error": format!("route exited {code}: {}", stderr.trim())}),
    };
    if cancelled {
        if let Some(o) = result.as_object_mut() {
            o.insert("cancelled".into(), json!(true));
        }
    }
    let _ = write_event(
        stream,
        &json!({
            "type": "result",
            "result": result,
            "elapsed_ms": started.elapsed().as_millis() as u64
        }),
    );
    let _ = write_event(
        stream,
        &json!({
            "type": "done",
            "ok": result.get("ok").and_then(|v| v.as_bool()).unwrap_or(false),
            "exit_code": code,
            "elapsed_ms": started.elapsed().as_millis() as u64
        }),
    );
}

/// Apply a `{cmd:"update_routing"}` patch to project routing defaults.
/// Omitted keys keep their value; `null` (or `""` for strings) clears optional values.
pub(crate) fn apply_routing_patch(r: &mut seda_core::RoutingOptions, req: &Value) -> Result<(), String> {
    fn opt_num(req: &Value, key: &str, min: f64, positive: bool) -> Result<Option<Option<f64>>, String> {
        match req.get(key) {
            None => Ok(None),
            Some(Value::Null) => Ok(Some(None)),
            Some(v) => {
                let n = v.as_f64().ok_or_else(|| format!("{key} must be a number"))?;
                if !n.is_finite() || n < min || (positive && n <= 0.0) {
                    return Err(format!(
                        "{key} must be {}",
                        if positive { "> 0" } else { ">= 0" }
                    ));
                }
                Ok(Some(Some(n)))
            }
        }
    }
    fn opt_uint(req: &Value, key: &str, min: u64) -> Result<Option<Option<u64>>, String> {
        match req.get(key) {
            None => Ok(None),
            Some(Value::Null) => Ok(Some(None)),
            Some(v) => {
                let n = v.as_u64().ok_or_else(|| format!("{key} must be a non-negative integer"))?;
                if n < min {
                    return Err(format!("{key} must be >= {min}"));
                }
                Ok(Some(Some(n)))
            }
        }
    }
    fn opt_bool(req: &Value, key: &str) -> Result<Option<bool>, String> {
        match req.get(key) {
            None => Ok(None),
            Some(Value::Bool(b)) => Ok(Some(*b)),
            Some(_) => Err(format!("{key} must be a boolean")),
        }
    }
    fn opt_choice(
        req: &Value,
        key: &str,
        choices: &[&str],
    ) -> Result<Option<Option<String>>, String> {
        match req.get(key) {
            None => Ok(None),
            Some(Value::Null) => Ok(Some(None)),
            Some(v) => {
                let t = v.as_str().ok_or_else(|| format!("{key} must be a string"))?.trim();
                if t.is_empty() {
                    return Ok(Some(None));
                }
                if !choices.contains(&t) {
                    return Err(format!("{key} must be one of: {}", choices.join(", ")));
                }
                Ok(Some(Some(t.to_string())))
            }
        }
    }
    if let Some(v) = opt_num(req, "grid_mm", 0.01, true)? {
        r.grid_mm = v;
    }
    if let Some(v) = opt_num(req, "via_cost", 0.0, false)? {
        r.via_cost = v;
    }
    if let Some(v) = opt_num(req, "soft_penalty", 0.0, false)? {
        r.soft_penalty = v;
    }
    if let Some(v) = opt_num(req, "microvia_diameter", 0.01, true)? {
        r.microvia_diameter = v;
    }
    if let Some(v) = opt_num(req, "microvia_drill", 0.01, true)? {
        r.microvia_drill = v;
    }
    if let Some(v) = opt_uint(req, "route_passes", 1)? {
        r.route_passes = v.map(|x| x as usize);
    }
    if let Some(v) = opt_uint(req, "attempts", 1)? {
        r.attempts = v.map(|x| x as usize);
    }
    if let Some(v) = opt_uint(req, "seed", 0)? {
        r.seed = v;
    }
    if let Some(v) = opt_choice(req, "strategy", &["route", "optimize", "place", "joint"])? {
        r.strategy = v;
    }
    if let Some(v) = opt_choice(req, "objective", &["completion", "width", "vias"])? {
        r.objective = v;
    }
    match req.get("via_pairs") {
        None => {}
        Some(Value::Null) => r.via_pairs = None,
        Some(v) => {
            let t = v.as_str().ok_or("via_pairs must be a string")?.trim();
            if t.is_empty() {
                r.via_pairs = None;
            } else {
                for part in t.split(',') {
                    let sides: Vec<&str> = part.split(':').map(|x| x.trim()).collect();
                    if sides.len() != 2 || sides[0].is_empty() || sides[1].is_empty() {
                        return Err(format!(
                            "via_pairs must be comma-separated LAYER:LAYER pairs (bad entry '{part}')"
                        ));
                    }
                }
                r.via_pairs = Some(t.to_string());
            }
        }
    }
    if let Some(v) = opt_bool(req, "auto_neck_down")? {
        r.auto_neck_down = v;
    }
    if let Some(v) = opt_bool(req, "auto_neck_down_all")? {
        r.auto_neck_down_all = v;
    }
    if let Some(v) = opt_bool(req, "fine_retry")? {
        r.fine_retry = v;
    }
    if let Some(v) = opt_bool(req, "microvias")? {
        r.microvias = v;
    }
    if let Some(v) = opt_bool(req, "soft_pad_escape")? {
        r.soft_pad_escape = v;
    }
    if let Some(v) = opt_bool(req, "no_stitch_vias")? {
        r.no_stitch_vias = v;
    }
    if let Some(v) = opt_bool(req, "no_avoid_plane_voids")? {
        r.no_avoid_plane_voids = v;
    }
    if let Some(v) = opt_bool(req, "skip_zone_nets")? {
        r.skip_zone_nets = v;
    }
    if let (Some(d), Some(h)) = (r.microvia_diameter, r.microvia_drill) {
        if h >= d {
            return Err("microvia_drill must be smaller than microvia_diameter".into());
        }
    }
    Ok(())
}

#[derive(Debug, Clone)]
struct MoveSpec {
    reference: String,
    x: Option<f64>,
    y: Option<f64>,
    rotation: Option<f64>,
    side: Option<seda_core::Side>,
}

fn parse_side(req: &Value) -> Option<seda_core::Side> {
    match req.get("side").and_then(|v| v.as_str()) {
        Some("bottom") => Some(seda_core::Side::Bottom),
        Some("top") => Some(seda_core::Side::Top),
        _ => None,
    }
}

fn parse_move_specs(req: &Value) -> Result<Vec<MoveSpec>, String> {
    if let Some(arr) = req.get("moves").and_then(|v| v.as_array()) {
        if arr.is_empty() {
            return Err("moves must not be empty".into());
        }
        let mut out = Vec::with_capacity(arr.len());
        for mv in arr {
            let reference = mv
                .get("reference")
                .and_then(|v| v.as_str())
                .ok_or("move entry missing reference")?
                .to_string();
            out.push(MoveSpec {
                reference,
                x: mv.get("x").and_then(|v| v.as_f64()),
                y: mv.get("y").and_then(|v| v.as_f64()),
                rotation: mv.get("rotation").and_then(|v| v.as_f64()),
                side: parse_side(mv),
            });
        }
        return Ok(out);
    }
    let reference = req
        .get("reference")
        .and_then(|v| v.as_str())
        .ok_or("missing reference (or moves array)")?
        .to_string();
    Ok(vec![MoveSpec {
        reference,
        x: req.get("x").and_then(|v| v.as_f64()),
        y: req.get("y").and_then(|v| v.as_f64()),
        rotation: req.get("rotation").and_then(|v| v.as_f64()),
        side: parse_side(req),
    }])
}

fn apply_move_specs(
    project: &mut seda_core::Project,
    specs: &[MoveSpec],
) -> Result<Vec<(String, f64, f64)>, String> {
    for spec in specs {
        seda_cad::move_footprint(
            project,
            &spec.reference,
            spec.x,
            spec.y,
            spec.rotation,
            spec.side,
            None,
        )?;
    }
    let mut moved = Vec::with_capacity(specs.len());
    for spec in specs {
        if let Some(fp) = project
            .board
            .footprints
            .iter()
            .find(|f| f.reference == spec.reference)
        {
            moved.push((spec.reference.clone(), fp.x, fp.y));
        }
    }
    Ok(moved)
}

fn moved_net_names(
    project: &seda_core::Project,
    lib: &seda_library::Library,
    references: &[String],
) -> Vec<String> {
    let mut nets: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for r in references {
        for n in crate::incremental::routed_footprint_nets(project, lib, r) {
            nets.insert(n);
        }
    }
    nets.into_iter().collect()
}

/// Live preview during footprint drag (single or multi-select): apply the move(s) on an
/// in-memory project copy, incrementally reroute affected nets in a preview work dir, and
/// return the resulting tracks/vias WITHOUT saving the project.
fn preview_move_reroute(project_dir: &Path, req: &Value) -> Result<Value, String> {
    let mut ctx = load_project(project_dir)?;
    let lib = load_library(&ctx)?;
    let specs = parse_move_specs(req)?;
    let moved = apply_move_specs(&mut ctx.project, &specs)?;
    let refs: Vec<String> = moved.iter().map(|(r, _, _)| r.clone()).collect();
    let moves_json: Vec<Value> = moved
        .iter()
        .map(|(r, x, y)| json!({"reference": r, "x": x, "y": y}))
        .collect();
    let first_ref = refs.first().cloned().unwrap_or_default();
    let first_xy = moved.first().map(|(_, x, y)| (*x, *y)).unwrap_or((0.0, 0.0));
    let nets: Vec<String> = match req.get("nets").and_then(|v| v.as_str()) {
        Some(s) => crate::incremental::parse_net_list(Some(s)),
        None => moved_net_names(&ctx.project, &lib, &refs),
    };
    if nets.is_empty() {
        return Ok(json!({
            "ok": true, "preview": true, "routed": false,
            "skipped": "no routed nets on footprint",
            "reference": first_ref, "x": first_xy.0, "y": first_xy.1,
            "moves": moves_json
        }));
    }
    let Some(mut cfg) = incremental_config_for(&ctx, req) else {
        return Ok(json!({
            "ok": false, "preview": true, "routed": false,
            "error": "seda-routing executable not found"
        }));
    };
    cfg.work_dir = ctx.dir.join("out").join("routing-work").join("preview");
    cfg.plans_dir = ctx.dir.join("out").join("plans").join("preview");
    match crate::incremental::run_incremental_route(&mut ctx.project, &lib, &cfg, &nets) {
        Ok(rep) => Ok(json!({
            "ok": true,
            "preview": true,
            "routed": true,
            "reference": first_ref,
            "x": first_xy.0,
            "y": first_xy.1,
            "moves": moves_json,
            "nets": nets,
            "tracks": ctx.project.board.tracks,
            "vias": ctx.project.board.vias,
            "route": rep,
        })),
        Err(e) => Ok(json!({
            "ok": false, "preview": true, "routed": false,
            "reference": first_ref, "x": first_xy.0, "y": first_xy.1,
            "moves": moves_json,
            "nets": nets, "error": e
        })),
    }
}

fn handle_command(project_dir: &Path, req: &Value) -> Value {
    let cmd = req.get("cmd").and_then(|v| v.as_str()).unwrap_or("");
    if cmd == "undo" || cmd == "redo" {
        let result = (|| -> Result<Value, String> {
            let ctx = load_project(project_dir)?;
            if cmd == "undo" {
                undo_project(&ctx)
            } else {
                redo_project(&ctx)
            }
        })();
        return match result {
            Ok(v) => v,
            Err(e) => json!({"ok": false, "error": e}),
        };
    }
    if cmd == "preview_move_reroute" {
        return match preview_move_reroute(project_dir, req) {
            Ok(v) => v,
            Err(e) => json!({"ok": false, "error": e}),
        };
    }
    if cmd == "route" {
        return match route_cli_args(req).and_then(|args| run_route_subprocess(project_dir, &args)) {
            Ok(v) => v,
            Err(e) => json!({"ok": false, "error": e}),
        };
    }
    let result = (|| -> Result<Value, String> {
        let mut ctx = load_project(project_dir)?;
        let lib = load_library(&ctx)?;
        let mut res = match cmd {
            "save" => json!({"ok": true}),
            "add_part" => {
                let part = req.get("part").and_then(|v| v.as_str()).ok_or("missing part")?;
                let footprint = req
                    .get("footprint")
                    .and_then(|v| v.as_str())
                    .or_else(|| req.get("footprint_id").and_then(|v| v.as_str()))
                    .map(|s| s.to_string());
                ops::add_part(
                    &mut ctx.project,
                    &lib,
                    part,
                    req.get("reference").and_then(|v| v.as_str()).map(|s| s.to_string()),
                    req.get("value").and_then(|v| v.as_str()).map(|s| s.to_string()),
                    footprint,
                    req.get("x").and_then(|v| v.as_f64()),
                    req.get("y").and_then(|v| v.as_f64()),
                    req.get("rotation").and_then(|v| v.as_f64()).unwrap_or(0.0),
                )?
            }
            "move_symbol" => {
                let reference = req.get("reference").and_then(|v| v.as_str()).ok_or("missing reference")?;
                ops::move_symbol(
                    &mut ctx.project,
                    reference,
                    req.get("x").and_then(|v| v.as_f64()),
                    req.get("y").and_then(|v| v.as_f64()),
                    req.get("rotation").and_then(|v| v.as_f64()),
                )?
            }
            "move_footprint" => {
                let reference = req.get("reference").and_then(|v| v.as_str()).ok_or("missing reference")?;
                let locked = req.get("locked").and_then(|v| v.as_bool());
                let side = match req.get("side").and_then(|v| v.as_str()) {
                    Some("bottom") => Some(seda_core::Side::Bottom),
                    Some("top") => Some(seda_core::Side::Top),
                    _ => None,
                };
                seda_cad::move_footprint(
                    &mut ctx.project,
                    reference,
                    req.get("x").and_then(|v| v.as_f64()),
                    req.get("y").and_then(|v| v.as_f64()),
                    req.get("rotation").and_then(|v| v.as_f64()),
                    side,
                    locked,
                )?;
                json!({"ok": true, "reference": reference})
            }
            "move_and_reroute" => {
                let specs = parse_move_specs(req)?;
                let before = ctx.project.clone();
                let moved = apply_move_specs(&mut ctx.project, &specs)?;
                let refs: Vec<String> = moved.iter().map(|(r, _, _)| r.clone()).collect();
                let moves_json: Vec<Value> = moved
                    .iter()
                    .map(|(r, x, y)| json!({"reference": r, "x": x, "y": y}))
                    .collect();
                let first_ref = refs.first().cloned().unwrap_or_default();
                let want_route = req.get("route").and_then(|v| v.as_bool()).unwrap_or(true);
                let mut routed = false;
                let mut route_val = json!({"ok": true, "skipped": "route disabled"});
                let mut warning: Option<String> = None;
                if want_route {
                    let nets: Vec<String> = match req.get("nets").and_then(|v| v.as_str()) {
                        Some(s) => crate::incremental::parse_net_list(Some(s)),
                        None => moved_net_names(&ctx.project, &lib, &refs),
                    };
                    if nets.is_empty() {
                        route_val = json!({"ok": true, "skipped": "no routed nets on footprint"});
                    } else if let Some(cfg) = incremental_config_for(&ctx, req) {
                        match crate::incremental::run_incremental_route(&mut ctx.project, &lib, &cfg, &nets) {
                            Ok(rep) => {
                                routed = rep.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
                                route_val = rep;
                            }
                            Err(e) => {
                                ctx.project = before;
                                return Err(format!("Move reverted: {e}"));
                            }
                        }
                    } else {
                        warning = Some("seda-routing executable not found; footprint moved without rerouting".into());
                        route_val = json!({"ok": false, "error": "seda-routing not found"});
                    }
                }
                let drc = seda_cad::run_drc(&ctx.project, &lib);
                json!({
                    "ok": true, "reference": first_ref, "moved": moves_json,
                    "routed": routed, "route": route_val, "warning": warning,
                    "drc": {"ok": drc.ok, "errors": drc.errors}
                })
            }
            "incremental_route" => {
                let before = ctx.project.clone();
                let nets: Vec<String> = match req.get("nets").and_then(|v| v.as_str()) {
                    Some(s) => crate::incremental::parse_net_list(Some(s)),
                    None => match req.get("reference").and_then(|v| v.as_str()) {
                        Some(r) => crate::incremental::routed_footprint_nets(&ctx.project, &lib, r),
                        None => Vec::new(),
                    },
                };
                if nets.is_empty() {
                    return Err("incremental_route requires nets or a reference with routed nets".into());
                }
                let cfg = incremental_config_for(&ctx, req).ok_or("seda-routing executable not found")?;
                match crate::incremental::run_incremental_route(&mut ctx.project, &lib, &cfg, &nets) {
                    Ok(rep) => {
                        let routed = rep.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
                        json!({"ok": true, "routed": routed, "nets": nets, "route": rep})
                    }
                    Err(e) => {
                        ctx.project = before;
                        return Err(e);
                    }
                }
            }
            "update_footprint" => {
                let reference = req.get("reference").and_then(|v| v.as_str()).ok_or("missing reference")?;
                let side = match req.get("side").and_then(|v| v.as_str()) {
                    Some("bottom") => Some(seda_core::Side::Bottom),
                    Some("top") => Some(seda_core::Side::Top),
                    Some(other) => return Err(format!("unknown side '{other}' (top, bottom)")),
                    None => None,
                };
                seda_cad::move_footprint(
                    &mut ctx.project,
                    reference,
                    req.get("x").and_then(|v| v.as_f64()),
                    req.get("y").and_then(|v| v.as_f64()),
                    req.get("rotation").and_then(|v| v.as_f64()),
                    side,
                    req.get("locked").and_then(|v| v.as_bool()),
                )?;
                let value = req.get("value").and_then(|v| v.as_str());
                let mpn = req.get("mpn").and_then(|v| v.as_str());
                if value.is_some() || mpn.is_some() {
                    seda_cad::set_footprint_fields(&mut ctx.project, reference, value, mpn)?;
                }
                json!({"ok": true, "reference": reference})
            }
            "set_model" => {
                let reference = req.get("reference").and_then(|v| v.as_str()).ok_or("missing reference")?;
                let clear = req.get("clear").and_then(|v| v.as_bool()).unwrap_or(false);
                let parse_vec = |key: &str| -> Result<Option<[f64; 3]>, String> {
                    match req.get(key) {
                        None | Some(Value::Null) => Ok(None),
                        Some(Value::Array(a)) if a.len() == 3 => {
                            let mut out = [0.0f64; 3];
                            for (i, v) in a.iter().enumerate() {
                                let n = v.as_f64().ok_or_else(|| format!("{key} must contain numbers"))?;
                                if !n.is_finite() {
                                    return Err(format!("{key} must be finite"));
                                }
                                out[i] = n;
                            }
                            Ok(Some(out))
                        }
                        Some(Value::String(text)) => {
                            let vals: Vec<f64> = text
                                .split(',')
                                .map(|s| s.trim().parse::<f64>())
                                .collect::<Result<Vec<_>, _>>()
                                .map_err(|_| format!("{key} must be three comma-separated numbers"))?;
                            if vals.len() != 3 || vals.iter().any(|v| !v.is_finite()) {
                                return Err(format!("{key} must be three finite numbers (x,y,z)"));
                            }
                            Ok(Some([vals[0], vals[1], vals[2]]))
                        }
                        Some(_) => Err(format!("{key} must be an array [x,y,z] or 'x,y,z'")),
                    }
                };
                let model = req.get("model").and_then(|v| v.as_str());
                let offset = parse_vec("offset")?;
                let rotation = parse_vec("rotation")?;
                let scale = parse_vec("scale")?;
                if clear && (model.is_some() || offset.is_some() || rotation.is_some() || scale.is_some()) {
                    return Err("clear cannot be combined with model/offset/rotation/scale".into());
                }
                if !clear && model.is_none() && offset.is_none() && rotation.is_none() && scale.is_none() {
                    return Err("set_model requires model, offset, rotation, scale or clear".into());
                }
                seda_cad::set_footprint_model(
                    &mut ctx.project,
                    reference,
                    model,
                    offset,
                    rotation,
                    scale,
                    clear,
                )?;
                let fp = ctx
                    .project
                    .board
                    .footprints
                    .iter()
                    .find(|f| f.reference == reference)
                    .ok_or("reference not found")?;
                let scale_out = fp
                    .model_scale_xyz
                    .map(|s| vec![s[0], s[1], s[2]])
                    .or_else(|| fp.model_scale.map(|s| vec![s, s, s]))
                    .unwrap_or_else(|| vec![1.0, 1.0, 1.0]);
                json!({
                    "ok": true,
                    "reference": reference,
                    "model": fp.model,
                    "offset": fp.model_offset,
                    "rotation": fp.model_rotation,
                    "scale": scale_out,
                })
            }
            "add_footprint" => {
                let part = req
                    .get("part")
                    .and_then(|v| v.as_str())
                    .or_else(|| req.get("part_id").and_then(|v| v.as_str()))
                    .ok_or("missing part")?;
                let x = req.get("x").and_then(|v| v.as_f64()).ok_or("missing x")?;
                let y = req.get("y").and_then(|v| v.as_f64()).ok_or("missing y")?;
                let side = match req.get("side").and_then(|v| v.as_str()) {
                    Some("bottom") => Some(seda_core::Side::Bottom),
                    Some("top") => Some(seda_core::Side::Top),
                    Some(other) => return Err(format!("unknown side '{other}' (top, bottom)")),
                    None => None,
                };
                let reference = seda_cad::add_board_footprint(
                    &mut ctx.project,
                    &lib,
                    part,
                    req.get("reference").and_then(|v| v.as_str()),
                    x,
                    y,
                    req.get("rotation").and_then(|v| v.as_f64()).unwrap_or(0.0),
                    side,
                    req.get("locked").and_then(|v| v.as_bool()).unwrap_or(false),
                )?;
                json!({"ok": true, "reference": reference, "part_id": part, "board_only": true})
            }
            "remove_footprint" => {
                let reference = req.get("reference").and_then(|v| v.as_str()).ok_or("missing reference")?;
                seda_cad::remove_footprint(&mut ctx.project, reference)?;
                json!({"ok": true, "removed": reference})
            }
            "apply_actions" => {
                let actions = req
                    .get("actions")
                    .and_then(|v| v.as_array())
                    .ok_or("missing actions array")?;
                let results = crate::actions::apply_edit_actions(&mut ctx.project, &lib, actions)?;
                json!({"ok": true, "applied": results.len(), "results": results})
            }
            "update_rules" => {
                let mut rules = ctx.project.design_rules.clone();
                let mut changed = false;
                let fields: [(&str, &mut f64); 13] = [
                    ("min_track_width", &mut rules.min_track_width),
                    ("min_clearance", &mut rules.min_clearance),
                    ("min_via_diameter", &mut rules.min_via_diameter),
                    ("min_via_drill", &mut rules.min_via_drill),
                    ("hole_clearance", &mut rules.hole_clearance),
                    ("copper_edge_clearance", &mut rules.copper_edge_clearance),
                    ("min_annular_ring", &mut rules.min_annular_ring),
                    ("hole_to_board_edge", &mut rules.hole_to_board_edge),
                    ("solder_mask_web_mm", &mut rules.solder_mask_web_mm),
                    ("via_smd_clearance_mm", &mut rules.via_smd_clearance_mm),
                    ("silk_pad_clearance_mm", &mut rules.silk_pad_clearance_mm),
                    ("min_text_height", &mut rules.min_text_height),
                    ("min_text_thickness", &mut rules.min_text_thickness),
                ];
                for (key, slot) in fields {
                    if let Some(v) = rule_value(req, key)? {
                        *slot = v;
                        changed = true;
                    }
                }
                if let Some(v) = req.get("allow_via_in_pad") {
                    match v {
                        Value::Null => {}
                        Value::Bool(b) => {
                            if rules.allow_via_in_pad != *b {
                                rules.allow_via_in_pad = *b;
                                changed = true;
                            }
                        }
                        _ => return Err("allow_via_in_pad must be a boolean".into()),
                    }
                }
                if changed {
                    ctx.project.design_rules = rules;
                }
                json!({"ok": true, "design_rules": ctx.project.design_rules})
            }
            "update_routing" => {
                let mut routing = ctx.project.routing.clone();
                apply_routing_patch(&mut routing, req)?;
                ctx.project.routing = routing;
                json!({"ok": true, "routing": ctx.project.routing})
            }
            "schematic_blocks_auto" => {
                let layout = req.get("layout").and_then(|v| v.as_bool()).unwrap_or(true);
                let reset = req.get("reset").and_then(|v| v.as_bool()).unwrap_or(false);
                seda_schematic::blocks::auto_blocks_with(&mut ctx.project, &lib, layout, reset)
            }
            "schematic_blocks_clear" => seda_schematic::blocks::clear_blocks(&mut ctx.project),
            "update_firmware" => {
                let doc_val = req.get("firmware").unwrap_or(req);
                let doc = crate::firmware::doc_from_json(doc_val)?;
                ctx.project.firmware = doc;
                let validation = crate::firmware::validate_doc(&ctx.project, &lib);
                json!({
                    "ok": true,
                    "firmware": ctx.project.firmware,
                    "firmware_validation": validation.to_json(),
                })
            }
            "firmware_validate" => {
                let doc = match req.get("firmware") {
                    Some(v) if !v.is_null() => crate::firmware::doc_from_json(v)?,
                    _ => ctx.project.firmware.clone(),
                };
                let mut project = ctx.project.clone();
                project.firmware = doc;
                let validation = crate::firmware::validate_doc(&project, &lib);
                json!({"ok": true, "validation": validation.to_json()})
            }
            "firmware_generate" => {
                let doc = match req.get("firmware") {
                    Some(v) if !v.is_null() => crate::firmware::doc_from_json(v)?,
                    _ => ctx.project.firmware.clone(),
                };
                let out_dir = ctx.dir.join("firmware");
                let report = crate::firmware::generate(&ctx.project, &lib, &doc, &out_dir)?;
                json!({"ok": true, "result": report})
            }
            "firmware_simulate" => {
                let doc = match req.get("firmware") {
                    Some(v) if !v.is_null() => crate::firmware::doc_from_json(v)?,
                    _ => ctx.project.firmware.clone(),
                };
                let steps = req.get("steps").and_then(|v| v.as_u64()).map(|v| v as usize);
                let inputs = match req.get("inputs") {
                    Some(v) if !v.is_null() => crate::firmware::inputs_from_json(v)?,
                    _ => std::collections::BTreeMap::new(),
                };
                let report = crate::firmware::simulate(&doc, steps, &inputs)?;
                json!({"ok": true, "result": report})
            }
            "set_netclass" => crate::netclass::set_netclass_from_value(&mut ctx.project, req)?,
            "remove_netclass" => {
                let name = req.get("name").and_then(|v| v.as_str()).ok_or("missing name")?;
                crate::netclass::remove_netclass(&mut ctx.project, name)?
            }
            "waiver_add" => {
                let check = req
                    .get("check")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let contains = req
                    .get("contains")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let reason = req
                    .get("reason")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if check.is_empty() {
                    return Err("check must not be empty (use '*' for any check)".into());
                }
                if contains.is_empty() {
                    return Err("contains must not be empty".into());
                }
                let id = format!(
                    "w-{}",
                    &seda_core::sha256_hex_str(&format!("{check}|{contains}|{reason}"))[..8]
                );
                if let Some(existing) = ctx.project.drc_waivers.iter_mut().find(|w| w.id == id) {
                    existing.check = check.clone();
                    existing.contains = contains.clone();
                    existing.reason = reason.clone();
                } else {
                    ctx.project.drc_waivers.push(seda_core::DrcWaiver {
                        id: id.clone(),
                        check,
                        contains,
                        reason,
                    });
                }
                json!({"ok": true, "id": id, "waivers": ctx.project.drc_waivers})
            }
            "waiver_remove" => {
                let id = req.get("id").and_then(|v| v.as_str()).ok_or("missing id")?;
                let before = ctx.project.drc_waivers.len();
                ctx.project.drc_waivers.retain(|w| w.id != id);
                if ctx.project.drc_waivers.len() == before {
                    return Err(format!("DRC waiver '{id}' not found"));
                }
                json!({"ok": true, "removed": id, "waivers": ctx.project.drc_waivers})
            }
            "update_symbol" => {
                let reference = req.get("reference").and_then(|v| v.as_str()).ok_or("missing reference")?;
                let value = req.get("value").and_then(|v| v.as_str()).map(|s| s.to_string());
                let dnp = req.get("dnp").and_then(|v| v.as_bool());
                let locked = req.get("locked").and_then(|v| v.as_bool());
                ops::move_symbol(
                    &mut ctx.project,
                    reference,
                    req.get("x").and_then(|v| v.as_f64()),
                    req.get("y").and_then(|v| v.as_f64()),
                    req.get("rotation").and_then(|v| v.as_f64()),
                )?;
                let res = ops::set_symbol_field(
                    &mut ctx.project,
                    &lib,
                    reference,
                    value.clone(),
                    None,
                    dnp,
                    locked,
                )?;
                if let Some(v) = &value {
                    if ctx.project.board.footprints.iter().any(|f| f.reference == reference) {
                        seda_cad::set_footprint_fields(&mut ctx.project, reference, Some(v.as_str()), None)?;
                    }
                }
                res
            }
            "add_track" => {
                let net = req.get("net").and_then(|v| v.as_str()).ok_or("missing net")?;
                let layer = req.get("layer").and_then(|v| v.as_str()).ok_or("missing layer")?;
                let pts = points_from_json(req.get("points").unwrap_or(&Value::Null))?;
                let width = req.get("width").and_then(|v| v.as_f64());
                let id = seda_cad::add_track(&mut ctx.project, net, layer, width, pts)?;
                json!({"ok": true, "id": id})
            }
            "add_via" => {
                let net = req.get("net").and_then(|v| v.as_str()).ok_or("missing net")?;
                let x = req.get("x").and_then(|v| v.as_f64()).ok_or("missing x")?;
                let y = req.get("y").and_then(|v| v.as_f64()).ok_or("missing y")?;
                let id = seda_cad::add_via(
                    &mut ctx.project,
                    net,
                    x,
                    y,
                    req.get("diameter").and_then(|v| v.as_f64()),
                    req.get("drill").and_then(|v| v.as_f64()),
                )?;
                json!({"ok": true, "id": id})
            }
            "add_wire" => {
                let pts = points_from_json(req.get("points").unwrap_or(&Value::Null))?;
                ops::add_wire(&mut ctx.project, pts)?
            }
            "add_label" => {
                let name = req.get("name").and_then(|v| v.as_str()).ok_or("missing name")?;
                let at = if let (Some(x), Some(y)) = (
                    req.get("x").and_then(|v| v.as_f64()),
                    req.get("y").and_then(|v| v.as_f64()),
                ) {
                    seda_core::Point2::new(x, y)
                } else if let Some(s) = req.get("at").and_then(|v| v.as_str()) {
                    ops::parse_at(s, &ctx.project, &lib)?
                } else {
                    return Err("missing x,y".into());
                };
                let kind = ops::parse_label_kind(req.get("kind").and_then(|v| v.as_str()).unwrap_or("local"))?;
                ops::add_label(&mut ctx.project, name, at, kind)?
            }
            "add_junction" => {
                let pts = points_from_json(req.get("points").unwrap_or(&Value::Null))?;
                ops::add_junction(&mut ctx.project, pts[0])?
            }
            "add_nc" => {
                let pts = points_from_json(req.get("points").unwrap_or(&Value::Null))?;
                ops::add_no_connect(&mut ctx.project, pts[0])?
            }
            "sync_board" => {
                let rep = seda_cad::sync_board(&mut ctx.project, &lib);
                json!({"ok": true, "sync": rep})
            }
            "set_outline" => {
                let x0 = req.get("x0").and_then(|v| v.as_f64()).ok_or("missing x0")?;
                let y0 = req.get("y0").and_then(|v| v.as_f64()).ok_or("missing y0")?;
                let x1 = req.get("x1").and_then(|v| v.as_f64()).ok_or("missing x1")?;
                let y1 = req.get("y1").and_then(|v| v.as_f64()).ok_or("missing y1")?;
                seda_cad::set_outline_rect(&mut ctx.project, x0, y0, x1, y1)?;
                json!({"ok": true})
            }
            "set_layers" => {
                let n = req.get("layers").and_then(|v| v.as_u64()).ok_or("missing layers")? as usize;
                seda_cad::set_copper_layers(&mut ctx.project, n)?;
                json!({"ok": true})
            }
            "remove_track" => {
                let id = req.get("id").and_then(|v| v.as_str()).ok_or("missing id")?;
                if !seda_cad::remove_track(&mut ctx.project, id) {
                    return Err(format!("track '{id}' not found"));
                }
                json!({"ok": true, "removed": id})
            }
            "remove_via" => {
                let id = req.get("id").and_then(|v| v.as_str()).ok_or("missing id")?;
                if !seda_cad::remove_via(&mut ctx.project, id) {
                    return Err(format!("via '{id}' not found"));
                }
                json!({"ok": true, "removed": id})
            }
            "add_zone" => {
                let net = req.get("net").and_then(|v| v.as_str()).unwrap_or("");
                let layer = req.get("layer").and_then(|v| v.as_str()).ok_or("missing layer")?;
                let pts = points_from_json(req.get("points").unwrap_or(&Value::Null))?;
                let clearance = req.get("clearance_mm").and_then(|v| v.as_f64());
                let keepout = req.get("keepout").and_then(|v| v.as_bool()).unwrap_or(false);
                if net.trim().is_empty() && !keepout {
                    return Err("copper zone requires a net (or enable keepout)".into());
                }
                let id = seda_cad::add_zone(
                    &mut ctx.project,
                    if keepout { "" } else { net },
                    vec![layer.to_string()],
                    keepout,
                    clearance,
                    pts,
                )?;
                json!({"ok": true, "id": id, "keepout": keepout})
            }
            "remove_wire" => {
                let id = req.get("id").and_then(|v| v.as_str()).ok_or("missing id")?;
                let before = ctx.project.schematic.wires.len();
                ctx.project.schematic.wires.retain(|w| w.id != id);
                if ctx.project.schematic.wires.len() == before {
                    return Err(format!("wire '{id}' not found"));
                }
                json!({"ok": true, "removed": id})
            }
            "remove_label" => {
                let id = req.get("id").and_then(|v| v.as_str()).ok_or("missing id")?;
                let before = ctx.project.schematic.labels.len();
                ctx.project.schematic.labels.retain(|l| l.id != id);
                if ctx.project.schematic.labels.len() == before {
                    return Err(format!("label '{id}' not found"));
                }
                json!({"ok": true, "removed": id})
            }
            "update_label" => {
                let id = req.get("id").and_then(|v| v.as_str()).ok_or("missing id")?;
                let name = req.get("name").and_then(|v| v.as_str()).ok_or("missing name")?;
                if name.trim().is_empty() {
                    return Err("label name must not be empty".into());
                }
                let Some(l) = ctx.project.schematic.labels.iter_mut().find(|l| l.id == id) else {
                    return Err(format!("label '{id}' not found"));
                };
                l.name = name.trim().to_string();
                json!({"ok": true, "id": id, "name": l.name})
            }
            "remove_junction" => {
                let x = req.get("x").and_then(|v| v.as_f64()).ok_or("missing x")?;
                let y = req.get("y").and_then(|v| v.as_f64()).ok_or("missing y")?;
                let before = ctx.project.schematic.junctions.len();
                ctx.project
                    .schematic
                    .junctions
                    .retain(|p| (p.x - x).abs() > 0.05 || (p.y - y).abs() > 0.05);
                if ctx.project.schematic.junctions.len() == before {
                    return Err(format!("junction near ({x}, {y}) not found"));
                }
                json!({"ok": true})
            }
            "remove_symbol" => {
                let reference = req.get("reference").and_then(|v| v.as_str()).ok_or("missing reference")?;
                let before = ctx.project.schematic.symbols.len();
                ctx.project.schematic.symbols.retain(|s| s.reference != reference);
                if ctx.project.schematic.symbols.len() == before {
                    return Err(format!("symbol '{reference}' not found"));
                }
                json!({"ok": true, "removed": reference})
            }
            "remove_nc" => {
                let x = req.get("x").and_then(|v| v.as_f64()).ok_or("missing x")?;
                let y = req.get("y").and_then(|v| v.as_f64()).ok_or("missing y")?;
                let before = ctx.project.schematic.no_connects.len();
                ctx.project
                    .schematic
                    .no_connects
                    .retain(|p| (p.x - x).abs() > 0.05 || (p.y - y).abs() > 0.05);
                if ctx.project.schematic.no_connects.len() == before {
                    return Err(format!("no-connect near ({x}, {y}) not found"));
                }
                json!({"ok": true})
            }
            "remove_zone" => {
                let id = req.get("id").and_then(|v| v.as_str()).ok_or("missing id")?;
                let before = ctx.project.board.zones.len();
                ctx.project.board.zones.retain(|z| z.id != id);
                if ctx.project.board.zones.len() == before {
                    return Err(format!("zone '{id}' not found"));
                }
                json!({"ok": true, "removed": id})
            }
            "move_footprints" => {
                let moves = req
                    .get("moves")
                    .and_then(|v| v.as_array())
                    .ok_or("missing moves array")?;
                let mut moved: Vec<String> = Vec::new();
                for mv in moves {
                    let reference = mv
                        .get("reference")
                        .and_then(|v| v.as_str())
                        .ok_or("move entry missing reference")?;
                    let x = mv.get("x").and_then(|v| v.as_f64());
                    let y = mv.get("y").and_then(|v| v.as_f64());
                    let rotation = mv.get("rotation").and_then(|v| v.as_f64());
                    seda_cad::move_footprint(&mut ctx.project, reference, x, y, rotation, None, None)?;
                    moved.push(reference.to_string());
                }
                json!({"ok": true, "moved": moved})
            }
            "check" => {
                let d = seda_cad::run_drc(&ctx.project, &lib);
                json!({"ok": d.ok, "drc": d})
            }
            "drc" => {
                let d = seda_cad::run_drc(&ctx.project, &lib);
                json!({"ok": d.ok, "drc": d})
            }
            other => return Err(format!("unknown command '{other}'")),
        };
        if !matches!(cmd, "check" | "drc" | "firmware_validate" | "firmware_generate" | "firmware_simulate") {
            let save = save_project(&mut ctx)?;
            if let Some(obj) = res.as_object_mut() {
                obj.insert("saved".into(), json!(save.revision));
            }
        }
        Ok(res)
    })();
    match result {
        Ok(v) => v,
        Err(e) => json!({"ok": false, "error": e}),
    }
}

fn extract_chat_messages(req: &Value) -> Result<Value, String> {
    match req.get("messages") {
        Some(v) => Ok(v.clone()),
        None => match req.get("prompt").and_then(|v| v.as_str()) {
            Some(p) => Ok(json!([{"role": "user", "content": p}])),
            None => Err("missing messages (or prompt)".into()),
        },
    }
}

fn handle_ai_chat(project_dir: &Path, req: &Value) -> Value {
    let result = (|| -> Result<Value, String> {
        let ctx = load_project(project_dir)?;
        let library = load_library(&ctx)?;
        let messages = extract_chat_messages(req)?;
        ai::ask(&ctx.dir, &ctx.project, &library, &messages)
    })();
    match result {
        Ok(v) => v,
        Err(e) => json!({"ok": false, "error": e}),
    }
}

fn start_sse(stream: &mut TcpStream) -> std::io::Result<()> {
    let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-cache, no-transform\r\nConnection: close\r\nTransfer-Encoding: chunked\r\nX-Accel-Buffering: no\r\n\r\n";
    stream.write_all(head.as_bytes())?;
    stream.flush()
}

fn send_sse(stream: &mut TcpStream, event: &Value) -> std::io::Result<()> {
    let payload = format!("data: {}\n\n", event);
    write!(stream, "{:x}\r\n", payload.len())?;
    stream.write_all(payload.as_bytes())?;
    stream.write_all(b"\r\n")?;
    stream.flush()
}

/// Streaming AI chat (`POST /api/ai/chat` with `"stream": true`): proxies upstream SSE
/// deltas as chunked `data: {...}` events (`delta`, then `done` or `error`).
fn handle_ai_chat_stream(stream: &mut TcpStream, project_dir: &Path, req: &Value) {
    let mut started = false;
    let result = (|| -> Result<Value, String> {
        let ctx = load_project(project_dir)?;
        let library = load_library(&ctx)?;
        let cfg = ai::load_config(&ctx.dir)?;
        let messages = extract_chat_messages(req)?;
        ai::ask_stream_with_config(&cfg, &ctx.project, &library, &messages, &mut |ev| {
            if !started {
                start_sse(stream).map_err(|e| format!("client write failed: {e}"))?;
                started = true;
            }
            let payload = match ev {
                ai::StreamEvent::Delta(d) => json!({"delta": d}),
                ai::StreamEvent::Tool(name) => json!({"tool": name}),
            };
            send_sse(stream, &payload).map_err(|e| format!("client write failed: {e}"))
        })
    })();
    if !started && start_sse(stream).is_err() {
        return;
    }
    let _ = match result {
        Ok(v) => send_sse(
            stream,
            &json!({
                "done": true,
                "reply": v.get("reply").cloned().unwrap_or(Value::Null),
                "model": v.get("model").cloned().unwrap_or(Value::Null),
                "usage": v.get("usage").cloned().unwrap_or(Value::Null),
                "tools_used": v.get("tools_used").cloned().unwrap_or(Value::Null),
                "proposals": v.get("proposals").cloned().unwrap_or(Value::Null),
            }),
        ),
        Err(e) => send_sse(stream, &json!({"error": e})),
    };
    let _ = stream.write_all(b"0\r\n\r\n");
    let _ = stream.flush();
}

fn url_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3])
                    .ok()
                    .and_then(|h| u8::from_str_radix(h, 16).ok());
                if let Some(b) = hex {
                    out.push(b);
                    i += 3;
                } else {
                    out.push(bytes[i]);
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

fn query_param(qs: &str, key: &str) -> Option<String> {
    for part in qs.split('&') {
        let (k, v) = part.split_once('=').unwrap_or((part, ""));
        if k == key {
            return Some(url_decode(v));
        }
    }
    None
}

fn handle_library_query(project_dir: &Path, path: &str) -> Value {
    let qs = path.split_once('?').map(|(_, q)| q).unwrap_or("");
    let query = query_param(qs, "query").unwrap_or_default();
    let board_only = query_param(qs, "board")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let limit = query_param(qs, "limit")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(100)
        .min(500);
    let result = (|| -> Result<Value, String> {
        let ctx = load_project(project_dir)?;
        let lib = load_library(&ctx)?;
        let mut parts: Vec<Value> = Vec::new();
        for p in lib.search(&query) {
            if board_only && !(p.on_board && p.default_footprint().is_some()) {
                continue;
            }
            let fp = p.default_footprint();
            parts.push(json!({
                "id": p.id,
                "name": p.name,
                "category": p.category,
                "mpn": p.mpn,
                "package": fp.map(|f| f.package.clone()).unwrap_or_default(),
                "footprint": fp.map(|f| f.id.clone()).unwrap_or_default(),
                "on_board": p.on_board,
                "ref_prefix": p.ref_prefix,
            }));
            if parts.len() >= limit {
                break;
            }
        }
        Ok(json!({"ok": true, "total": parts.len(), "parts": parts}))
    })();
    result.unwrap_or_else(|e| json!({"ok": false, "error": e}))
}

fn sanitize_model_filename(raw: &str) -> Result<String, String> {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or(raw).trim();
    let mut out = String::new();
    for ch in base.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-') {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    while out.starts_with('.') {
        out.remove(0);
    }
    if out.is_empty() {
        return Err("model filename must not be empty".into());
    }
    let ext = Path::new(&out)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !matches!(ext.as_str(), "step" | "stp" | "stl" | "obj") {
        return Err("model file must be .step, .stp, .stl or .obj".into());
    }
    Ok(out)
}

fn read_http_request(stream: &mut TcpStream) -> Result<(String, String, Vec<u8>), String> {
    let mut buf: Vec<u8> = Vec::new();
    let mut tmp = [0u8; 4096];
    let header_end;
    loop {
        let n = stream.read(&mut tmp).map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("connection closed".into());
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            header_end = pos + 4;
            break;
        }
        if buf.len() > 128 * 1024 {
            return Err("request header too large".into());
        }
    }
    let header_text = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let mut lines = header_text.split("\r\n");
    let request_line = lines.next().unwrap_or("");
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let path = parts.next().unwrap_or("/").to_string();
    let mut content_length = 0usize;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse::<usize>().unwrap_or(0);
            }
        }
    }
    let max_body = if path.starts_with("/api/upload-model") {
        64 * 1024 * 1024
    } else {
        4 * 1024 * 1024
    };
    if content_length > max_body {
        return Err("request body too large".into());
    }
    while buf.len() < header_end + content_length {
        let n = stream.read(&mut tmp).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    let body = buf[header_end..(header_end + content_length).min(buf.len())].to_vec();
    Ok((method, path, body))
}

fn respond(stream: &mut TcpStream, status: u16, content_type: &str, body: &[u8]) {
    let reason = match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        500 => "Internal Server Error",
        _ => "OK",
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}


fn cli_executable() -> Result<PathBuf, String> {
    if let Ok(v) = std::env::var("SEDA_CLI") {
        let p = PathBuf::from(v.trim());
        if !v.trim().is_empty() && p.is_file() {
            return Ok(p);
        }
    }
    let exe_name = if cfg!(windows) { "seda.exe" } else { "seda" };
    if let Ok(cur) = std::env::current_exe() {
        let fname = cur.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if fname.eq_ignore_ascii_case(exe_name) || fname.eq_ignore_ascii_case("seda") {
            return Ok(cur);
        }
        if let Some(dir) = cur.parent() {
            let sib = dir.join(exe_name);
            if sib.is_file() {
                return Ok(sib);
            }
        }
    }
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let p = dir.join(exe_name);
            if p.is_file() {
                return Ok(p);
            }
        }
    }
    Err(format!("sEDA CLI executable '{exe_name}' not found next to the editor server or in PATH"))
}

fn split_cli_args(input: &str) -> Result<Vec<String>, String> {
    let mut args: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut chars = input.chars().peekable();
    let mut quote: Option<char> = None;
    let mut has_token = false;
    while let Some(c) = chars.next() {
        match quote {
            Some(q) if c == q => quote = None,
            Some('"') if c == '\\' => {
                if let Some(&next) = chars.peek() {
                    if next == '"' || next == '\\' {
                        cur.push(chars.next().unwrap());
                    } else {
                        cur.push(c);
                    }
                } else {
                    cur.push(c);
                }
            }
            Some(_) => cur.push(c),
            None if c == '\'' || c == '"' => {
                quote = Some(c);
                has_token = true;
            }
            None if c.is_whitespace() => {
                if has_token {
                    args.push(std::mem::take(&mut cur));
                    has_token = false;
                }
            }
            None => {
                cur.push(c);
                has_token = true;
            }
        }
    }
    if quote.is_some() {
        return Err("unterminated quote in command".into());
    }
    if has_token {
        args.push(cur);
    }
    Ok(args)
}

fn quote_cli_display(arg: &str) -> String {
    if arg.is_empty() {
        return "\"\"".into();
    }
    if arg.chars().any(|c| c.is_whitespace() || c == '"' || c == '\'') {
        format!("\"{}\"", arg.replace('"', "\\\""))
    } else {
        arg.to_string()
    }
}

fn cli_command_for_project(project_dir: &Path, raw: &str) -> Result<(Vec<String>, String, String), String> {
    let mut tokens = split_cli_args(raw.trim())?;
    if tokens.is_empty() {
        return Err("empty command".into());
    }
    if tokens.first().map(|s| s == "$").unwrap_or(false) {
        tokens.remove(0);
    }
    if tokens.is_empty() {
        return Err("empty command".into());
    }
    if tokens[0].eq_ignore_ascii_case("seda") || tokens[0].eq_ignore_ascii_case("seda.exe") {
        tokens.remove(0);
    }
    if tokens.is_empty() {
        return Err("missing command after seda".into());
    }
    let first = tokens[0].to_ascii_lowercase();
    if first == "serve" || first == "mcp" {
        return Err(format!("'{first}' is a long-running server command and is not allowed in the Console"));
    }
    let has_project = tokens
        .iter()
        .any(|t| t == "--project" || t.starts_with("--project="));
    let mut args: Vec<String> = Vec::new();
    if !has_project {
        args.push("--project".into());
        args.push(project_dir.to_string_lossy().to_string());
    }
    args.extend(tokens.iter().cloned());
    let exe_display = if cfg!(windows) { "seda.exe" } else { "seda" };
    let display = format!(
        "{} {}",
        exe_display,
        args.iter().map(|a| quote_cli_display(a)).collect::<Vec<_>>().join(" ")
    );
    let raw_clean = raw.trim().to_string();
    Ok((args, display, raw_clean))
}

fn stream_cli_command(stream: &mut TcpStream, project_dir: &Path, raw: &str) {
    let write_event = |stream: &mut TcpStream, ev: &Value| -> bool {
        let mut line = ev.to_string();
        line.push('\n');
        stream.write_all(line.as_bytes()).is_ok() && stream.flush().is_ok()
    };
    let head = "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson; charset=utf-8\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n";
    if stream.write_all(head.as_bytes()).is_err() || stream.flush().is_err() {
        return;
    }
    let started = Instant::now();
    let cli = match cli_executable() {
        Ok(p) => p,
        Err(e) => {
            let _ = write_event(stream, &json!({"type": "error", "message": e}));
            let _ = write_event(stream, &json!({"type": "done", "ok": false, "exit_code": Value::Null, "elapsed_ms": started.elapsed().as_millis() as u64}));
            return;
        }
    };
    let (args, display, typed) = match cli_command_for_project(project_dir, raw) {
        Ok(v) => v,
        Err(e) => {
            let _ = write_event(stream, &json!({"type": "start", "command": raw.trim(), "typed": raw.trim(), "project": project_dir}));
            let _ = write_event(stream, &json!({"type": "error", "message": e}));
            let _ = write_event(stream, &json!({"type": "done", "ok": false, "exit_code": Value::Null, "elapsed_ms": started.elapsed().as_millis() as u64}));
            return;
        }
    };
    if !write_event(stream, &json!({
        "type": "start",
        "command": display,
        "typed": typed,
        "args": args,
        "project": project_dir,
        "elapsed_ms": 0
    })) {
        return;
    }
    let mut cmd = Command::new(&cli);
    cmd.args(&args);
    cmd.current_dir(project_dir);
    cmd.stdin(Stdio::null());
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let _ = write_event(stream, &json!({"type": "error", "message": format!("cannot start sEDA CLI: {e}")}));
            let _ = write_event(stream, &json!({"type": "done", "ok": false, "exit_code": Value::Null, "elapsed_ms": started.elapsed().as_millis() as u64}));
            return;
        }
    };
    enum CliStreamEvent {
        Stdout(String),
        Stderr(String),
    }
    let (tx, rx) = mpsc::channel::<CliStreamEvent>();
    let out_handle = child.stdout.take().map(|pipe| {
        let tx = tx.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                if tx.send(CliStreamEvent::Stdout(line)).is_err() {
                    break;
                }
            }
        })
    });
    let err_handle = child.stderr.take().map(|pipe| {
        let tx = tx.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                if tx.send(CliStreamEvent::Stderr(line)).is_err() {
                    break;
                }
            }
        })
    });
    let mut exit_status = None;
    let mut disconnected = false;
    let mut last_progress = Instant::now();
    loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(CliStreamEvent::Stdout(line)) => {
                if !write_event(stream, &json!({"type": "stdout", "line": line})) {
                    disconnected = true;
                    break;
                }
            }
            Ok(CliStreamEvent::Stderr(line)) => {
                if !write_event(stream, &json!({"type": "stderr", "line": line})) {
                    disconnected = true;
                    break;
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if exit_status.is_none() {
                    if let Ok(Some(status)) = child.try_wait() {
                        exit_status = Some(status);
                        break;
                    }
                }
                if last_progress.elapsed() >= Duration::from_millis(500) {
                    let _ = write_event(stream, &json!({
                        "type": "progress",
                        "state": "running",
                        "elapsed_ms": started.elapsed().as_millis() as u64
                    }));
                    last_progress = Instant::now();
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                if exit_status.is_none() {
                    if let Ok(Some(status)) = child.try_wait() {
                        exit_status = Some(status);
                    }
                }
                break;
            }
        }
    }
    if disconnected {
        let _ = child.kill();
    }
    let final_status = if let Some(s) = exit_status {
        Some(s)
    } else {
        child.wait().ok()
    };
    if let Some(h) = out_handle {
        let _ = h.join();
    }
    if let Some(h) = err_handle {
        let _ = h.join();
    }
    while let Ok(ev) = rx.try_recv() {
        if disconnected {
            break;
        }
        match ev {
            CliStreamEvent::Stdout(line) => {
                if !write_event(stream, &json!({"type": "stdout", "line": line})) {
                    disconnected = true;
                    break;
                }
            }
            CliStreamEvent::Stderr(line) => {
                if !write_event(stream, &json!({"type": "stderr", "line": line})) {
                    disconnected = true;
                    break;
                }
            }
        }
    }
    if !disconnected {
        let ok = final_status.as_ref().map(|s| s.success()).unwrap_or(false);
        let _ = write_event(stream, &json!({
            "type": "done",
            "ok": ok,
            "exit_code": final_status.and_then(|s| s.code()),
            "elapsed_ms": started.elapsed().as_millis() as u64
        }));
    }
}

fn handle_client(mut stream: TcpStream, project_dir: &Path) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let (method, path, body) = match read_http_request(&mut stream) {
        Ok(v) => v,
        Err(_) => return,
    };
    let path_only = path.split('?').next().unwrap_or("/");
    if method == "GET" && (path_only == "/" || path_only == "/index.html") {
        respond(&mut stream, 200, "text/html; charset=utf-8", EDITOR_HTML.as_bytes());
    } else if method == "GET" && path_only == "/api/health" {
        let text = json!({"ok": true, "name": "sEDA", "version": env!("CARGO_PKG_VERSION")}).to_string();
        respond(&mut stream, 200, "application/json; charset=utf-8", text.as_bytes());
    } else if method == "GET" && path_only == "/api/revision" {
        match revision_value(project_dir) {
            Ok(v) => {
                let text = v.to_string();
                respond(&mut stream, 200, "application/json; charset=utf-8", text.as_bytes());
            }
            Err(e) => {
                let text = json!({"ok": false, "error": e}).to_string();
                respond(&mut stream, 200, "application/json; charset=utf-8", text.as_bytes());
            }
        }
    } else if method == "GET" && path_only == "/api/state" {
        match load_state(project_dir) {
            Ok(v) => {
                let text = v.to_string();
                respond(&mut stream, 200, "application/json; charset=utf-8", text.as_bytes());
            }
            Err(e) => {
                let text = json!({"ok": false, "error": e}).to_string();
                respond(&mut stream, 200, "application/json; charset=utf-8", text.as_bytes());
            }
        }
    } else if method == "GET" && path_only == "/api/library" {
        let res = handle_library_query(project_dir, &path);
        respond(&mut stream, 200, "application/json; charset=utf-8", res.to_string().as_bytes());
    } else if method == "GET" && path_only == "/api/render3d" {
        let qs = path.split_once('?').map(|(_, q)| q).unwrap_or("");
        let width = query_param(qs, "w")
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(1600)
            .clamp(320, 2048);
        let height = query_param(qs, "h")
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(1200)
            .clamp(240, 2048);
        let engine = query_param(qs, "engine").unwrap_or_else(|| "auto".into());
        let qs_yaw = query_param(qs, "yaw");
        let qs_pitch = query_param(qs, "pitch");
        let result = (|| -> Result<Vec<u8>, String> {
            let default_yaw = 0.62_f32.to_degrees();
            let default_pitch = 0.92_f32.to_degrees();
            let parse_angle = |name: &str, value: Option<String>| -> Result<Option<f32>, String> {
                match value {
                    Some(v) => {
                        let deg: f32 = v.parse().map_err(|_| format!("invalid {name}: expected degrees"))?;
                        if !deg.is_finite() {
                            return Err(format!("invalid {name}: must be finite"));
                        }
                        Ok(Some(deg.to_radians()))
                    }
                    None => Ok(None),
                }
            };
            let yaw = parse_angle("yaw", qs_yaw)?;
            let pitch = parse_angle("pitch", qs_pitch)?;
            let view = if yaw.is_some() || pitch.is_some() {
                Some((
                    yaw.unwrap_or(default_yaw.to_radians()),
                    pitch.unwrap_or(default_pitch.to_radians()),
                ))
            } else {
                None
            };
            let ctx = load_project(project_dir)?;
            let lib = load_library(&ctx)?;
            let (bytes, _used) = crate::render3d::render_board_image_view(
                &ctx.project,
                &lib,
                ctx.dir.as_path(),
                width,
                height,
                &engine,
                view,
            )?;
            Ok(bytes)
        })();
        match result {
            Ok(bytes) => respond(&mut stream, 200, "image/png", &bytes),
            Err(e) => {
                let text = json!({"ok": false, "error": e}).to_string();
                respond(&mut stream, 500, "application/json; charset=utf-8", text.as_bytes());
            }
        }
    } else if method == "GET" && path_only == "/api/model3d" {
        let result = (|| -> Result<Vec<u8>, String> {
            let ctx = load_project(project_dir)?;
            let lib = load_library(&ctx)?;
            Ok(seda_export::board_mesh3d_binary(
                &ctx.project,
                &lib,
                Some(ctx.dir.as_path()),
            ))
        })();
        match result {
            Ok(bytes) => respond(&mut stream, 200, "application/octet-stream", &bytes),
            Err(e) => {
                let text = json!({"ok": false, "error": e}).to_string();
                respond(&mut stream, 500, "application/json; charset=utf-8", text.as_bytes());
            }
        }
    } else if method == "GET" && path_only == "/api/modelcheck" {
        let res = (|| -> Result<Value, String> {
            let ctx = load_project(project_dir)?;
            let lib = load_library(&ctx)?;
            let mut v = crate::model_check_report(&ctx.project, &lib, ctx.dir.as_path());
            if let Some(obj) = v.as_object_mut() {
                obj.insert("project".into(), json!(ctx.project.name));
                obj.insert("revision".into(), json!(ctx.project.revision));
            }
            Ok(v)
        })()
        .unwrap_or_else(|e| json!({"ok": false, "error": e}));
        respond(&mut stream, 200, "application/json; charset=utf-8", res.to_string().as_bytes());
    } else if method == "GET" && path_only == "/api/blockdiagram" {
        let res = (|| -> Result<Value, String> {
            let ctx = load_project(project_dir)?;
            let lib = load_library(&ctx)?;
            let mut v = seda_schematic::blocks::block_diagram(&ctx.project, &lib);
            if let Some(obj) = v.as_object_mut() {
                obj.insert("project".into(), json!(ctx.project.name));
                obj.insert("revision".into(), json!(ctx.project.revision));
            }
            Ok(v)
        })()
        .unwrap_or_else(|e| json!({"ok": false, "error": e}));
        respond(&mut stream, 200, "application/json; charset=utf-8", res.to_string().as_bytes());
    } else if method == "POST" && path_only == "/api/cli" {
        let loopback = stream.peer_addr().map(|a| a.ip().is_loopback()).unwrap_or(false);
        if !loopback {
            let text = json!({"ok": false, "error": "Console CLI endpoint is local-only"}).to_string();
            respond(&mut stream, 403, "application/json; charset=utf-8", text.as_bytes());
            return;
        }
        match serde_json::from_slice::<Value>(&body) {
            Ok(req) => {
                let raw = req.get("command").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
                stream_cli_command(&mut stream, project_dir, &raw);
            }
            Err(e) => {
                let text = json!({"ok": false, "error": format!("invalid JSON: {e}")}).to_string();
                respond(&mut stream, 400, "application/json; charset=utf-8", text.as_bytes());
            }
        }
    } else if method == "POST" && path_only == "/api/update" {
        let loopback = stream.peer_addr().map(|a| a.ip().is_loopback()).unwrap_or(false);
        if !loopback {
            let text = json!({"ok": false, "error": "Update endpoint is local-only"}).to_string();
            respond(&mut stream, 403, "application/json; charset=utf-8", text.as_bytes());
            return;
        }
        match serde_json::from_slice::<Value>(&body) {
            Ok(req) => {
                let res = crate::update::handle_update_request(&req);
                respond(&mut stream, 200, "application/json; charset=utf-8", res.to_string().as_bytes());
            }
            Err(e) => {
                let text = json!({"ok": false, "error": format!("invalid JSON: {e}")}).to_string();
                respond(&mut stream, 400, "application/json; charset=utf-8", text.as_bytes());
            }
        }
    } else if method == "POST" && path_only == "/api/upload-model" {
        let res = (|| -> Result<Value, String> {
            let qs = path.split_once('?').map(|(_, q)| q).unwrap_or("");
            let raw_name = query_param(qs, "name").unwrap_or_default();
            let name = sanitize_model_filename(&raw_name)?;
            if body.is_empty() {
                return Err("model file is empty".into());
            }
            let ctx = load_project(project_dir)?;
            let dir = ctx.dir.join("libs").join("3dmodels");
            std::fs::create_dir_all(&dir)
                .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
            let target = dir.join(&name);
            std::fs::write(&target, &body)
                .map_err(|e| format!("cannot write {}: {e}", target.display()))?;
            Ok(json!({
                "ok": true,
                "name": name,
                "path": format!("libs/3dmodels/{name}"),
                "model": format!("${{KIPRJMOD}}/libs/3dmodels/{name}"),
                "bytes": body.len(),
            }))
        })();
        let status = if res.is_ok() { 200 } else { 400 };
        let value = res.unwrap_or_else(|e| json!({"ok": false, "error": e}));
        respond(&mut stream, status, "application/json; charset=utf-8", value.to_string().as_bytes());
    } else if method == "POST" && path_only == "/api/route" {
        match serde_json::from_slice::<Value>(&body) {
            Ok(req) => stream_route(&mut stream, project_dir, &req),
            Err(e) => {
                let text = json!({"ok": false, "error": format!("invalid JSON: {e}")}).to_string();
                respond(&mut stream, 400, "application/json; charset=utf-8", text.as_bytes());
            }
        }
    } else if method == "POST" && path_only == "/api/route/cancel" {
        let res = match serde_json::from_slice::<Value>(&body) {
            Ok(req) => match req
                .get("id")
                .and_then(|v| v.as_str())
                .and_then(sanitize_route_run_id)
            {
                Some(id) => {
                    let path = route_cancel_path(&id);
                    match std::fs::write(&path, b"cancel") {
                        Ok(()) => json!({"ok": true, "id": id}),
                        Err(e) => json!({"ok": false, "error": format!("cannot write cancel flag: {e}")}),
                    }
                }
                None => json!({"ok": false, "error": "invalid route run id"}),
            },
            Err(e) => json!({"ok": false, "error": format!("invalid JSON: {e}")}),
        };
        let status = if res.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) { 200 } else { 400 };
        respond(&mut stream, status, "application/json; charset=utf-8", res.to_string().as_bytes());
    } else if method == "POST" && path_only == "/api/command" {
        match serde_json::from_slice::<Value>(&body) {
            Ok(req) => {
                let res = handle_command(project_dir, &req);
                let text = res.to_string();
                respond(&mut stream, 200, "application/json; charset=utf-8", text.as_bytes());
            }
            Err(e) => {
                let text = json!({"ok": false, "error": format!("invalid JSON: {e}")}).to_string();
                respond(&mut stream, 400, "application/json; charset=utf-8", text.as_bytes());
            }
        }
    } else if method == "GET" && path_only == "/api/ai/config" {
        let text = ai::config_summary(project_dir).to_string();
        respond(&mut stream, 200, "application/json; charset=utf-8", text.as_bytes());
    } else if method == "POST" && path_only == "/api/ai/config" {
        match serde_json::from_slice::<Value>(&body) {
            Ok(patch) => {
                let res = match ai::save_config(project_dir, &patch) {
                    Ok(v) => v,
                    Err(e) => json!({"ok": false, "error": e}),
                };
                respond(&mut stream, 200, "application/json; charset=utf-8", res.to_string().as_bytes());
            }
            Err(e) => {
                let text = json!({"ok": false, "error": format!("invalid JSON: {e}")}).to_string();
                respond(&mut stream, 400, "application/json; charset=utf-8", text.as_bytes());
            }
        }
    } else if method == "GET" && path_only == "/api/ai/models" {
        let res = (|| -> Result<Value, String> {
            let ctx = load_project(project_dir)?;
            ai::list_models(&ctx.dir)
        })()
        .unwrap_or_else(|e| json!({"ok": false, "error": e}));
        respond(&mut stream, 200, "application/json; charset=utf-8", res.to_string().as_bytes());
    } else if method == "POST" && path_only == "/api/ai/chat" {
        match serde_json::from_slice::<Value>(&body) {
            Ok(req) => {
                let want_stream = req.get("stream").and_then(|v| v.as_bool()).unwrap_or(false);
                if want_stream {
                    handle_ai_chat_stream(&mut stream, project_dir, &req);
                } else {
                    let res = handle_ai_chat(project_dir, &req);
                    respond(&mut stream, 200, "application/json; charset=utf-8", res.to_string().as_bytes());
                }
            }
            Err(e) => {
                let text = json!({"ok": false, "error": format!("invalid JSON: {e}")}).to_string();
                respond(&mut stream, 400, "application/json; charset=utf-8", text.as_bytes());
            }
        }
    } else if method == "GET" && path_only == "/favicon.ico" {
        respond(&mut stream, 204, "image/x-icon", &[]);
    } else {
        let text = json!({"ok": false, "error": "not found"}).to_string();
        respond(&mut stream, 404, "application/json; charset=utf-8", text.as_bytes());
    }
}

pub fn open_browser(url: &str) {
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("cmd").args(["/C", "start", "", url]).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(url).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }
}

/// Accept connections forever, one thread per connection so long AI requests do not block
/// editor refreshes.
fn serve_loop(listener: TcpListener, project_dir: PathBuf) {
    for incoming in listener.incoming() {
        match incoming {
            Ok(stream) => {
                let dir = project_dir.clone();
                std::thread::spawn(move || handle_client(stream, &dir));
            }
            Err(e) => eprintln!("warning: connection failed: {e}"),
        }
    }
}

/// Bind `host:port` (port 0 picks a free port) and serve the embedded editor for
/// `project_dir` on a background thread. Returns the editor URL. Used by the native
/// Windows GUI (`seda-gui`).
pub fn spawn_server(project_dir: &std::path::Path, host: &str, port: u16) -> Result<String, String> {
    let _ = load_project(project_dir)?;
    let addr = format!("{host}:{port}");
    let listener = TcpListener::bind(&addr).map_err(|e| format!("cannot bind {addr}: {e}"))?;
    let actual_port = listener.local_addr().map(|a| a.port()).unwrap_or(port);
    let url = format!("http://{host}:{actual_port}/");
    let dir = project_dir.to_path_buf();
    std::thread::spawn(move || serve_loop(listener, dir));
    Ok(url)
}

pub fn cmd_serve(project_dir: PathBuf, host: String, port: u16, no_open: bool) -> Result<i32, String> {
    // Validate project before binding.
    let _ = load_project(&project_dir)?;
    let addr = format!("{host}:{port}");
    let listener = TcpListener::bind(&addr).map_err(|e| format!("cannot bind {addr}: {e}"))?;
    let url = format!("http://{host}:{port}/");
    eprintln!("sEDA editor: {url} (project: {})", project_dir.display());
    if !matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1") {
        eprintln!("warning: binding to {host} exposes the editor beyond localhost; there is no authentication");
    }
    match ai::load_config(&project_dir) {
        Ok(cfg) if cfg.configured() => eprintln!(
            "AI assistant: configured (model {}, {})",
            cfg.model,
            cfg.endpoint()
        ),
        Ok(_) => eprintln!(
            "AI assistant: not configured (use AI Settings in the Web UI or `seda ai setup`)"
        ),
        Err(e) => eprintln!("AI assistant: configuration error: {e}"),
    }
    if !no_open {
        open_browser(&url);
    }
    println!("{}", json!({"ok": true, "url": url, "project": project_dir, "host": host, "port": port}));
    serve_loop(listener, project_dir);
    Ok(0)
}


#[cfg(test)]
mod routing_serve_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn console_cli_parsing_and_guards() {
        let dir = std::path::Path::new("C:/tmp/proj");
        let (args, display, _) = cli_command_for_project(dir, "seda board check").unwrap();
        assert_eq!(args[0], "--project");
        assert_eq!(args[1], dir.to_string_lossy());
        assert_eq!(args[2], "board");
        assert!(display.starts_with("seda"));
        let (args, _, _) = cli_command_for_project(dir, "board move \"R 1\" --x 12.5 --y 3").unwrap();
        assert!(args.contains(&"R 1".to_string()));
        let (args, _, _) = cli_command_for_project(dir, "seda --project other info").unwrap();
        assert_eq!(args[0], "--project");
        assert_eq!(args[1], "other");
        assert!(cli_command_for_project(dir, "serve").is_err());
        assert!(cli_command_for_project(dir, "mcp").is_err());
        assert!(cli_command_for_project(dir, "info \"unterminated").is_err());
        assert!(cli_command_for_project(dir, "   ").is_err());
        let toks = split_cli_args("one 'two three' \"four\\\"five\"").unwrap();
        assert_eq!(toks, vec!["one", "two three", "four\"five"]);
    }

    #[test]
    fn editor_html_polls_live_revision() {
        assert!(EDITOR_HTML.contains("/api/revision"));
        assert!(EDITOR_HTML.contains("pollLiveRevision"));
        assert!(EDITOR_HTML.contains("LIVE_POLL_MS"));
        assert!(EDITOR_HTML.contains("file_stamp"));
    }

    #[test]
    fn editor_html_has_update_dialog() {
        assert!(EDITOR_HTML.contains("openUpdateDialog"));
        assert!(EDITOR_HTML.contains("/api/update"));
        assert!(EDITOR_HTML.contains("Download portable update"));
        assert!(EDITOR_HTML.contains("Check for sEDA updates"));
        assert!(EDITOR_HTML.contains("quickConsole('update --check')"));
        assert!(EDITOR_HTML.contains("checkUpdateQuiet"));
        assert!(EDITOR_HTML.contains("update-release-sel"));
        assert!(EDITOR_HTML.contains("sb-update"));
    }

    #[test]
    fn editor_html_has_3d_preview_and_block_diagram_ui() {
        for needle in [
            "open3dDialog",
            "refresh3dPreview",
            "/api/render3d",
            "/api/model3d",
            "initViewer3d",
            "load3dMesh",
            "viewer3dDraw",
            "applyViewer3dDrag",
            "bindImage3dDrag",
            "viewer3d-hint",
            "preview3d-drag-hint",
            "viewer3dSavePng",
            "viewer3dPngDataUrl",
            "viewer3dBuildGrid",
            "viewer3d-grid",
            "loadModelCheck",
            "/api/modelcheck",
            "preview3d-models",
            "openModelEditor",
            "modelEditFill",
            "preview3d-model-edit",
            "modelEditUpload",
            "/api/upload-model",
            "btn-3d",
            "tab-blocks",
            "block-view",
            "block-svg",
            "loadBlockDiagram",
            "renderBlockDiagram",
            "applyBlockDiagram",
            "/api/blockdiagram",
        ] {
            assert!(EDITOR_HTML.contains(needle), "editor missing {needle}");
        }
    }

    #[test]
    fn live_revision_stamp_tracks_native_persistence() {
        let dir = std::env::temp_dir().join(format!(
            "seda-revision-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let native = dir.join("demo.seda.json");
        std::fs::write(&native, "{\"schema\":\"seda/1\"}").unwrap();
        let a = revision_value(&dir).unwrap();
        assert_eq!(a["ok"], true);
        assert!(a["native_file"].as_str().unwrap().ends_with("demo.seda.json"));
        let stamp_a = a["stamp"].as_str().unwrap().to_string();
        std::fs::write(&native, "{\"schema\":\"seda/1\",\"name\":\"demo\"}").unwrap();
        let b = revision_value(&dir).unwrap();
        let stamp_b = b["stamp"].as_str().unwrap();
        assert_ne!(stamp_a, stamp_b, "native file rewrite must change the live stamp");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn route_run_id_sanitization() {
        assert_eq!(sanitize_route_run_id("r-abc_123"), Some("r-abc_123".to_string()));
        assert_eq!(sanitize_route_run_id("  id1  "), Some("id1".to_string()));
        assert!(sanitize_route_run_id("").is_none());
        assert!(sanitize_route_run_id("../evil").is_none());
        assert!(sanitize_route_run_id("a b").is_none());
        assert!(sanitize_route_run_id(&"a".repeat(65)).is_none());
    }

    #[test]
    fn route_cli_args_modes() {
        let a = route_cli_args(&json!({"mode": "route"})).unwrap();
        assert_eq!(a[0], "route");
        assert!(!a.iter().any(|x| x == "--place" || x == "--joint" || x == "--optimize" || x == "--incremental"));
        assert!(a.iter().any(|x| x == "--drc"), "drc defaults to true");

        let a = route_cli_args(&json!({"mode": "optimize", "place": true, "drc": false})).unwrap();
        assert!(a.iter().any(|x| x == "--optimize"));
        assert!(a.iter().any(|x| x == "--place"));
        assert!(!a.iter().any(|x| x == "--drc"));

        let a = route_cli_args(&json!({"mode": "incremental", "nets": "GND,LED"})).unwrap();
        assert!(a.iter().any(|x| x == "--incremental"));
        let pos = a.iter().position(|x| x == "--nets").unwrap();
        assert_eq!(a[pos + 1], "GND,LED");

        // Legacy Web payload key `spcb` is still accepted as the routing binary path.
        let a = route_cli_args(&json!({"routing_bin": "/opt/seda-routing.exe"})).unwrap();
        let pos = a.iter().position(|x| x == "--routing-bin").unwrap();
        assert_eq!(a[pos + 1], "/opt/seda-routing.exe");
        let a = route_cli_args(&json!({"spcb": "/old/spcb.exe"})).unwrap();
        let pos = a.iter().position(|x| x == "--routing-bin").unwrap();
        assert_eq!(a[pos + 1], "/old/spcb.exe");

        // Web "Retry unrouted (rescue)" payload: incremental + rescue flags.
        let a = route_cli_args(&json!({
            "mode": "incremental",
            "nets": "NRF_IRQ,CAM_RX",
            "auto_neck_down": true,
            "auto_neck_down_all": true,
            "drc": false
        }))
        .unwrap();
        assert!(a.iter().any(|x| x == "--incremental"));
        assert!(a.iter().any(|x| x == "--auto-neck-down"));
        assert!(a.iter().any(|x| x == "--auto-neck-down-all"));
        assert!(!a.iter().any(|x| x == "--drc"));
        let pos = a.iter().position(|x| x == "--nets").unwrap();
        assert_eq!(a[pos + 1], "NRF_IRQ,CAM_RX");

        assert!(route_cli_args(&json!({"mode": "bogus"})).is_err());
    }

    #[test]
    fn route_cli_args_legacy_booleans_unchanged() {
        // legacy requests without mode keep the old Web UI mapping
        let a = route_cli_args(&json!({"joint": true, "drc": true})).unwrap();
        assert!(a.iter().any(|x| x == "--joint") && !a.iter().any(|x| x == "--optimize") && !a.iter().any(|x| x == "--place"));
        let a = route_cli_args(&json!({"optimize": true})).unwrap();
        assert!(a.iter().any(|x| x == "--optimize") && !a.iter().any(|x| x == "--place"));
        let a = route_cli_args(&json!({})).unwrap();
        assert!(a.iter().any(|x| x == "--place") && !a.iter().any(|x| x == "--joint"));
    }

    #[test]
    fn route_cli_args_forwards_all_options() {
        let a = route_cli_args(&json!({
            "mode": "optimize",
            "grid": 0.2,
            "grids": "0.2,0.25",
            "seeds": "2,3",
            "passes": 14,
            "attempts": 4,
            "seed": 7,
            "via_cost": 9.0,
            "via_costs": "9,12",
            "soft_penalty": 30.0,
            "objective": "vias",
            "neck_caps": "0.25,0.2",
            "neck_down_width": 0.2,
            "auto_neck_down": true,
            "auto_neck_down_all": true,
            "neck_down_all": true,
            "fine_retry": true,
            "skip_zone_nets": true,
            "no_skip_existing": true,
            "grid_offset_cells": "0.5,0",
            "direction_penalty": 1.3,
            "pth_transitions": true,
            "include_nets": "GND",
            "exclude_nets": "VCC",
            "microvias": true,
            "microvia_diameter": 0.3,
            "microvia_drill": 0.15,
            "via_pairs": "F.Cu:In1.Cu",
            "soft_pad_escape": true,
            "no_stitch_vias": true,
            "no_avoid_plane_voids": true,
            "place_candidates": 3,
            "refine": 4,
            "place_iterations": 20,
            "routing_bin": "/opt/sEDA-Routing/seda-routing.exe",
            "net_weights": ["RF=4", "  ", "GND=2"]
        }))
        .unwrap();
        let s = a.join(" ");
        for needle in [
            "--optimize",
            "--routing-bin /opt/sEDA-Routing/seda-routing.exe",
            "--grid 0.2",
            "--grids 0.2,0.25",
            "--seeds 2,3",
            "--passes 14",
            "--attempts 4",
            "--seed 7",
            "--via-cost 9",
            "--via-costs 9,12",
            "--soft-penalty 30",
            "--objective vias",
            "--neck-caps 0.25,0.2",
            "--neck-down-width 0.2",
            "--auto-neck-down ",
            "--auto-neck-down-all",
            "--neck-down-all",
            "--fine-retry",
            "--skip-zone-nets",
            "--no-skip-existing",
            "--grid-offset-cells 0.5,0",
            "--direction-penalty 1.3",
            "--pth-transitions",
            "--include-nets GND",
            "--exclude-nets VCC",
            "--microvias",
            "--microvia-diameter 0.3",
            "--microvia-drill 0.15",
            "--via-pairs F.Cu:In1.Cu",
            "--soft-pad-escape",
            "--no-stitch-vias",
            "--no-avoid-plane-voids",
            "--place-candidates 3",
            "--refine 4",
            "--place-iterations 20",
            "--net-weight RF=4",
            "--net-weight GND=2",
        ] {
            assert!(s.contains(needle), "missing {needle} in: {s}");
        }
        assert!(!s.contains("--net-weight  "), "blank weights are skipped");
    }

    #[test]
    fn routing_patch_sets_validates_and_clears() {
        let mut r = seda_core::RoutingOptions::default();
        apply_routing_patch(
            &mut r,
            &json!({
                "strategy": "optimize",
                "grid_mm": 0.2,
                "route_passes": 16,
                "attempts": 4,
                "seed": 7,
                "objective": "vias",
                "via_cost": 10.0,
                "soft_penalty": 35.0,
                "auto_neck_down": true,
                "auto_neck_down_all": true,
                "fine_retry": true,
                "microvias": true,
                "microvia_diameter": 0.3,
                "microvia_drill": 0.15,
                "via_pairs": "F.Cu:In1.Cu, B.Cu:In2.Cu",
                "soft_pad_escape": true,
                "no_stitch_vias": true,
                "no_avoid_plane_voids": true,
                "skip_zone_nets": true
            }),
        )
        .unwrap();
        assert_eq!(r.grid_mm, Some(0.2));
        assert_eq!(r.route_passes, Some(16));
        assert_eq!(r.attempts, Some(4));
        assert_eq!(r.seed, Some(7));
        assert_eq!(r.strategy.as_deref(), Some("optimize"));
        assert_eq!(r.objective.as_deref(), Some("vias"));
        assert!(r.microvias && r.fine_retry && r.skip_zone_nets && r.auto_neck_down_all);
        assert_eq!(r.via_pairs.as_deref(), Some("F.Cu:In1.Cu, B.Cu:In2.Cu"));
        // omitted keys keep their value; null clears
        apply_routing_patch(&mut r, &json!({"grid_mm": null, "objective": "", "microvias": false})).unwrap();
        assert_eq!(r.grid_mm, None);
        assert_eq!(r.objective, None);
        assert!(!r.microvias);
        assert_eq!(r.attempts, Some(4));
        // validation errors
        for bad in [
            json!({"grid_mm": 0}),
            json!({"grid_mm": "big"}),
            json!({"route_passes": 0}),
            json!({"attempts": -1}),
            json!({"strategy": "turbo"}),
            json!({"objective": "area"}),
            json!({"via_pairs": "F.Cu-In1.Cu"}),
            json!({"microvias": "yes"}),
            json!({"microvia_diameter": 0.2, "microvia_drill": 0.2}),
        ] {
            let mut r2 = seda_core::RoutingOptions::default();
            assert!(apply_routing_patch(&mut r2, &bad).is_err(), "expected error for {bad}");
        }
    }
}
