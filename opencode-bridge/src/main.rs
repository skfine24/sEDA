use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

#[derive(Clone)]
struct Config {
    host: String,
    port: u16,
    project: PathBuf,
    opencode: Option<PathBuf>,
    agent: String,
    model: Option<String>,
    token: Option<String>,
    model_id: String,
    init_project: bool,
}

#[derive(Default)]
struct SessionState {
    session_id: Option<String>,
    last_user_count: usize,
}

fn usage() -> &'static str {
    "opencode-bridge 0.1.74\n\nUsage:\n  opencode-bridge [OPTIONS]\n\nOptions:\n  --host <HOST>          Listen host (default 127.0.0.1)\n  --port <PORT>          Listen port (default 8790)\n  --project <DIR>        sEDA project directory (default current directory)\n  --opencode <PATH>      opencode/opencode-cli executable (default PATH / OPENCODE_BIN)\n  --agent <NAME>         OpenCode agent (default seda)\n  --model <PROVIDER/MODEL>  Optional OpenCode model override\n  --token <TOKEN>        Optional bearer token required by /v1/*\n  --init-project         Install project-local .opencode/opencode.json (seda agent) + seda-cli skill\n  --help, -h             Show this help\n  --version, -V          Show version\n\nEndpoints:\n  GET  /health\n  GET  /v1/models\n  POST /v1/chat/completions   (OpenAI-compatible; stream true/false)\n"
}

fn parse_args() -> Result<Config, String> {
    let mut host = "127.0.0.1".to_string();
    let mut port: u16 = 8790;
    let mut project = std::env::current_dir().map_err(|e| e.to_string())?;
    let mut opencode: Option<PathBuf> = None;
    let mut agent = "seda".to_string();
    let mut model: Option<String> = None;
    let mut token: Option<String> = None;
    let mut init_project = false;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--host" => host = args.next().ok_or("missing value for --host")?,
            "--port" => port = args.next().ok_or("missing value for --port")?.parse().map_err(|_| "invalid --port")?,
            "--project" => project = PathBuf::from(args.next().ok_or("missing value for --project")?),
            "--opencode" => opencode = Some(PathBuf::from(args.next().ok_or("missing value for --opencode")?)),
            "--agent" => agent = args.next().ok_or("missing value for --agent")?,
            "--model" => model = Some(args.next().ok_or("missing value for --model")?),
            "--token" => token = Some(args.next().ok_or("missing value for --token")?),
            "--init-project" => init_project = true,
            "--help" | "-h" => {
                print!("{}", usage());
                std::process::exit(0);
            }
            "--version" | "-V" => {
                println!("opencode-bridge {}", env!("CARGO_PKG_VERSION"));
                std::process::exit(0);
            }
            other => return Err(format!("unknown option: {other}\n\n{}", usage())),
        }
    }
    if !project.is_dir() {
        return Err(format!("project directory not found: {}", project.display()));
    }
    project = std::fs::canonicalize(&project).unwrap_or(project);
    #[cfg(windows)]
    {
        if let Some(stripped) = project.to_string_lossy().strip_prefix(r"\\?\") {
            project = PathBuf::from(stripped);
        }
    }
    let model_id = format!("opencode/{agent}");
    Ok(Config { host, port, project, opencode, agent, model, token, model_id, init_project })
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn strip_win_prefix(p: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(s) = p.to_string_lossy().strip_prefix(r"\\?\") {
            return PathBuf::from(s);
        }
    }
    p
}

