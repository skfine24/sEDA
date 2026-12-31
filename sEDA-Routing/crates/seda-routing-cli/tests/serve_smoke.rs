//! Integration test for `seda-routing serve`: starts the embedded viewer server on an
//! OS-assigned port and checks the HTML and state endpoints.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

const BOARD: &str = r#"(kicad_pcb
  (version 20241229)
  (generator "pcbnew")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 1 "N1")
  (gr_rect (start 0 0) (end 10 10) (layer "Edge.Cuts"))
  (footprint "T:X" (layer "F.Cu") (at 5 5) (property "Reference" "U1")
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 1 "N1"))
  )
)"#;

fn http_get(addr: &str, path: &str) -> String {
    let mut stream = TcpStream::connect(addr).expect("connect to viewer server");
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut out = String::new();
    stream.read_to_string(&mut out).unwrap();
    out
}

#[test]
fn serve_returns_viewer_and_state_json() {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("seda-routing-serve-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let board = dir.join("board.kicad_pcb");
    std::fs::write(&board, BOARD).unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_seda-routing"))
        .arg("serve")
        .arg(&board)
        .args(["--port", "0", "--no-open"])
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn seda-routing serve");
    let stderr = child.stderr.take().unwrap();
    let mut reader = BufReader::new(stderr);
    let mut url = String::new();
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line).unwrap();
        if n == 0 {
            break;
        }
        if let Some(rest) = line.trim().strip_prefix("sEDA-Routing 3D viewer: ") {
            url = rest.trim_end_matches('/').to_string();
            break;
        }
    }
    assert!(url.starts_with("http://127.0.0.1:"), "unexpected url: {url:?}");
    let addr = url.trim_start_matches("http://").to_string();

    let html = http_get(&addr, "/");
    assert!(html.contains("200 OK"), "{html:.120}");
    assert!(html.contains("sEDA-Routing 3D Viewer"));
    assert!(html.contains("getContext('webgl'"));

    let state = http_get(&addr, "/api/state");
    assert!(state.contains("200 OK"), "{state:.120}");
    let body = state.split("\r\n\r\n").nth(1).expect("body");
    let json: serde_json::Value = serde_json::from_str(body).expect("state JSON");
    assert_eq!(json["board"]["copper_layers"].as_array().unwrap().len(), 2);
    assert_eq!(json["board"]["pads"].as_array().unwrap().len(), 1);
    assert_eq!(json["board"]["nets"][0]["name"], "N1");
    assert!(json["route"].is_null());

    let missing = http_get(&addr, "/nope");
    assert!(missing.contains("404 Not Found"));

    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&dir);
}
