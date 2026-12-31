//! Machine-readable CLI progress events (opt-in via `seda route --progress`).
//!
//! Events are written to stderr as `@@SEDA_PROGRESS@@ {json}` lines. The Web
//! editor's streaming `POST /api/route` endpoint parses them and forwards them
//! as NDJSON `progress` events while the routing subprocess runs.

use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::Instant;

use serde_json::{json, Value};

pub const PREFIX: &str = "@@SEDA_PROGRESS@@ ";

static ENABLED: AtomicBool = AtomicBool::new(false);
static START: OnceLock<Instant> = OnceLock::new();
static CANCEL_FILE: OnceLock<PathBuf> = OnceLock::new();

/// Enable or disable progress emission for this process and start the clock.
pub fn enable(on: bool) {
    ENABLED.store(on, Ordering::Relaxed);
    let _ = START.get_or_init(Instant::now);
}

pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// Format one progress line (without the trailing newline) for a stage.
pub fn format_line(
    stage: &str,
    detail: &str,
    current: Option<usize>,
    total: Option<usize>,
    elapsed_ms: u64,
) -> String {
    let mut ev = json!({
        "type": "progress",
        "stage": stage,
        "detail": detail,
        "elapsed_ms": elapsed_ms,
    });
    if let Some(c) = current {
        ev["current"] = json!(c);
    }
    if let Some(t) = total {
        ev["total"] = json!(t);
    }
    format!("{PREFIX}{ev}")
}

/// Emit a progress event with optional `current`/`total` counters.
pub fn emit_counts(stage: &str, detail: &str, current: usize, total: usize) {
    if !enabled() {
        return;
    }
    let elapsed = START.get().map(|s| s.elapsed().as_millis() as u64).unwrap_or(0);
    eprintln!(
        "{}",
        format_line(stage, detail, Some(current), Some(total), elapsed)
    );
}

/// Emit a progress event without counters.
pub fn emit(stage: &str, detail: &str) {
    if !enabled() {
        return;
    }
    let elapsed = START.get().map(|s| s.elapsed().as_millis() as u64).unwrap_or(0);
    eprintln!("{}", format_line(stage, detail, None, None, elapsed));
}

/// Parse a stderr line emitted by `emit`/`emit_counts`; `None` for normal lines.
pub fn parse_line(line: &str) -> Option<Value> {
    let raw = line.trim().strip_prefix(PREFIX)?;
    serde_json::from_str(raw).ok()
}

/// Set the optional cancel flag file for this route process (first call wins).
pub fn set_cancel_file(path: Option<PathBuf>) {
    if let Some(p) = path {
        let _ = CANCEL_FILE.set(p);
    }
}

/// True when the Web cancel endpoint (or caller) created the cancel flag file.
pub fn cancel_requested() -> bool {
    CANCEL_FILE.get().map(|p| p.exists()).unwrap_or(false)
}

/// Abort the current route before it imports or saves anything.
pub fn check_cancelled() -> Result<(), String> {
    if cancel_requested() {
        Err("routing cancelled".into())
    } else {
        Ok(())
    }
}

fn cancelled_error() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::Interrupted, "routing cancelled")
}

/// Run an sEDA-Routing engine command. With progress enabled the child inherits our
/// stderr (so engine `@@SEDA_PROGRESS@@` lines stream straight to the CLI/Web stream)
/// and gets `SEDA_ROUTING_PROGRESS=1`; stdout is always captured for the JSON result.
/// When a cancel flag file is configured, the engine child is polled and killed on
/// cancel (the engine only writes plan JSON under `out/`; the project is untouched).
pub fn run_command(cmd: &mut Command) -> std::io::Result<Output> {
    if !enabled() {
        return cmd.output();
    }
    cmd.env("SEDA_ROUTING_PROGRESS", "1");
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    if CANCEL_FILE.get().is_none() {
        let child = cmd.spawn()?;
        return child.wait_with_output();
    }
    if cancel_requested() {
        return Err(cancelled_error());
    }
    let mut child = cmd.spawn()?;
    loop {
        if let Some(_status) = child.try_wait()? {
            return child.wait_with_output();
        }
        if cancel_requested() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(cancelled_error());
        }
        std::thread::sleep(std::time::Duration::from_millis(60));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_line_roundtrip_with_counts() {
        let line = format_line("route", "Routing candidate", Some(2), Some(3), 1234);
        assert!(line.starts_with(PREFIX));
        let ev = parse_line(&line).expect("valid progress event");
        assert_eq!(ev["type"], "progress");
        assert_eq!(ev["stage"], "route");
        assert_eq!(ev["detail"], "Routing candidate");
        assert_eq!(ev["current"], 2);
        assert_eq!(ev["total"], 3);
        assert_eq!(ev["elapsed_ms"], 1234);
        assert!(parse_line("plain stderr line").is_none());
    }

    #[test]
    fn progress_line_omits_optional_counts() {
        let ev = parse_line(&format_line("prepare", "Preparing", None, None, 5)).unwrap();
        assert_eq!(ev["stage"], "prepare");
        assert!(ev.get("current").is_none());
        assert!(ev.get("total").is_none());
    }
}