fn bundled_skill_dir() -> Result<PathBuf, String> {
    if let Ok(v) = std::env::var("OPENCODE_BRIDGE_SKILLS") {
        let p = PathBuf::from(v.trim());
        if p.join("SKILL.md").is_file() {
            return Ok(strip_win_prefix(std::fs::canonicalize(&p).unwrap_or(p)));
        }
        let sub = p.join("seda-cli");
        if sub.join("SKILL.md").is_file() {
            return Ok(strip_win_prefix(std::fs::canonicalize(&sub).unwrap_or(sub)));
        }
    }
    let mut cands: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            cands.push(dir.join("skills").join("seda-cli"));
            if let Some(grand) = dir.parent().and_then(|d| d.parent()) {
                cands.push(grand.join("skills").join("seda-cli"));
            }
        }
    }
    cands.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("skills").join("seda-cli"));
    for c in cands {
        if c.join("SKILL.md").is_file() {
            return Ok(strip_win_prefix(std::fs::canonicalize(&c).unwrap_or(c)));
        }
    }
    Err("bundled skills/seda-cli/SKILL.md not found (set OPENCODE_BRIDGE_SKILLS or pass a packaged build)".into())
}

fn init_project_agent(cfg: &Config) -> Result<Value, String> {
    let open_dir = cfg.project.join(".opencode");
    let cfg_path = open_dir.join("opencode.json");
    if cfg_path.is_file() {
        return Ok(json!({
            "ok": true,
            "already_exists": true,
            "config": cfg_path,
            "message": ".opencode/opencode.json already exists; left unchanged"
        }));
    }
    let skill_src = bundled_skill_dir()?;
    let skill_dst = open_dir.join("skills").join("seda-cli");
    std::fs::create_dir_all(&skill_dst).map_err(|e| format!("cannot create {}: {e}", skill_dst.display()))?;
    for entry in std::fs::read_dir(&skill_src).map_err(|e| e.to_string())?.flatten() {
        let p = entry.path();
        if p.is_file() {
            std::fs::copy(&p, skill_dst.join(entry.file_name())).map_err(|e| e.to_string())?;
        }
    }
    let skills_dir = open_dir.join("skills");
    let skills_abs = strip_win_prefix(std::fs::canonicalize(&skills_dir).unwrap_or(skills_dir));
    let agent = json!({
        "description": "sEDA assistant - drives sEDA through the seda CLI and seda-cli skill",
        "mode": "primary",
        "permissions": [
            {"action": "*", "resource": "*", "effect": "deny"},
            {"action": "read", "resource": "*", "effect": "allow"},
            {"action": "glob", "resource": "*", "effect": "allow"},
            {"action": "grep", "resource": "*", "effect": "allow"},
            {"action": "skill", "resource": "*", "effect": "allow"},
            {"action": "shell", "resource": "*", "effect": "allow"}
        ]
    });
    let doc = json!({
        "agents": { cfg.agent.clone(): agent },
        "skills": [skills_abs.to_string_lossy()]
    });
    let text = serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())?;
    std::fs::write(&cfg_path, text).map_err(|e| format!("cannot write {}: {e}", cfg_path.display()))?;
    Ok(json!({
        "ok": true,
        "created": true,
        "config": cfg_path,
        "skill": skill_dst.join("SKILL.md"),
        "agent": cfg.agent
    }))
}

fn find_on_path(names: &[&str]) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        for name in names {
            let p = dir.join(name);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

fn resolve_opencode(override_path: Option<&Path>) -> Result<PathBuf, String> {
    if let Some(p) = override_path {
        if p.is_file() {
            return Ok(p.to_path_buf());
        }
        return Err(format!("opencode executable not found: {}", p.display()));
    }
    if let Ok(v) = std::env::var("OPENCODE_BIN") {
        let p = PathBuf::from(v.trim());
        if !v.trim().is_empty() && p.is_file() {
            return Ok(p);
        }
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    #[cfg(windows)]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            candidates.push(PathBuf::from(&local).join("Programs").join("@opencode-aidesktop").join("opencode-cli.exe"));
        }
        if let Some(appdata) = std::env::var_os("APPDATA") {
            candidates.push(PathBuf::from(&appdata).join("npm").join("opencode.cmd"));
        }
        if let Some(p) = find_on_path(&["opencode-cli.exe", "opencode.exe", "opencode.cmd"]) {
            candidates.push(p);
        }
    }
    #[cfg(not(windows))]
    {
        if let Some(p) = find_on_path(&["opencode"]) {
            candidates.push(p);
        }
    }
    for p in candidates {
        if p.is_file() {
            return Ok(p);
        }
    }
    Err("opencode executable not found (pass --opencode, set OPENCODE_BIN, or install OpenCode)".into())
}

