use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

const BIN: &str = env!("CARGO_BIN_EXE_seda");

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("seda-cli-{tag}-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

const AI_ENV_VARS: [&str; 7] = [
    "SEDA_AI_BASE_URL",
    "SEDA_AI_MODEL",
    "SEDA_AI_PATH",
    "SEDA_AI_API_KEY",
    "SEDA_AI_TEMPERATURE",
    "SEDA_AI_MAX_TOKENS",
    "SEDA_AI_TIMEOUT_SECS",
];

fn strip_ai_env(cmd: &mut Command) {
    for k in AI_ENV_VARS {
        cmd.env_remove(k);
    }
}

fn run(project: Option<&std::path::Path>, args: &[&str]) -> (i32, Value, String) {
    let mut cmd = Command::new(BIN);
    strip_ai_env(&mut cmd);
    if let Some(p) = project {
        cmd.arg("--project").arg(p);
    }
    cmd.args(args);
    let out = cmd.output().expect("run seda");
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    let value: Value = serde_json::from_str(stdout.trim()).unwrap_or_else(|_| json!({"raw": stdout}));
    (out.status.code().unwrap_or(-1), value, stderr)
}

fn run_with_stdin(project: Option<&std::path::Path>, args: &[&str], input: &str) -> (i32, String, String) {
    let mut cmd = Command::new(BIN);
    strip_ai_env(&mut cmd);
    if let Some(p) = project {
        cmd.arg("--project").arg(p);
    }
    cmd.args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().expect("run seda");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

fn decode_chunked(body: &str) -> String {
    let mut out = String::new();
    let mut rest = body;
    loop {
        let Some(pos) = rest.find("\r\n") else { break };
        let size_str = rest[..pos].split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(size_str, 16).unwrap_or(0);
        rest = &rest[pos + 2..];
        if size == 0 {
            break;
        }
        if rest.len() < size {
            out.push_str(rest);
            break;
        }
        out.push_str(&rest[..size]);
        rest = &rest[size..];
        if let Some(stripped) = rest.strip_prefix("\r\n") {
            rest = stripped;
        }
    }
    out
}

fn http_request(port: u16, method: &str, path: &str, body: Option<&str>) -> (u16, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
    let payload = body.unwrap_or("");
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{payload}",
        payload.len()
    );
    stream.write_all(req.as_bytes()).unwrap();
    let mut resp = String::new();
    stream.read_to_string(&mut resp).unwrap();
    let status = resp
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let (head, raw_body) = resp.split_once("\r\n\r\n").unwrap_or(("", ""));
    let body = if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        decode_chunked(raw_body)
    } else {
        raw_body.to_string()
    };
    (status, body)
}

fn http_request_bytes(port: u16, method: &str, path: &str) -> (u16, Vec<u8>) {
    use std::io::Read;
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let _ = stream.set_read_timeout(Some(Duration::from_secs(60)));
    let req = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).unwrap();
    let mut resp = Vec::new();
    stream.read_to_end(&mut resp).unwrap();
    let pos = resp.windows(4).position(|w| w == b"\r\n\r\n").unwrap_or(0);
    let head = String::from_utf8_lossy(&resp[..pos]).to_string();
    let status = head.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    (status, resp[(pos + 4).min(resp.len())..].to_vec())
}

/// Reserves a block of `span` consecutive free TCP ports outside the OS ephemeral range.
///
/// The no-argument launcher and the native GUI scan `SEDA_LAUNCH_PORT..+32` for an already
/// running sEDA editor and reuse it, so a port chosen by `bind("127.0.0.1:0")` can fall next
/// to another parallel test's server and be reused instead of starting a fresh one. Static
/// high ports avoid that collision; all `span` listeners are bound at once and released.
fn free_port_block(span: u16) -> u16 {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT_BLOCK: AtomicUsize = AtomicUsize::new(0);
    for _ in 0..96 {
        let idx = NEXT_BLOCK.fetch_add(1, Ordering::SeqCst) % 100;
        let base = 23000u16 + (idx as u16) * 54;
        let mut listeners = Vec::new();
        let mut ok = true;
        for p in base..base + span {
            match std::net::TcpListener::bind(("127.0.0.1", p)) {
                Ok(l) => listeners.push(l),
                Err(_) => {
                    ok = false;
                    break;
                }
            }
        }
        drop(listeners);
        if ok {
            return base;
        }
    }
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    l.local_addr().unwrap().port()
}

fn mock_json_response(status: &str, body: &Value) -> String {
    let text = body.to_string();
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        text.len(),
        text
    )
}

fn mock_sse_response(events: &[String]) -> String {
    let mut out = String::from(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
    );
    for ev in events {
        let frame = format!("data: {ev}\n\n");
        out.push_str(&format!("{:x}\r\n{}\r\n", frame.len(), frame));
    }
    out.push_str("0\r\n\r\n");
    out
}

