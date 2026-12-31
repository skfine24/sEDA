//! `seda-routing serve` — local, dependency-free HTTP server for the embedded 3D viewer.
//!
//! The viewer HTML/JS/WebGL is embedded in the binary (`include_str!`), so the
//! single-file distribution keeps working with no external assets or network.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use clap::Args;
use serde_json::{json, Value};
use seda_routing_core::Board;

const VIEWER_HTML: &str = include_str!("../assets/viewer.html");

#[derive(Args)]
pub struct ServeArgs {
    /// Board file to display.
    pub board: PathBuf,
    /// Directory with <stem>.placement.json / .route.json / .validation.json.
    #[arg(long)]
    pub plans: Option<PathBuf>,
    #[arg(long, default_value_t = 8765)]
    pub port: u16,
    /// Do not open the default browser automatically.
    #[arg(long)]
    pub no_open: bool,
}

struct State {
    board: Board,
    board_path: PathBuf,
    plans_dir: Option<PathBuf>,
    placement: Option<PathBuf>,
    route: Option<PathBuf>,
    validation: Option<PathBuf>,
}

fn read_json_opt(path: &Option<PathBuf>) -> Value {
    let Some(p) = path else {
        return Value::Null;
    };
    match std::fs::read_to_string(p) {
        Ok(text) => {
            let text = text.trim_start_matches('\u{feff}');
            serde_json::from_str(text).unwrap_or_else(|e| {
                json!({"error": format!("invalid JSON in {}: {e}", p.display())})
            })
        }
        Err(_) => Value::Null,
    }
}

fn state_json(state: &State) -> Vec<u8> {
    let body = json!({
        "board_path": state.board_path.to_string_lossy(),
        "plans_dir": state.plans_dir.as_ref().map(|p| p.to_string_lossy().to_string()),
        "board": state.board,
        "placement": read_json_opt(&state.placement),
        "route": read_json_opt(&state.route),
        "validation": read_json_opt(&state.validation),
    });
    serde_json::to_vec(&body).unwrap_or_else(|_| b"{}".to_vec())
}

fn respond(stream: &mut TcpStream, status: &str, content_type: &str, body: &[u8]) {
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

fn handle(mut stream: TcpStream, state: Arc<State>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut buf = [0u8; 4096];
    let Ok(n) = stream.read(&mut buf) else {
        return;
    };
    let req = String::from_utf8_lossy(&buf[..n]);
    let Some(first) = req.lines().next() else {
        return;
    };
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("");
    let raw_path = parts.next().unwrap_or("/");
    let path = raw_path.split('?').next().unwrap_or("/");
    if method != "GET" && method != "HEAD" {
        respond(&mut stream, "405 Method Not Allowed", "text/plain; charset=utf-8", b"GET only");
        return;
    }
    match path {
        "/" | "/index.html" => respond(
            &mut stream,
            "200 OK",
            "text/html; charset=utf-8",
            VIEWER_HTML.as_bytes(),
        ),
        "/api/state" => {
            let body = state_json(&state);
            respond(&mut stream, "200 OK", "application/json; charset=utf-8", &body);
        }
        "/favicon.ico" => respond(&mut stream, "204 No Content", "image/x-icon", b""),
        _ => respond(&mut stream, "404 Not Found", "text/plain; charset=utf-8", b"not found"),
    }
}

fn open_browser(url: &str) {
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn();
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

fn plan_path(dir: &Path, stem: &str, suffix: &str) -> Option<PathBuf> {
    let p = dir.join(format!("{stem}.{suffix}.json"));
    if p.is_file() {
        Some(p)
    } else {
        None
    }
}

pub fn cmd_serve(args: ServeArgs) -> i32 {
    let board = match seda_routing_kicad::parse_board_file(&args.board) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("error: {e}");
            return 1;
        }
    };
    let board_path = std::fs::canonicalize(&args.board).unwrap_or(args.board.clone());
    let stem = board_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("board")
        .to_string();
    let plans_dir = args
        .plans
        .as_ref()
        .map(|p| std::fs::canonicalize(p).unwrap_or_else(|_| p.clone()));
    let (placement, route, validation) = match &plans_dir {
        Some(dir) => (
            plan_path(dir, &stem, "placement"),
            plan_path(dir, &stem, "route"),
            plan_path(dir, &stem, "validation"),
        ),
        None => (None, None, None),
    };
    let addr = format!("127.0.0.1:{}", args.port);
    let listener = match TcpListener::bind(&addr) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("error: cannot bind {addr}: {e}");
            return 1;
        }
    };
    // With --port 0 the OS picks a free port; report the actual bound address.
    let local = listener
        .local_addr()
        .map(|a| a.to_string())
        .unwrap_or_else(|_| addr.clone());
    let url = format!("http://{local}/");
    let state = Arc::new(State {
        board,
        board_path,
        plans_dir,
        placement,
        route,
        validation,
    });
    eprintln!("sEDA-Routing 3D viewer: {url}");
    eprintln!(
        "  board: {} | plan files: {}",
        state.board_path.display(),
        state.route.as_ref().map(|_| "route").unwrap_or("none")
    );
    eprintln!("  Ctrl+C to stop");
    if !args.no_open {
        open_browser(&url);
    }
    for stream in listener.incoming() {
        match stream {
            Ok(s) => {
                let st = Arc::clone(&state);
                std::thread::spawn(move || handle(s, st));
            }
            Err(_) => continue,
        }
    }
    0
}