fn make_opencode_command(cfg: &Config, args: &[String]) -> Result<Command, String> {
    let exe = resolve_opencode(cfg.opencode.as_deref())?;
    let mut cmd = if cfg!(windows) && exe.extension().and_then(|e| e.to_str()).map(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat")).unwrap_or(false) {
        let mut c = Command::new("cmd");
        c.arg("/C").arg(&exe);
        c
    } else {
        Command::new(&exe)
    };
    cmd.args(args);
    cmd.current_dir(&cfg.project);
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    Ok(cmd)
}

fn read_http_request(stream: &mut TcpStream) -> Result<(String, String, HashMap<String, String>, Vec<u8>), String> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
    let mut buf: Vec<u8> = Vec::new();
    let mut tmp = [0u8; 8192];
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
        if buf.len() > 256 * 1024 {
            return Err("request headers too large".into());
        }
    }
    let head = String::from_utf8_lossy(&buf[..header_end]);
    let mut lines = head.split("\r\n");
    let first = lines.next().unwrap_or("");
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let path = parts.next().unwrap_or("/").to_string();
    let mut headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    let content_len: usize = headers.get("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
    if content_len > 32 * 1024 * 1024 {
        return Err("request body too large".into());
    }
    let mut body = buf[header_end..].to_vec();
    while body.len() < content_len {
        let n = stream.read(&mut tmp).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
    }
    body.truncate(content_len);
    Ok((method, path, headers, body))
}