/// Minimal OpenAI-compatible mock endpoint for tests (one request per connection).
/// Supports plain chat, chunked SSE, `/models`, tool-call rounds (user prompt containing
/// `TOOL_TRIGGER` calls `seda_erc`) and a `no-tools-model` that rejects the `tools` field.
struct MockAi {
    port: u16,
    requests: Arc<Mutex<Vec<Value>>>,
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl MockAi {
    fn start() -> Self {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let reqs = requests.clone();
        let st = stop.clone();
        let handle = std::thread::spawn(move || {
            while !st.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        // macOS accepted sockets can inherit the listener's non-blocking mode.
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(20)));
                        let mut buf: Vec<u8> = Vec::new();
                        let mut tmp = [0u8; 4096];
                        let mut header_end: Option<usize> = None;
                        let mut content_length = 0usize;
                        let mut read_timeouts = 0usize;
                        loop {
                            match stream.read(&mut tmp) {
                                Ok(0) => break,
                                Ok(n) => {
                                    buf.extend_from_slice(&tmp[..n]);
                                    if header_end.is_none() {
                                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                            header_end = Some(pos + 4);
                                            let head = String::from_utf8_lossy(&buf[..pos]).to_string();
                                            for line in head.split("\r\n") {
                                                if let Some((k, v)) = line.split_once(':') {
                                                    if k.trim().eq_ignore_ascii_case("content-length") {
                                                        content_length = v.trim().parse().unwrap_or(0);
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    if let Some(he) = header_end {
                                        if buf.len() >= he + content_length {
                                            break;
                                        }
                                    }
                                }
                                Err(e)
                                    if e.kind() == std::io::ErrorKind::Interrupted =>
                                {
                                    continue
                                }
                                Err(e)
                                    if e.kind() == std::io::ErrorKind::WouldBlock
                                        || e.kind() == std::io::ErrorKind::TimedOut =>
                                {
                                    read_timeouts += 1;
                                    if read_timeouts > 2 {
                                        break;
                                    }
                                }
                                Err(_) => break,
                            }
                        }
                        let he = header_end.unwrap_or(buf.len());
                        let head_text = String::from_utf8_lossy(&buf[..he.min(buf.len())]).to_string();
                        let first = head_text.lines().next().unwrap_or("").to_string();
                        let auth = head_text.lines().find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            if k.trim().eq_ignore_ascii_case("authorization") {
                                Some(v.trim().to_string())
                            } else {
                                None
                            }
                        });
                        let body_bytes = buf[he.min(buf.len())..(he + content_length).min(buf.len())].to_vec();
                        let body: Value = serde_json::from_slice(&body_bytes).unwrap_or(Value::Null);
                        let user_text = body
                            .get("messages")
                            .and_then(|m| m.as_array())
                            .and_then(|arr| {
                                arr.iter()
                                    .rev()
                                    .find(|m| m.get("role").and_then(|r| r.as_str()) == Some("user"))
                            })
                            .and_then(|m| m.get("content").and_then(|c| c.as_str()))
                            .unwrap_or("")
                            .to_string();
                        reqs.lock().unwrap().push(json!({
                            "request_line": first,
                            "authorization": auth,
                            "body": body,
                        }));
                        let first_parts: Vec<&str> = first.split_whitespace().collect();
                        let req_method = first_parts.first().copied().unwrap_or("");
                        let req_path = first_parts.get(1).copied().unwrap_or("");
                        let model_name = body.get("model").and_then(|v| v.as_str()).unwrap_or("mock");
                        let messages = body
                            .get("messages")
                            .and_then(|m| m.as_array())
                            .cloned()
                            .unwrap_or_default();
                        let last_msg = messages.last();
                        let last_role = last_msg
                            .and_then(|m| m.get("role"))
                            .and_then(|r| r.as_str())
                            .unwrap_or("");
                        let last_content = last_msg
                            .and_then(|m| m.get("content"))
                            .and_then(|c| c.as_str())
                            .unwrap_or("");
                        let has_tools = body
                            .get("tools")
                            .and_then(|t| t.as_array())
                            .map(|a| !a.is_empty())
                            .unwrap_or(false);
                        let want_stream = body.get("stream").and_then(|v| v.as_bool()).unwrap_or(false);
                        let plain_reply = |text: &str| -> String {
                            if want_stream {
                                mock_sse_response(&[
                                    json!({"model": model_name, "choices": [{"delta": {"role": "assistant", "content": text}}]}).to_string(),
                                    json!({"choices": [{"delta": {}, "finish_reason": "stop"}], "usage": {"total_tokens": 7}}).to_string(),
                                    "[DONE]".to_string(),
                                ])
                            } else {
                                mock_json_response(
                                    "200 OK",
                                    &json!({
                                        "model": model_name,
                                        "choices": [{"message": {"role": "assistant", "content": text}}],
                                        "usage": {"prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15}
                                    }),
                                )
                            }
                        };
                        let resp = if req_method == "GET" && req_path.ends_with("/models") {
                            mock_json_response(
                                "200 OK",
                                &json!({
                                    "object": "list",
                                    "data": [{"id": "mock-model", "object": "model"}, {"id": "mock-model-2"}, {"id": "llama-test"}]
                                }),
                            )
                        } else if model_name == "no-tools-model" && has_tools {
                            mock_json_response(
                                "400 Bad Request",
                                &json!({"error": {"message": "tools are not supported by this model"}}),
                            )
                        } else if has_tools && last_role == "user" && last_content.contains("PROPOSE_TRIGGER") {
                            let propose_args = json!({
                                "summary": "Set R1 to 22k and tighten hole-to-board-edge",
                                "actions": [
                                    {"type": "update_symbol", "reference": "R1", "value": "22k"},
                                    {"type": "update_rules", "hole_to_board_edge": 0.4}
                                ]
                            })
                            .to_string();
                            let call = json!({
                                "id": "call_prop_1", "type": "function",
                                "function": {"name": "seda_propose_edit", "arguments": propose_args}
                            });
                            if want_stream {
                                let args_split = propose_args.split_at(propose_args.len() / 2);
                                mock_sse_response(&[
                                    json!({"model": model_name, "choices": [{"delta": {"role": "assistant", "tool_calls": [{"index": 0, "id": "call_prop_1", "type": "function", "function": {"name": "seda_propose_edit", "arguments": args_split.0}}]}}]}).to_string(),
                                    json!({"choices": [{"delta": {"tool_calls": [{"index": 0, "function": {"arguments": args_split.1}}]}}]}).to_string(),
                                    json!({"choices": [{"delta": {}, "finish_reason": "tool_calls"}]}).to_string(),
                                    "[DONE]".to_string(),
                                ])
                            } else {
                                mock_json_response(
                                    "200 OK",
                                    &json!({
                                        "model": model_name,
                                        "choices": [{"message": {"role": "assistant", "content": null, "tool_calls": [call]}, "finish_reason": "tool_calls"}],
                                        "usage": {"total_tokens": 4}
                                    }),
                                )
                            }
                        } else if has_tools && last_role == "user" && last_content.contains("TOOL_TRIGGER") {
                            let call = json!({
                                "id": "call_erc_1", "type": "function",
                                "function": {"name": "seda_erc", "arguments": "{}"}
                            });
                            if want_stream {
                                mock_sse_response(&[
                                    json!({"model": model_name, "choices": [{"delta": {"role": "assistant", "tool_calls": [{"index": 0, "id": "call_erc_1", "type": "function", "function": {"name": "seda_erc", "arguments": ""}}]}}]}).to_string(),
                                    json!({"choices": [{"delta": {"tool_calls": [{"index": 0, "function": {"arguments": "{}"}}]}}]}).to_string(),
                                    json!({"choices": [{"delta": {}, "finish_reason": "tool_calls"}]}).to_string(),
                                    "[DONE]".to_string(),
                                ])
                            } else {
                                mock_json_response(
                                    "200 OK",
                                    &json!({
                                        "model": model_name,
                                        "choices": [{"message": {"role": "assistant", "content": null, "tool_calls": [call]}, "finish_reason": "tool_calls"}],
                                        "usage": {"total_tokens": 3}
                                    }),
                                )
                            }
                        } else if has_tools && last_role == "tool" {
                            let tool_val: Value = serde_json::from_str(last_content).unwrap_or(Value::Null);
                            let answer = if let Some(pid) = tool_val.get("proposal_id").and_then(|v| v.as_str()) {
                                format!("PROPOSAL VALIDATED: {pid}")
                            } else {
                                format!(
                                    "TOOL ANSWER: erc ok={} errors={}",
                                    tool_val.get("ok").cloned().unwrap_or(Value::Null),
                                    tool_val.get("errors").cloned().unwrap_or(Value::Null)
                                )
                            };
                            plain_reply(&answer)
                        } else if want_stream {
                            mock_sse_response(&[
                                json!({"model": model_name, "choices": [{"delta": {"role": "assistant"}}]}).to_string(),
                                json!({"choices": [{"delta": {"content": "MOCK "}}]}).to_string(),
                                json!({"choices": [{"delta": {"content": format!("STREAM: {user_text}")}}]}).to_string(),
                                json!({"choices": [{"delta": {}, "finish_reason": "stop"}], "usage": {"total_tokens": 7}}).to_string(),
                                "[DONE]".to_string(),
                            ])
                        } else {
                            plain_reply(&format!("MOCK REPLY: {user_text}"))
                        };
                        let _ = stream.write_all(resp.as_bytes());
                        let _ = stream.flush();
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(10))
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            port,
            requests,
            stop,
            handle: Some(handle),
        }
    }

    fn take_requests(&self) -> Vec<Value> {
        self.requests.lock().unwrap().clone()
    }
}

impl Drop for MockAi {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

#[test]
fn full_headless_workflow_from_schematic_to_gerber() {
    let dir = temp_dir("flow");
    let dir_s = dir.to_string_lossy().to_string();
    let project = dir.join("flowproj");
    let project_s = project.to_string_lossy().to_string();
    let (code, newv, err) = run(None, &["new", &project_s, "--name", "flow", "--width", "60", "--height", "40"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(newv["ok"], true);
    assert!(project.join("flow.seda.json").is_file());
    assert!(project.join("flow.kicad_pcb").is_file());
    assert!(project.join("flow.kicad_sch").is_file());
    assert!(project.join("flow.kicad_pro").is_file());

    // Schematic: R1 -> LED D1 with a named net LED, NC on the other pins.
    for args in [
        vec!["sch", "add-part", "--part", "R_0603", "--ref", "R1", "--value", "1k", "--x", "50", "--y", "50"],
        vec!["sch", "add-part", "--part", "LED_0603", "--ref", "D1", "--value", "Green", "--x", "70", "--y", "50"],
        vec!["sch", "add-label", "--name", "LED", "--at-pin", "R1.2", "--kind", "local"],
        vec!["sch", "add-label", "--name", "LED", "--at-pin", "D1.2", "--kind", "local"],
        vec!["sch", "add-nc", "--at", "R1.1"],
        vec!["sch", "add-nc", "--at", "D1.1"],
    ] {
        let (c, v, e) = run(Some(&project), &args);
        assert_eq!(c, 0, "{args:?} failed: {e} {v}");
    }
    let (code, erc, _) = run(Some(&project), &["erc"]);
    assert_eq!(code, 0, "{erc}");
    assert_eq!(erc["ok"], true);
    assert_eq!(erc["errors"], 0);
    let (code, netlist, _) = run(Some(&project), &["netlist"]);
    assert_eq!(code, 0);
    assert!(netlist["nets"].as_array().unwrap().iter().any(|n| n["name"] == "LED"));

    let (code, bom, _) = run(Some(&project), &["bom"]);
    assert_eq!(code, 0, "{bom}");
    assert_eq!(bom["rows"].as_array().unwrap().len(), 2);
    let bom_csv = project.join("out").join("bom_custom.csv");
    let (code, out, _) = run(
        Some(&project),
        &["bom", "--format", "csv", "--out", bom_csv.to_str().unwrap()],
    );
    assert_eq!(code, 0, "{out}");
    let csv = std::fs::read_to_string(&bom_csv).unwrap();
    assert!(csv.contains("RC0603FR-0710KL"));
    assert!(csv.contains("LTST-C191KGKT"));

    // Board sync + explicit placement + manual track around D1 pad 1.
    let (code, sync, _) = run(Some(&project), &["board", "sync"]);
    assert_eq!(code, 0, "{sync}");
    assert_eq!(sync["sync"]["added"].as_array().unwrap().len(), 2);
    let (code, _mv1, _) = run(Some(&project), &["board", "move", "R1", "--x", "10", "--y", "10"]);
    assert_eq!(code, 0);
    let (code, _mv2, _) = run(Some(&project), &["board", "move", "D1", "--x", "25", "--y", "10", "--lock"]);
    assert_eq!(code, 0);
    let (code, pre, _) = run(Some(&project), &["board", "check"]);
    assert_eq!(code, 2, "unrouted board should fail connectivity: {pre}");
    let (code, track, _) = run(
        Some(&project),
        &[
            "board", "add-track", "--net", "LED", "--layer", "F.Cu", "--width", "0.25",
            "--points", "10.8,10;10.8,8;25.8,8;25.8,10",
        ],
    );
    assert_eq!(code, 0, "{track}");
    let (code, drc, _) = run(Some(&project), &["board", "check"]);
    assert_eq!(code, 0, "native DRC should pass: {drc}");
    assert_eq!(drc["ok"], true);
    assert!(drc["checks"].as_array().unwrap().iter().any(|c| c["name"] == "keepout"));

    // Board-only NPTH mounting hole (no schematic symbol, survives save).
    let (code, hole, _) = run(
        Some(&project),
        &["board", "add-footprint", "--part", "MountingHole_3.2mm", "--ref", "H1", "--x", "55", "--y", "35", "--lock"],
    );
    assert_eq!(code, 0, "{hole}");
    assert_eq!(hole["board_only"], true);
    let (code, bd, _) = run(Some(&project), &["board", "describe"]);
    assert_eq!(code, 0);
    let h1 = bd["footprints"].as_array().unwrap().iter().find(|f| f["reference"] == "H1").unwrap();
    assert_eq!(h1["board_only"], true);
    assert_eq!(h1["pads"][0]["plated"], false);

    // Render + save + derived artifacts.
    let board_svg = project.join("out").join("board.svg");
    let (code, r, _) = run(Some(&project), &["board", "render", "--out", board_svg.to_str().unwrap()]);
    assert_eq!(code, 0, "{r}");
    assert!(std::fs::read_to_string(&board_svg).unwrap().contains("<svg"));
    let sch_svg = project.join("out").join("schematic.svg");
    let (code, r, _) = run(Some(&project), &["sch", "render", "--out", sch_svg.to_str().unwrap()]);
    assert_eq!(code, 0, "{r}");
    let (code, save, _) = run(Some(&project), &["save"]);
    assert_eq!(code, 0, "{save}");
    assert_eq!(save["ok"], true);
    for f in [
        "flow.seda.json",
        "flow.kicad_pcb",
        "flow.kicad_sch",
        "flow.kicad_pro",
        "out/netlist.json",
        "out/erc.json",
        "out/bom.csv",
        "out/schematic.pdf",
        "out/placement.pdf",
        "out/bom.xlsx",
        "out/cpl.csv",
    ] {
        assert!(project.join(f).is_file(), "missing {f}");
    }
    // A4 landscape schematic PDF + placement PDF
    let sch_pdf = project.join("out").join("schematic.pdf");
    let pdf_bytes = std::fs::read(&sch_pdf).unwrap();
    assert!(pdf_bytes.starts_with(b"%PDF-1.4"));
    assert!(String::from_utf8_lossy(&pdf_bytes).contains("/MediaBox [0 0 841.8898 595.2756]"));
    let place_pdf = project.join("out").join("placement.pdf");
    let place_bytes = std::fs::read(&place_pdf).unwrap();
    assert!(String::from_utf8_lossy(&place_bytes).contains("Component Placement Drawing"));
    let (code, r, _) = run(Some(&project), &["sch", "pdf", "--out", project.join("out").join("s.pdf").to_str().unwrap()]);
    assert_eq!(code, 0, "{r}");
    let (code, r, _) = run(Some(&project), &["board", "placement-pdf", "--out", project.join("out").join("pl.pdf").to_str().unwrap()]);
    assert_eq!(code, 0, "{r}");

    // STEP 3D assembly export (AP214 planar B-rep solids) + board-only variant.
    let step_out = project.join("out").join("board.step");
    let (code, r, _) = run(Some(&project), &["board", "step", "--out", step_out.to_str().unwrap()]);
    assert_eq!(code, 0, "{r}");
    assert_eq!(r["ok"], true);
    let solids_n = r["solids"].as_u64().unwrap();
    assert!(solids_n >= 2, "expected board + component solids: {r}");
    assert_eq!(r["components"].as_u64().unwrap(), solids_n - 1);
    let step_text = std::fs::read_to_string(&step_out).unwrap();
    assert!(step_text.starts_with("ISO-10303-21;"));
    assert!(step_text.contains("FILE_SCHEMA(('AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'));"));
    assert_eq!(step_text.matches("MANIFOLD_SOLID_BREP(").count() as u64, solids_n);
    assert!(step_text.trim_end().ends_with("END-ISO-10303-21;"));
    let step_only = project.join("out").join("board_only.step");
    let (code, r, _) = run(Some(&project), &["board", "step", "--board-only", "--out", step_only.to_str().unwrap()]);
    assert_eq!(code, 0, "{r}");
    assert_eq!(r["solids"], 1);
    assert_eq!(r["components"], 0);
    let only_text = std::fs::read_to_string(&step_only).unwrap();
    assert_eq!(only_text.matches("MANIFOLD_SOLID_BREP(").count(), 1);
    // STEP import: tessellate the exported assembly STEP to ASCII STL (no project needed).
    let stl_out = project.join("out").join("board_mesh.stl");
    let (code, imp, _) = run(
        None,
        &["step-import", step_out.to_str().unwrap(), "--out", stl_out.to_str().unwrap()],
    );
    assert_eq!(code, 0, "{imp}");
    assert_eq!(imp["ok"], true);
    assert_eq!(imp["solids"].as_u64().unwrap(), solids_n);
    assert!(imp["triangles"].as_u64().unwrap() >= solids_n * 12);
    assert_eq!(imp["skipped_faces"], 0);
    assert_eq!(imp["mesh"]["format"], "stl");
    let stl = std::fs::read_to_string(&stl_out).unwrap();
    assert!(stl.starts_with("solid "));
    assert!(stl.contains("facet normal") && stl.contains("endsolid"));
    let obj_out = project.join("out").join("board_mesh.obj");
    let (code, imp2, _) = run(
        None,
        &["step-import", step_out.to_str().unwrap(), "--out", obj_out.to_str().unwrap()],
    );
    assert_eq!(code, 0, "{imp2}");
    assert_eq!(imp2["mesh"]["format"], "obj");
    let obj = std::fs::read_to_string(&obj_out).unwrap();
    assert!(obj.starts_with("v ") && obj.contains("\nf "));
    // Fused component sub-parts (CSG boolean union) + fixed header timestamp.
    let step_fused = project.join("out").join("board_fused.step");
    let (code, r, _) = run(
        Some(&project),
        &[
            "board", "step", "--fuse-shapes", "--timestamp", "2026-01-02T03:04:05",
            "--out", step_fused.to_str().unwrap(),
        ],
    );
    assert_eq!(code, 0, "{r}");
    assert_eq!(r["fuse_shapes"], true);
    let fused_solids = r["solids"].as_u64().unwrap();
    assert!(fused_solids < solids_n, "fused {fused_solids} should be fewer than unfused {solids_n}");
    assert_eq!(r["warnings"].as_array().unwrap().len(), 0, "{r}");
    let fused_text = std::fs::read_to_string(&step_fused).unwrap();
    assert!(fused_text.contains("'2026-01-02T03:04:05'"));
    assert_eq!(fused_text.matches("MANIFOLD_SOLID_BREP(").count() as u64, fused_solids);
    let (code, imp3, _) = run(None, &["step-import", step_fused.to_str().unwrap()]);
    assert_eq!(code, 0, "{imp3}");
    assert_eq!(imp3["solids"].as_u64().unwrap(), fused_solids);
    assert_eq!(imp3["skipped_faces"], 0);
    // Outer-layer copper export (pads, tracks, via barrels) as a Copper product.
    let step_cu = project.join("out").join("board_copper.step");
    let (code, r, _) = run(
        Some(&project),
        &["board", "step", "--copper", "--out", step_cu.to_str().unwrap()],
    );
    assert_eq!(code, 0, "{r}");
    assert_eq!(r["copper"], true);
    let cu_solids = r["solids"].as_u64().unwrap();
    assert!(cu_solids > solids_n, "copper adds solids: {cu_solids} vs {solids_n}");
    assert_eq!(r["warnings"].as_array().unwrap().len(), 0, "{r}");
    let cu_text = std::fs::read_to_string(&step_cu).unwrap();
    assert!(cu_text.contains("PRODUCT('Copper'"));
    let (code, imp4, _) = run(None, &["step-import", step_cu.to_str().unwrap()]);
    assert_eq!(code, 0, "{imp4}");
    assert_eq!(imp4["solids"].as_u64().unwrap(), cu_solids);
    assert_eq!(imp4["skipped_faces"], 0);
    // Silkscreen references / board texts as a flat surface product (no new solids).
    let step_silk = project.join("out").join("board_silk.step");
    let (code, r, _) = run(
        Some(&project),
        &["board", "step", "--silkscreen", "--out", step_silk.to_str().unwrap()],
    );
    assert_eq!(code, 0, "{r}");
    assert_eq!(r["silkscreen"], true);
    assert_eq!(r["solids"].as_u64().unwrap(), solids_n);
    assert!(r["surfaces"].as_u64().unwrap() >= 1, "{r}");
    assert_eq!(r["warnings"].as_array().unwrap().len(), 0, "{r}");
    let silk_text = std::fs::read_to_string(&step_silk).unwrap();
    assert!(silk_text.contains("PRODUCT('Silkscreen'"));
    let (code, imp5, _) = run(None, &["step-import", step_silk.to_str().unwrap()]);
    assert_eq!(code, 0, "{imp5}");
    assert_eq!(imp5["solids"].as_u64().unwrap(), solids_n);
    assert_eq!(imp5["skipped_faces"], 0);
    // Drill holes cut through the board substrate (16-gon walls, no new solids).
    let step_holes = project.join("out").join("board_holes.step");
    let (code, r, _) = run(
        Some(&project),
        &["board", "step", "--drill-holes", "--out", step_holes.to_str().unwrap()],
    );
    assert_eq!(code, 0, "{r}");
    assert_eq!(r["drill_holes"], true);
    assert_eq!(r["solids"].as_u64().unwrap(), solids_n);
    assert_eq!(r["warnings"].as_array().unwrap().len(), 0, "{r}");
    let (code, imp6, _) = run(None, &["step-import", step_holes.to_str().unwrap()]);
    assert_eq!(code, 0, "{imp6}");
    assert_eq!(imp6["solids"].as_u64().unwrap(), solids_n);
    assert_eq!(imp6["skipped_faces"], 0);

    // 2D and 3D PCB PNG images
    for view in ["2d", "3d"] {
        let out = project.join("out").join(format!("board_{view}.png"));
        let (code, r, _) = run(
            Some(&project),
            &["board", "image", "--view", view, "--width", "320", "--height", "240", "--out", out.to_str().unwrap()],
        );
        assert_eq!(code, 0, "{r}");
        let bytes = std::fs::read(&out).unwrap();
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(u32::from_be_bytes(bytes[16..20].try_into().unwrap()), 320);
    }

    // Excel BOM
    let xlsx = project.join("out").join("bom_cmd.xlsx");
    let (code, r, _) = run(Some(&project), &["bom", "--format", "xlsx", "--out", xlsx.to_str().unwrap()]);
    assert_eq!(code, 0, "{r}");
    let xbytes = std::fs::read(&xlsx).unwrap();
    assert!(xbytes.starts_with(b"PK\x03\x04"));
    assert!(String::from_utf8_lossy(&xbytes).contains("<sheet name=\"BOM\""));
    let (code, r, _) = run(Some(&project), &["bom", "--format", "xlsx"]);
    assert_eq!(code, 0, "{r}");
    assert!(project.join("out").join("bom.xlsx").is_file());

    // Pick-and-place / CPL CSV (detailed + JLCPCB 5-column format)
    let cpl = project.join("out").join("cpl_cmd.csv");
    let (code, r, _) = run(Some(&project), &["pos", "--out", cpl.to_str().unwrap()]);
    assert_eq!(code, 0, "{r}");
    let cpl_text = std::fs::read_to_string(&cpl).unwrap();
    assert!(cpl_text.starts_with("Designator,Mid X,Mid Y,Layer,Rotation,Value,Package,Footprint,MPN,LCSC,DNP"));
    assert!(cpl_text.contains("R1,"));
    assert!(cpl_text.contains("D1,"));
    let jlc_cpl = project.join("out").join("cpl_jlc.csv");
    let (code, r, _) = run(Some(&project), &["pos", "--format", "jlc", "--out", jlc_cpl.to_str().unwrap()]);
    assert_eq!(code, 0, "{r}");
    let jlc_text = std::fs::read_to_string(&jlc_cpl).unwrap();
    assert!(jlc_text.starts_with("Designator,Mid X,Mid Y,Layer,Rotation\n"));
    assert_eq!(jlc_text.lines().count(), 3);
    let jlc_bom = project.join("out").join("bom_jlc.csv");
    let (code, r, _) = run(Some(&project), &["bom", "--format", "jlc", "--out", jlc_bom.to_str().unwrap()]);
    assert_eq!(code, 0, "{r}");
    let jlc_bom_text = std::fs::read_to_string(&jlc_bom).unwrap();
    assert!(jlc_bom_text.starts_with("Comment,Designator,Footprint,LCSC Part #"));
    assert!(jlc_bom_text.lines().count() == 3);
    let native: Value = serde_json::from_str(&std::fs::read_to_string(project.join("flow.seda.json")).unwrap()).unwrap();
    assert_eq!(native["schema"], "seda/1");
    assert_eq!(native["board"]["footprints"][1]["locked"], true);
    let flow_pcb = std::fs::read_to_string(project.join("flow.kicad_pcb")).unwrap();
    assert!(flow_pcb.contains("(locked yes)"));
    assert!(flow_pcb.contains("np_thru_hole"), "mounting hole must export as NPTH pad");

    // Gerber export
    let gerber_dir = project.join("out").join("gerbers");
    let (code, g, _) = run(Some(&project), &["gerber", "--out", gerber_dir.to_str().unwrap()]);
    assert_eq!(code, 0, "{g}");
    assert_eq!(g["ok"], true);
    assert!(gerber_dir.join("F_Cu.gtl").is_file());
    assert!(gerber_dir.join("B_Cu.gbl").is_file());
    assert!(gerber_dir.join("Edge_Cuts.gm1").is_file());
    assert!(gerber_dir.join("NPTH.drl").is_file());

    // Complete manufacturing package
    let pkg = project.join("out").join("package");
    let (code, pj, _) = run(Some(&project), &["package", "--out", pkg.to_str().unwrap()]);
    assert_eq!(code, 0, "{pj}");
    for f in [
        "manifest.json",
        "bom.csv",
        "bom.xlsx",
        "bom_jlc.csv",
        "cpl.csv",
        "cpl_jlc.csv",
        "schematic.pdf",
        "placement.pdf",
        "board_2d.png",
        "board_3d.png",
        "gerbers/F_Cu.gtl",
        "gerbers/Edge_Cuts.gm1",
        "gerbers.zip",
        "package.zip",
    ] {
        assert!(pkg.join(f).is_file(), "package missing {f}");
    }
    let manifest: Value = serde_json::from_str(&std::fs::read_to_string(pkg.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["schema"], "seda-package/1");
    let fp_total = native["board"]["footprints"].as_array().unwrap().len() as u64;
    assert_eq!(manifest["model_check"]["total"].as_u64().unwrap(), fp_total, "{manifest}");
    assert!(manifest["model_check"]["problems"].is_array(), "{manifest}");
    assert_eq!(pj["model_check"]["total"].as_u64().unwrap(), fp_total, "{pj}");
    assert_eq!(manifest["archives"]["gerbers"], "gerbers.zip");
    assert_eq!(manifest["archives"]["package"], "package.zip");
    let pkg_files = manifest["files"].as_array().unwrap();
    assert!(pkg_files.len() >= 15, "package manifest files: {}", pkg_files.len());
    assert!(pkg_files.iter().all(|f| f["sha256"].as_str().unwrap().len() == 64));
    assert!(pkg_files.iter().any(|f| f["path"] == "gerbers.zip"));
    assert!(!pkg_files.iter().any(|f| f["path"] == "package.zip"), "package.zip must not self-hash in manifest");
    assert!(pj["gerbers_zip"].as_str().unwrap().ends_with("gerbers.zip"));
    assert!(pj["package_zip"].as_str().unwrap().ends_with("package.zip"));
    assert!(pj["gerbers_zip_entries"].as_u64().unwrap() >= 10);
    assert_eq!(pj["package_zip_entries"].as_u64().unwrap() as usize, pkg_files.len() + 1);
    // Gerber upload archive: stored ZIP with flat gerber/drill file names.
    let gz = std::fs::read(pkg.join("gerbers.zip")).unwrap();
    assert!(gz.starts_with(b"PK\x03\x04"), "gerbers.zip signature");
    let gz_text = String::from_utf8_lossy(&gz);
    assert!(gz_text.contains("F_Cu.gtl") && gz_text.contains("Edge_Cuts.gm1"), "gerbers.zip entries");
    // Complete archive: all listed files + manifest.json (no nested package.zip).
    let pz = std::fs::read(pkg.join("package.zip")).unwrap();
    assert!(pz.starts_with(b"PK\x03\x04"), "package.zip signature");
    let pz_text = String::from_utf8_lossy(&pz);
    for name in [
        "manifest.json",
        "bom.xlsx",
        "schematic.pdf",
        "board_3d.png",
        "gerbers.zip",
        "gerbers/F_Cu.gtl",
        "gerbers/Edge_Cuts.gm1",
    ] {
        assert!(pz_text.contains(name), "package.zip missing {name}");
    }
    // Manifest hash for gerbers.zip matches the archive on disk.
    let gz_entry = pkg_files.iter().find(|f| f["path"] == "gerbers.zip").unwrap();
    assert_eq!(gz_entry["sha256"], seda_core::sha256_hex(&gz));

    // Design skill: applying blinky-basics should fail its check (missing parts) but apply itself works.
    let (code, sk, _) = run(Some(&project), &["skill", "apply", "blinky-basics"]);
    assert_eq!(code, 0, "{sk}");
    assert_eq!(sk["applied_skills"].as_array().unwrap().len(), 1);
    let (code, skc, _) = run(Some(&project), &["skill", "check"]);
    assert_eq!(code, 2, "{skc}");
    assert_eq!(skc["ok"], false);
    let _ = std::fs::remove_dir_all(&dir);
    let _ = dir_s;
}

#[test]
fn mcp_stdio_lists_tools_and_returns_structured_result() {
    let dir = temp_dir("mcp");
    let project = dir.join("p");
    let project_s = project.to_string_lossy().to_string();
    let (code, _, err) = run(None, &["new", &project_s, "--name", "mcp"]);
    assert_eq!(code, 0, "{err}");
    let (code, _, err) = run(Some(&project), &["sch", "add-part", "--part", "R_0603", "--ref", "R1"]);
    assert_eq!(code, 0, "{err}");

    let mut mcp_cmd = Command::new(BIN);
    strip_ai_env(&mut mcp_cmd);
    let mut child = mcp_cmd
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn seda mcp");
    let mut stdin = child.stdin.take().unwrap();
    let requests = [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"seda_project_info","arguments":{"project": project_s}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"seda_board_describe","arguments":{"project": project_s}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"seda_no_such_tool","arguments":{}}}),
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"seda_render","arguments":{"project": project_s, "target": "placement_pdf"}}}),
        json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"seda_ai_status","arguments":{"project": project_s}}}),
        json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"seda_ai_models","arguments":{"project": project_s}}}),
        json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"seda_board_rules","arguments":{"project": project_s}}}),
        json!({"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"seda_board_waivers","arguments":{"project": project_s}}}),
        json!({"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"seda_board_stats","arguments":{"project": project_s}}}),
        json!({"jsonrpc":"2.0","id":12,"method":"tools/call","params":{"name":"seda_apply_actions","arguments":{"project": project_s, "actions": [{"type": "update_rules", "hole_to_board_edge": 0.35}]}}}),
        json!({"jsonrpc":"2.0","id":13,"method":"tools/call","params":{"name":"seda_board_rules","arguments":{"project": project_s}}}),
        json!({"jsonrpc":"2.0","id":14,"method":"tools/call","params":{"name":"seda_undo","arguments":{"project": project_s}}}),
        json!({"jsonrpc":"2.0","id":15,"method":"tools/call","params":{"name":"seda_board_rules","arguments":{"project": project_s}}}),
        json!({"jsonrpc":"2.0","id":16,"method":"tools/call","params":{"name":"seda_redo","arguments":{"project": project_s}}}),
        json!({"jsonrpc":"2.0","id":17,"method":"tools/call","params":{"name":"seda_board_rules","arguments":{"project": project_s}}}),
        json!({"jsonrpc":"2.0","id":18,"method":"tools/call","params":{"name":"seda_archive_export","arguments":{"project": project_s, "out": dir.join("mcp-archive.zip").to_string_lossy().to_string()}}}),
        json!({"jsonrpc":"2.0","id":19,"method":"tools/call","params":{"name":"seda_archive_import","arguments":{"file": dir.join("mcp-archive.zip").to_string_lossy().to_string(), "dir": dir.join("imported").to_string_lossy().to_string()}}}),
        json!({"jsonrpc":"2.0","id":20,"method":"tools/call","params":{"name":"seda_board_netclass","arguments":{"project": project_s}}}),
        json!({"jsonrpc":"2.0","id":21,"method":"tools/call","params":{"name":"seda_board_netclass","arguments":{"project": project_s, "action": "set", "name": "POWER", "width": 0.5, "clearance": 0.3, "nets": "VCC, GND"}}}),
        json!({"jsonrpc":"2.0","id":22,"method":"tools/call","params":{"name":"seda_board_netclass","arguments":{"project": project_s, "action": "remove", "name": "POWER"}}}),
        json!({"jsonrpc":"2.0","id":23,"method":"tools/call","params":{"name":"seda_render","arguments":{"project": project_s, "target": "step"}}}),
        json!({"jsonrpc":"2.0","id":24,"method":"tools/call","params":{"name":"seda_step_import","arguments":{"file": project.join("out").join("step.step").to_string_lossy().to_string(), "out": dir.join("mcp_mesh.stl").to_string_lossy().to_string()}}}),
        json!({"jsonrpc":"2.0","id":25,"method":"tools/call","params":{"name":"seda_render","arguments":{"project": project_s, "target": "step", "fuse_shapes": true, "copper": true, "silkscreen": true, "drill_holes": true, "timestamp": "2026-01-02T03:04:05", "out": dir.join("mcp_step_ts.step").to_string_lossy().to_string()}}}),
        json!({"jsonrpc":"2.0","id":26,"method":"tools/call","params":{"name":"seda_board_add_footprint","arguments":{"project": project_s, "part": "MountingHole_3.2mm", "reference": "H1", "x": 50, "y": 30}}}),
        json!({"jsonrpc":"2.0","id":27,"method":"tools/call","params":{"name":"seda_board_set_model","arguments":{"project": project_s, "reference": "H1", "model": "${KIPRJMOD}/libs/3dmodels/hole.step", "offset": [0.1, -0.2, 0.3], "rotation": "0,0,90", "scale": [2, 1, 1]}}}),
        json!({"jsonrpc":"2.0","id":28,"method":"tools/call","params":{"name":"seda_model_check","arguments":{"project": project_s}}}),
        json!({"jsonrpc":"2.0","id":29,"method":"tools/call","params":{"name":"seda_render","arguments":{"project": project_s, "target": "pcb_3d", "engine": "native", "yaw": 20, "pitch": 35, "width": 160, "height": 120, "out": dir.join("mcp_3d.png").to_string_lossy().to_string()}}}),
    ];
    for req in &requests {
        writeln!(stdin, "{req}").unwrap();
    }
    drop(stdin);
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut responses = Vec::new();
    while let Some(Ok(line)) = lines.next() {
        if line.trim().is_empty() {
            continue;
        }
        responses.push(serde_json::from_str::<Value>(&line).expect("valid JSON-RPC line"));
    }
    let status = child.wait().unwrap();
    assert!(status.success());
    assert_eq!(responses.len(), 29, "notification must not get a response");
    assert_eq!(responses[0]["result"]["serverInfo"]["name"], "seda");
    let tools = responses[1]["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    for expected in [
        "seda_project_new",
        "seda_schematic_describe",
        "seda_schematic_add_part",
        "seda_bom",
        "seda_board_sync",
        "seda_board_add_track",
        "seda_board_add_zone",
        "seda_board_add_footprint",
        "seda_board_set",
        "seda_board_set_model",
        "seda_model_check",
        "seda_board_rules",
        "seda_board_netclass",
        "seda_board_waivers",
        "seda_board_stats",
        "seda_apply_actions",
        "seda_archive_export",
        "seda_archive_import",
        "seda_undo",
        "seda_redo",
        "seda_board_remove_footprint",
        "seda_schematic_move",
        "seda_board_check",
        "seda_route",
        "seda_export_gerber",
        "seda_package",
        "seda_ai_status",
        "seda_ai_setup",
        "seda_ai_ask",
        "seda_ai_models",
        "seda_kicad_import",
        "seda_kicad_import_sch",
        "seda_library_verify",
        "seda_skill_apply",
        "seda_step_import",
    ] {
        assert!(names.contains(&expected), "missing tool {expected}");
    }
    assert_eq!(tools.len(), 65, "MCP tool count");
    assert!(tools.iter().all(|t| t["inputSchema"]["type"] == "object"));
    assert_eq!(responses[2]["result"]["isError"], false);
    assert_eq!(responses[2]["result"]["structuredContent"]["ok"], true);
    assert_eq!(responses[2]["result"]["structuredContent"]["output"]["name"], "mcp");
    assert_eq!(responses[3]["result"]["isError"], false);
    assert_eq!(responses[3]["result"]["structuredContent"]["output"]["footprints"].as_array().unwrap().len(), 0);
    // unknown tool -> tool error result
    assert_eq!(responses[4]["result"]["isError"], true);
    // render placement_pdf via MCP -> success
    assert_eq!(responses[5]["result"]["isError"], false);
    let render_out = responses[5]["result"]["structuredContent"]["output"]["out"].as_str().unwrap();
    assert!(std::path::Path::new(render_out).is_file());
    assert_eq!(responses[5]["result"]["structuredContent"]["output"]["target"], "placement_pdf");
    // AI status tool works without an API key and never requires network.
    assert_eq!(responses[6]["result"]["isError"], false);
    assert_eq!(responses[6]["result"]["structuredContent"]["output"]["configured"], false);
    // AI model listing without a configured base_url is a tool error, not a crash.
    assert_eq!(responses[7]["result"]["isError"], true);
    assert!(responses[7]["result"]["structuredContent"]["error"]
        .as_str()
        .unwrap()
        .contains("base_url"));
    // Design rules tool returns current rules without modifying the project.
    assert_eq!(responses[8]["result"]["isError"], false);
    let rules = &responses[8]["result"]["structuredContent"]["output"]["design_rules"];
    assert_eq!(rules["hole_to_board_edge"], 0.3);
    assert_eq!(rules["min_annular_ring"], 0.13);
    // Waiver tool lists an empty waiver list for a fresh project.
    assert_eq!(responses[9]["result"]["isError"], false);
    let waivers = &responses[9]["result"]["structuredContent"]["output"];
    assert_eq!(waivers["count"], 0);
    assert_eq!(waivers["waivers"].as_array().unwrap().len(), 0);
    // Board stats tool returns metrics and a DRC summary.
    assert_eq!(responses[10]["result"]["isError"], false);
    let stats = &responses[10]["result"]["structuredContent"]["output"]["stats"];
    assert_eq!(stats["components"]["footprints"], 0);
    assert_eq!(stats["board"]["layers"], 2);
    assert!(stats["drc"]["total_checks"].as_u64().unwrap() >= 14);
    assert!(stats["drc"]["failed_checks"].is_array());
    assert!(stats["nets"].is_array());
    // Explicit apply_actions (user/agent-confirmed application) modifies and saves.
    assert_eq!(responses[11]["result"]["isError"], false);
    let applied = &responses[11]["result"]["structuredContent"]["output"];
    assert_eq!(applied["applied"], 1);
    assert!(applied["saved"].as_str().is_some());
    assert_eq!(responses[12]["result"]["isError"], false);
    assert_eq!(
        responses[12]["result"]["structuredContent"]["output"]["design_rules"]["hole_to_board_edge"],
        0.35
    );
    // History: undo reverts the applied rule change, redo re-applies it.
    assert_eq!(responses[13]["result"]["isError"], false);
    let und = &responses[13]["result"]["structuredContent"]["output"];
    assert_eq!(und["action"], "undo");
    assert_eq!(
        responses[14]["result"]["structuredContent"]["output"]["design_rules"]["hole_to_board_edge"],
        0.3
    );
    assert_eq!(responses[15]["result"]["isError"], false);
    assert_eq!(responses[15]["result"]["structuredContent"]["output"]["action"], "redo");
    assert_eq!(
        responses[16]["result"]["structuredContent"]["output"]["design_rules"]["hole_to_board_edge"],
        0.35
    );
    // Project archive export/import tools.
    assert_eq!(responses[17]["result"]["isError"], false, "{:?}", responses[17]);
    let exp = &responses[17]["result"]["structuredContent"]["output"];
    assert_eq!(exp["ok"], true);
    assert_eq!(exp["name"], "mcp");
    let archive_path = dir.join("mcp-archive.zip");
    assert!(archive_path.is_file());
    assert!(exp["files"].as_u64().unwrap() >= 1);
    assert_eq!(responses[18]["result"]["isError"], false, "{:?}", responses[18]);
    let imp = &responses[18]["result"]["structuredContent"]["output"];
    assert_eq!(imp["ok"], true);
    assert_eq!(imp["name"], "mcp");
    assert_eq!(imp["manifest"], true);
    assert!(dir.join("imported").join("out").join("netlist.json").is_file());
    assert!(dir.join("imported").join("mcp.kicad_pcb").is_file());
    // Netclass tool: list default, set POWER (saved), remove POWER.
    assert_eq!(responses[19]["result"]["isError"], false, "{:?}", responses[19]);
    let ncs = responses[19]["result"]["structuredContent"]["output"]["netclasses"].as_array().unwrap();
    assert_eq!(ncs.len(), 1);
    assert_eq!(ncs[0]["name"], "Default");
    assert_eq!(responses[20]["result"]["isError"], false, "{:?}", responses[20]);
    let set_out = &responses[20]["result"]["structuredContent"]["output"];
    assert_eq!(set_out["netclass"]["name"], "POWER");
    assert_eq!(set_out["netclass"]["width"], 0.5);
    assert_eq!(set_out["netclass"]["nets"], json!(["VCC", "GND"]));
    assert!(set_out["saved"].as_str().is_some());
    assert_eq!(responses[21]["result"]["isError"], false, "{:?}", responses[21]);
    assert_eq!(responses[21]["result"]["structuredContent"]["output"]["removed"], "POWER");
    // STEP render target via MCP (default out path <project>/out/step.step).
    assert_eq!(responses[22]["result"]["isError"], false, "{:?}", responses[22]);
    let step_out = &responses[22]["result"]["structuredContent"]["output"];
    assert_eq!(step_out["target"], "step");
    assert!(step_out["bytes"].as_u64().unwrap() > 1000);
    let step_path = step_out["out"].as_str().unwrap();
    assert!(step_path.ends_with("step.step"), "{step_path}");
    let step_text = std::fs::read_to_string(step_path).unwrap();
    assert!(step_text.starts_with("ISO-10303-21;"));
    assert!(step_text.contains("MANIFOLD_SOLID_BREP("));
    assert!(step_text.contains("END-ISO-10303-21;"));
    // STEP import tool: tessellate the rendered step.step (board only) and write STL.
    assert_eq!(responses[23]["result"]["isError"], false, "{:?}", responses[23]);
    let imp = &responses[23]["result"]["structuredContent"]["output"];
    assert_eq!(imp["ok"], true);
    assert_eq!(imp["solids"], 1);
    assert_eq!(imp["triangles"], 12);
    assert_eq!(imp["skipped_faces"], 0);
    assert_eq!(imp["mesh"]["format"], "stl");
    let mesh_path = imp["mesh"]["out"].as_str().unwrap();
    let stl = std::fs::read_to_string(mesh_path).unwrap();
    assert!(stl.starts_with("solid "));
    assert!(stl.contains("facet normal") && stl.contains("endsolid"));
    // STEP render options: fixed timestamp honored via MCP.
    assert_eq!(responses[24]["result"]["isError"], false, "{:?}", responses[24]);
    let ts_path = responses[24]["result"]["structuredContent"]["output"]["out"].as_str().unwrap();
    let ts_text = std::fs::read_to_string(ts_path).unwrap();
    assert!(ts_text.contains("'2026-01-02T03:04:05'"));
    // MCP model assignment + coverage + native 3D render with camera angles.
    assert_eq!(responses[25]["result"]["isError"], false, "{:?}", responses[25]);
    assert_eq!(responses[25]["result"]["structuredContent"]["output"]["reference"], "H1");
    assert_eq!(responses[26]["result"]["isError"], false, "{:?}", responses[26]);
    let set_model = &responses[26]["result"]["structuredContent"]["output"];
    assert_eq!(set_model["model"], "${KIPRJMOD}/libs/3dmodels/hole.step", "{set_model}");
    assert_eq!(set_model["offset"], json!([0.1, -0.2, 0.3]), "{set_model}");
    assert_eq!(set_model["rotation"], json!([0.0, 0.0, 90.0]), "{set_model}");
    assert_eq!(set_model["scale"], json!([2.0, 1.0, 1.0]), "{set_model}");
    assert_eq!(responses[27]["result"]["isError"], false, "{:?}", responses[27]);
    let mc = &responses[27]["result"]["structuredContent"]["output"];
    assert_eq!(mc["total"], 1, "{mc}");
    assert_eq!(mc["missing_file"], 1, "{mc}");
    assert_eq!(mc["problems"][0]["reference"], "H1", "{mc}");
    assert_eq!(responses[28]["result"]["isError"], false, "{:?}", responses[28]);
    let mut png3d = std::fs::File::open(dir.join("mcp_3d.png")).unwrap();
    let mut magic = [0u8; 8];
    std::io::Read::read_exact(&mut png3d, &mut magic).unwrap();
    assert_eq!(&magic, b"\x89PNG\r\n\x1a\n");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ai_assistant_cli_and_web_chat_with_mock_server() {
    let dir = temp_dir("ai");
    let project = dir.join("p");
    let project_s = project.to_string_lossy().to_string();
    let (code, _, err) = run(None, &["new", &project_s, "--name", "ai_proj"]);
    assert_eq!(code, 0, "{err}");

    // Unconfigured project: status works, ask fails cleanly with JSON.
    let (code, status, _) = run(Some(&project), &["ai", "status"]);
    assert_eq!(code, 0);
    assert_eq!(status["configured"], false);
    let (code, ask_fail, _) = run(Some(&project), &["ai", "ask", "hello"]);
    assert_eq!(code, 2, "{ask_fail}");
    assert_eq!(ask_fail["ok"], false);
    assert!(ask_fail["error"].as_str().unwrap().contains("not configured"));

    // Doctor reports the AI capability and redacted config.
    let (code, doctor, _) = run(Some(&project), &["doctor"]);
    assert_eq!(code, 0);
    assert_eq!(doctor["capabilities"]["ai_assistant"], true);
    assert_eq!(doctor["ai"]["configured"], false);
    // Routing engine identity: sEDA-Routing binary/capability/env names (legacy spcb keys gone).
    assert!(doctor.get("routing_bin").is_some(), "doctor exposes routing_bin");
    assert_eq!(doctor["capabilities"]["routing"].as_bool(), Some(doctor["routing_bin"].is_string()));
    assert!(doctor.get("spcb").is_none());
    assert!(doctor["env"].get("SEDA_ROUTING_BIN").is_some());
    assert!(doctor["env"].get("SPCB_BIN").is_none());

    let mock = MockAi::start();
    let base = format!("http://127.0.0.1:{}/v1", mock.port);
    let (code, setup, err) = run(
        Some(&project),
        &[
            "ai",
            "setup",
            "--base-url",
            &base,
            "--model",
            "mock-model",
            "--api-key",
            "test-secret-key-123",
            "--temperature",
            "0.1",
            "--timeout-secs",
            "20",
            "--system-prompt",
            "Answer in English test mode.",
        ],
    );
    assert_eq!(code, 0, "{err} {setup}");
    assert_eq!(setup["configured"], true);
    assert_eq!(setup["base_url"], base);
    assert_eq!(setup["model"], "mock-model");
    assert_eq!(setup["has_api_key"], true);
    assert_eq!(setup["has_system_prompt"], true);
    assert!(!setup.to_string().contains("test-secret-key-123"));

    let (code, status, _) = run(Some(&project), &["ai", "status"]);
    assert_eq!(code, 0);
    assert_eq!(status["configured"], true);
    assert_eq!(status["endpoint"], format!("{base}/chat/completions"));
    assert_eq!(status["temperature"], 0.1);
    assert!(!status.to_string().contains("test-secret-key-123"));

    // Local compiled prompt (no network).
    let (code, prompt_v, _) = run(Some(&project), &["ai", "prompt"]);
    assert_eq!(code, 0);
    let prompt = prompt_v["raw"].as_str().unwrap();
    assert!(prompt.contains("ai_proj"), "{prompt}");
    assert!(prompt.contains("ERC:"), "{prompt}");
    assert!(prompt.contains("Native PCB DRC:"), "{prompt}");

    // One-shot ask and --text mode.
    let (code, ask, err) = run(Some(&project), &["ai", "ask", "What is the ERC status?"]);
    assert_eq!(code, 0, "{err} {ask}");
    assert_eq!(ask["ok"], true);
    assert_eq!(ask["reply"], "MOCK REPLY: What is the ERC status?");
    assert_eq!(ask["model"], "mock-model");
    assert_eq!(ask["usage"]["total_tokens"], 15);
    let (code, text_out, err) = run(Some(&project), &["ai", "ask", "--text", "plain reply please"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        text_out["raw"].as_str().unwrap().trim(),
        "MOCK REPLY: plain reply please"
    );

    // Interactive terminal chat.
    let (code, chat_out, chat_err) = run_with_stdin(
        Some(&project),
        &["ai", "chat"],
        "/status\nhello chat\n/clear\n/exit\n",
    );
    assert_eq!(code, 0, "{chat_err}");
    assert!(chat_out.contains("MOCK REPLY: hello chat"), "{chat_out}");
    assert!(chat_out.contains("(history cleared)"), "{chat_out}");

    // Model discovery via CLI (GET <base>/models with Bearer auth).
    let (code, models, err) = run(Some(&project), &["ai", "models"]);
    assert_eq!(code, 0, "{err} {models}");
    assert_eq!(models["ok"], true);
    assert_eq!(models["url"], format!("{base}/models"));
    let ids: Vec<&str> = models["models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(ids, vec!["llama-test", "mock-model", "mock-model-2"]);

    let reqs = mock.take_requests();
    assert_eq!(reqs.len(), 4, "requests: {reqs:?}");
    assert_eq!(reqs[3]["request_line"], "GET /v1/models HTTP/1.1");
    assert_eq!(reqs[3]["authorization"], "Bearer test-secret-key-123");
    assert_eq!(reqs[0]["request_line"], "POST /v1/chat/completions HTTP/1.1");
    assert_eq!(reqs[0]["authorization"], "Bearer test-secret-key-123");
    assert_eq!(reqs[0]["body"]["model"], "mock-model");
    assert_eq!(reqs[0]["body"]["temperature"], 0.1);
    let sys0 = reqs[0]["body"]["messages"][0]["content"].as_str().unwrap();
    assert!(sys0.contains("ai_proj"), "{sys0}");
    assert!(sys0.contains("Answer in English test mode."));
    assert!(sys0.contains("ERC:"));
    assert!(sys0.contains("Native PCB DRC:"));
    assert_eq!(reqs[0]["body"]["messages"][1]["role"], "user");
    assert_eq!(reqs[0]["body"]["messages"][1]["content"], "What is the ERC status?");
    assert_eq!(reqs[2]["body"]["messages"].as_array().unwrap().len(), 2);

    // Web server: UI markup + AI config/chat endpoints.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let mut serve_cmd = Command::new(BIN);
    strip_ai_env(&mut serve_cmd);
    let mut child = serve_cmd
        .args([
            "--project",
            &project_s,
            "serve",
            "--host",
            "127.0.0.1",
            "--port",
            &port.to_string(),
            "--no-open",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn seda serve");
    let mut ready = false;
    for _ in 0..60 {
        std::thread::sleep(Duration::from_millis(100));
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            ready = true;
            break;
        }
    }
    assert!(ready, "serve did not start on port {port}");

    let (st, html) = http_request(port, "GET", "/", None);
    assert_eq!(st, 200);
    for marker in [
        "AI Assistant",
        "ai-panel",
        "sendAiMessage",
        "loadAiModels",
        "ai-stop",
        "stopAi",
        "localStorage",
        "stream: true",
    ] {
        assert!(html.contains(marker), "editor HTML missing {marker}");
    }

    let (st, cfg_body) = http_request(port, "GET", "/api/ai/config", None);
    assert_eq!(st, 200);
    let cfg: Value = serde_json::from_str(&cfg_body).unwrap();
    assert_eq!(cfg["configured"], true);
    assert_eq!(cfg["model"], "mock-model");
    assert_eq!(cfg["has_api_key"], true);
    assert!(!cfg_body.contains("test-secret-key-123"));

    // Update model via web API without touching the stored key.
    let (st, cfg2_body) = http_request(port, "POST", "/api/ai/config", Some(r#"{"model":"mock-model-2"}"#));
    assert_eq!(st, 200);
    let cfg2: Value = serde_json::from_str(&cfg2_body).unwrap();
    assert_eq!(cfg2["configured"], true);
    assert_eq!(cfg2["model"], "mock-model-2");
    assert_eq!(cfg2["has_api_key"], true);

    // Model discovery through the web API.
    let (st, models_body) = http_request(port, "GET", "/api/ai/models", None);
    assert_eq!(st, 200);
    let models_v: Value = serde_json::from_str(&models_body).unwrap();
    assert_eq!(models_v["ok"], true, "{models_body}");
    assert_eq!(models_v["models"].as_array().unwrap().len(), 3);

    // Multi-turn non-streaming chat through the web API.
    let chat_req = json!({"messages": [
        {"role": "user", "content": "Hello web"},
        {"role": "assistant", "content": "Hi"},
        {"role": "user", "content": "Second question"}
    ]})
    .to_string();
    let (st, chat_body) = http_request(port, "POST", "/api/ai/chat", Some(&chat_req));
    assert_eq!(st, 200);
    let chat: Value = serde_json::from_str(&chat_body).unwrap();
    assert_eq!(chat["ok"], true, "{chat_body}");
    assert_eq!(chat["reply"], "MOCK REPLY: Second question");

    // Streaming chat through the web API (chunked SSE passthrough).
    let stream_req = json!({"messages": [{"role": "user", "content": "Stream please"}], "stream": true}).to_string();
    let (st, stream_body) = http_request(port, "POST", "/api/ai/chat", Some(&stream_req));
    assert_eq!(st, 200);
    let mut deltas = String::new();
    let mut done_event: Option<Value> = None;
    let mut event_count = 0usize;
    for block in stream_body.split("\n\n") {
        let block = block.trim();
        if block.is_empty() {
            continue;
        }
        let data = block
            .strip_prefix("data:")
            .unwrap_or_else(|| panic!("SSE block without data prefix: {block:?} in {stream_body:?}"))
            .trim();
        let ev: Value = serde_json::from_str(data).unwrap_or_else(|e| panic!("bad SSE JSON {data:?}: {e}"));
        event_count += 1;
        assert!(ev.get("error").is_none(), "unexpected stream error: {ev}");
        if let Some(d) = ev.get("delta").and_then(|v| v.as_str()) {
            deltas.push_str(d);
        }
        if ev.get("done").and_then(|v| v.as_bool()).unwrap_or(false) {
            done_event = Some(ev);
        }
    }
    assert_eq!(deltas, "MOCK STREAM: Stream please");
    assert!(event_count >= 3, "expected delta/delta/done events, got {event_count}: {stream_body:?}");
    let done = done_event.expect("stream done event");
    assert_eq!(done["reply"], "MOCK STREAM: Stream please");
    assert_eq!(done["model"], "mock-model-2");
    assert_eq!(done["usage"]["total_tokens"], 7);

    // Invalid settings are rejected without breaking the server.
    let (st, bad_body) = http_request(port, "POST", "/api/ai/config", Some(r#"{"base_url":"ftp://bad"}"#));
    assert_eq!(st, 200);
    let bad: Value = serde_json::from_str(&bad_body).unwrap();
    assert_eq!(bad["ok"], false);

    // Existing endpoints still respond while AI chat works.
    let (st, health_body) = http_request(port, "GET", "/api/health", None);
    assert_eq!(st, 200);
    assert!(health_body.contains("\"ok\":true"));

    let _ = child.kill();
    let _ = child.wait();
    let reqs = mock.take_requests();
    assert_eq!(reqs.len(), 7, "requests: {reqs:?}");
    assert_eq!(reqs[4]["request_line"], "GET /v1/models HTTP/1.1");
    assert_eq!(reqs[5]["body"]["model"], "mock-model-2");
    assert_eq!(reqs[5]["body"]["stream"], false);
    assert_eq!(reqs[5]["body"]["messages"].as_array().unwrap().len(), 4);
    assert_eq!(reqs[5]["body"]["messages"][3]["content"], "Second question");
    assert_eq!(reqs[6]["request_line"], "POST /v1/chat/completions HTTP/1.1");
    assert_eq!(reqs[6]["body"]["model"], "mock-model-2");
    assert_eq!(reqs[6]["body"]["stream"], true);
    assert_eq!(reqs[6]["body"]["messages"][1]["content"], "Stream please");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn serve_http_health_state_and_save_command() {
    let dir = temp_dir("serve");
    let project = dir.join("p");
    let project_s = project.to_string_lossy().to_string();
    let (code, _, err) = run(None, &["new", &project_s, "--name", "web"]);
    assert_eq!(code, 0, "{err}");
    // Pick a free port.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let mut serve_cmd = Command::new(BIN);
    strip_ai_env(&mut serve_cmd);
    let mut child = serve_cmd
        .args(["--project", &project_s, "serve", "--host", "127.0.0.1", "--port", &port.to_string(), "--no-open"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn seda serve");
    let port_s = port.to_string();
    let mut body = String::new();
    let mut ok = false;
    for _ in 0..50 {
        std::thread::sleep(Duration::from_millis(100));
        if let Ok(mut stream) = TcpStream::connect(("127.0.0.1", port)) {
            let req = format!("GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port_s}\r\nConnection: close\r\n\r\n");
            if stream.write_all(req.as_bytes()).is_ok() {
                let mut resp = String::new();
                if stream.read_to_string(&mut resp).is_ok() {
                    body = resp;
                    ok = true;
                    break;
                }
            }
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    if !ok {
        let _ = std::fs::remove_dir_all(&dir);
        panic!("serve did not answer on port {port}");
    }
    assert!(body.contains("200 OK"), "{body}");
    assert!(body.contains("sEDA"), "{body}");
    assert!(body.contains("\"ok\":true"), "{body}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn board_set_remove_footprint_and_update_fields_cli() {
    let dir = temp_dir("boardset");
    let project = dir.join("p");
    let project_s = project.to_string_lossy().to_string();
    let (code, _, err) = run(None, &["new", &project_s, "--name", "bset", "--width", "60", "--height", "40"]);
    assert_eq!(code, 0, "{err}");
    let (code, _, err) = run(Some(&project), &["sch", "add-part", "--part", "R_0603", "--ref", "R1", "--value", "1k"]);
    assert_eq!(code, 0, "{err}");
    let (code, _, err) = run(Some(&project), &["board", "sync"]);
    assert_eq!(code, 0, "{err}");
    // board set updates board + schematic value and MPN.
    let (code, v, err) = run(Some(&project), &["board", "set", "R1", "--value", "4.7k", "--mpn", "TEST-MPN-1"]);
    assert_eq!(code, 0, "{err} {v}");
    assert_eq!(v["ok"], true);
    let (code, bd, _) = run(Some(&project), &["board", "describe"]);
    assert_eq!(code, 0);
    let fp = bd["footprints"].as_array().unwrap().iter().find(|f| f["reference"] == "R1").unwrap();
    assert_eq!(fp["value"], "4.7k");
    assert_eq!(fp["mpn"], "TEST-MPN-1");
    let (code, sd, _) = run(Some(&project), &["sch", "describe"]);
    assert_eq!(code, 0);
    let sym = sd["symbols"].as_array().unwrap().iter().find(|s| s["reference"] == "R1").unwrap();
    assert_eq!(sym["value"], "4.7k");
    // board set without options is a usage error.
    let (code, _fail, _) = run(Some(&project), &["board", "set", "R1"]);
    assert_ne!(code, 0);
    // board stats reports metrics and a DRC summary.
    let (code, stats, err) = run(Some(&project), &["board", "stats"]);
    assert_eq!(code, 0, "{err} {stats}");
    assert_eq!(stats["ok"], true);
    assert_eq!(stats["stats"]["components"]["footprints"], 1);
    assert_eq!(stats["stats"]["board"]["outline_area_mm2"], 2400.0);
    assert_eq!(stats["stats"]["copper"]["tracks"], 0);
    assert_eq!(stats["stats"]["drc"]["ok"], true, "{stats}");
    // board rules: show defaults, update rules, reject negative values.
    let (code, rules, err) = run(Some(&project), &["board", "rules"]);
    assert_eq!(code, 0, "{err} {rules}");
    assert_eq!(rules["design_rules"]["hole_to_board_edge"], 0.3);
    assert_eq!(rules["design_rules"]["min_annular_ring"], 0.13);
    let (code, rules2, err) = run(
        Some(&project),
        &["board", "rules", "--hole-to-board-edge", "0.5", "--min-annular-ring", "0.2"],
    );
    assert_eq!(code, 0, "{err} {rules2}");
    assert_eq!(rules2["design_rules"]["hole_to_board_edge"], 0.5);
    assert_eq!(rules2["design_rules"]["min_annular_ring"], 0.2);
    let (code, rules3, _) = run(Some(&project), &["board", "rules"]);
    assert_eq!(code, 0);
    assert_eq!(rules3["design_rules"]["hole_to_board_edge"], 0.5);
    let (code, _bad, _) = run(Some(&project), &["board", "rules", "--min-clearance", "-1"]);
    assert_ne!(code, 0);
    // board netclass: list defaults, set with exclusive net assignment, remove default rejected.
    let (code, nc, err) = run(Some(&project), &["board", "netclass", "list"]);
    assert_eq!(code, 0, "{err} {nc}");
    assert_eq!(nc["netclasses"].as_array().unwrap().len(), 1);
    assert_eq!(nc["netclasses"][0]["name"], "Default");
    let (code, nc2, err) = run(
        Some(&project),
        &[
            "board", "netclass", "set", "POWER", "--width", "0.5", "--clearance", "0.3",
            "--via-diameter", "1.0", "--via-drill", "0.5", "--nets", "VCC, GND",
        ],
    );
    assert_eq!(code, 0, "{err} {nc2}");
    assert_eq!(nc2["netclass"]["name"], "POWER");
    assert_eq!(nc2["netclass"]["width"], 0.5);
    assert_eq!(nc2["netclass"]["nets"], json!(["VCC", "GND"]));
    let (code, _bad, _) = run(Some(&project), &["board", "netclass", "remove", "Default"]);
    assert_ne!(code, 0, "Default netclass must not be removable");
    let (code, rem, err) = run(Some(&project), &["board", "netclass", "remove", "POWER"]);
    assert_eq!(code, 0, "{err} {rem}");
    assert_eq!(rem["removed"], "POWER");
    // Add a board-only mounting hole, lock it, removal fails, unlock then remove works.
    let (code, hole, err) = run(
        Some(&project),
        &["board", "add-footprint", "--part", "MountingHole_3.2mm", "--ref", "H1", "--x", "50", "--y", "30", "--lock"],
    );
    assert_eq!(code, 0, "{err} {hole}");
    let (code, fail, _) = run(Some(&project), &["board", "remove-footprint", "H1"]);
    assert_ne!(code, 0, "locked remove should fail: {fail}");
    let (code, _, err) = run(Some(&project), &["board", "move", "H1", "--unlock"]);
    assert_eq!(code, 0, "{err}");
    let (code, rem, err) = run(Some(&project), &["board", "remove-footprint", "H1"]);
    assert_eq!(code, 0, "{err} {rem}");
    assert_eq!(rem["removed"], "H1");
    let (code, bd, _) = run(Some(&project), &["board", "describe"]);
    assert_eq!(code, 0);
    assert!(bd["footprints"].as_array().unwrap().iter().all(|f| f["reference"] != "H1"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn serve_http_editing_commands_and_library_search() {
    let dir = temp_dir("serve-edit");
    let project = dir.join("p");
    let project_s = project.to_string_lossy().to_string();
    let (code, _, err) = run(None, &["new", &project_s, "--name", "edit"]);
    assert_eq!(code, 0, "{err}");
    let (code, _, err) = run(Some(&project), &["sch", "add-part", "--part", "R_0603", "--ref", "R1", "--value", "1k", "--x", "30", "--y", "30"]);
    assert_eq!(code, 0, "{err}");
    let (code, _, err) = run(Some(&project), &["board", "sync"]);
    assert_eq!(code, 0, "{err}");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let mut serve_cmd = Command::new(BIN);
    strip_ai_env(&mut serve_cmd);
    let mut child = serve_cmd
        .args([
            "--project",
            &project_s,
            "serve",
            "--host",
            "127.0.0.1",
            "--port",
            &port.to_string(),
            "--no-open",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn seda serve");
    let mut ready = false;
    for _ in 0..60 {
        std::thread::sleep(Duration::from_millis(100));
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            ready = true;
            break;
        }
    }
    assert!(ready, "serve did not start on port {port}");
    let post = |payload: Value| -> Value {
        let (st, body) = http_request(port, "POST", "/api/command", Some(&payload.to_string()));
        assert_eq!(st, 200, "command {payload}: {body}");
        serde_json::from_str(&body).unwrap()
    };
    // Editor HTML contains the inspector / layers / add-footprint controls and commands.
    let (st, html) = http_request(port, "GET", "/", None);
    assert_eq!(st, 200);
    for marker in [
        "fp-props",
        "sym-props",
        "applyFootprintProps",
        "applySymbolProps",
        "renderInspector",
        "layer-toggles",
        "searchAddParts",
        "addBoardFootprint",
        "update_footprint",
        "update_symbol",
        "remove_footprint",
        "rules-box",
        "applyRules",
        "addWaiver",
        "removeWaiver",
        "update_rules",
        "waiver_add",
        "waiver_remove",
        "rule-hole-to-board-edge",
        "rule-solder-mask-web",
        "rule-via-smd-clearance",
        "rule-min-text-height",
        "rule-min-text-thickness",
        "via_smd_clearance_mm",
        "waiver-check-list",
        "check-view",
        "renderDrcCheckView",
        "renderErcCheckView",
        "waiveDrcItem",
        "focusDrcItem",
        "drcItemTarget",
        "waive-btn",
        "ai-proposal",
        "applyAiProposal",
        "dismissAiProposal",
        "apply_actions",
        "btn-undo",
        "btn-redo",
        "historyAction",
        "addpart-select",
        "searchSymbolParts",
        "addSchematicPart",
        "add_part",
        // Professional studio UI shell (build 27): top bar, tool rail, docked panes,
        // command palette, status bar, markdown chat, hover tooltips and modal dialogs.
        "topbar",
        "rail-pcb",
        "rail-sch",
        "dock-tabs",
        "pane-layers",
        "pane-library",
        "pane-rules",
        "pane-problems",
        "palette-input",
        "statusbar",
        "showDock",
        "openPalette",
        "renderPalette",
        "runPaletteIndex",
        "openShortcuts",
        "renderMarkdownInto",
        "renderNetclasses",
        "saveNetclass",
        "removeNetclass",
        "resetNetclassForm",
        "zoomBy",
        "cycleGrid",
        "updateHover",
        "drawOverlayCursors",
        "drawCanvasNote",
        "openModal",
        "uiConfirm",
        "uiPrompt",
        "initResizer",
        "queuePartSearch",
        "updateLayerActiveUI",
        "dim-others",
        "grid-select",
        "snap-toggle",
        "fp-pads",
        "project-summary",
        // Build 32: joint placement/routing + real-time move & incremental reroute.
        "btn-live-route",
        "toggleLiveRoute",
        "syncLiveRouteButton",
        "moveFootprintTo",
        "move_and_reroute",
        "Incremental route",
        // Build 36: schematic delete, zone keepout, multi-select group move, DRC canvas markers.
        "schtool-delete",
        "zone-keepout",
        "hitWire",
        "hitLabel",
        "move_footprints",
        "remove_zone",
        "drcRefs",
        "mentionRef",
        // Build 37: live drag routing preview.
        "preview_move_reroute",
        "requestDragPreview",
        "dragRouteTimer",
        "dragPv",
        // Build 39: marquee box select + multi-footprint preview/reroute.
        "tool-box",
        "applyMoves",
        "kind: 'box'",
        "preview_move_reroute', moves",
        // Build 41: persisted AI proposals with per-action checkboxes and partial apply.
        "aiProposalsKey",
        "loadStoredProposals",
        "saveAiProposals",
        "setAiProposals",
        "actionLabel",
        "updateApplySelectionLabel",
        "ai-action-cb",
        "Apply selected (",
        "ai-proposal-btns",
        "JSON details (diff preview)",
        // Build 43: group rotation + polygon zone drawing.
        "rotateSelection",
        "finishZonePolygon",
        "zone-poly",
        "pendingZone",
        "Rotate -90",
        "Polygon zone",
    ] {
        assert!(html.contains(marker), "editor HTML missing {marker}");
    }
    // Library search endpoint (board parts with footprints).
    let (st, lib_body) = http_request(port, "GET", "/api/library?board=1&query=mounting&limit=10", None);
    assert_eq!(st, 200);
    let lib: Value = serde_json::from_str(&lib_body).unwrap();
    assert_eq!(lib["ok"], true, "{lib_body}");
    assert!(
        lib["parts"].as_array().unwrap().iter().any(|p| p["id"] == "MountingHole_3.2mm"),
        "{lib_body}"
    );
    // Add board-only footprint.
    let res = post(json!({"cmd": "add_footprint", "part": "MountingHole_3.2mm", "reference": "H1", "x": 50, "y": 30}));
    assert_eq!(res["ok"], true, "{res}");
    assert_eq!(res["board_only"], true);
    assert!(res["saved"].as_str().is_some());
    // Update footprint fields + transform in one command.
    let res = post(json!({
        "cmd": "update_footprint", "reference": "R1", "value": "2.2k", "mpn": "MPN-XYZ",
        "x": 12.5, "y": 14.5, "rotation": 90, "side": "bottom", "locked": true
    }));
    assert_eq!(res["ok"], true, "{res}");
    let (st, state_body) = http_request(port, "GET", "/api/state", None);
    assert_eq!(st, 200);
    let state: Value = serde_json::from_str(&state_body).unwrap();
    let fp = state["board"]["footprints"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["reference"] == "R1")
        .unwrap()
        .clone();
    assert_eq!(fp["value"], "2.2k");
    assert_eq!(fp["mpn"], "MPN-XYZ");
    assert_eq!(fp["x"], 12.5);
    assert_eq!(fp["y"], 14.5);
    assert_eq!(fp["rotation"], 90.0);
    assert_eq!(fp["side"], "bottom");
    assert_eq!(fp["locked"], true);
    let sym = state["schematic"]["symbols"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["reference"] == "R1")
        .unwrap()
        .clone();
    assert_eq!(sym["value"], "2.2k");
    // Update symbol: value mirrors to the board footprint, DNP/rotation/lock applied.
    let res = post(json!({
        "cmd": "update_symbol", "reference": "R1", "value": "3.3k",
        "x": 40, "y": 45, "rotation": 90, "dnp": true, "locked": false
    }));
    assert_eq!(res["ok"], true, "{res}");
    let (_, state_body) = http_request(port, "GET", "/api/state", None);
    let state: Value = serde_json::from_str(&state_body).unwrap();
    let sym = state["schematic"]["symbols"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["reference"] == "R1")
        .unwrap()
        .clone();
    assert_eq!(sym["value"], "3.3k");
    assert_eq!(sym["x"], 40.0);
    assert_eq!(sym["y"], 45.0);
    assert_eq!(sym["rotation"], 90.0);
    assert_eq!(sym["dnp"], true);
    assert_eq!(sym["locked"], false);
    let fp = state["board"]["footprints"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["reference"] == "R1")
        .unwrap()
        .clone();
    assert_eq!(fp["value"], "3.3k");
    // Locked footprint cannot be removed.
    let res = post(json!({"cmd": "update_footprint", "reference": "R1", "locked": true}));
    assert_eq!(res["ok"], true, "{res}");
    let res = post(json!({"cmd": "remove_footprint", "reference": "R1"}));
    assert_eq!(res["ok"], false, "{res}");
    assert!(res["error"].as_str().unwrap().contains("locked"), "{res}");
    // Unlock and remove; board-only footprint removal works too.
    let res = post(json!({"cmd": "update_footprint", "reference": "R1", "locked": false}));
    assert_eq!(res["ok"], true, "{res}");
    let res = post(json!({"cmd": "remove_footprint", "reference": "R1"}));
    assert_eq!(res["ok"], true, "{res}");
    assert_eq!(res["removed"], "R1");
    let res = post(json!({"cmd": "remove_footprint", "reference": "H1"}));
    assert_eq!(res["ok"], true, "{res}");
    let (_, state_body) = http_request(port, "GET", "/api/state", None);
    let state: Value = serde_json::from_str(&state_body).unwrap();
    assert!(state["board"]["footprints"].as_array().unwrap().is_empty());
    assert_eq!(state["schematic"]["symbols"].as_array().unwrap().len(), 1);
    // Unknown command is reported cleanly.
    let res = post(json!({"cmd": "no_such_cmd"}));
    assert_eq!(res["ok"], false);
    // URL-encoded query search.
    let (st, lib_body) = http_request(port, "GET", "/api/library?board=1&query=tactile%20switch&limit=5", None);
    assert_eq!(st, 200);
    let lib: Value = serde_json::from_str(&lib_body).unwrap();
    assert_eq!(lib["ok"], true, "{lib_body}");
    // Design rules + waivers via the HTTP API (backing the sidebar editor).
    let (_, state_body) = http_request(port, "GET", "/api/state", None);
    let state: Value = serde_json::from_str(&state_body).unwrap();
    assert_eq!(state["board"]["design_rules"]["hole_to_board_edge"], 0.3);
    assert_eq!(state["drc_waivers"].as_array().unwrap().len(), 0);
    let res = post(json!({"cmd": "update_rules", "hole_to_board_edge": 0.45, "min_annular_ring": 0.18}));
    assert_eq!(res["ok"], true, "{res}");
    assert_eq!(res["design_rules"]["hole_to_board_edge"], 0.45);
    assert_eq!(res["design_rules"]["min_annular_ring"], 0.18);
    let (_, state_body) = http_request(port, "GET", "/api/state", None);
    let state: Value = serde_json::from_str(&state_body).unwrap();
    assert_eq!(state["board"]["design_rules"]["hole_to_board_edge"], 0.45);
    let res = post(json!({"cmd": "update_rules", "min_clearance": -1}));
    assert_eq!(res["ok"], false, "{res}");
    // Netclass editing via the HTTP API (backing the sidebar netclass panel).
    let res = post(json!({"cmd": "set_netclass", "name": "POWER", "width": 0.6, "clearance": 0.3, "nets": "VCC, GND"}));
    assert_eq!(res["ok"], true, "{res}");
    assert_eq!(res["netclass"]["name"], "POWER");
    let (_, state_body) = http_request(port, "GET", "/api/state", None);
    let state: Value = serde_json::from_str(&state_body).unwrap();
    let power = state["board"]["netclasses"].as_array().unwrap().iter().find(|c| c["name"] == "POWER").unwrap();
    assert_eq!(power["width"], 0.6);
    assert_eq!(power["nets"], json!(["VCC", "GND"]));
    let res = post(json!({"cmd": "remove_netclass", "name": "Default"}));
    assert_eq!(res["ok"], false, "{res}");
    let res = post(json!({"cmd": "remove_netclass", "name": "POWER"}));
    assert_eq!(res["ok"], true, "{res}");
    assert_eq!(res["removed"], "POWER");
    let res = post(json!({"cmd": "waiver_add", "check": "dangling_tracks", "contains": "track", "reason": "web test"}));
    assert_eq!(res["ok"], true, "{res}");
    let waiver_id = res["id"].as_str().unwrap().to_string();
    assert!(waiver_id.starts_with("w-"), "{waiver_id}");
    assert_eq!(res["waivers"].as_array().unwrap().len(), 1);
    let (_, state_body) = http_request(port, "GET", "/api/state", None);
    let state: Value = serde_json::from_str(&state_body).unwrap();
    assert_eq!(state["drc_waivers"][0]["id"], waiver_id.as_str());
    assert_eq!(state["drc_waivers"][0]["reason"], "web test");
    let res = post(json!({"cmd": "waiver_add", "check": "dangling_tracks", "contains": " "}));
    assert_eq!(res["ok"], false);
    let res = post(json!({"cmd": "waiver_remove", "id": waiver_id}));
    assert_eq!(res["ok"], true, "{res}");
    assert_eq!(res["removed"], waiver_id.as_str());
    let res = post(json!({"cmd": "waiver_remove", "id": waiver_id}));
    assert_eq!(res["ok"], false);
    let (_, state_body) = http_request(port, "GET", "/api/state", None);
    let state: Value = serde_json::from_str(&state_body).unwrap();
    assert_eq!(state["drc_waivers"].as_array().unwrap().len(), 0);
    // Undo restores the removed waiver; redo removes it again; state reports history counts.
    assert!(state["history"]["undo"].as_u64().unwrap() > 0 || state["history"]["redo"].as_u64().unwrap() > 0);
    let res = post(json!({"cmd": "undo"}));
    assert_eq!(res["ok"], true, "{res}");
    assert_eq!(res["action"], "undo");
    let (_, state_body) = http_request(port, "GET", "/api/state", None);
    let state: Value = serde_json::from_str(&state_body).unwrap();
    assert_eq!(state["drc_waivers"].as_array().unwrap().len(), 1);
    assert_eq!(state["drc_waivers"][0]["id"], waiver_id.as_str());
    assert!(state["history"]["redo"].as_u64().unwrap() >= 1);
    let res = post(json!({"cmd": "redo"}));
    assert_eq!(res["ok"], true, "{res}");
    assert_eq!(res["action"], "redo");
    let (_, state_body) = http_request(port, "GET", "/api/state", None);
    let state: Value = serde_json::from_str(&state_body).unwrap();
    assert_eq!(state["drc_waivers"].as_array().unwrap().len(), 0);
    // Add a schematic component via the HTTP command used by the Add Component panel.
    let (st, lib_body) = http_request(port, "GET", "/api/library?limit=20&query=R_0603", None);
    assert_eq!(st, 200);
    let lib: Value = serde_json::from_str(&lib_body).unwrap();
    assert_eq!(lib["ok"], true, "{lib_body}");
    assert!(lib["parts"].as_array().unwrap().iter().any(|p| p["id"] == "R_0603"), "{lib_body}");
    let res = post(json!({"cmd": "add_part", "part": "R_0603", "reference": "R2", "value": "4.7k", "x": 30, "y": 30}));
    assert_eq!(res["ok"], true, "{res}");
    assert!(res["saved"].as_str().is_some());
    let (_, state_body) = http_request(port, "GET", "/api/state", None);
    let state: Value = serde_json::from_str(&state_body).unwrap();
    let r2 = state["schematic"]["symbols"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["reference"] == "R2")
        .expect("R2 should be added to the schematic");
    assert_eq!(r2["value"], "4.7k");
    assert_eq!(r2["part_id"], "R_0603");
    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ai_tool_calling_cli_web_and_no_tools_fallback() {
    let dir = temp_dir("ai-tools");
    let project = dir.join("p");
    let project_s = project.to_string_lossy().to_string();
    let (code, _, err) = run(None, &["new", &project_s, "--name", "aitools"]);
    assert_eq!(code, 0, "{err}");
    let (code, _, err) = run(Some(&project), &["sch", "add-part", "--part", "R_0603", "--ref", "R1", "--value", "10k"]);
    assert_eq!(code, 0, "{err}");
    let (code, _, err) = run(Some(&project), &["sch", "add-nc", "--at", "R1.1"]);
    assert_eq!(code, 0, "{err}");
    let (code, _, err) = run(Some(&project), &["sch", "add-nc", "--at", "R1.2"]);
    assert_eq!(code, 0, "{err}");
    let (code, erc, _) = run(Some(&project), &["erc"]);
    assert_eq!(code, 0, "{erc}");
    assert_eq!(erc["ok"], true);
    assert_eq!(erc["errors"], 0);

    let mock = MockAi::start();
    let base = format!("http://127.0.0.1:{}/v1", mock.port);
    let (code, setup, err) = run(
        Some(&project),
        &["ai", "setup", "--base-url", &base, "--model", "mock-model", "--api-key", "tool-secret"],
    );
    assert_eq!(code, 0, "{err} {setup}");

    // CLI one-shot: tool call round-trip (non-streaming).
    let (code, out, err) = run(Some(&project), &["ai", "ask", "--text", "TOOL_TRIGGER check ERC"]);
    assert_eq!(code, 0, "{err} {out}");
    assert_eq!(out["raw"].as_str().unwrap().trim(), "TOOL ANSWER: erc ok=true errors=0");

    // CLI JSON envelope includes tools_used.
    let (code, ask, err) = run(Some(&project), &["ai", "ask", "TOOL_TRIGGER again"]);
    assert_eq!(code, 0, "{err} {ask}");
    assert_eq!(ask["ok"], true);
    assert_eq!(ask["reply"], "TOOL ANSWER: erc ok=true errors=0", "reqs: {:?}", mock.take_requests());
    let used: Vec<&str> = ask["tools_used"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(used, vec!["seda_erc"]);

    let reqs = mock.take_requests();
    assert_eq!(reqs.len(), 4, "requests: {reqs:?}");
    // Round 1: request advertises 8 tools, sends the trigger prompt.
    let tools = reqs[0]["body"]["tools"].as_array().unwrap();
    assert!(tools.iter().any(|t| t["function"]["name"] == "seda_erc"), "{tools:?}");
    assert_eq!(tools.len(), 10);
    assert_eq!(reqs[0]["body"]["tool_choice"], "auto");
    assert_eq!(reqs[0]["body"]["messages"][1]["content"], "TOOL_TRIGGER check ERC");
    // Round 2: assistant tool_calls echoed + tool result message with real ERC output.
    let msgs = reqs[1]["body"]["messages"].as_array().unwrap();
    assert_eq!(msgs.len(), 4, "{msgs:?}");
    assert_eq!(msgs[2]["role"], "assistant");
    assert_eq!(msgs[2]["tool_calls"][0]["id"], "call_erc_1");
    assert_eq!(msgs[2]["tool_calls"][0]["function"]["name"], "seda_erc");
    assert_eq!(msgs[3]["role"], "tool");
    assert_eq!(msgs[3]["tool_call_id"], "call_erc_1");
    let tool_result: Value = serde_json::from_str(msgs[3]["content"].as_str().unwrap()).unwrap();
    assert_eq!(tool_result["ok"], true);
    assert_eq!(tool_result["errors"], 0);
    assert_eq!(reqs[3]["body"]["messages"][3]["role"], "tool");

    // Web streaming tool loop emits tool event + deltas + done with tools_used.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let mut serve_cmd = Command::new(BIN);
    strip_ai_env(&mut serve_cmd);
    let mut child = serve_cmd
        .args(["--project", &project_s, "serve", "--host", "127.0.0.1", "--port", &port.to_string(), "--no-open"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn seda serve");
    let mut ready = false;
    for _ in 0..60 {
        std::thread::sleep(Duration::from_millis(100));
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            ready = true;
            break;
        }
    }
    assert!(ready, "serve did not start on port {port}");
    let stream_req = json!({"messages": [{"role": "user", "content": "TOOL_TRIGGER via web"}], "stream": true}).to_string();
    let (st, stream_body) = http_request(port, "POST", "/api/ai/chat", Some(&stream_req));
    assert_eq!(st, 200);
    let mut tools_seen: Vec<String> = Vec::new();
    let mut deltas = String::new();
    let mut done: Option<Value> = None;
    for block in stream_body.split("\n\n") {
        let block = block.trim();
        if block.is_empty() {
            continue;
        }
        let data = block
            .strip_prefix("data:")
            .unwrap_or_else(|| panic!("bad SSE block: {block:?}"))
            .trim();
        let ev: Value = serde_json::from_str(data).unwrap_or_else(|e| panic!("bad SSE JSON {data:?}: {e}"));
        assert!(ev.get("error").is_none(), "unexpected error event {ev}");
        if let Some(t) = ev.get("tool").and_then(|v| v.as_str()) {
            tools_seen.push(t.to_string());
        }
        if let Some(d) = ev.get("delta").and_then(|v| v.as_str()) {
            deltas.push_str(d);
        }
        if ev.get("done").and_then(|v| v.as_bool()).unwrap_or(false) {
            done = Some(ev);
        }
    }
    assert_eq!(tools_seen, vec!["seda_erc"]);
    assert_eq!(deltas, "TOOL ANSWER: erc ok=true errors=0");
    let done = done.expect("done event");
    assert_eq!(done["reply"], "TOOL ANSWER: erc ok=true errors=0");
    assert_eq!(done["tools_used"][0], "seda_erc");

    // Fallback: model that rejects the tools field -> retried without tools (CLI + web stream).
    let (code, setup2, err) = run(Some(&project), &["ai", "setup", "--model", "no-tools-model"]);
    assert_eq!(code, 0, "{err} {setup2}");
    let (code, out, err) = run(Some(&project), &["ai", "ask", "--text", "fallback please"]);
    assert_eq!(code, 0, "{err} {out}");
    assert_eq!(out["raw"].as_str().unwrap().trim(), "MOCK REPLY: fallback please");
    let fallback_req = json!({"messages": [{"role": "user", "content": "web stream fallback"}], "stream": true}).to_string();
    let (st, fb_body) = http_request(port, "POST", "/api/ai/chat", Some(&fallback_req));
    assert_eq!(st, 200);
    let mut fb_deltas = String::new();
    let mut fb_done: Option<Value> = None;
    for block in fb_body.split("\n\n") {
        let block = block.trim();
        if block.is_empty() {
            continue;
        }
        let data = block.strip_prefix("data:").unwrap_or("").trim();
        let ev: Value = serde_json::from_str(data).unwrap_or(Value::Null);
        if let Some(d) = ev.get("delta").and_then(|v| v.as_str()) {
            fb_deltas.push_str(d);
        }
        if ev.get("done").and_then(|v| v.as_bool()).unwrap_or(false) {
            fb_done = Some(ev);
        }
    }
    assert_eq!(fb_deltas, "MOCK STREAM: web stream fallback");
    assert_eq!(
        fb_done.expect("fallback done")["reply"],
        "MOCK STREAM: web stream fallback"
    );
    let _ = child.kill();
    let _ = child.wait();

    let reqs = mock.take_requests();
    assert_eq!(reqs.len(), 10, "requests: {reqs:?}");
    assert_eq!(reqs[4]["body"]["stream"], true);
    assert!(reqs[4]["body"].get("tools").is_some());
    assert_eq!(reqs[5]["body"]["messages"].as_array().unwrap().last().unwrap()["role"], "tool");
    assert_eq!(reqs[6]["body"]["model"], "no-tools-model");
    assert!(reqs[6]["body"].get("tools").is_some());
    assert!(reqs[7]["body"].get("tools").is_none(), "retry must omit tools");
    assert!(reqs[8]["body"].get("tools").is_some());
    assert_eq!(reqs[8]["body"]["stream"], true);
    assert!(reqs[9]["body"].get("tools").is_none());
    assert_eq!(reqs[9]["body"]["stream"], true);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn drc_waiver_cli_workflow() {
    let dir = temp_dir("waiver");
    let project = dir.join("p");
    let project_s = project.to_string_lossy().to_string();
    let (code, _, err) = run(None, &["new", &project_s, "--name", "waive"]);
    assert_eq!(code, 0, "{err}");
    let (code, _, err) = run(Some(&project), &["sch", "add-part", "--part", "Conn_01x02", "--ref", "J1"]);
    assert_eq!(code, 0, "{err}");
    let (code, _, err) = run(Some(&project), &["board", "sync"]);
    assert_eq!(code, 0, "{err}");
    // A track on a net with no pads has two dangling endpoints.
    let (code, track, err) = run(
        Some(&project),
        &["board", "add-track", "--net", "X", "--layer", "F.Cu", "--width", "0.25", "--points", "20,20;25,20"],
    );
    assert_eq!(code, 0, "{err} {track}");
    let (code, drc, _) = run(Some(&project), &["board", "check"]);
    assert_eq!(code, 2, "dangling track should fail DRC: {drc}");
    let dang = drc["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "dangling_tracks")
        .unwrap();
    assert_eq!(dang["ok"], false);
    let dangling_items = dang["items"].as_array().unwrap().len();
    assert_eq!(dangling_items, 2, "{dang}");
    // Add a waiver covering the dangling track items.
    let (code, add, err) = run(
        Some(&project),
        &[
            "board",
            "waiver",
            "add",
            "--check",
            "dangling_tracks",
            "--contains",
            "track",
            "--reason",
            "temporary test track",
        ],
    );
    assert_eq!(code, 0, "{err} {add}");
    let id = add["id"].as_str().unwrap().to_string();
    assert!(id.starts_with("w-"), "{id}");
    assert_eq!(add["waivers"].as_array().unwrap().len(), 1);
    let (code, list, _) = run(Some(&project), &["board", "waiver", "list"]);
    assert_eq!(code, 0);
    assert_eq!(list["count"], 1);
    assert_eq!(list["waivers"][0]["reason"], "temporary test track");
    // DRC now passes with an audit trail of waived items.
    let (code, drc2, _) = run(Some(&project), &["board", "check"]);
    assert_eq!(code, 0, "waived DRC should pass: {drc2}");
    assert_eq!(drc2["waived_count"], 2);
    assert_eq!(drc2["waived"].as_array().unwrap().len(), 2);
    assert_eq!(drc2["waived"][0]["waiver_id"], id.as_str());
    let dang = drc2["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "dangling_tracks")
        .unwrap();
    assert_eq!(dang["ok"], true);
    assert!(dang["items"].as_array().unwrap().is_empty());
    assert!(dang["detail"].as_str().unwrap().contains("waived"), "{dang}");
    // Invalid waiver add is rejected.
    let (code, _bad, _) = run(
        Some(&project),
        &["board", "waiver", "add", "--check", "dangling_tracks", "--contains", " "],
    );
    assert_ne!(code, 0);
    // Removing the waiver restores the failure; removing again errors.
    let (code, rem, err) = run(Some(&project), &["board", "waiver", "remove", &id]);
    assert_eq!(code, 0, "{err} {rem}");
    assert_eq!(rem["removed"], id.as_str());
    let (code, drc3, _) = run(Some(&project), &["board", "check"]);
    assert_eq!(code, 2, "{drc3}");
    assert_eq!(drc3["waived_count"], 0);
    let (code, _missing, _) = run(Some(&project), &["board", "waiver", "remove", &id]);
    assert_ne!(code, 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ai_edit_proposal_validated_then_applied() {
    let dir = temp_dir("ai-proposal");
    let project = dir.join("p");
    let project_s = project.to_string_lossy().to_string();
    let (code, _, err) = run(None, &["new", &project_s, "--name", "aiprop"]);
    assert_eq!(code, 0, "{err}");
    let (code, _, err) = run(Some(&project), &["sch", "add-part", "--part", "R_0603", "--ref", "R1", "--value", "10k"]);
    assert_eq!(code, 0, "{err}");
    let (code, _, err) = run(Some(&project), &["sch", "add-nc", "--at", "R1.1"]);
    assert_eq!(code, 0, "{err}");
    let (code, _, err) = run(Some(&project), &["sch", "add-nc", "--at", "R1.2"]);
    assert_eq!(code, 0, "{err}");

    let mock = MockAi::start();
    let base = format!("http://127.0.0.1:{}/v1", mock.port);
    let (code, setup, err) = run(
        Some(&project),
        &["ai", "setup", "--base-url", &base, "--model", "mock-model", "--api-key", "prop-secret"],
    );
    assert_eq!(code, 0, "{err} {setup}");

    // 1. Model proposes edits: validated on a copy, NOT applied.
    let (code, ask, err) = run(Some(&project), &["ai", "ask", "PROPOSE_TRIGGER please"]);
    assert_eq!(code, 0, "{err} {ask}");
    assert_eq!(ask["ok"], true);
    let reply = ask["reply"].as_str().unwrap();
    assert!(reply.starts_with("PROPOSAL VALIDATED: p-"), "{reply}");
    let proposals = ask["proposals"].as_array().unwrap();
    assert_eq!(proposals.len(), 1);
    let p = proposals[0].clone();
    assert!(p["id"].as_str().unwrap().starts_with("p-"));
    assert_eq!(p["action_count"], 2);
    assert_eq!(p["actions"].as_array().unwrap().len(), 2);
    assert!(p["summary"].as_str().unwrap().contains("Set R1"));
    assert!(ask["tools_used"].as_array().unwrap().iter().any(|t| t == "seda_propose_edit"));
    // Project on disk must be unchanged.
    let (code, sd, _) = run(Some(&project), &["sch", "describe"]);
    assert_eq!(code, 0);
    let r1 = sd["symbols"].as_array().unwrap().iter().find(|s| s["reference"] == "R1").unwrap();
    assert_eq!(r1["value"], "10k");
    let (code, rules, _) = run(Some(&project), &["board", "rules"]);
    assert_eq!(code, 0);
    assert_eq!(rules["design_rules"]["hole_to_board_edge"], 0.3);

    // Requests: tools advertised incl. seda_propose_edit; tool result says committed:false.
    let reqs = mock.take_requests();
    assert_eq!(reqs.len(), 2, "{reqs:?}");
    assert!(reqs[0]["body"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .any(|t| t["function"]["name"] == "seda_propose_edit"));
    let tool_msg = reqs[1]["body"]["messages"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(tool_msg["role"], "tool");
    let tool_val: Value = serde_json::from_str(tool_msg["content"].as_str().unwrap()).unwrap();
    assert_eq!(tool_val["ok"], true);
    assert_eq!(tool_val["committed"], false);
    assert_eq!(tool_val["proposal_id"], p["id"]);

    // 2. Explicit user/agent application via `apply-actions --file` (proposal object accepted).
    let proposal_file = dir.join("proposal.json");
    std::fs::write(&proposal_file, serde_json::to_string_pretty(&p).unwrap()).unwrap();
    let (code, applied, err) = run(Some(&project), &["apply-actions", "--file", proposal_file.to_str().unwrap()]);
    assert_eq!(code, 0, "{err} {applied}");
    assert_eq!(applied["ok"], true);
    assert_eq!(applied["applied"], 2);
    assert!(applied["saved"].as_str().is_some(), "{applied}");
    let (code, sd, _) = run(Some(&project), &["sch", "describe"]);
    assert_eq!(code, 0);
    let r1 = sd["symbols"].as_array().unwrap().iter().find(|s| s["reference"] == "R1").unwrap();
    assert_eq!(r1["value"], "22k");
    let (code, rules, _) = run(Some(&project), &["board", "rules"]);
    assert_eq!(code, 0);
    assert_eq!(rules["design_rules"]["hole_to_board_edge"], 0.4);

    // 3. Invalid action batch fails without saving any action.
    let bad_file = dir.join("bad_actions.json");
    std::fs::write(
        &bad_file,
        r#"{"actions":[{"type":"update_symbol","reference":"R1","value":"33k"},{"type":"move_footprint","reference":"NOPE","x":1,"y":1}]}"#,
    )
    .unwrap();
    let (code, _bad, _) = run(Some(&project), &["apply-actions", "--file", bad_file.to_str().unwrap()]);
    assert_ne!(code, 0);
    let (code, sd, _) = run(Some(&project), &["sch", "describe"]);
    assert_eq!(code, 0);
    let r1 = sd["symbols"].as_array().unwrap().iter().find(|s| s["reference"] == "R1").unwrap();
    assert_eq!(r1["value"], "22k", "failed batch must not persist partial changes");

    // 4. Web streaming: done event carries the validated proposal (no auto-apply).
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let mut serve_cmd = Command::new(BIN);
    strip_ai_env(&mut serve_cmd);
    let mut child = serve_cmd
        .args(["--project", &project_s, "serve", "--host", "127.0.0.1", "--port", &port.to_string(), "--no-open"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn seda serve");
    let mut ready = false;
    for _ in 0..60 {
        std::thread::sleep(Duration::from_millis(100));
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            ready = true;
            break;
        }
    }
    assert!(ready, "serve did not start on port {port}");
    let body = json!({"messages": [{"role": "user", "content": "PROPOSE_TRIGGER via web"}], "stream": true}).to_string();
    let (st, stream_body) = http_request(port, "POST", "/api/ai/chat", Some(&body));
    assert_eq!(st, 200);
    let mut done: Option<Value> = None;
    let mut tools_seen: Vec<String> = Vec::new();
    let mut deltas = String::new();
    for block in stream_body.split("\n\n") {
        let block = block.trim();
        if block.is_empty() {
            continue;
        }
        let data = block
            .strip_prefix("data:")
            .unwrap_or_else(|| panic!("bad SSE block {block:?}"))
            .trim();
        let ev: Value = serde_json::from_str(data).unwrap_or_else(|e| panic!("bad SSE JSON {data:?}: {e}"));
        assert!(ev.get("error").is_none(), "unexpected SSE error {ev}");
        if let Some(t) = ev.get("tool").and_then(|v| v.as_str()) {
            tools_seen.push(t.to_string());
        }
        if let Some(d) = ev.get("delta").and_then(|v| v.as_str()) {
            deltas.push_str(d);
        }
        if ev.get("done").and_then(|v| v.as_bool()).unwrap_or(false) {
            done = Some(ev);
        }
    }
    assert!(tools_seen.iter().any(|t| t == "seda_propose_edit"), "{tools_seen:?}");
    assert!(deltas.starts_with("PROPOSAL VALIDATED: p-"), "{deltas}");
    let done = done.expect("done event");
    let web_props = done["proposals"].as_array().expect("proposals in done event");
    assert_eq!(web_props.len(), 1);
    assert!(web_props[0]["id"].as_str().unwrap().starts_with("p-"));
    assert_eq!(web_props[0]["actions"].as_array().unwrap().len(), 2);
    let _ = child.kill();
    let _ = child.wait();
    let (code, sd, _) = run(Some(&project), &["sch", "describe"]);
    assert_eq!(code, 0);
    let r1 = sd["symbols"].as_array().unwrap().iter().find(|s| s["reference"] == "R1").unwrap();
    assert_eq!(r1["value"], "22k", "streamed proposal must not auto-apply");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn undo_redo_history_cli() {
    let dir = temp_dir("history");
    let project = dir.join("p");
    let project_s = project.to_string_lossy().to_string();
    let (code, _, err) = run(None, &["new", &project_s, "--name", "hist"]);
    assert_eq!(code, 0, "{err}");
    // Fresh project has no history.
    let (code, _none, _) = run(Some(&project), &["undo"]);
    assert_ne!(code, 0, "undo on a fresh project should fail");
    // Change 1: add R1. Change 2: update hole-to-board-edge rule.
    let (code, _, err) = run(Some(&project), &["sch", "add-part", "--part", "R_0603", "--ref", "R1", "--value", "10k"]);
    assert_eq!(code, 0, "{err}");
    let (code, _, err) = run(Some(&project), &["board", "rules", "--hole-to-board-edge", "0.5"]);
    assert_eq!(code, 0, "{err}");
    // Undo -> rule back to 0.3, R1 still present.
    let (code, u1, err) = run(Some(&project), &["undo"]);
    assert_eq!(code, 0, "{err} {u1}");
    assert_eq!(u1["ok"], true);
    assert_eq!(u1["action"], "undo");
    assert_eq!(u1["history"]["undo"], 1);
    assert_eq!(u1["history"]["redo"], 1);
    assert!(u1["save"]["revision"].as_str().is_some());
    let (code, rules, _) = run(Some(&project), &["board", "rules"]);
    assert_eq!(code, 0);
    assert_eq!(rules["design_rules"]["hole_to_board_edge"], 0.3);
    let (code, sd, _) = run(Some(&project), &["sch", "describe"]);
    assert_eq!(code, 0);
    assert_eq!(sd["symbols"].as_array().unwrap().len(), 1);
    // Undo -> R1 removed (empty project), redo stack grows.
    let (code, u2, err) = run(Some(&project), &["undo"]);
    assert_eq!(code, 0, "{err} {u2}");
    assert_eq!(u2["history"]["undo"], 0);
    assert_eq!(u2["history"]["redo"], 2);
    let (code, sd, _) = run(Some(&project), &["sch", "describe"]);
    assert_eq!(code, 0);
    assert_eq!(sd["symbols"].as_array().unwrap().len(), 0);
    // No more undo.
    let (code, _empty, _) = run(Some(&project), &["undo"]);
    assert_ne!(code, 0);
    // Regenerated artifacts exist after undo.
    assert!(project.join("out").join("netlist.json").is_file());
    assert!(project.join("hist.kicad_sch").is_file());
    // Redo twice -> R1 back, then rule 0.5.
    let (code, r1, err) = run(Some(&project), &["redo"]);
    assert_eq!(code, 0, "{err} {r1}");
    assert_eq!(r1["action"], "redo");
    assert_eq!(r1["history"]["undo"], 1);
    assert_eq!(r1["history"]["redo"], 1);
    let (code, sd, _) = run(Some(&project), &["sch", "describe"]);
    assert_eq!(code, 0);
    assert_eq!(sd["symbols"].as_array().unwrap().len(), 1);
    let (code, r2, err) = run(Some(&project), &["redo"]);
    assert_eq!(code, 0, "{err} {r2}");
    assert_eq!(r2["history"]["redo"], 0);
    let (code, rules, _) = run(Some(&project), &["board", "rules"]);
    assert_eq!(code, 0);
    assert_eq!(rules["design_rules"]["hole_to_board_edge"], 0.5);
    let (code, _none, _) = run(Some(&project), &["redo"]);
    assert_ne!(code, 0, "redo stack empty");
    // A new mutation clears the redo stack.
    let (code, u3, _) = run(Some(&project), &["undo"]);
    assert_eq!(code, 0);
    assert_eq!(u3["history"]["redo"], 1);
    let (code, _, err) = run(Some(&project), &["board", "rules", "--min-clearance", "0.2"]);
    assert_eq!(code, 0, "{err}");
    let (code, _cleared, _) = run(Some(&project), &["redo"]);
    assert_ne!(code, 0, "new mutation must clear redo stack");
    // Optional no-op save does not create a duplicate history entry.
    let (code, _, err) = run(Some(&project), &["save"]);
    assert_eq!(code, 0, "{err}");
    let (code, u4, _) = run(Some(&project), &["undo"]);
    assert_eq!(code, 0);
    // Undoing the no-op save first would be wrong; undo must go straight to the rule change.
    let (code, rules, _) = run(Some(&project), &["board", "rules"]);
    assert_eq!(code, 0);
    assert_eq!(rules["design_rules"]["min_clearance"], 0.15, "no-op save must not add history");
    assert_eq!(u4["action"], "undo");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn project_archive_export_import_roundtrip() {
    let dir = temp_dir("archive");
    let project = dir.join("p");
    let project_s = project.to_string_lossy().to_string();
    let (code, _, err) = run(None, &["new", &project_s, "--name", "arch"]);
    assert_eq!(code, 0, "{err}");
    let (code, _, err) = run(Some(&project), &["sch", "add-part", "--part", "R_0603", "--ref", "R1", "--value", "10k"]);
    assert_eq!(code, 0, "{err}");
    let (code, _, err) = run(Some(&project), &["board", "sync"]);
    assert_eq!(code, 0, "{err}");
    let (code, _, err) = run(Some(&project), &["board", "rules", "--hole-to-board-edge", "0.5"]);
    assert_eq!(code, 0, "{err}");
    // Uploaded local 3D models under libs/3dmodels must travel with the project archive.
    let stl = "solid tri\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid tri\n";
    std::fs::create_dir_all(project.join("libs").join("3dmodels")).unwrap();
    std::fs::write(project.join("libs").join("3dmodels").join("testbox.stl"), stl).unwrap();
    // AI config (secret) and history must never be archived.
    std::fs::write(
        project.join(".seda").join("ai.json"),
        r#"{"base_url":"http://example.invalid/v1","model":"m","api_key":"SECRET-ARCHIVE-KEY"}"#,
    )
    .unwrap();
    assert!(project.join(".seda").join("history").join("undo").is_dir());
    // Default output path: <project>/out/<name>.seda.zip
    let (code, def, err) = run(Some(&project), &["archive", "export"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(def["ok"], true);
    let default_path = std::path::PathBuf::from(def["out"].as_str().unwrap());
    assert!(default_path.is_file(), "{}", default_path.display());
    assert!(default_path.ends_with("out/arch.seda.zip") || default_path.ends_with("out\\arch.seda.zip"));
    // Explicit output path.
    let archive_path = dir.join("proj.seda.zip");
    let (code, exp, err) = run(Some(&project), &["archive", "export", "--out", archive_path.to_str().unwrap()]);
    assert_eq!(code, 0, "{err} {exp}");
    assert_eq!(exp["ok"], true);
    assert_eq!(exp["name"], "arch");
    assert!(exp["files"].as_u64().unwrap() >= 4);
    assert!(exp["bytes"].as_u64().unwrap() > 1000);
    let raw = std::fs::read(&archive_path).unwrap();
    assert!(raw.starts_with(b"PK\x03\x04"));
    let text = String::from_utf8_lossy(&raw);
    assert!(text.contains("archive.json"), "manifest entry missing");
    assert!(text.contains("arch.seda.json"), "native project missing from archive");
    assert!(text.contains("arch.kicad_pcb"), "KiCad mirror missing from archive");
    assert!(text.contains("libs/3dmodels/testbox.stl"), "local 3D model missing from archive");
    assert!(!text.contains(".seda/ai.json"), "AI config must be excluded");
    assert!(!text.contains("SECRET-ARCHIVE-KEY"), "AI key must not be archived");
    assert!(!text.contains(".seda/history"), "history snapshots must be excluded");
    assert!(!text.contains("out/netlist.json"), "out/ artifacts must be excluded");
    // Import into a new directory: files restored, outputs regenerated.
    let dest = dir.join("imported");
    let (code, imp, err) = run(None, &["archive", "import", "--file", archive_path.to_str().unwrap(), "--dir", dest.to_str().unwrap()]);
    assert_eq!(code, 0, "{err} {imp}");
    assert_eq!(imp["ok"], true);
    assert_eq!(imp["name"], "arch");
    assert_eq!(imp["manifest"], true);
    assert!(dest.join("arch.seda.json").is_file());
    assert!(dest.join("arch.kicad_pcb").is_file());
    assert!(dest.join("out").join("netlist.json").is_file());
    assert!(dest.join("out").join("schematic.pdf").is_file());
    assert_eq!(std::fs::read_to_string(dest.join("libs").join("3dmodels").join("testbox.stl")).unwrap(), stl);
    assert!(!dest.join(".seda").join("ai.json").exists());
    let (code, sd, _) = run(Some(&dest), &["sch", "describe"]);
    assert_eq!(code, 0);
    let r1 = sd["symbols"].as_array().unwrap().iter().find(|s| s["reference"] == "R1").unwrap();
    assert_eq!(r1["value"], "10k");
    let (code, rules, _) = run(Some(&dest), &["board", "rules"]);
    assert_eq!(code, 0);
    assert_eq!(rules["design_rules"]["hole_to_board_edge"], 0.5);
    // Import into a non-empty directory fails.
    let (code, _nonempty, _) = run(None, &["archive", "import", "--file", archive_path.to_str().unwrap(), "--dir", dest.to_str().unwrap()]);
    assert_ne!(code, 0);
    // Tampered archive fails manifest checksum validation before writing anything.
    let mut entries = seda_export::read_zip(&raw).expect("read deflated archive entries");
    let native = entries
        .iter_mut()
        .find(|(n, _)| n == "arch.seda.json")
        .expect("native project entry");
    let changed = String::from_utf8_lossy(&native.1).replace("10k", "22k");
    native.1 = changed.into_bytes();
    let tampered = seda_export::deflated_zip(&entries).expect("rebuild tampered archive");
    let tampered_path = dir.join("tampered.seda.zip");
    std::fs::write(&tampered_path, &tampered).unwrap();
    let bad_dest = dir.join("tampered_out");
    let (code, _bad, _) = run(None, &["archive", "import", "--file", tampered_path.to_str().unwrap(), "--dir", bad_dest.to_str().unwrap()]);
    assert_ne!(code, 0, "tampered archive should fail");
    assert!(!bad_dest.exists(), "failed validation must not create target dir");
    // Unsafe path traversal entries are rejected.
    let evil_zip = seda_export::stored_zip(&[
        ("project.seda.json".to_string(), b"{}".to_vec()),
        ("../evil.txt".to_string(), b"evil".to_vec()),
    ]);
    let evil_path = dir.join("evil.zip");
    std::fs::write(&evil_path, &evil_zip).unwrap();
    let evil_dest = dir.join("evil_out");
    let (code, _evil, _) = run(None, &["archive", "import", "--file", evil_path.to_str().unwrap(), "--dir", evil_dest.to_str().unwrap()]);
    assert_ne!(code, 0, "path traversal archive must fail");
    assert!(!dir.join("evil.txt").exists());
    assert!(!evil_dest.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn kicad_import_cli_and_netclass_pattern_cli() {
    let src = temp_dir("kicad-src");
    let dest = temp_dir("kicad-import");
    let pcb = src.join("mini.kicad_pcb");
    std::fs::write(
        &pcb,
        r#"(kicad_pcb
	(version 20260206)
	(general (thickness 1.0))
	(layers (0 "F.Cu" signal) (2 "B.Cu" signal))
	(footprint "Lib:Test"
		(layer "F.Cu")
		(at 5 5 0)
		(property "Reference" "U1" (at 0 0 0) (layer "F.SilkS"))
		(property "Value" "TEST" (at 0 0 0) (layer "F.Fab"))
		(pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask" "F.Paste") (net "USB_DP"))
		(pad "2" smd rect (at 2 0) (size 1 1) (layers "F.Cu" "F.Mask" "F.Paste") (net "VBUS"))
	)
	(segment (start 5 5) (end 7 5) (width 0.2) (layer "F.Cu") (net "USB_DP"))
	(gr_rect (start 0 0) (end 20 20) (layer "Edge.Cuts"))
)"#,
    )
    .unwrap();
    std::fs::write(
        src.join("mini.kicad_pro"),
        r#"{"net_settings":{"classes":[{"name":"Default","clearance":0.2,"track_width":0.25,"via_diameter":0.8,"via_drill":0.4},{"name":"USB","clearance":0.15,"track_width":0.2,"via_diameter":0.45,"via_drill":0.25}],"netclass_patterns":[{"netclass":"USB","pattern":"USB_*"}]}}"#,
    )
    .unwrap();
    let (code, out, err) = run(
        None,
        &[
            "import-kicad",
            pcb.to_str().unwrap(),
            dest.to_str().unwrap(),
            "--name",
            "mini",
        ],
    );
    assert_eq!(code, 0, "stderr: {err}\nstdout: {out}");
    assert_eq!(out["ok"], true);
    assert_eq!(out["footprints"], 1);
    assert_eq!(out["tracks"], 1);
    assert_eq!(out["nets"], 2);
    assert_eq!(out["pro_path"].as_str().is_some(), true);
    assert!(dest.join("mini.seda.json").is_file());
    assert!(dest.join("mini.kicad_pcb").is_file());
    // Imported project keeps the KiCad USB wildcard pattern.
    let (code, info, _) = run(Some(&dest), &["info"]);
    assert_eq!(code, 0);
    assert_eq!(info["board"]["footprints"], 1);
    // CLI netclass patterns are stored and reported.
    let (code, res, _) = run(
        Some(&dest),
        &[
            "board",
            "netclass",
            "set",
            "MOTOR",
            "--width",
            "1.0",
            "--patterns",
            "MOTOR[1-4],M[1-4]_SRC",
        ],
    );
    assert_eq!(code, 0);
    assert_eq!(res["netclass"]["patterns"], json!(["MOTOR[1-4]", "M[1-4]_SRC"]));
    let (_, listed, _) = run(Some(&dest), &["board", "netclass", "list"]);
    let motor = listed["netclasses"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "MOTOR")
        .unwrap();
    assert_eq!(motor["width"], 1.0);
    assert_eq!(motor["patterns"], json!(["MOTOR[1-4]", "M[1-4]_SRC"]));
    // Length/skew limits and solder-mask web rule are accepted from the CLI.
    let (code, usb, _) = run(
        Some(&dest),
        &[
            "board",
            "netclass",
            "set",
            "USB",
            "--max-length",
            "40",
            "--max-skew",
            "0.5",
        ],
    );
    assert_eq!(code, 0);
    assert_eq!(usb["netclass"]["max_length_mm"], 40.0);
    assert_eq!(usb["netclass"]["max_skew_mm"], 0.5);
    assert_eq!(usb["netclass"]["patterns"], json!(["USB_*"]));
    let (code, rules, _) = run(Some(&dest), &["board", "rules", "--solder-mask-web", "0.1", "--via-smd-clearance", "0.15"]);
    assert_eq!(code, 0);
    assert_eq!(rules["design_rules"]["solder_mask_web_mm"], 0.1);
    assert_eq!(rules["design_rules"]["via_smd_clearance_mm"], 0.15);
    // Stored .kicad_pro mirror carries KiCad-compatible patterns and assignments.
    let pro: Value =
        serde_json::from_str(&std::fs::read_to_string(dest.join("mini.kicad_pro")).unwrap()).unwrap();
    let pats = pro["net_settings"]["netclass_patterns"].as_array().unwrap();
    assert!(pats.iter().any(|p| p["netclass"] == "MOTOR" && p["pattern"] == "MOTOR[1-4]"));
    assert!(pats.iter().any(|p| p["netclass"] == "USB" && p["pattern"] == "USB_*"));
    let _ = std::fs::remove_dir_all(&src);
    let _ = std::fs::remove_dir_all(&dest);
}

#[test]
fn kicad_schematic_import_cli_roundtrip() {
    let src = temp_dir("kicad-sch-src");
    let dest = temp_dir("kicad-sch-import");
    let sch = src.join("flat.kicad_sch");
    std::fs::write(
        &sch,
        r##"(kicad_sch
	(version 20260101)
	(generator "eeschema")
	(lib_symbols
		(symbol
			"Device:R"
			(in_bom yes)
			(on_board yes)
			(property "Reference" "R")
			(property "Value" "R")
			(symbol "R_0_1" (rectangle (start -1.016 -2.54) (end 1.016 2.54)))
			(symbol
				"R_1_1"
				(pin passive line (at 0 3.81 270) (length 1.27) (name "~") (number "1"))
				(pin passive line (at 0 -3.81 90) (length 1.27) (name "~") (number "2"))
			)
		)
	)
	(symbol
		(lib_id "Device:R")
		(at 20 70 0)
		(unit 1)
		(in_bom yes)
		(dnp no)
		(property "Reference" "R1")
		(property "Value" "10k")
		(property "Footprint" "Resistor_SMD:R_0402")
	)
	(symbol
		(lib_id "Device:R")
		(at 40 70 0)
		(unit 1)
		(in_bom yes)
		(dnp no)
		(property "Reference" "R2")
		(property "Value" "22k")
		(property "Footprint" "Resistor_SMD:R_0402")
	)
	(global_label "NET_A" (shape passive) (at 20 66.19 0))
	(global_label "NET_A" (shape passive) (at 40 66.19 0))
	(global_label "GND" (shape passive) (at 20 73.81 0))
	(global_label "GND" (shape passive) (at 40 73.81 0))
)"##,
    )
    .unwrap();
    let (code, out, err) = run(
        None,
        &[
            "import-kicad-sch",
            sch.to_str().unwrap(),
            dest.to_str().unwrap(),
            "--name",
            "flat",
        ],
    );
    assert_eq!(code, 0, "stderr: {err}\nstdout: {out}");
    assert_eq!(out["ok"], true);
    assert_eq!(out["symbols"], 2);
    assert_eq!(out["imported_parts"], 1);
    assert_eq!(out["nets"], 2);
    assert_eq!(out["erc"]["errors"], 0);
    assert!(dest.join("flat.seda.json").is_file());
    assert!(dest.join("library").join("kicad_imported_flat.json").is_file());
    assert!(dest.join("flat.kicad_sch").is_file());
    // The re-exported KiCad schematic uses global labels (keeps net name without "/").
    let exported = std::fs::read_to_string(dest.join("flat.kicad_sch")).unwrap();
    assert!(exported.contains("(global_label \"NET_A\""));
    // Netlist extracted by sEDA after reload.
    let (code, nl, _) = run(Some(&dest), &["netlist"]);
    assert_eq!(code, 0);
    let net_a = nl["nets"].as_array().unwrap().iter().find(|n| n["name"] == "NET_A").unwrap();
    assert_eq!(net_a["pins"].as_array().unwrap().len(), 2);
    let _ = std::fs::remove_dir_all(&src);
    let _ = std::fs::remove_dir_all(&dest);
}

#[test]
fn kicad_pcb_and_schematic_merge_cli_preserves_board_geometry_on_sync() {
    let src = temp_dir("kicad-merge-src");
    let dest = temp_dir("kicad-merge-dst");
    let pcb = src.join("merged.kicad_pcb");
    let sch = src.join("merged.kicad_sch");
    std::fs::write(
        &pcb,
        r#"(kicad_pcb
	(version 20260206)
	(general (thickness 1.0))
	(layers (0 "F.Cu" signal) (2 "B.Cu" signal))
	(footprint "Lib:Test"
		(layer "F.Cu")
		(at 5 5 0)
		(property "Reference" "U1" (at 0 0 0) (layer "F.SilkS"))
		(property "Value" "TEST" (at 0 0 0) (layer "F.Fab"))
		(pad "1" smd rect (at -1 0) (size 0.8 0.8) (layers "F.Cu" "F.Mask" "F.Paste") (net "SIG"))
		(pad "2" smd rect (at 1 0) (size 0.8 0.8) (layers "F.Cu" "F.Mask" "F.Paste") (net "GND"))
	)
	(segment (start 4 5) (end 7 5) (width 0.2) (layer "F.Cu") (net "SIG"))
	(gr_rect (start 0 0) (end 20 20) (layer "Edge.Cuts"))
)"#,
    )
    .unwrap();
    std::fs::write(
        &sch,
        r##"(kicad_sch
	(version 20260101)
	(generator "eeschema")
	(lib_symbols
		(symbol
			"Device:R"
			(in_bom yes)
			(on_board yes)
			(property "Reference" "R")
			(property "Value" "R")
			(symbol "R_0_1" (rectangle (start -1.016 -2.54) (end 1.016 2.54)))
			(symbol
				"R_1_1"
				(pin passive line (at 0 3.81 270) (length 1.27) (name "~") (number "1"))
				(pin passive line (at 0 -3.81 90) (length 1.27) (name "~") (number "2"))
			)
		)
	)
	(symbol
		(lib_id "Device:R")
		(at 20 70 0)
		(unit 1)
		(in_bom yes)
		(dnp no)
		(property "Reference" "U1")
		(property "Value" "TEST")
		(property "Footprint" "Lib:Test")
	)
	(global_label "SIG" (shape passive) (at 20 66.19 0))
	(global_label "GND" (shape passive) (at 20 73.81 0))
)"##,
    )
    .unwrap();
    let (code, out, err) = run(
        None,
        &[
            "import-kicad",
            pcb.to_str().unwrap(),
            dest.to_str().unwrap(),
            "--sch",
            sch.to_str().unwrap(),
            "--name",
            "merged",
        ],
    );
    assert_eq!(code, 0, "stderr: {err}\nstdout: {out}");
    assert_eq!(out["ok"], true);
    assert_eq!(out["merged"]["matched_symbols"], 1);
    assert_eq!(out["merged"]["board_only"].as_array().unwrap().len(), 0);
    assert_eq!(out["merged"]["schematic_symbols"], 1);
    assert_eq!(out["merged"]["nets"], 2);
    assert!(dest.join("library").join("kicad_imported_merged.json").is_file());
    // Board sync must keep the imported board pads (placeholder footprint protection).
    let before: Value = serde_json::from_str(
        &std::fs::read_to_string(dest.join("merged.seda.json")).unwrap(),
    )
    .unwrap();
    let (code, _, _) = run(Some(&dest), &["board", "sync"]);
    assert_eq!(code, 0);
    let after: Value = serde_json::from_str(
        &std::fs::read_to_string(dest.join("merged.seda.json")).unwrap(),
    )
    .unwrap();
    let pads_before = before["board"]["footprints"][0]["pads"].as_array().unwrap();
    let pads_after = after["board"]["footprints"][0]["pads"].as_array().unwrap();
    assert_eq!(pads_before.len(), 2);
    assert_eq!(pads_after.len(), 2);
    assert_eq!(pads_before[0]["width"], 0.8);
    assert_eq!(pads_after[0]["width"], 0.8);
    assert_eq!(pads_after[0]["x"], pads_before[0]["x"]);
    assert_eq!(pads_after[0]["net"], "SIG");
    let _ = std::fs::remove_dir_all(&src);
    let _ = std::fs::remove_dir_all(&dest);
}

#[test]
fn serve_http_schematic_delete_keepout_zone_and_multimove() {
    let dir = temp_dir("serve-edit2");
    let project = dir.join("p");
    let project_s = project.to_string_lossy().to_string();
    let (code, _, err) = run(None, &["new", &project_s, "--name", "edit2"]);
    assert_eq!(code, 0, "{err}");
    for (r, x) in [("R1", "20"), ("R2", "40")] {
        let (code, _, err) = run(Some(&project), &["sch", "add-part", "--part", "R_0603", "--ref", r, "--value", "1k", "--x", x, "--y", "30"]);
        assert_eq!(code, 0, "{err}");
    }
    let (code, _, err) = run(Some(&project), &["board", "sync"]);
    assert_eq!(code, 0, "{err}");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let mut serve_cmd = Command::new(BIN);
    strip_ai_env(&mut serve_cmd);
    let mut child = serve_cmd
        .args(["--project", &project_s, "serve", "--host", "127.0.0.1", "--port", &port.to_string(), "--no-open"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn seda serve");
    let mut ready = false;
    for _ in 0..60 {
        std::thread::sleep(Duration::from_millis(100));
        if TcpStream::connect(("127.0.0.1", port)).is_ok() { ready = true; break; }
    }
    assert!(ready, "serve did not start on port {port}");
    let post = |payload: Value| -> Value {
        let (st, body) = http_request(port, "POST", "/api/command", Some(&payload.to_string()));
        assert_eq!(st, 200, "command {payload}: {body}");
        serde_json::from_str(&body).unwrap()
    };
    let state = || -> Value {
        let (st, body) = http_request(port, "GET", "/api/state", None);
        assert_eq!(st, 200);
        serde_json::from_str(&body).unwrap()
    };
    // Wire / label / junction / no-connect add + update + delete.
    let w = post(json!({"cmd":"add_wire","points":[[10,10],[20,10]]}));
    assert_eq!(w["ok"], true);
    let wire_id = w["id"].as_str().unwrap().to_string();
    let r = post(json!({"cmd":"remove_wire","id":wire_id}));
    assert_eq!(r["ok"], true);
    assert_eq!(state()["schematic"]["wires"].as_array().unwrap().len(), 0);
    let l = post(json!({"cmd":"add_label","name":"SIG","x":10,"y":10,"kind":"local"}));
    let label_id = l["label"]["id"].as_str().unwrap().to_string();
    let u = post(json!({"cmd":"update_label","id":label_id,"name":"SIG2"}));
    assert_eq!(u["ok"], true);
    assert_eq!(state()["schematic"]["labels"][0]["name"], "SIG2");
    let r = post(json!({"cmd":"remove_label","id":label_id}));
    assert_eq!(r["ok"], true);
    assert_eq!(state()["schematic"]["labels"].as_array().unwrap().len(), 0);
    assert_eq!(post(json!({"cmd":"add_junction","points":[[10,10]]}))["ok"], true);
    assert_eq!(post(json!({"cmd":"remove_junction","x":10,"y":10}))["ok"], true);
    assert_eq!(state()["schematic"]["junctions"].as_array().unwrap().len(), 0);
    assert_eq!(post(json!({"cmd":"add_nc","points":[[20,20]]}))["ok"], true);
    assert_eq!(post(json!({"cmd":"remove_nc","x":20,"y":20}))["ok"], true);
    assert_eq!(state()["schematic"]["no_connects"].as_array().unwrap().len(), 0);
    // Copper zone requires a net, keepout zone works with empty net and can be removed.
    let bad = post(json!({"cmd":"add_zone","net":"","layer":"F.Cu","points":[[1,1],[5,1],[5,5],[1,5]]}));
    assert_eq!(bad["ok"], false);
    let z = post(json!({"cmd":"add_zone","net":"","layer":"F.Cu","keepout":true,"points":[[1,1],[5,1],[5,5],[1,5]]}));
    assert_eq!(z["ok"], true);
    assert_eq!(z["keepout"], true);
    let zone_id = z["id"].as_str().unwrap().to_string();
    let st = state();
    let zones = st["board"]["zones"].as_array().unwrap();
    assert_eq!(zones.len(), 1);
    assert_eq!(zones[0]["keepout"], true);
    assert_eq!(zones[0]["net"], "");
    // Polygon keepout zone (5 points) accepted through the same add_zone command.
    let pz = post(json!({"cmd":"add_zone","net":"","layer":"F.Cu","keepout":true,"points":[[2,2],[8,2],[9,5],[5,9],[1,6]]}));
    assert_eq!(pz["ok"], true);
    let pz_id = pz["id"].as_str().unwrap().to_string();
    let st = state();
    let zones = st["board"]["zones"].as_array().unwrap();
    assert_eq!(zones.len(), 2);
    let poly_zone = zones.iter().find(|z| z["id"] == pz_id).unwrap();
    assert_eq!(poly_zone["polygon"].as_array().unwrap().len(), 5);
    assert_eq!(poly_zone["keepout"], true);
    let r = post(json!({"cmd":"remove_zone","id":pz_id}));
    assert_eq!(r["ok"], true);
    let r = post(json!({"cmd":"remove_zone","id":zone_id}));
    assert_eq!(r["ok"], true);
    assert_eq!(state()["board"]["zones"].as_array().unwrap().len(), 0);
    // Batch move of multiple footprints in one command.
    let mv = post(json!({"cmd":"move_footprints","moves":[{"reference":"R1","x":25,"y":35},{"reference":"R2","x":45,"y":35}]}));
    assert_eq!(mv["ok"], true);
    let st = state();
    let fps = st["board"]["footprints"].as_array().unwrap();
    let r1 = fps.iter().find(|f| f["reference"] == "R1").unwrap();
    let r2 = fps.iter().find(|f| f["reference"] == "R2").unwrap();
    assert_eq!(r1["x"], 25.0);
    assert_eq!(r2["x"], 45.0);
    assert_eq!(r1["y"], 35.0);
    // Live drag preview must NOT save state (no routed nets here -> skipped).
    let pv = post(json!({"cmd":"preview_move_reroute","reference":"R1","x":28,"y":38}));
    assert_eq!(pv["preview"], true);
    assert_eq!(pv["routed"], false);
    let st = state();
    let r1 = st["board"]["footprints"].as_array().unwrap().iter().find(|f| f["reference"] == "R1").unwrap();
    assert_eq!(r1["x"], 25.0);
    assert_eq!(r1["y"], 35.0);
    // Multi-footprint preview (no save) and multi move_and_reroute (no routed nets -> plain move).
    let pv2 = post(json!({"cmd":"preview_move_reroute","moves":[{"reference":"R1","x":28,"y":38},{"reference":"R2","x":48,"y":38}]}));
    assert_eq!(pv2["preview"], true);
    assert_eq!(pv2["routed"], false);
    assert_eq!(pv2["moves"].as_array().unwrap().len(), 2);
    let st = state();
    let r1 = st["board"]["footprints"].as_array().unwrap().iter().find(|f| f["reference"] == "R1").unwrap();
    assert_eq!(r1["x"], 25.0);
    let mr = post(json!({"cmd":"move_and_reroute","moves":[{"reference":"R1","x":26,"y":36,"rotation":90},{"reference":"R2","x":46,"y":36,"rotation":270}]}));
    assert_eq!(mr["ok"], true);
    assert_eq!(mr["moved"].as_array().unwrap().len(), 2);
    assert_eq!(mr["routed"], false);
    let st = state();
    let fps = st["board"]["footprints"].as_array().unwrap();
    let r1 = fps.iter().find(|f| f["reference"] == "R1").unwrap();
    let r2 = fps.iter().find(|f| f["reference"] == "R2").unwrap();
    assert_eq!(r1["x"], 26.0);
    assert_eq!(r1["y"], 36.0);
    assert_eq!(r1["rotation"], 90.0);
    assert_eq!(r2["x"], 46.0);
    assert_eq!(r2["rotation"], 270.0);
    // Symbol delete command.
    let rs = post(json!({"cmd":"remove_symbol","reference":"R2"}));
    assert_eq!(rs["ok"], true);
    assert_eq!(state()["schematic"]["symbols"].as_array().unwrap().len(), 1);
    drop(child.kill());
    let _ = std::process::Child::wait(&mut child);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn lib_verify_cli_records_sourcing_and_clears_bom_warning() {
    let dir = temp_dir("lib-verify");
    let project = dir.join("p");
    let project_s = project.to_string_lossy().to_string();
    let (code, _, err) = run(None, &["new", &project_s, "--name", "verifytest"]);
    assert_eq!(code, 0, "{err}");
    let (code, _, err) = run(Some(&project), &["sch", "add-part", "--part", "R_0603", "--ref", "R1", "--value", "10k", "--x", "30", "--y", "30"]);
    assert_eq!(code, 0, "{err}");
    // Before verification the built-in sourcing entry is unverified.
    let (code, before, _) = run(Some(&project), &["lib", "show", "R_0603"]);
    assert_eq!(code, 0);
    assert_eq!(before["part"]["sourcing"][0]["verified"], false);
    // Mismatched MPN is rejected before writing.
    let (code, bad, bad_err) = run(Some(&project), &["lib", "verify", "--part", "R_0603", "--distributor", "DigiKey", "--sku", "X", "--mpn", "WRONG"]);
    assert_ne!(code, 0);
    let bad_msg = format!("{bad} {bad_err}");
    assert!(bad_msg.contains("MPN mismatch"), "{bad_msg}");
    assert!(!project.join("library").join("sourcing_verified.json").exists());
    // JSON record file verification.
    let records = dir.join("records.json");
    std::fs::write(
        &records,
        r#"{"records":[{"part":"R_0603","distributor":"DigiKey","sku":"311-10.0KCRTR-ND","mpn":"RC0603FR-0710KL","stock":5000,"unit_price":0.1,"currency":"USD","url":"https://www.digikey.com/en/products/detail/yageo/RC0603FR-0710KL/726470"}]}"#,
    )
    .unwrap();
    let (code, out, err) = run(Some(&project), &["lib", "verify", "--file", records.to_str().unwrap()]);
    assert_eq!(code, 0, "{err} {out}");
    assert_eq!(out["ok"], true);
    assert_eq!(out["verified_count"], 1);
    assert_eq!(out["verified"][0]["sku"], "311-10.0KCRTR-ND");
    assert!(project.join("library").join("sourcing_verified.json").is_file());
    let (code, after, _) = run(Some(&project), &["lib", "show", "R_0603"]);
    assert_eq!(code, 0);
    assert!(after["origin"].as_str().unwrap().contains("sourcing_verified.json"), "{}", after["origin"]);
    let verified = after["part"]["sourcing"].as_array().unwrap().iter().find(|s| s["distributor"] == "DigiKey").unwrap();
    assert_eq!(verified["verified"], true);
    assert_eq!(verified["stock"], 5000);
    assert_eq!(verified["unit_price"], 0.1);
    // BOM no longer reports R_0603 as unverified sourcing.
    let (code, bom, _) = run(Some(&project), &["bom", "--format", "json"]);
    assert_eq!(code, 0);
    let row = bom["rows"].as_array().unwrap().iter().find(|r| r["part_id"] == "R_0603").unwrap();
    assert_eq!(row["sourcing_verified"], true);
    let unverified_issue = bom["issues"].as_array().unwrap().iter().any(|i| i["message"].as_str().unwrap_or("").contains("unverified") && i["message"].as_str().unwrap_or("").contains("R1"));
    assert!(!unverified_issue, "{:?}", bom["issues"]);
    let _ = std::fs::remove_dir_all(&dir);
}


#[test]
fn no_args_launcher_creates_demo_project_and_serves_editor() {
    let dir = temp_dir("launcher");
    let cwd = dir.join("empty");
    std::fs::create_dir_all(&cwd).unwrap();
    let home = dir.join("home");
    let port = free_port_block(34);
    let mut cmd = Command::new(BIN);
    strip_ai_env(&mut cmd);
    cmd.current_dir(&cwd)
        .env("SEDA_HOME", &home)
        .env("SEDA_LAUNCH_PORT", port.to_string())
        .env("SEDA_LAUNCH_NO_OPEN", "1")
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = cmd.spawn().expect("spawn seda launcher");
    let mut healthy = false;
    for _ in 0..100 {
        std::thread::sleep(Duration::from_millis(100));
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            let (st, body) = http_request(port, "GET", "/api/health", None);
            if st == 200 && body.contains("sEDA") {
                healthy = true;
                break;
            }
        }
    }
    let (state_status, state_body) = if healthy {
        http_request(port, "GET", "/api/state", None)
    } else {
        (0, String::new())
    };
    let _ = child.kill();
    let _ = child.wait();
    assert!(healthy, "no-argument launcher did not start the editor server");
    assert_eq!(state_status, 200);
    assert!(
        state_body.contains("\"demo\""),
        "launcher state sample: {}",
        &state_body[..state_body.len().min(200)]
    );
    let native = home.join("demo").join("demo.seda.json");
    assert!(native.is_file(), "default demo project created at SEDA_HOME/demo");

    // Launcher inside an existing project directory opens that project instead of the demo.
    let proj = dir.join("myproj");
    let (code, _, err) = run(None, &["new", proj.to_str().unwrap(), "--name", "myproj"]);
    assert_eq!(code, 0, "{err}");
    let port2 = free_port_block(34);
    let mut cmd2 = Command::new(BIN);
    strip_ai_env(&mut cmd2);
    cmd2.current_dir(&proj)
        .env("SEDA_HOME", &home)
        .env("SEDA_LAUNCH_PORT", port2.to_string())
        .env("SEDA_LAUNCH_NO_OPEN", "1")
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child2 = cmd2.spawn().expect("spawn seda launcher in project");
    let mut healthy2 = false;
    for _ in 0..100 {
        std::thread::sleep(Duration::from_millis(100));
        if std::net::TcpStream::connect(("127.0.0.1", port2)).is_ok() {
            let (st, body) = http_request(port2, "GET", "/api/state", None);
            if st == 200 && body.contains("myproj") {
                healthy2 = true;
                break;
            }
        }
    }
    let _ = child2.kill();
    let _ = child2.wait();
    assert!(healthy2, "launcher did not serve the project in the current directory");
    let _ = std::fs::remove_dir_all(&dir);
}


#[cfg(windows)]
#[test]
fn gui_binary_creates_window_and_serves_editor() {
    let dir = temp_dir("gui");
    let cwd = dir.join("empty");
    std::fs::create_dir_all(&cwd).unwrap();
    let home = dir.join("home");
    let base_port = free_port_block(12);
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_seda-gui"));
    strip_ai_env(&mut cmd);
    cmd.current_dir(&cwd)
        .env("SEDA_HOME", &home)
        .env("SEDA_LAUNCH_PORT", base_port.to_string())
        .env("SEDA_GUI_AUTO_CLOSE_MS", "2500")
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = cmd.spawn().expect("spawn seda-gui");
    let mut port = None;
    for _ in 0..100 {
        for cand in base_port..base_port.saturating_add(8) {
            if std::net::TcpStream::connect(("127.0.0.1", cand)).is_ok() {
                let (st, body) = http_request(cand, "GET", "/api/health", None);
                if st == 200 && body.contains("sEDA") {
                    port = Some(cand);
                    break;
                }
            }
        }
        if port.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let port = port.expect("seda-gui did not start the editor server");
    let (st, state) = http_request(port, "GET", "/api/state", None);
    let mut status = None;
    for _ in 0..150 {
        if let Ok(Some(s)) = child.try_wait() {
            status = Some(s);
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    if status.is_none() {
        let _ = child.kill();
        let _ = child.wait();
    }
    assert_eq!(st, 200);
    assert!(
        state.contains("\"demo\""),
        "gui state sample: {}",
        &state[..state.len().min(160)]
    );
    assert!(home.join("demo").join("demo.seda.json").is_file());
    let status = status.expect("seda-gui did not exit after SEDA_GUI_AUTO_CLOSE_MS");
    assert!(status.success(), "seda-gui exit status: {status:?}");
    let _ = std::fs::remove_dir_all(&dir);
}


#[test]
fn editor_i18n_dictionary_covers_ko_es_en() {
    let html = include_str!("../assets/editor.html");
    let marker = "<script id=\"i18n-data\" type=\"application/json\">";
    let start = html.find(marker).expect("i18n-data block") + marker.len();
    let end = start + html[start..].find("</script>").expect("i18n-data end");
    let data: serde_json::Value = serde_json::from_str(&html[start..end]).expect("valid i18n JSON");
    let langs: Vec<&str> = data["languages"]
        .as_array()
        .expect("languages array")
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(langs, vec!["ko", "es", "en"]);
    assert_eq!(data["labels"]["ko"], "한국어");
    assert_eq!(data["labels"]["es"], "Español");
    let ko = data["ko"].as_object().expect("ko table");
    let es = data["es"].as_object().expect("es table");
    assert!(ko.len() >= 500, "ko key count {}", ko.len());
    assert_eq!(ko.len(), es.len(), "ko/es key count mismatch");
    for (k, v) in ko {
        assert!(es.contains_key(k), "missing es key: {k}");
        assert!(!v.as_str().unwrap_or("").is_empty(), "empty ko value: {k}");
        assert!(!es[k].as_str().unwrap_or("").is_empty(), "empty es value: {k}");
    }
    let rko = data["rules"]["ko"].as_array().expect("ko rules");
    let res = data["rules"]["es"].as_array().expect("es rules");
    assert_eq!(rko.len(), res.len(), "rule count mismatch");
    assert!(rko.len() >= 20);
    for (a, b) in rko.iter().zip(res.iter()) {
        assert_eq!(a[0], b[0], "rule pattern mismatch");
        assert!(!a[1].as_str().unwrap_or("").is_empty());
        assert!(!b[1].as_str().unwrap_or("").is_empty());
    }
    for cap in html.split("data-i18n-html=\"").skip(1) {
        let raw_key = &cap[..cap.find('"').unwrap()];
        // Attribute values are HTML-escaped in the document but decoded by the DOM
        // (`getAttribute('data-i18n-html')`) before the dictionary lookup.
        let key = raw_key
            .replace("&quot;", "\"")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&amp;", "&");
        assert!(ko.contains_key(&key), "data-i18n-html key not translated: {key}");
        assert!(es.contains_key(&key), "data-i18n-html key not translated (es): {key}");
    }
    // language selector + persistence + URL override hooks
    assert!(html.contains("id=\"lang-select\""));
    assert!(html.contains("<option value=\"ko\">한국어</option>"));
    assert!(html.contains("<option value=\"es\">Español</option>"));
    assert!(html.contains("<option value=\"en\">English</option>"));
    assert!(html.contains("function setLanguage("));
    assert!(html.contains("localStorage.getItem('seda.lang')"));
    assert!(html.contains("localStorage.setItem('seda.lang', l)"));
    assert!(html.contains("new URLSearchParams(window.location.search || '').get('lang')"));
    assert!(html.contains("function localizeTree("));
}


#[test]
fn serve_update_routing_options_and_route_mode_validation() {
    let dir = temp_dir("routing");
    let project = dir.join("p");
    let project_s = project.to_string_lossy().to_string();
    let (code, _, err) = run(None, &["new", &project_s, "--name", "rt", "--layers", "4"]);
    assert_eq!(code, 0, "{err}");
    let port = free_port_block(4);
    let mut serve_cmd = Command::new(BIN);
    strip_ai_env(&mut serve_cmd);
    let mut child = serve_cmd
        .args(["--project", &project_s, "serve", "--host", "127.0.0.1", "--port", &port.to_string(), "--no-open"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn seda serve");
    let mut ready = false;
    for _ in 0..50 {
        std::thread::sleep(Duration::from_millis(100));
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            let (st, body) = http_request(port, "GET", "/api/health", None);
            if st == 200 && body.contains("sEDA") {
                ready = true;
                break;
            }
        }
    }
    assert!(ready, "serve did not start on port {port}");
    // 1) update_routing persists validated project defaults
    let patch = serde_json::json!({
        "cmd": "update_routing",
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
    });
    let (st, body) = http_request(port, "POST", "/api/command", Some(&patch.to_string()));
    let v: Value = serde_json::from_str(&body).expect("update_routing json");
    assert_eq!(st, 200, "{body}");
    assert_eq!(v["ok"], true, "{body}");
    assert!(v.get("saved").is_some(), "update_routing must save: {body}");
    assert_eq!(v["routing"]["grid_mm"], 0.2);
    assert_eq!(v["routing"]["route_passes"], 16);
    assert_eq!(v["routing"]["attempts"], 4);
    assert_eq!(v["routing"]["seed"], 7);
    assert_eq!(v["routing"]["strategy"], "optimize");
    assert_eq!(v["routing"]["objective"], "vias");
    assert_eq!(v["routing"]["microvias"], true);
    assert_eq!(v["routing"]["fine_retry"], true);
    assert_eq!(v["routing"]["skip_zone_nets"], true);
    assert_eq!(v["routing"]["via_pairs"], "F.Cu:In1.Cu, B.Cu:In2.Cu");
    // 2) state exposes routing defaults and they are persisted in the native project
    let (st, state) = http_request(port, "GET", "/api/state", None);
    let sv: Value = serde_json::from_str(&state).expect("state json");
    assert_eq!(st, 200);
    assert_eq!(sv["routing"]["strategy"], "optimize", "{state}");
    assert_eq!(sv["routing"]["microvias"], true);
    let native = std::fs::read_to_string(project.join("rt.seda.json")).expect("native project");
    let nv: Value = serde_json::from_str(&native).expect("native json");
    assert_eq!(nv["routing"]["strategy"], "optimize");
    assert_eq!(nv["routing"]["microvia_diameter"], 0.3);
    assert_eq!(nv["routing"]["auto_neck_down_all"], true);
    // 3) null clears optional values, omitted keys are preserved
    let clear = serde_json::json!({"cmd": "update_routing", "grid_mm": null, "objective": "", "microvias": false});
    let (_, body) = http_request(port, "POST", "/api/command", Some(&clear.to_string()));
    let cv: Value = serde_json::from_str(&body).expect("clear json");
    assert_eq!(cv["ok"], true, "{body}");
    assert!(cv["routing"]["grid_mm"].is_null(), "{body}");
    assert!(cv["routing"]["objective"].is_null(), "{body}");
    assert_eq!(cv["routing"]["microvias"], false);
    assert_eq!(cv["routing"]["attempts"], 4);
    // 4) validation errors
    let (_, body) = http_request(port, "POST", "/api/command", Some(r#"{"cmd":"update_routing","grid_mm":0}"#));
    let bv: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(bv["ok"], false, "{body}");
    assert!(bv["error"].as_str().unwrap_or("").contains("grid_mm"), "{body}");
    let (_, body) = http_request(
        port,
        "POST",
        "/api/command",
        Some(r#"{"cmd":"update_routing","microvia_diameter":0.2,"microvia_drill":0.25}"#),
    );
    let bv: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(bv["ok"], false, "{body}");
    assert!(bv["error"].as_str().unwrap_or("").contains("microvia_drill"), "{body}");
    // 5) route command rejects unknown modes before launching sEDA-Routing
    let (_, body) = http_request(port, "POST", "/api/command", Some(r#"{"cmd":"route","mode":"turbo"}"#));
    let bv: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(bv["ok"], false, "{body}");
    assert!(bv["error"].as_str().unwrap_or("").contains("unknown route mode"), "{body}");
    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&dir);
}


fn firmware_fixture_project(tag: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let dir = temp_dir(tag);
    let project = dir.join("p");
    let project_s = project.to_string_lossy().to_string();
    let (code, _, err) = run(None, &["new", &project_s, "--name", "fwtest"]);
    assert_eq!(code, 0, "{err}");
    for args in [
        vec!["sch", "add-part", "--part", "ATtiny85-20SU", "--ref", "U2", "--value", "ATtiny85", "--x", "60", "--y", "40"],
        vec!["sch", "add-label", "--name", "LED", "--at-pin", "U2.5", "--kind", "local"],
        vec!["sch", "add-label", "--name", "BTN", "--at-pin", "U2.6", "--kind", "local"],
    ] {
        let (c, v, e) = run(Some(&project), &args);
        assert_eq!(c, 0, "{args:?} failed: {e} {v}");
    }
    (dir, project)
}

#[test]
fn firmware_cli_workflow_and_validation() {
    let (dir, project) = firmware_fixture_project("fwcli");
    // describe before configuration: MCU candidate detected
    let (code, d, err) = run(Some(&project), &["firmware", "describe"]);
    assert_eq!(code, 0, "{err} {d}");
    let cands = d["mcu_candidates"].as_array().unwrap();
    assert!(cands.iter().any(|c| c["reference"] == "U2" && c["part_id"] == "ATtiny85-20SU"), "{d}");
    assert_eq!(d["language"], "arduino");
    assert_eq!(d["name"], "firmware");
    assert_eq!(d["validation"]["ok"], true);

    let (code, r, err) = run(Some(&project), &["firmware", "set-target", "--ref", "U2", "--language", "arduino", "--name", "blinky_fw"]);
    assert_eq!(code, 0, "{err} {r}");
    assert_eq!(r["firmware"]["target"], "U2");
    assert!(r.get("saved").is_some(), "{r}");
    // net auto-filled from the schematic
    let (code, r, err) = run(Some(&project), &["firmware", "add-signal", "--name", "LED", "--pin", "5", "--direction", "output"]);
    assert_eq!(code, 0, "{err} {r}");
    assert_eq!(r["firmware"]["signals"][0]["net"], "LED");
    let (code, r, err) = run(Some(&project), &["firmware", "add-signal", "--name", "BTN", "--pin", "6", "--direction", "input_pullup"]);
    assert_eq!(code, 0, "{err} {r}");
    assert_eq!(r["firmware"]["signals"][1]["net"], "BTN");
    // duplicate signal needs --replace
    let (code, _, err) = run(Some(&project), &["firmware", "add-signal", "--name", "LED", "--pin", "5"]);
    assert_ne!(code, 0);
    assert!(err.contains("already exists"), "{err}");

    for args in [
        vec!["firmware", "add-behavior", "--name", "init", "--when", "start", "--do", "LED = 0"],
        vec!["firmware", "add-behavior", "--name", "toggle", "--when", "rise(BTN)", "--do", "LED = toggle"],
        vec!["firmware", "set-code", "--text", "// custom marker from cli"],
    ] {
        let (c, v, e) = run(Some(&project), &args);
        assert_eq!(c, 0, "{args:?} failed: {e} {v}");
    }
    let (code, v, err) = run(Some(&project), &["firmware", "validate"]);
    assert_eq!(code, 0, "{err} {v}");
    assert_eq!(v["ok"], true, "{v}");
    assert!(v["errors"].as_array().unwrap().is_empty(), "{v}");

    // simulation: toggle on rising edge of BTN, init behavior runs on step 1
    let (code, sim, err) = run(Some(&project), &["firmware", "simulate", "--steps", "5", "--input", "BTN=0,1,1,0,1"]);
    assert_eq!(code, 0, "{err} {sim}");
    let led: Vec<i64> = sim["steps"].as_array().unwrap().iter().map(|s| s["outputs"]["LED"].as_i64().unwrap()).collect();
    assert_eq!(led, vec![0, 1, 1, 1, 0], "{sim}");
    assert_eq!(sim["steps"][0]["fired"][0], "init");
    assert_eq!(sim["steps"][1]["fired"][0], "toggle");
    assert_eq!(sim["final_outputs"]["LED"], 0);
    assert_eq!(sim["inputs"][0], "BTN");
    assert_eq!(sim["outputs"][0], "LED");

    // generation writes the Arduino skeleton + pin map with the custom code
    let (code, g, err) = run(Some(&project), &["firmware", "generate"]);
    assert_eq!(code, 0, "{err} {g}");
    assert_eq!(g["language"], "arduino");
    let out_dir = std::path::PathBuf::from(g["out_dir"].as_str().unwrap());
    assert!(out_dir.ends_with("firmware"), "{g}");
    let ino = std::fs::read_to_string(out_dir.join("blinky_fw.ino")).expect("ino");
    assert!(ino.contains("#define PIN_LED 5"), "{ino}");
    assert!(ino.contains("cur_BTN && !prev_BTN"), "{ino}");
    assert!(ino.contains("// custom marker from cli"), "{ino}");
    let pinmap = std::fs::read_to_string(out_dir.join("pinmap.md")).expect("pinmap");
    assert!(pinmap.contains("| LED | 5 | PB0 | LED | output |"), "{pinmap}");

    // validation failures: power pin + writing to an input signal + generation abort
    let (_, r, err) = run(Some(&project), &["firmware", "add-signal", "--name", "PWR", "--pin", "8"]);
    assert!(r["validation"]["ok"].is_null() || r["ok"] == true, "{err}");
    assert_eq!(r["validation"]["ok"], false, "{r}");
    let (code, v, _) = run(Some(&project), &["firmware", "validate"]);
    assert_eq!(code, 2);
    assert!(v["errors"].as_array().unwrap().iter().any(|e| e.as_str().unwrap().contains("power pin")), "{v}");
    let (code, _, err) = run(Some(&project), &["firmware", "generate"]);
    assert_ne!(code, 0);
    assert!(err.contains("validation failed"), "{err}");
    let (code, _, _) = run(Some(&project), &["firmware", "remove-signal", "--name", "PWR"]);
    assert_eq!(code, 0);

    let (code, _, _) = run(Some(&project), &["firmware", "add-behavior", "--name", "bad", "--do", "BTN = 1"]);
    assert_eq!(code, 0);
    let (code, v, _) = run(Some(&project), &["firmware", "validate"]);
    assert_eq!(code, 2);
    assert!(v["errors"].as_array().unwrap().iter().any(|e| e.as_str().unwrap().contains("writes to input signal 'BTN'")), "{v}");
    let (code, _, _) = run(Some(&project), &["firmware", "remove-behavior", "--name", "bad"]);
    assert_eq!(code, 0);
    let (code, v, _) = run(Some(&project), &["firmware", "validate"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["ok"], true);

    // persisted in the native project
    let native = std::fs::read_to_string(project.join("fwtest.seda.json")).expect("native");
    let nv: Value = serde_json::from_str(&native).unwrap();
    assert_eq!(nv["firmware"]["target"], "U2");
    assert_eq!(nv["firmware"]["language"], "arduino");
    assert_eq!(nv["firmware"]["signals"][0]["name"], "LED");
    assert_eq!(nv["firmware"]["behaviors"][1]["when"], "rise(BTN)");
    // wrong net / unknown pin / other languages via describe + regenerate
    let (code, r, _) = run(Some(&project), &["firmware", "add-signal", "--name", "BAD", "--pin", "5", "--net", "WRONG", "--replace"]);
    assert_eq!(code, 0, "{r}");
    let (code, v, _) = run(Some(&project), &["firmware", "validate"]);
    assert_eq!(code, 2);
    let errs = v["errors"].as_array().unwrap().iter().map(|e| e.as_str().unwrap()).collect::<Vec<_>>().join("|");
    assert!(errs.contains("net 'LED'") || errs.contains("already assigned"), "{errs}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn serve_firmware_state_update_generate_simulate() {
    let (dir, project) = firmware_fixture_project("fwserve");
    let project_s = project.to_string_lossy().to_string();
    // configure firmware via CLI first so the server state has it
    for args in [
        vec!["firmware", "set-target", "--ref", "U2", "--language", "arduino", "--name", "blinky_fw"],
        vec!["firmware", "add-signal", "--name", "LED", "--pin", "5", "--direction", "output"],
        vec!["firmware", "add-signal", "--name", "BTN", "--pin", "6", "--direction", "input_pullup"],
        vec!["firmware", "add-behavior", "--name", "init", "--when", "start", "--do", "LED = 0"],
        vec!["firmware", "add-behavior", "--name", "toggle", "--when", "rise(BTN)", "--do", "LED = toggle"],
    ] {
        let (c, v, e) = run(Some(&project), &args);
        assert_eq!(c, 0, "{args:?}: {e} {v}");
    }
    let port = free_port_block(4);
    let mut serve_cmd = Command::new(BIN);
    strip_ai_env(&mut serve_cmd);
    let mut child = serve_cmd
        .args(["--project", &project_s, "serve", "--host", "127.0.0.1", "--port", &port.to_string(), "--no-open"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn seda serve");
    let mut ready = false;
    for _ in 0..50 {
        std::thread::sleep(Duration::from_millis(100));
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            let (st, body) = http_request(port, "GET", "/api/health", None);
            if st == 200 && body.contains("sEDA") {
                ready = true;
                break;
            }
        }
    }
    assert!(ready, "serve did not start");
    let (st, state) = http_request(port, "GET", "/api/state", None);
    assert_eq!(st, 200);
    let sv: Value = serde_json::from_str(&state).expect("state json");
    assert_eq!(sv["firmware"]["target"], "U2", "{state}");
    assert_eq!(sv["firmware"]["signals"][0]["net"], "LED");
    assert_eq!(sv["firmware_validation"]["ok"], true);
    assert_eq!(sv["mcu_candidates"][0]["reference"], "U2");
    assert!(sv["mcu_candidates"][0]["pins"].as_array().unwrap().iter().any(|p| p["number"] == "5" && p["net"] == "LED"));

    // unsaved validate override: wrong net fails, valid override passes
    let mut bad_doc = sv["firmware"].clone();
    bad_doc["signals"][0]["net"] = serde_json::json!("WRONG");
    let body = serde_json::json!({"cmd": "firmware_validate", "firmware": bad_doc}).to_string();
    let (_, resp) = http_request(port, "POST", "/api/command", Some(&body));
    let rv: Value = serde_json::from_str(&resp).unwrap();
    assert_eq!(rv["ok"], true, "{resp}");
    assert_eq!(rv["validation"]["ok"], false, "{resp}");
    assert!(rv["validation"]["errors"].as_array().unwrap().iter().any(|e| e.as_str().unwrap().contains("net 'LED'")));
    assert!(rv.get("saved").is_none(), "firmware_validate must not save: {resp}");

    // simulation override via HTTP
    let body = serde_json::json!({"cmd": "firmware_simulate", "steps": 5, "inputs": {"BTN": [0, 1, 1, 0, 1]}}).to_string();
    let (_, resp) = http_request(port, "POST", "/api/command", Some(&body));
    let rv: Value = serde_json::from_str(&resp).unwrap();
    assert_eq!(rv["ok"], true, "{resp}");
    let led: Vec<i64> = rv["result"]["steps"].as_array().unwrap().iter().map(|s| s["outputs"]["LED"].as_i64().unwrap()).collect();
    assert_eq!(led, vec![0, 1, 1, 1, 0], "{resp}");
    let body = serde_json::json!({"cmd": "firmware_simulate", "inputs": {"NOPE": [1]}}).to_string();
    let (_, resp) = http_request(port, "POST", "/api/command", Some(&body));
    let rv: Value = serde_json::from_str(&resp).unwrap();
    assert_eq!(rv["ok"], false, "{resp}");
    assert!(rv["error"].as_str().unwrap_or("").contains("not a defined signal"), "{resp}");

    // generate via HTTP writes into <project>/firmware
    let (_, resp) = http_request(port, "POST", "/api/command", Some(r#"{"cmd":"firmware_generate"}"#));
    let rv: Value = serde_json::from_str(&resp).unwrap();
    assert_eq!(rv["ok"], true, "{resp}");
    let files = rv["result"]["files"].as_array().unwrap();
    assert_eq!(files.len(), 2);
    assert!(project.join("firmware").join("blinky_fw.ino").is_file());
    assert!(project.join("firmware").join("pinmap.md").is_file());
    assert!(rv["result"]["files"][0]["path"].as_str().unwrap().contains("blinky_fw.ino"));
    assert!(rv.get("saved").is_none(), "firmware_generate must not save: {resp}");

    // update_firmware saves a new document and returns its validation
    let mut doc = sv["firmware"].clone();
    doc["custom_code"] = serde_json::json!("// web custom");
    doc["signals"].as_array_mut().unwrap().push(serde_json::json!({"name": "PWR", "pin": "8", "direction": "output"}));
    let body = serde_json::json!({"cmd": "update_firmware", "firmware": doc}).to_string();
    let (_, resp) = http_request(port, "POST", "/api/command", Some(&body));
    let rv: Value = serde_json::from_str(&resp).unwrap();
    assert_eq!(rv["ok"], true, "{resp}");
    assert!(rv.get("saved").is_some(), "{resp}");
    assert_eq!(rv["firmware_validation"]["ok"], false, "{resp}");
    assert!(rv["firmware_validation"]["errors"].as_array().unwrap().iter().any(|e| e.as_str().unwrap().contains("power pin")));
    // remove the bad signal again and verify valid saved state
    let mut doc2 = doc.clone();
    doc2["signals"].as_array_mut().unwrap().pop();
    let body = serde_json::json!({"cmd": "update_firmware", "firmware": doc2}).to_string();
    let (_, resp) = http_request(port, "POST", "/api/command", Some(&body));
    let rv: Value = serde_json::from_str(&resp).unwrap();
    assert_eq!(rv["firmware_validation"]["ok"], true, "{resp}");
    let (_, state2) = http_request(port, "GET", "/api/state", None);
    let sv2: Value = serde_json::from_str(&state2).unwrap();
    assert_eq!(sv2["firmware_validation"]["ok"], true, "{state2}");
    assert_eq!(sv2["firmware"]["custom_code"], "// web custom");
    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&dir);
}


#[test]
fn schematic_blocks_cli_render_and_serve() {
    let dir = temp_dir("blocks");
    let project = dir.join("blinky");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(
        project.join("blinky.seda.json"),
        include_str!("../../../examples/blinky/blinky.seda.json"),
    )
    .unwrap();
    let (code, d0, err) = run(Some(&project), &["sch", "describe"]);
    assert_eq!(code, 0, "{err} {d0}");
    assert_eq!(d0["blocks"].as_array().unwrap().len(), 0);
    let pos_before: Vec<(String, f64, f64)> = d0["symbols"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| (s["reference"].as_str().unwrap().to_string(), s["x"].as_f64().unwrap(), s["y"].as_f64().unwrap()))
        .collect();
    let lab_before: Vec<(String, f64, f64)> = d0["labels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| (l["name"].as_str().unwrap().to_string(), l["x"].as_f64().unwrap(), l["y"].as_f64().unwrap()))
        .collect();
    let (_, nl0, _) = run(Some(&project), &["netlist"]);
    let net_sig = |nl: &Value| -> Vec<(String, Vec<(String, String)>)> {
        let mut v: Vec<(String, Vec<(String, String)>)> = nl["nets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| {
                let mut pins: Vec<(String, String)> = n["pins"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|p| (p["reference"].as_str().unwrap().to_string(), p["pin"].as_str().unwrap().to_string()))
                    .collect();
                pins.sort();
                (n["name"].as_str().unwrap().to_string(), pins)
            })
            .collect();
        v.sort();
        v
    };
    let before_sig = net_sig(&nl0);

    // Auto blocks + layout
    let (code, r, err) = run(Some(&project), &["sch", "block", "auto"]);
    assert_eq!(code, 0, "{err} {r}");
    assert_eq!(r["layout_applied"], true, "{r}");
    assert_eq!(r["block_count"], 3, "{r}");
    assert!(r.get("saved").is_some(), "{r}");
    let blocks = r["blocks"].as_array().unwrap();
    let names: Vec<&str> = blocks.iter().map(|b| b["name"].as_str().unwrap()).collect();
    assert_eq!(names, vec!["Power", "Controller", "Indicators"], "{r}");
    let syms = |i: usize| -> Vec<String> {
        blocks[i]["symbols"].as_array().unwrap().iter().map(|s| s.as_str().unwrap().to_string()).collect()
    };
    assert_eq!(syms(0), vec!["#FLG1", "#FLG2", "C1", "C2", "J1", "U1"]);
    assert_eq!(syms(1), vec!["U2"]);
    assert_eq!(syms(2), vec!["D1", "R1"]);
    for b in blocks {
        assert!(b["color"].as_str().unwrap().starts_with('#'));
        assert!(b["w"].as_f64().unwrap() > 30.0 && b["h"].as_f64().unwrap() > 20.0);
    }

    // Netlist unchanged; symbols and their pin labels moved; blocks visible in describe
    let (_, nl1, _) = run(Some(&project), &["netlist"]);
    assert_eq!(before_sig, net_sig(&nl1), "layout must preserve connectivity");
    let (_, d1, _) = run(Some(&project), &["sch", "describe"]);
    assert_eq!(d1["blocks"].as_array().unwrap().len(), 3);
    let moved_syms = d1["symbols"].as_array().unwrap().iter().filter(|s| {
        let r = s["reference"].as_str().unwrap();
        pos_before.iter().any(|(p, x, y)| p == r && ((s["x"].as_f64().unwrap() - x).abs() > 0.5 || (s["y"].as_f64().unwrap() - y).abs() > 0.5))
    }).count();
    assert!(moved_syms >= 7, "moved symbols: {moved_syms}");
    let moved_labels = d1["labels"].as_array().unwrap().iter().filter(|l| {
        let n = l["name"].as_str().unwrap();
        lab_before.iter().any(|(ln, x, y)| ln == n && ((l["x"].as_f64().unwrap() - x).abs() > 0.05 || (l["y"].as_f64().unwrap() - y).abs() > 0.05))
    }).count();
    assert!(moved_labels > 0, "pin labels must follow their symbols");

    // SVG + PDF render block frames and titles
    let svg_path = dir.join("sch.svg");
    let (code, rs, err) = run(Some(&project), &["sch", "render", "--out", svg_path.to_str().unwrap()]);
    assert_eq!(code, 0, "{err} {rs}");
    let svg = std::fs::read_to_string(&svg_path).unwrap();
    for marker in [">Power<", ">Controller<", ">Indicators<"] {
        assert!(svg.contains(marker), "svg missing block title {marker}");
    }
    assert_eq!(svg.matches("stroke-dasharray=\"1.6 0.9\"").count(), 3, "expected 3 block frames");
    let pdf_path = dir.join("sch.pdf");
    let (code, rp, err) = run(Some(&project), &["sch", "pdf", "--out", pdf_path.to_str().unwrap()]);
    assert_eq!(code, 0, "{err} {rp}");
    let pdf = std::fs::read(&pdf_path).unwrap();
    assert!(pdf.starts_with(b"%PDF-") && pdf.len() > 5000, "pdf bytes {}", pdf.len());

    // Save writes the blocks into the KiCad schematic mirror (.kicad_sch)
    let (code, sv, err) = run(Some(&project), &["save"]);
    assert_eq!(code, 0, "{err} {sv}");
    let ksch = std::fs::read_to_string(project.join("blinky.kicad_sch")).unwrap();
    assert_eq!(ksch.matches("(type dash)").count(), 3, "expected 3 dashed block rectangles in .kicad_sch");
    for marker in ["(text \"Power\"", "(text \"Controller\"", "(text \"Indicators\"", "(color 47 129 247 1)"] {
        assert!(ksch.contains(marker), "kicad_sch missing {marker}");
    }

    // Manual add / preserve custom / reset / remove / clear / no-layout
    let (code, a, err) = run(Some(&project), &["sch", "block", "add", "--name", "Custom", "--refs", "R1,D1", "--color", "#ff00aa"]);
    assert_eq!(code, 0, "{err} {a}");
    assert_eq!(a["block"]["symbols"], serde_json::json!(["D1", "R1"]));
    assert_eq!(a["block"]["color"], "#ff00aa");
    assert_eq!(a["block"]["custom"], true);
    assert_eq!(a["blocks"].as_array().unwrap().len(), 4);
    let (code, _, err) = run(Some(&project), &["sch", "block", "add", "--name", "custom", "--refs", "R1"]);
    assert_ne!(code, 0);
    assert!(err.contains("already exists"), "{err}");
    // auto preserves the user-defined block and lays it out with the automatic groups
    let (code, pa, err) = run(Some(&project), &["sch", "block", "auto", "--no-layout"]);
    assert_eq!(code, 0, "{err} {pa}");
    assert_eq!(pa["preserved_custom_blocks"], 1, "{pa}");
    assert_eq!(pa["block_count"], 3, "{pa}");
    let pnames: Vec<&str> = pa["blocks"].as_array().unwrap().iter().map(|b| b["name"].as_str().unwrap()).collect();
    assert_eq!(pnames, vec!["Custom", "Power", "Controller"], "{pa}");
    assert_eq!(pa["blocks"][0]["custom"], true);
    assert_eq!(pa["blocks"][0]["color"], "#ff00aa");
    // --reset discards custom blocks and rebuilds every group automatically
    let (code, rs, err) = run(Some(&project), &["sch", "block", "auto", "--reset", "--no-layout"]);
    assert_eq!(code, 0, "{err} {rs}");
    assert_eq!(rs["preserved_custom_blocks"], 0, "{rs}");
    assert_eq!(rs["reset_custom"], true, "{rs}");
    let rnames: Vec<&str> = rs["blocks"].as_array().unwrap().iter().map(|b| b["name"].as_str().unwrap()).collect();
    assert_eq!(rnames, vec!["Power", "Controller", "Indicators"], "{rs}");
    let (code, a2, err) = run(Some(&project), &["sch", "block", "add", "--name", "Custom", "--refs", "R1,D1"]);
    assert_eq!(code, 0, "{err} {a2}");
    let (code, rm, _) = run(Some(&project), &["sch", "block", "remove", "--name", "Custom"]);
    assert_eq!(code, 0);
    assert_eq!(rm["blocks"].as_array().unwrap().len(), 3);
    let (code, cl, _) = run(Some(&project), &["sch", "block", "clear"]);
    assert_eq!(code, 0);
    assert_eq!(cl["removed"], 3);
    assert_eq!(cl["blocks"].as_array().unwrap().len(), 0);
    let (code, nl, err) = run(Some(&project), &["sch", "block", "auto", "--no-layout"]);
    assert_eq!(code, 0, "{err} {nl}");
    assert_eq!(nl["layout_applied"], false);
    assert_eq!(nl["moved_symbols"], 0);
    assert_eq!(nl["block_count"], 3);

    // HTTP: clear + auto commands and state.schematic.blocks
    let project_s = project.to_string_lossy().to_string();
    let port = free_port_block(4);
    let mut serve_cmd = Command::new(BIN);
    strip_ai_env(&mut serve_cmd);
    let mut child = serve_cmd
        .args(["--project", &project_s, "serve", "--host", "127.0.0.1", "--port", &port.to_string(), "--no-open"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn seda serve");
    let mut ready = false;
    for _ in 0..50 {
        std::thread::sleep(Duration::from_millis(100));
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            let (st, body) = http_request(port, "GET", "/api/health", None);
            if st == 200 && body.contains("sEDA") {
                ready = true;
                break;
            }
        }
    }
    assert!(ready, "serve did not start");
    let (_, body) = http_request(port, "POST", "/api/command", Some(r#"{"cmd":"schematic_blocks_clear"}"#));
    let cv: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(cv["ok"], true, "{body}");
    assert_eq!(cv["removed"], 3, "{body}");
    assert!(cv.get("saved").is_some(), "{body}");
    let (_, body) = http_request(port, "POST", "/api/command", Some(r#"{"cmd":"schematic_blocks_auto","layout":false,"reset":true}"#));
    let av: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(av["ok"], true, "{body}");
    assert_eq!(av["layout_applied"], false, "{body}");
    assert_eq!(av["reset_custom"], true, "{body}");
    assert_eq!(av["block_count"], 3, "{body}");
    let (_, state) = http_request(port, "GET", "/api/state", None);
    let sv: Value = serde_json::from_str(&state).unwrap();
    assert_eq!(sv["schematic"]["blocks"].as_array().unwrap().len(), 3, "{state}");
    let bnames: Vec<&str> = sv["schematic"]["blocks"].as_array().unwrap().iter().map(|b| b["name"].as_str().unwrap()).collect();
    assert_eq!(bnames, vec!["Power", "Controller", "Indicators"]);
    assert_eq!(sv["schematic"]["blocks"][0]["custom"], false, "{state}");
    // Block Diagram tab API: non-mutating blocks + inter-block net connections.
    let (st, bd_body) = http_request(port, "GET", "/api/blockdiagram", None);
    assert_eq!(st, 200);
    let bd: Value = serde_json::from_str(&bd_body).unwrap();
    assert_eq!(bd["ok"], true, "{bd_body}");
    assert_eq!(bd["stats"]["blocks"], 3, "{bd_body}");
    let bd_names: Vec<&str> = bd["blocks"].as_array().unwrap().iter().map(|b| b["name"].as_str().unwrap()).collect();
    assert_eq!(bd_names, vec!["Power", "Controller", "Indicators"]);
    let conns = bd["connections"].as_array().unwrap();
    assert!(conns.iter().any(|c| (c["from"] == "Power" && c["to"] == "Controller") || (c["from"] == "Controller" && c["to"] == "Power") || (c["from"] == "Controller" && c["to"] == "Indicators") || (c["from"] == "Indicators" && c["to"] == "Controller")), "{bd_body}");
    // The endpoint must not modify the project.
    let (_, state2) = http_request(port, "GET", "/api/state", None);
    let sv2: Value = serde_json::from_str(&state2).unwrap();
    assert_eq!(sv2["schematic"]["blocks"].as_array().unwrap().len(), 3, "blockdiagram must not mutate project");
    // Interactive 3D mesh: binary header + triangle count matching payload size.
    let (st3, mesh) = http_request_bytes(port, "GET", "/api/model3d");
    assert_eq!(st3, 200);
    assert!(mesh.len() >= 12, "mesh too short: {}", mesh.len());
    assert_eq!(&mesh[..8], b"SEDA3D01");
    let tri_count = u32::from_le_bytes(mesh[8..12].try_into().unwrap()) as usize;
    assert!(tri_count > 0);
    assert_eq!(mesh.len(), 12 + tri_count * 3 * 16);
    // Model coverage API: totals must partition all board footprints.
    let (st4, mc_body) = http_request(port, "GET", "/api/modelcheck", None);
    assert_eq!(st4, 200);
    let mc: Value = serde_json::from_str(&mc_body).unwrap();
    let total = mc["total"].as_u64().unwrap();
    assert!(total > 0, "{mc_body}");
    let sum = ["resolved", "missing_file", "no_model", "board_only"]
        .iter()
        .map(|k| mc[*k].as_u64().unwrap())
        .sum::<u64>();
    assert_eq!(sum, total, "{mc_body}");
    assert!(mc["problems"].is_array(), "{mc_body}");
    // Model file upload: raw bytes saved under libs/3dmodels with a sanitized name.
    let stl = "solid tri\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid tri\n";
    let (st5, up_body) = http_request(port, "POST", "/api/upload-model?name=..%2F..%2Fmy%20model.stl", Some(stl));
    assert_eq!(st5, 200, "{up_body}");
    let up: Value = serde_json::from_str(&up_body).unwrap();
    assert_eq!(up["ok"], true, "{up_body}");
    assert_eq!(up["name"], "my_model.stl", "{up_body}");
    assert_eq!(up["model"], "${KIPRJMOD}/libs/3dmodels/my_model.stl", "{up_body}");
    assert_eq!(std::fs::read_to_string(project.join("libs").join("3dmodels").join("my_model.stl")).unwrap(), stl);
    // Invalid extension and empty body are rejected.
    let (st6, bad_body) = http_request(port, "POST", "/api/upload-model?name=evil.exe", Some("MZ"));
    assert_eq!(st6, 400, "{bad_body}");
    let bad: Value = serde_json::from_str(&bad_body).unwrap();
    assert_eq!(bad["ok"], false, "{bad_body}");
    let (st7, empty_body) = http_request(port, "POST", "/api/upload-model?name=empty.step", Some(""));
    assert_eq!(st7, 400, "{empty_body}");
    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn package_blocks_drc_failing_board_unless_allowed() {
    let dir = temp_dir("pkg-gate");
    let project = dir.join("p");
    let project_s = project.to_string_lossy().to_string();
    let (code, _, err) = run(None, &["new", &project_s, "--name", "gate"]);
    assert_eq!(code, 0, "{err}");
    // A track on a net with no pads has dangling endpoints -> native DRC fails.
    let (code, _, err) = run(
        Some(&project),
        &["board", "add-track", "--net", "X", "--layer", "F.Cu", "--points", "10,10;20,10"],
    );
    assert_eq!(code, 0, "{err}");
    let pkg = dir.join("pkg");
    let pkg_s = pkg.to_string_lossy().to_string();
    let (code, blocked, _) = run(Some(&project), &["package", "--out", &pkg_s]);
    assert_eq!(code, 2, "{blocked}");
    assert_eq!(blocked["ok"], false);
    assert!(
        blocked["error"].as_str().unwrap().contains("native DRC failed"),
        "{blocked}"
    );
    assert!(
        blocked["drc"]["failed_checks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["name"] == "dangling_tracks"),
        "{blocked}"
    );
    assert!(!pkg.join("manifest.json").exists(), "blocked package must not write outputs");

    let (code, allowed, err) = run(
        Some(&project),
        &["package", "--out", &pkg_s, "--allow-drc-errors"],
    );
    assert_eq!(code, 0, "{allowed} {err}");
    assert_eq!(allowed["ok"], true);
    assert_eq!(allowed["drc_ok"], false);
    assert!(
        allowed["drc_failed_checks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n == "dangling_tracks"),
        "{allowed}"
    );
    let manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(pkg.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["drc"]["ok"], false);
    assert!(
        manifest["drc"]["failed_checks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["name"] == "dangling_tracks")
    );
    assert!(
        manifest["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap().contains("--allow-drc-errors"))
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn save_preserves_existing_native_file_stem_when_name_differs() {
    let dir = temp_dir("stem");
    let project = dir.join("proj");
    let ps = project.to_string_lossy().to_string();
    let (code, _, err) = run(None, &["new", &ps, "--name", "orig", "--width", "60", "--height", "40"]);
    assert_eq!(code, 0, "{err}");
    let renamed = project.join("custom_stem.seda.json");
    std::fs::rename(project.join("orig.seda.json"), &renamed).unwrap();
    let (code, out, err) = run(Some(&project), &["save"]);
    assert_eq!(code, 0, "{err} {out}");
    assert!(renamed.exists(), "existing native file must be updated in place");
    assert!(
        !project.join("orig.seda.json").exists(),
        "save must not create a duplicate <name>.seda.json beside the existing file"
    );
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(&renamed).unwrap()).unwrap();
    assert_eq!(saved["name"], "orig");
    let files = out["files"].as_array().unwrap();
    assert!(
        files
            .iter()
            .any(|f| f.as_str().unwrap().ends_with("custom_stem.seda.json")),
        "{out}"
    );
}

#[cfg(windows)]
#[test]
fn gui_binary_project_argument_opens_explicit_project() {
    let dir = temp_dir("guiarg");
    let cwd = dir.join("empty");
    std::fs::create_dir_all(&cwd).unwrap();
    let home = dir.join("home");
    let project = dir.join("proj");
    let ps = project.to_string_lossy().to_string();
    let (code, _, err) = run(None, &["new", &ps, "--name", "guiproj", "--width", "60", "--height", "40"]);
    assert_eq!(code, 0, "{err}");
    assert!(project.join("guiproj.seda.json").is_file());
    let base_port = free_port_block(12);
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_seda-gui"));
    strip_ai_env(&mut cmd);
    cmd.current_dir(&cwd)
        .arg("--project")
        .arg(&project)
        .env("SEDA_HOME", &home)
        .env("SEDA_LAUNCH_PORT", base_port.to_string())
        .env("SEDA_GUI_AUTO_CLOSE_MS", "2500")
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = cmd.spawn().expect("spawn seda-gui --project");
    let mut port = None;
    for _ in 0..100 {
        for cand in base_port..base_port.saturating_add(8) {
            if std::net::TcpStream::connect(("127.0.0.1", cand)).is_ok() {
                let (st, body) = http_request(cand, "GET", "/api/health", None);
                if st == 200 && body.contains("sEDA") {
                    port = Some(cand);
                    break;
                }
            }
        }
        if port.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let port = port.expect("seda-gui --project did not start the editor server");
    let (st, state) = http_request(port, "GET", "/api/state", None);
    let mut status = None;
    for _ in 0..150 {
        if let Ok(Some(s)) = child.try_wait() {
            status = Some(s);
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    if status.is_none() {
        let _ = child.kill();
        let _ = child.wait();
    }
    assert_eq!(st, 200);
    assert!(state.contains("guiproj"), "gui state sample: {}", &state[..state.len().min(200)]);
    assert!(
        !home.join("demo").exists(),
        "explicit --project must not fall back to the demo project"
    );
    let status = status.expect("seda-gui did not exit after SEDA_GUI_AUTO_CLOSE_MS");
    assert!(status.success(), "seda-gui exit status: {status:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn board_set_model_assigns_transform_checks_and_clears() {
    let dir = temp_dir("setmodel");
    let project = dir.join("p");
    let project_s = project.to_string_lossy().to_string();
    let (code, _, err) = run(None, &["new", &project_s, "--name", "mdl"]);
    assert_eq!(code, 0, "{err}");
    let (code, _, err) = run(
        Some(&project),
        &["board", "add-footprint", "--part", "MountingHole_3.2mm", "--ref", "H1", "--x", "50", "--y", "30"],
    );
    assert_eq!(code, 0, "{err}");
    let (code, r, err) = run(
        Some(&project),
        &[
            "board", "set-model", "H1",
            "--model", "${KIPRJMOD}/libs/3dmodels/hole.step",
            "--offset", "0.1,-0.2,0.3",
            "--rotate", "0,0,90",
            "--scale", "2,1,1",
        ],
    );
    assert_eq!(code, 0, "{err} {r}");
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["model"], "${KIPRJMOD}/libs/3dmodels/hole.step", "{r}");
    assert_eq!(r["offset"], serde_json::json!([0.1, -0.2, 0.3]), "{r}");
    assert_eq!(r["rotation"], serde_json::json!([0.0, 0.0, 90.0]), "{r}");
    assert_eq!(r["scale"], serde_json::json!([2.0, 1.0, 1.0]), "{r}");
    let native = std::fs::read_to_string(project.join("mdl.seda.json")).unwrap();
    let doc: Value = serde_json::from_str(&native).unwrap();
    let fp = doc["board"]["footprints"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["reference"] == "H1")
        .unwrap();
    assert_eq!(fp["model_scale_xyz"], serde_json::json!([2.0, 1.0, 1.0]), "{fp}");
    assert_eq!(fp["model_offset"], serde_json::json!([0.1, -0.2, 0.3]), "{fp}");
    let (code, mc, _) = run(Some(&project), &["board", "model-check"]);
    assert_eq!(code, 2, "{mc}");
    let probs = mc["problems"].as_array().unwrap();
    assert_eq!(probs.len(), 1, "{mc}");
    assert_eq!(probs[0]["reference"], "H1", "{mc}");
    assert_eq!(probs[0]["status"], "missing_file", "{mc}");
    let (code, r, err) = run(Some(&project), &["board", "set-model", "H1", "--scale", "1,1,1"]);
    assert_eq!(code, 0, "{err} {r}");
    assert_eq!(r["scale"], serde_json::json!([1.0, 1.0, 1.0]), "{r}");
    let (code, _, err) = run(Some(&project), &["board", "set-model", "H1", "--scale=-1,1,1"]);
    assert_ne!(code, 0, "negative scale must fail");
    assert!(err.to_ascii_lowercase().contains("positive"), "{err}");
    let (code, _, err) = run(Some(&project), &["board", "set-model", "H1", "--offset", "1,2"]);
    assert_ne!(code, 0, "bad offset must fail");
    assert!(err.to_ascii_lowercase().contains("offset"), "{err}");
    let (code, r, err) = run(Some(&project), &["board", "set-model", "H1", "--clear"]);
    assert_eq!(code, 0, "{err} {r}");
    assert!(r["model"].is_null(), "{r}");
    assert_eq!(r["offset"], serde_json::json!([0.0, 0.0, 0.0]), "{r}");
    assert_eq!(r["rotation"], serde_json::json!([0.0, 0.0, 0.0]), "{r}");
    assert_eq!(r["scale"], serde_json::json!([1.0, 1.0, 1.0]), "{r}");
    let (code, _, err) = run(Some(&project), &["board", "set-model", "H1", "--clear", "--offset", "1,2,3"]);
    assert_ne!(code, 0, "clear combined with fields must fail");
    assert!(err.to_ascii_lowercase().contains("clear"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn board_image_engine_option_native_and_invalid() {
    let dir = temp_dir("imgengine");
    let project = dir.join("p");
    let project_s = project.to_string_lossy().to_string();
    let (code, _, err) = run(None, &["new", &project_s, "--name", "img"]);
    assert_eq!(code, 0, "{err}");
    let out = dir.join("native3d.png");
    let (code, r, err) = run(
        Some(&project),
        &["board", "image", "--view", "3d", "--engine", "native", "--width", "320", "--height", "240", "--out", out.to_str().unwrap()],
    );
    assert_eq!(code, 0, "{err} {r}");
    assert_eq!(r["engine"], "native", "{r}");
    let bytes = std::fs::read(&out).unwrap();
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
    let out2 = dir.join("native3d_view.png");
    let (code, r2, err) = run(
        Some(&project),
        &["board", "image", "--view", "3d", "--engine", "native", "--width", "320", "--height", "240", "--yaw", "20", "--pitch", "35", "--out", out2.to_str().unwrap()],
    );
    assert_eq!(code, 0, "{err} {r2}");
    assert!((r2["yaw"].as_f64().unwrap() - 20.0).abs() < 1e-3, "{r2}");
    assert!((r2["pitch"].as_f64().unwrap() - 35.0).abs() < 1e-3, "{r2}");
    let bytes2 = std::fs::read(&out2).unwrap();
    assert_eq!(&bytes2[..8], b"\x89PNG\r\n\x1a\n");
    assert_ne!(bytes, bytes2, "camera angles must change rendered output");
    let (code, _, err) = run(
        Some(&project),
        &["board", "image", "--view", "3d", "--engine", "native", "--yaw", "NaN", "--out", dir.join("badview.png").to_str().unwrap()],
    );
    assert_ne!(code, 0, "non-finite angle must fail");
    assert!(err.to_ascii_lowercase().contains("invalid --yaw"), "{err}");
    let (code, _, err) = run(
        Some(&project),
        &["board", "image", "--view", "3d", "--engine", "bogus", "--out", dir.join("bogus.png").to_str().unwrap()],
    );
    assert_ne!(code, 0, "unknown engine must fail");
    assert!(err.to_ascii_lowercase().contains("unknown image engine"), "{err}");
    let (code, mc, err) = run(Some(&project), &["board", "model-check"]);
    assert_eq!(code, 0, "empty project has no missing models: {err} {mc}");
    assert_eq!(mc["total"], 0, "{mc}");
    let _ = std::fs::remove_dir_all(&dir);
}