fn write_response(stream: &mut TcpStream, status: u16, content_type: &str, body: &[u8]) {
    let reason = match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        405 => "Method Not Allowed",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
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

fn json_response(stream: &mut TcpStream, status: u16, v: Value) {
    write_response(stream, status, "application/json; charset=utf-8", v.to_string().as_bytes());
}

fn start_sse(stream: &mut TcpStream) -> bool {
    let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n";
    stream.write_all(head.as_bytes()).is_ok() && stream.flush().is_ok()
}

fn sse_chunk(id: &str, model: &str, created: u64, delta: Value, finish: Option<&str>) -> String {
    let v = json!({
        "id": id,
        "object": "chat.completion.chunk",
        "created": created,
        "model": model,
        "choices": [{"index": 0, "delta": delta, "finish_reason": finish}]
    });
    format!("data: {}\n\n", v)
}

fn flatten_content(v: &Value) -> String {
    if let Some(s) = v.as_str() {
        return s.to_string();
    }
    if let Some(arr) = v.as_array() {
        return arr
            .iter()
            .filter_map(|part| {
                part.get("text")
                    .and_then(|t| t.as_str())
                    .or_else(|| part.as_str())
            })
            .collect::<Vec<_>>()
            .join("\n");
    }
    String::new()
}

fn extract_user_prompt(body: &Value, _cfg: &Config) -> Result<(String, bool), String> {
    let messages = body
        .get("messages")
        .and_then(|m| m.as_array())
        .ok_or("messages must be an array")?;
    let users: Vec<(usize, String)> = messages
        .iter()
        .enumerate()
        .filter(|(_, m)| m.get("role").and_then(|r| r.as_str()) == Some("user"))
        .map(|(i, m)| (i, flatten_content(m.get("content").unwrap_or(&Value::Null))))
        .collect();
    let (last_idx, last_user) = users.last().cloned().ok_or("messages must include a user message")?;
    if last_user.trim().is_empty() {
        return Err("last user message is empty".into());
    }
    Ok((last_user, users.len() == 1 || last_idx == 0))
}

fn handle_chat(stream: &mut TcpStream, cfg: &Config, state: &Arc<Mutex<SessionState>>, body: &Value, headers: &HashMap<String, String>) {
    if let Some(expected) = &cfg.token {
        let got = headers.get("authorization").and_then(|v| v.strip_prefix("Bearer ")).unwrap_or("");
        if got != expected {
            json_response(stream, 401, json!({"error": {"message": "unauthorized", "type": "auth_error"}}));
            return;
        }
    }
    let stream_mode = body.get("stream").and_then(|v| v.as_bool()).unwrap_or(false);
    let model_name = body.get("model").and_then(|v| v.as_str()).unwrap_or(&cfg.model_id).to_string();
    let (last_user, single_user) = match extract_user_prompt(body, cfg) {
        Ok(v) => v,
        Err(e) => {
            json_response(stream, 400, json!({"error": {"message": e, "type": "invalid_request_error"}}));
            return;
        }
    };
    let user_count = body.get("messages").and_then(|m| m.as_array()).map(|a| a.iter().filter(|x| x.get("role").and_then(|r| r.as_str()) == Some("user")).count()).unwrap_or(1);
    let (use_session, new_session) = {
        let mut st = state.lock().unwrap();
        let new_session = single_user || st.session_id.is_none() || user_count < st.last_user_count;
        let use_session = if new_session { None } else { st.session_id.clone() };
        if new_session {
            st.session_id = None;
        }
        st.last_user_count = user_count;
        (use_session, new_session)
    };
    let prompt = if new_session {
        let mut p = String::new();
        // Keep a short system message for generic clients; sEDA's large compiled context is
        // intentionally omitted because the OpenCode agent reads the project through the sEDA CLI skill.
        if let Some(messages) = body.get("messages").and_then(|m| m.as_array()) {
            for m in messages {
                if m.get("role").and_then(|r| r.as_str()) == Some("system") {
                    let s = flatten_content(m.get("content").unwrap_or(&Value::Null));
                    if !s.trim().is_empty() && s.len() <= 4000 && !s.contains("read-only project tools") {
                        p.push_str(&s);
                        p.push_str("\n\n");
                    }
                }
            }
        }
        p.push_str("[sEDA OpenCode bridge]\n");
        p.push_str(&format!("Project directory: {}\n", cfg.project.display()));
        p.push_str("Use the seda-cli skill and the `seda` CLI for any sEDA project inspection or edits. Do not edit native project JSON or KiCad files directly.\n\n");
        p.push_str(&last_user);
        p
    } else {
        last_user
    };
    if prompt.chars().count() > 24000 {
        json_response(stream, 400, json!({"error": {"message": "prompt is too long for opencode run argument (limit 24000 chars)", "type": "invalid_request_error"}}));
        return;
    }

    let mut args: Vec<String> = vec!["run".into(), "--format".into(), "json".into()];
    if !cfg.agent.trim().is_empty() {
        args.push("--agent".into());
        args.push(cfg.agent.clone());
    }
    if let Some(m) = &cfg.model {
        args.push("--model".into());
        args.push(m.clone());
    }
    if let Some(sid) = &use_session {
        args.push("--session".into());
        args.push(sid.clone());
    } else {
        args.push("--title".into());
        args.push("sEDA AI".into());
    }
    args.push(prompt);

    let mut cmd = match make_opencode_command(cfg, &args) {
        Ok(c) => c,
        Err(e) => {
            json_response(stream, 502, json!({"error": {"message": e, "type": "bridge_error"}}));
            return;
        }
    };
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            json_response(stream, 502, json!({"error": {"message": format!("cannot start opencode: {e}"), "type": "bridge_error"}}));
            return;
        }
    };
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let err_handle = stderr.map(|pipe| {
        std::thread::spawn(move || {
            let mut s = String::new();
            let mut r = BufReader::new(pipe);
            let _ = r.read_to_string(&mut s);
            s
        })
    });

    let created = now_secs();
    let completion_id = format!("chatcmpl-{}", created);
    let mut full_text = String::new();
    let mut stream_ok = true;
    if stream_mode {
        stream_ok = start_sse(stream);
        if stream_ok {
            let _ = stream.write_all(sse_chunk(&completion_id, &model_name, created, json!({"role": "assistant"}), None).as_bytes());
            let _ = stream.flush();
        }
    }

    let mut saw_text = false;
    let mut oc_error: Option<String> = None;
    if let Some(out) = stdout {
        let reader = BufReader::new(out);
        for line in reader.lines() {
            let line = match line {
                Ok(l) => l,
                Err(_) => break,
            };
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let ev: Value = match serde_json::from_str(line) {
                Ok(v) => v,
                Err(_) => continue,
            };
            if let Some(sid) = ev.get("sessionID").and_then(|s| s.as_str()) {
                if !sid.is_empty() {
                    if let Ok(mut st) = state.lock() {
                        st.session_id = Some(sid.to_string());
                    }
                }
            }
            let typ = ev.get("type").and_then(|t| t.as_str()).unwrap_or("");
            match typ {
                "text" => {
                    if let Some(text) = ev.pointer("/part/text").and_then(|t| t.as_str()) {
                        if !text.is_empty() {
                            saw_text = true;
                            if stream_mode {
                                if stream_ok {
                                    let delta = json!({"content": text});
                                    if stream.write_all(sse_chunk(&completion_id, &model_name, created, delta, None).as_bytes()).is_err() {
                                        stream_ok = false;
                                    }
                                    let _ = stream.flush();
                                }
                            } else {
                                full_text.push_str(text);
                            }
                        }
                    }
                }
                "tool_use" => {
                    if stream_mode && stream_ok {
                        let tool = ev.pointer("/part/tool").and_then(|x| x.as_str()).unwrap_or("tool");
                        let status = ev.pointer("/part/state/status").and_then(|x| x.as_str()).unwrap_or("");
                        let label = if status.is_empty() {
                            format!("OpenCode: {tool}")
                        } else {
                            format!("OpenCode: {tool} ({status})")
                        };
                        let delta = json!({"seda_progress": label});
                        if stream.write_all(sse_chunk(&completion_id, &model_name, created, delta, None).as_bytes()).is_err() {
                            stream_ok = false;
                        }
                        let _ = stream.flush();
                    }
                }
                "error" => {
                    let msg = ev.get("error").map(|e| e.to_string()).unwrap_or_else(|| "opencode error".to_string());
                    oc_error = Some(msg);
                }
                _ => {}
            }
        }
    }
    let status = child.wait();
    let stderr_text = err_handle.and_then(|h| h.join().ok()).unwrap_or_default();
    let ok = status.as_ref().map(|s| s.success()).unwrap_or(false);
    if !ok && !saw_text && oc_error.is_none() {
        oc_error = Some(format!("opencode exited with error: {}", stderr_text.trim()));
    }
    if let Some(err) = &oc_error {
        if stream_mode {
            if stream_ok && !saw_text {
                let delta = json!({"content": format!("[opencode-bridge error] {err}")});
                let _ = stream.write_all(sse_chunk(&completion_id, &model_name, created, delta, None).as_bytes());
            }
        } else if !saw_text {
            json_response(stream, 502, json!({"error": {"message": err, "type": "bridge_error"}}));
            return;
        }
    }
    if stream_mode {
        if stream_ok {
            let _ = stream.write_all(sse_chunk(&completion_id, &model_name, created, json!({}), Some("stop")).as_bytes());
            let _ = stream.write_all(b"data: [DONE]\n\n");
            let _ = stream.flush();
        }
    } else {
        if !saw_text {
            json_response(stream, 502, json!({"error": {"message": "opencode returned no text", "type": "bridge_error"}}));
            return;
        }
        let resp = json!({
            "id": completion_id,
            "object": "chat.completion",
            "created": created,
            "model": model_name,
            "choices": [{
                "index": 0,
                "message": {"role": "assistant", "content": full_text},
                "finish_reason": "stop"
            }],
            "usage": {"prompt_tokens": 0, "completion_tokens": 0, "total_tokens": 0}
        });
        json_response(stream, 200, resp);
    }
}

fn handle_client(mut stream: TcpStream, cfg: Config, state: Arc<Mutex<SessionState>>) {
    let (method, path, headers, body) = match read_http_request(&mut stream) {
        Ok(v) => v,
        Err(_) => return,
    };
    let path_only = path.split('?').next().unwrap_or("/");
    if method == "OPTIONS" {
        write_response(&mut stream, 204, "text/plain", &[]);
        return;
    }
    if method == "GET" && (path_only == "/health" || path_only == "/") {
        json_response(&mut stream, 200, json!({
            "ok": true,
            "service": "opencode-bridge",
            "version": env!("CARGO_PKG_VERSION"),
            "project": cfg.project,
            "agent": cfg.agent,
            "model": cfg.model,
        }));
    } else if method == "GET" && path_only == "/v1/models" {
        if let Some(expected) = &cfg.token {
            let got = headers.get("authorization").and_then(|v| v.strip_prefix("Bearer ")).unwrap_or("");
            if got != expected {
                json_response(&mut stream, 401, json!({"error": {"message": "unauthorized", "type": "auth_error"}}));
                return;
            }
        }
        let mut data = vec![json!({
            "id": cfg.model_id,
            "object": "model",
            "created": 0,
            "owned_by": "opencode-bridge"
        })];
        if let Some(m) = &cfg.model {
            data.push(json!({"id": m, "object": "model", "created": 0, "owned_by": "opencode"}));
        }
        json_response(&mut stream, 200, json!({"object": "list", "data": data}));
    } else if method == "POST" && path_only == "/v1/chat/completions" {
        match serde_json::from_slice::<Value>(&body) {
            Ok(v) => handle_chat(&mut stream, &cfg, &state, &v, &headers),
            Err(e) => json_response(&mut stream, 400, json!({"error": {"message": format!("invalid JSON: {e}"), "type": "invalid_request_error"}})),
        }
    } else {
        json_response(&mut stream, 404, json!({"error": {"message": "not found", "type": "not_found"}}));
    }
}

fn main() {
    let cfg = match parse_args() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(2);
        }
    };
    if cfg.init_project {
        match init_project_agent(&cfg) {
            Ok(v) => {
                println!("{}", v);
                return;
            }
            Err(e) => {
                eprintln!("error: {e}");
                std::process::exit(1);
            }
        }
    }
    let addr = format!("{}:{}", cfg.host, cfg.port);
    let listener = match TcpListener::bind(&addr) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("error: cannot bind {addr}: {e}");
            std::process::exit(1);
        }
    };
    let state = Arc::new(Mutex::new(SessionState::default()));
    println!(
        "{}",
        json!({
            "ok": true,
            "service": "opencode-bridge",
            "version": env!("CARGO_PKG_VERSION"),
            "listen": format!("http://{}", addr),
            "base_url": format!("http://{}/v1", addr),
            "project": cfg.project,
            "agent": cfg.agent,
            "opencode": resolve_opencode(cfg.opencode.as_deref()).ok()
        })
    );
    for incoming in listener.incoming() {
        match incoming {
            Ok(stream) => {
                let c = cfg.clone();
                let st = state.clone();
                std::thread::spawn(move || handle_client(stream, c, st));
            }
            Err(e) => eprintln!("warning: connection failed: {e}"),
        }
    }
}
