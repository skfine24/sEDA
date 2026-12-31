//! OpenAI-compatible AI assistant client for the sEDA Web UI and `seda ai`.
//!
//! Configuration is read from environment variables (`SEDA_AI_BASE_URL`,
//! `SEDA_AI_MODEL`, `SEDA_AI_PATH`, `SEDA_AI_API_KEY`, `SEDA_AI_TEMPERATURE`,
//! `SEDA_AI_MAX_TOKENS`, `SEDA_AI_TIMEOUT_SECS`) with fallback to
//! `<project>/.seda/ai.json`. API keys are never returned by config summary
//! endpoints and never written to logs.

use std::collections::BTreeMap;
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use seda_bom::{build_bom, BomOptions};
use seda_core::{read_text_bom, write_text_atomic, Project};
use seda_library::Library;
use seda_schematic::{extract_netlist, run_erc};

pub const DEFAULT_PATH: &str = "/chat/completions";
pub const DEFAULT_TEMPERATURE: f64 = 0.2;
pub const DEFAULT_TIMEOUT_SECS: u64 = 120;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AiFileConfig {
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub api_key: String,
    #[serde(default)]
    pub temperature: Option<f64>,
    #[serde(default)]
    pub max_tokens: Option<u32>,
    #[serde(default)]
    pub timeout_secs: Option<u64>,
    #[serde(default)]
    pub system_prompt: Option<String>,
}

#[derive(Debug, Clone)]
pub struct AiConfig {
    pub base_url: String,
    pub model: String,
    pub path: String,
    pub api_key: String,
    pub temperature: f64,
    pub max_tokens: Option<u32>,
    pub timeout_secs: u64,
    pub system_prompt: Option<String>,
    pub file_exists: bool,
    pub env_overrides: Vec<String>,
    pub key_source: String,
}

impl AiConfig {
    pub fn configured(&self) -> bool {
        !self.base_url.trim().is_empty() && !self.model.trim().is_empty()
    }

    pub fn endpoint(&self) -> String {
        let base = self.base_url.trim().trim_end_matches('/');
        if base.ends_with("/chat/completions") {
            return base.to_string();
        }
        let p = self.path.trim();
        let path = if p.is_empty() {
            DEFAULT_PATH.to_string()
        } else if p.starts_with('/') {
            p.to_string()
        } else {
            format!("/{p}")
        };
        format!("{base}{path}")
    }
}

pub fn config_path(project_dir: &Path) -> PathBuf {
    project_dir.join(".seda").join("ai.json")
}

fn env_nonempty(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn load_file_config(project_dir: &Path) -> Result<(AiFileConfig, bool), String> {
    let path = config_path(project_dir);
    if !path.is_file() {
        return Ok((AiFileConfig::default(), false));
    }
    let text = read_text_bom(&path)?;
    let cfg: AiFileConfig = serde_json::from_str(&text)
        .map_err(|e| format!("invalid AI config {}: {e}", path.display()))?;
    Ok((cfg, true))
}

pub fn load_config(project_dir: &Path) -> Result<AiConfig, String> {
    let (file_cfg, file_exists) = load_file_config(project_dir)?;
    let mut overrides: Vec<String> = Vec::new();
    let mut base_url = file_cfg.base_url.trim().to_string();
    if let Some(v) = env_nonempty("SEDA_AI_BASE_URL") {
        base_url = v;
        overrides.push("SEDA_AI_BASE_URL".into());
    }
    let mut model = file_cfg.model.trim().to_string();
    if let Some(v) = env_nonempty("SEDA_AI_MODEL") {
        model = v;
        overrides.push("SEDA_AI_MODEL".into());
    }
    let mut path = file_cfg.path.trim().to_string();
    if let Some(v) = env_nonempty("SEDA_AI_PATH") {
        path = v;
        overrides.push("SEDA_AI_PATH".into());
    }
    let mut api_key = file_cfg.api_key.trim().to_string();
    let key_from_file = !api_key.is_empty();
    let mut key_from_env = false;
    if let Some(v) = env_nonempty("SEDA_AI_API_KEY") {
        api_key = v;
        key_from_env = true;
        overrides.push("SEDA_AI_API_KEY".into());
    }
    let mut temperature = file_cfg.temperature.unwrap_or(DEFAULT_TEMPERATURE);
    if let Some(v) = env_nonempty("SEDA_AI_TEMPERATURE").and_then(|s| s.parse::<f64>().ok()) {
        if v.is_finite() && v >= 0.0 {
            temperature = v;
            overrides.push("SEDA_AI_TEMPERATURE".into());
        }
    }
    let mut max_tokens = file_cfg.max_tokens;
    if let Some(v) = env_nonempty("SEDA_AI_MAX_TOKENS").and_then(|s| s.parse::<u32>().ok()) {
        if v > 0 {
            max_tokens = Some(v);
            overrides.push("SEDA_AI_MAX_TOKENS".into());
        }
    }
    let mut timeout_secs = file_cfg.timeout_secs.unwrap_or(DEFAULT_TIMEOUT_SECS);
    if let Some(v) = env_nonempty("SEDA_AI_TIMEOUT_SECS").and_then(|s| s.parse::<u64>().ok()) {
        if v > 0 {
            timeout_secs = v;
            overrides.push("SEDA_AI_TIMEOUT_SECS".into());
        }
    }
    let key_source = if key_from_env {
        "env:SEDA_AI_API_KEY".to_string()
    } else if key_from_file {
        "file:.seda/ai.json".to_string()
    } else {
        "none".to_string()
    };
    Ok(AiConfig {
        base_url,
        model,
        path,
        api_key,
        temperature,
        max_tokens,
        timeout_secs,
        system_prompt: file_cfg.system_prompt.clone().filter(|s| !s.trim().is_empty()),
        file_exists,
        env_overrides: overrides,
        key_source,
    })
}

fn redacted_summary(cfg: &AiConfig, project_dir: &Path) -> Value {
    json!({
        "ok": true,
        "configured": cfg.configured(),
        "base_url": cfg.base_url,
        "model": cfg.model,
        "path": cfg.path,
        "endpoint": if cfg.configured() { Some(cfg.endpoint()) } else { None },
        "temperature": cfg.temperature,
        "max_tokens": cfg.max_tokens,
        "timeout_secs": cfg.timeout_secs,
        "has_api_key": !cfg.api_key.is_empty(),
        "key_source": cfg.key_source,
        "file_exists": cfg.file_exists,
        "config_file": config_path(project_dir),
        "env_overrides": cfg.env_overrides,
        "has_system_prompt": cfg.system_prompt.is_some(),
    })
}

pub fn config_summary(project_dir: &Path) -> Value {
    match load_config(project_dir) {
        Ok(cfg) => redacted_summary(&cfg, project_dir),
        Err(e) => json!({
            "ok": false,
            "configured": false,
            "error": e,
            "config_file": config_path(project_dir),
        }),
    }
}

pub fn doctor_summary(project_dir: &Path) -> Value {
    match load_config(project_dir) {
        Ok(cfg) => json!({
            "configured": cfg.configured(),
            "base_url": cfg.base_url,
            "model": cfg.model,
            "has_api_key": !cfg.api_key.is_empty(),
            "key_source": cfg.key_source,
            "env_overrides": cfg.env_overrides,
        }),
        Err(e) => json!({"configured": false, "error": e}),
    }
}

/// Save project-level AI settings into `.seda/ai.json`. Only fields present in
/// `patch` are changed; `api_key` is only replaced when non-empty and removed
/// with `clear_api_key: true`. Returns the redacted summary.
pub fn save_config(project_dir: &Path, patch: &Value) -> Result<Value, String> {
    let (mut file_cfg, _) = if patch.get("reset").and_then(|v| v.as_bool()).unwrap_or(false) {
        (AiFileConfig::default(), false)
    } else {
        load_file_config(project_dir)?
    };
    if let Some(v) = patch.get("base_url") {
        let s = v.as_str().unwrap_or("").trim().to_string();
        if !s.is_empty() && !(s.starts_with("http://") || s.starts_with("https://")) {
            return Err("base_url must start with http:// or https://".into());
        }
        file_cfg.base_url = s;
    }
    if let Some(v) = patch.get("model") {
        file_cfg.model = v.as_str().unwrap_or("").trim().to_string();
    }
    if let Some(v) = patch.get("path") {
        file_cfg.path = v.as_str().unwrap_or("").trim().to_string();
    }
    if patch.get("clear_api_key").and_then(|v| v.as_bool()).unwrap_or(false) {
        file_cfg.api_key.clear();
    } else if let Some(k) = patch.get("api_key").and_then(|v| v.as_str()) {
        let k = k.trim();
        if !k.is_empty() {
            file_cfg.api_key = k.to_string();
        }
    }
    if let Some(v) = patch.get("temperature") {
        if v.is_null() {
            file_cfg.temperature = None;
        } else if let Some(t) = v.as_f64() {
            if !t.is_finite() || !(0.0..=2.0).contains(&t) {
                return Err("temperature must be between 0.0 and 2.0".into());
            }
            file_cfg.temperature = Some(t);
        }
    }
    if let Some(v) = patch.get("max_tokens") {
        if v.is_null() {
            file_cfg.max_tokens = None;
        } else if let Some(n) = v.as_u64() {
            if n == 0 || n > 1_000_000 {
                return Err("max_tokens must be between 1 and 1000000".into());
            }
            file_cfg.max_tokens = Some(n as u32);
        }
    }
    if let Some(v) = patch.get("timeout_secs") {
        if let Some(n) = v.as_u64() {
            if n == 0 || n > 3600 {
                return Err("timeout_secs must be between 1 and 3600".into());
            }
            file_cfg.timeout_secs = Some(n);
        }
    }
    if patch.get("clear_system_prompt").and_then(|v| v.as_bool()).unwrap_or(false) {
        file_cfg.system_prompt = None;
    } else if let Some(v) = patch.get("system_prompt") {
        if v.is_null() || v.as_str().map(|s| s.trim().is_empty()).unwrap_or(false) {
            file_cfg.system_prompt = None;
        } else if let Some(s) = v.as_str() {
            file_cfg.system_prompt = Some(s.trim().to_string());
        }
    }
    let path = config_path(project_dir);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    let mut text = serde_json::to_string_pretty(&file_cfg).map_err(|e| e.to_string())?;
    text.push('\n');
    write_text_atomic(&path, &text)?;
    let cfg = load_config(project_dir)?;
    Ok(redacted_summary(&cfg, project_dir))
}

/// Compact project context for the assistant system prompt.
pub fn build_system_prompt(project: &Project, library: &Library) -> String {
    let netlist = extract_netlist(project, library);
    let erc = run_erc(project, library);
    let bom = build_bom(project, library, &BomOptions::default());
    let mut s = String::new();
    s.push_str("You are the built-in AI design assistant inside sEDA, a standalone AI-first EDA tool (schematic capture + ERC, BOM, PCB CAD + native DRC, Gerber/Excellon export, KiCad-compatible mirrors, design skills and sEDA-Routing integration).\n");
    s.push_str("Answer in the user's language (Korean if the user writes in Korean). Be concise, technically accurate and specific. If you are unsure or lack data, say so.\n");
    s.push_str("You are chatting inside the sEDA Web UI. You can explain issues, review the design, and suggest exact sEDA CLI or MCP commands; you cannot directly modify project files from chat, so tell the user or agent what to run. Never invent MPN stock, prices or DRC results.\n");
    s.push_str("You may call read-only project tools (seda_erc, seda_drc, seda_bom, seda_netlist, seda_board, seda_board_stats, seda_schematic, seda_search_library, seda_get_part) to fetch exact details that are not in the summary below. Tools cannot modify the project. Use them when needed instead of guessing, and cite their results.\n");
    s.push_str("To suggest edits, call seda_propose_edit with a short summary and an actions list. Proposals are validated on a copy and are NOT applied by the tool: the user must explicitly confirm/Apply them (Web UI Apply button, `seda apply-actions`, or the apply_actions command). Never claim an edit was applied unless the tool result or user confirms it. Prefer a small, focused set of actions per proposal.\n\n");
    s.push_str("Current project context:\n");
    s.push_str(&format!(
        "- Project: {} (revision {}, {} copper layer(s): {}, thickness {:.2} mm)\n",
        project.name,
        project.revision,
        project.board.copper_count(),
        project.board.copper_names().join(", "),
        project.board.thickness_mm
    ));
    if let Some(bb) = project.board.outline_bbox() {
        s.push_str(&format!(
            "- Board bbox: {:.1} x {:.1} mm; footprints {} (locked {}), tracks {}, vias {}, zones {}\n",
            bb[2] - bb[0],
            bb[3] - bb[1],
            project.board.footprints.len(),
            project.board.footprints.iter().filter(|f| f.locked).count(),
            project.board.tracks.len(),
            project.board.vias.len(),
            project.board.zones.len()
        ));
    }
    if !project.applied_skills.is_empty() {
        let skills: Vec<String> = project
            .applied_skills
            .iter()
            .map(|a| format!("{}@{}", a.id, a.version))
            .collect();
        s.push_str(&format!("- Applied design skills: {}\n", skills.join(", ")));
    }
    s.push_str(&format!(
        "- Schematic: {} symbols, {} wires, {} labels, {} nets; BOM rows {}, BOM warnings {}, BOM errors {}\n",
        project.schematic.symbols.len(),
        project.schematic.wires.len(),
        project.schematic.labels.len(),
        netlist.nets.len(),
        bom.rows.len(),
        bom.warnings,
        bom.errors
    ));
    s.push_str(&format!(
        "- ERC: {} error(s), {} warning(s){}\n",
        erc.errors,
        erc.warnings,
        if erc.violations.is_empty() {
            String::new()
        } else {
            let items: Vec<String> = erc
                .violations
                .iter()
                .take(10)
                .map(|v| format!("[{}] {}", v.code, v.message))
                .collect();
            format!(" — {}", items.join("; "))
        }
    ));
    // Footprints
    if !project.board.footprints.is_empty() {
        let mut parts: Vec<String> = Vec::new();
        for fp in project.board.footprints.iter().take(60) {
            let lock = if fp.locked { ",locked" } else { "" };
            let bo = if fp.board_only { ",board-only" } else { "" };
            let mpn = if fp.mpn.is_empty() {
                String::new()
            } else {
                format!(",{}", fp.mpn)
            };
            parts.push(format!(
                "{}={} ({},{}{}{}{})",
                fp.reference, fp.value, fp.package, fp.side_str(), lock, bo, mpn
            ));
        }
        let more = if project.board.footprints.len() > 60 { ", ..." } else { "" };
        s.push_str(&format!("- Footprints: {}{}\n", parts.join("; "), more));
    }
    // Nets
    if !netlist.nets.is_empty() {
        let names: Vec<String> = netlist
            .nets
            .iter()
            .take(50)
            .map(|n| format!("{}({} pins)", n.name, n.pins.len()))
            .collect();
        let more = if netlist.nets.len() > 50 { ", ..." } else { "" };
        s.push_str(&format!("- Nets: {}{}\n", names.join(", "), more));
    }
    // BOM warnings (first few)
    if !bom.issues.is_empty() {
        let items: Vec<String> = bom
            .issues
            .iter()
            .take(6)
            .map(|i| format!("[{}] {}", i.code, i.message))
            .collect();
        s.push_str(&format!("- BOM notes: {}\n", items.join("; ")));
    }
    // Firmware / behavior logic summary (build 61+)
    let fw = &project.firmware;
    if fw.target.is_some() || !fw.signals.is_empty() || !fw.behaviors.is_empty() {
        let fw_lang = crate::firmware::normalize_language(fw);
        let fwv = crate::firmware::validate_doc(project, library);
        s.push_str(&format!(
            "- Firmware logic: target {}, language {}, {} signal(s), {} behavior(s), validation {}\n",
            fw.target.as_deref().unwrap_or("(none)"),
            fw_lang,
            fw.signals.len(),
            fw.behaviors.len(),
            if fwv.ok() {
                "ok".to_string()
            } else {
                format!("{} error(s): {}", fwv.errors.len(), truncate(&fwv.errors.join("; "), 200))
            }
        ));
        let sigs: Vec<String> = fw
            .signals
            .iter()
            .map(|x| {
                format!(
                    "{}={}@{} ({})",
                    x.name,
                    x.pin,
                    x.net.clone().unwrap_or_else(|| "-".into()),
                    x.direction.clone().unwrap_or_else(|| "output".into())
                )
            })
            .collect();
        if !sigs.is_empty() {
            s.push_str(&format!("  Signals: {}\n", truncate(&sigs.join(", "), 240)));
        }
        let behs: Vec<String> = fw
            .behaviors
            .iter()
            .map(|b| {
                format!(
                    "{}: {} -> {}",
                    b.name.clone().unwrap_or_else(|| "behavior".into()),
                    b.when.clone().unwrap_or_else(|| "always".into()),
                    b.actions.join("; ")
                )
            })
            .collect();
        if !behs.is_empty() {
            s.push_str(&format!("  Behaviors: {}\n", truncate(&behs.join(" | "), 300)));
        }
    }
    // Native PCB DRC summary
    let drc = seda_cad::run_drc(project, library);
    let failed: Vec<String> = drc
        .checks
        .iter()
        .filter(|c| !c.ok)
        .take(6)
        .map(|c| truncate(&format!("{}: {}", c.name, c.detail.replace('\n', " ")), 180))
        .collect();
    let drc_text = if failed.is_empty() {
        String::new()
    } else {
        format!(" — {}", failed.join("; "))
    };
    s.push_str(&format!(
        "- Native PCB DRC: {} ({} error(s), {} warning(s)){}\n",
        if drc.ok { "pass" } else { "fail" },
        drc.errors,
        drc.warnings.len(),
        drc_text
    ));
    s.push_str("\nUseful sEDA commands: `seda --project <dir> erc`, `bom --format xlsx|jlc`, `pos --format jlc`, `board check`, `board image --view 2d|3d`, `sch pdf`, `board placement-pdf`, `gerber`, `route --place --drc`, `firmware validate`, `firmware simulate`, `firmware generate`, `package`, `serve`, `mcp`. Available MCP tools include seda_* board/schematic/library/skill/route/firmware/export tools.\n");
    s
}

trait SideLabel {
    fn side_str(&self) -> &'static str;
}
impl SideLabel for seda_core::BoardFootprint {
    fn side_str(&self) -> &'static str {
        match self.side {
            seda_core::Side::Top => "top",
            seda_core::Side::Bottom => "bottom",
        }
    }
}

fn truncate(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars).collect();
        out.push_str("...");
        out
    }
}

fn extract_error_message(body: &str) -> Option<String> {
    let v: Value = serde_json::from_str(body).ok()?;
    if let Some(m) = v.pointer("/error/message").and_then(|x| x.as_str()) {
        return Some(m.to_string());
    }
    v.get("error").and_then(|x| x.as_str()).map(|s| s.to_string())
}

fn extract_reply(value: &Value) -> Option<String> {
    let content = value.pointer("/choices/0/message/content");
    match content {
        Some(Value::String(s)) if !s.trim().is_empty() => Some(s.clone()),
        Some(Value::Array(parts)) => {
            let mut text = String::new();
            for p in parts {
                if let Some(t) = p.get("text").and_then(|x| x.as_str()) {
                    text.push_str(t);
                } else if let Some(t) = p.as_str() {
                    text.push_str(t);
                }
            }
            if text.trim().is_empty() { None } else { Some(text) }
        }
        _ => value
            .pointer("/choices/0/text")
            .and_then(|x| x.as_str())
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.to_string()),
    }
}

/// Chat history entry from the UI/CLI.
pub fn sanitize_messages(raw: &Value) -> Result<Vec<Value>, String> {
    let arr = raw
        .as_array()
        .ok_or_else(|| "messages must be an array".to_string())?;
    let mut out: Vec<Value> = Vec::new();
    for m in arr.iter().rev().take(30).collect::<Vec<_>>().into_iter().rev() {
        let role = m.get("role").and_then(|r| r.as_str()).unwrap_or("user");
        if role != "user" && role != "assistant" {
            continue;
        }
        let content = match m.get("content") {
            Some(Value::String(s)) => s.trim().to_string(),
            Some(Value::Array(parts)) => parts
                .iter()
                .filter_map(|p| p.get("text").and_then(|t| t.as_str()))
                .collect::<Vec<_>>()
                .join("\n")
                .trim()
                .to_string(),
            _ => String::new(),
        };
        if content.is_empty() {
            continue;
        }
        out.push(json!({"role": role, "content": truncate(&content, 12000)}));
    }
    if !out.iter().any(|m| m["role"] == "user") {
        return Err("at least one non-empty user message is required".into());
    }
    Ok(out)
}

fn not_configured_message() -> String {
    "AI assistant is not configured. Set SEDA_AI_BASE_URL and SEDA_AI_MODEL, or open AI Settings in the Web UI / run `seda ai setup --base-url ... --model ...`."
        .to_string()
}

const MAX_TOOL_ROUNDS: usize = 6;
const MAX_TOOL_CALLS: usize = 16;
const MAX_TOOL_RESULT_CHARS: usize = 16_000;

/// Read-only project tools offered to the model (OpenAI function-calling schema).
pub fn tool_specs() -> Value {
    let no_args = json!({"type": "object", "properties": {}, "required": []});
    json!([
        {"type": "function", "function": {
            "name": "seda_erc",
            "description": "Run native electrical rule checks (ERC) on the current schematic and return ok, error/warning counts and all violation details.",
            "parameters": no_args
        }},
        {"type": "function", "function": {
            "name": "seda_drc",
            "description": "Run native PCB DRC and return ok, error count, warnings and every check with its detailed items (connectivity, clearance, hole clearance, keepout, etc.).",
            "parameters": no_args
        }},
        {"type": "function", "function": {
            "name": "seda_bom",
            "description": "Build the grouped bill of materials: rows with references, value, MPN, LCSC, manufacturer, package, footprint, DNP and sourcing flags, plus issues/errors/warnings.",
            "parameters": no_args
        }},
        {"type": "function", "function": {
            "name": "seda_netlist",
            "description": "Return the extracted schematic netlist: every net with its connected pins (REF.pin) and pin-to-net mapping.",
            "parameters": no_args
        }},
        {"type": "function", "function": {
            "name": "seda_board",
            "description": "Return the PCB layout state: board summary, footprints with placement/rotation/side/lock/value/MPN, tracks, vias, zones, outline bbox and design rules.",
            "parameters": no_args
        }},
        {"type": "function", "function": {
            "name": "seda_board_stats",
            "description": "Return board statistics and design-quality metrics: outline/net area, layer stack, copper totals with per-layer track length, component/pad counts, courtyard utilization, per-net track length/track segments/vias/zones/layers, and a native DRC summary.",
            "parameters": no_args
        }},
        {"type": "function", "function": {
            "name": "seda_schematic",
            "description": "Return the schematic state: all symbols with reference/value/part/footprint/position/rotation/DNP/lock and counts of wires, labels, junctions and no-connects.",
            "parameters": no_args
        }},
        {"type": "function", "function": {
            "name": "seda_search_library",
            "description": "Search the embedded and project component libraries by keyword (id, name, MPN, category, package, tags). Returns up to `limit` part summaries.",
            "parameters": json!({
                "type": "object",
                "properties": {
                    "query": {"type": "string", "description": "Search keywords (empty lists parts)"},
                    "limit": {"type": "integer", "description": "Max results (1..30, default 15)"}
                },
                "required": ["query"]
            })
        }},
        {"type": "function", "function": {
            "name": "seda_get_part",
            "description": "Get full library part details by part id: summary, symbol pins (number/name/electrical type/position) and footprints with packages, pad counts and pin maps.",
            "parameters": json!({
                "type": "object",
                "properties": {"id": {"type": "string", "description": "Library part id, e.g. R_0603 or DFC_0402WGF1003TCE"}},
                "required": ["id"]
            })
        }},
        {"type": "function", "function": {
            "name": "seda_propose_edit",
            "description": "Validate a proposed list of project edits on a COPY without saving. The proposal is returned to the user for explicit confirmation and is NOT applied by this tool. Actions (1..20) each have a 'type': move_footprint {reference, x?, y?, rotation?, side?, locked?}; update_footprint {reference, value?, mpn?, x?, y?, rotation?, side?, locked?}; add_footprint {part, reference?, x, y, rotation?, side?, locked?}; remove_footprint {reference}; update_symbol {reference, value?, x?, y?, rotation?, dnp?, locked?}; add_part {part, reference?, value?, footprint_id?, x?, y?, rotation?}; add_wire {points:'x,y;x,y' or [[x,y],...]}; add_label {name, x,y or at/at_pin, kind?:local|global|power}; add_junction {x,y or at}; add_nc {x,y or at}; add_track {net, layer, width?, points:[[x,y],...]}; add_via {net, x, y, diameter?, drill?}; remove_track {id}; remove_via {id}; add_zone {net, layers:'F.Cu,B.Cu' or layer, points/polygon, keepout?, clearance_mm?}; remove_zone {id}; set_outline {x0,y0,x1,y1 or outline:'x0,y0,x1,y1'}; set_layers {layers:2|4|6|8}; set_netclass {name, width?, clearance?, via_diameter?, via_drill?, nets?: 'A,B' or [..], patterns?: 'USB_*,CC[12]' or [..], max_length_mm?, max_skew_mm?, impedance_ohm?, impedance_tolerance_pct?, max_current_a?}; remove_netclass {name}; update_rules {min_track_width?, min_clearance?, min_via_diameter?, min_via_drill?, hole_clearance?, copper_edge_clearance?, min_annular_ring?, hole_to_board_edge?, solder_mask_web_mm?, via_smd_clearance_mm?, silk_pad_clearance_mm?, min_text_height?, min_text_thickness?, allow_via_in_pad?}; remove_wire {id}; remove_label {id}; update_label {id, name}; remove_junction {x, y}; remove_nc {x, y}; remove_symbol {reference}; remove_zone {id}; move_footprints {moves:[{reference, x?, y?, rotation?, side?, locked?}]}; add_board_text {text, x, y, layer?, size?}; update_routing {grid_mm?, via_cost?, soft_penalty?, route_passes?, attempts?, seed?, strategy?:route|optimize|place|joint, objective?:completion|width|vias, via_pairs?:'F.Cu:In1.Cu', microvia_diameter?, microvia_drill?, auto_neck_down?, auto_neck_down_all?, fine_retry?, microvias?, soft_pad_escape?, no_stitch_vias?, no_avoid_plane_voids?, skip_zone_nets?}; add_waiver {check, contains, reason?}; remove_waiver {id}. Use exact references/ids from the project. Explain the proposal in your reply and ask the user to confirm/Apply it.",
            "parameters": json!({
                "type": "object",
                "properties": {
                    "summary": {"type": "string", "description": "Short human-readable summary of the proposed edits"},
                    "actions": {
                        "type": "array",
                        "minItems": 1,
                        "maxItems": 20,
                        "description": "Edit action objects with 'type' and fields as described in the tool description",
                        "items": {
                            "type": "object",
                            "properties": {"type": {"type": "string"}},
                            "required": ["type"]
                        }
                    }
                },
                "required": ["summary", "actions"]
            })
        }}
    ])
}

fn tool_result_text(value: &Value) -> String {
    let text = serde_json::to_string(value).unwrap_or_else(|_| value.to_string());
    if text.chars().count() > MAX_TOOL_RESULT_CHARS {
        truncate(&text, MAX_TOOL_RESULT_CHARS)
    } else {
        text
    }
}

/// Execute one read-only project tool. Returns a JSON value (truncated by the caller when sent
/// to the model). Unknown tools or bad arguments return `Err`.
pub fn execute_tool(
    name: &str,
    args: &Value,
    project: &Project,
    library: &Library,
) -> Result<Value, String> {
    match name {
        "seda_erc" => {
            let report = run_erc(project, library);
            Ok(json!({
                "ok": report.ok,
                "errors": report.errors,
                "warnings": report.warnings,
                "violations": report.violations,
            }))
        }
        "seda_drc" => {
            let report = seda_cad::run_drc(project, library);
            Ok(json!({
                "ok": report.ok,
                "errors": report.errors,
                "warnings": report.warnings,
                "checks": report.checks,
            }))
        }
        "seda_bom" => {
            let report = build_bom(project, library, &BomOptions::default());
            Ok(json!({
                "ok": report.ok,
                "errors": report.errors,
                "warnings": report.warnings,
                "total_components": report.total_components,
                "rows": report.rows.iter().map(|r| json!({
                    "item": r.item, "quantity": r.quantity, "refs": r.refs, "dnp_refs": r.dnp_refs,
                    "value": r.value, "part_id": r.part_id, "mpn": r.mpn, "lcsc": r.lcsc,
                    "manufacturer": r.manufacturer, "package": r.package, "footprint_id": r.footprint_id,
                    "description": r.description, "lifecycle": r.lifecycle,
                    "sourcing_verified": r.sourcing_verified, "sourcing_note": r.sourcing_note,
                    "alternates": r.alternates,
                })).collect::<Vec<_>>(),
                "issues": report.issues,
            }))
        }
        "seda_netlist" => {
            let netlist = extract_netlist(project, library);
            Ok(json!({
                "nets": netlist.nets.iter().map(|n| json!({
                    "name": n.name,
                    "named": n.named,
                    "labels": n.labels,
                    "pins": n.pins.iter().map(|p| json!({
                        "key": p.key, "reference": p.reference, "pin": p.pin,
                        "name": p.name, "electrical_type": p.electrical_type,
                    })).collect::<Vec<_>>(),
                })).collect::<Vec<_>>(),
                "pin_nets": netlist.pin_nets,
                "warnings": netlist.warnings,
            }))
        }
        "seda_board" => {
            let board = &project.board;
            let footprints: Vec<Value> = board
                .footprints
                .iter()
                .map(|fp| {
                    json!({
                        "reference": fp.reference, "value": fp.value, "part_id": fp.part_id,
                        "footprint_id": fp.footprint_id, "package": fp.package, "mpn": fp.mpn,
                        "x": fp.x, "y": fp.y, "rotation": fp.rotation, "side": fp.side,
                        "locked": fp.locked, "board_only": fp.board_only,
                        "pads": fp.pads.len(),
                    })
                })
                .collect();
            let tracks: Vec<Value> = board
                .tracks
                .iter()
                .map(|t| {
                    json!({
                        "net": t.net, "layer": board.layer_name(t.layer), "width": t.width,
                        "points": t.points, "locked": t.locked,
                    })
                })
                .collect();
            let vias: Vec<Value> = board
                .vias
                .iter()
                .map(|v| {
                    json!({
                        "net": v.net, "x": v.x, "y": v.y, "diameter": v.diameter,
                        "drill": v.drill, "layers": v.layer_span(board.copper_count()),
                    })
                })
                .collect();
            let zones: Vec<Value> = board
                .zones
                .iter()
                .map(|z| {
                    json!({
                        "id": z.id, "net": z.net,
                        "layers": z.layers.iter().map(|&i| board.layer_name(i).unwrap_or("?").to_string()).collect::<Vec<_>>(),
                        "keepout": z.keepout, "clearance_mm": z.clearance_mm,
                        "vertices": z.polygon.len(),
                    })
                })
                .collect();
            Ok(json!({
                "summary": seda_cad::board_summary(project),
                "outline_bbox": board.outline_bbox(),
                "thickness_mm": board.thickness_mm,
                "layers": board.copper_layers,
                "footprints": footprints,
                "tracks": tracks,
                "vias": vias,
                "zones": zones,
                "texts": board.texts.len(),
                "design_rules": project.design_rules,
            }))
        }
        "seda_board_stats" => Ok(seda_cad::board_stats(project, library)),
        "seda_schematic" => {
            let symbols: Vec<Value> = project
                .schematic
                .symbols
                .iter()
                .map(|s| {
                    json!({
                        "reference": s.reference, "value": s.value, "part_id": s.part_id,
                        "footprint_id": s.footprint_id, "x": s.x, "y": s.y,
                        "rotation": s.rotation, "unit": s.unit, "dnp": s.dnp, "locked": s.locked,
                    })
                })
                .collect();
            Ok(json!({
                "name": project.name,
                "revision": project.revision,
                "symbols": symbols,
                "counts": {
                    "wires": project.schematic.wires.len(),
                    "labels": project.schematic.labels.len(),
                    "junctions": project.schematic.junctions.len(),
                    "no_connects": project.schematic.no_connects.len(),
                    "texts": project.schematic.texts.len(),
                },
                "applied_skills": project.applied_skills,
            }))
        }
        "seda_search_library" => {
            let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("").trim();
            let limit = args
                .get("limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(15)
                .clamp(1, 30) as usize;
            let matched = library.search(query);
            let total = matched.len();
            let parts: Vec<Value> = matched
                .into_iter()
                .take(limit)
                .map(seda_library::part_summary)
                .collect();
            Ok(json!({"query": query, "total": total, "parts": parts}))
        }
        "seda_get_part" => {
            let id = args
                .get("id")
                .and_then(|v| v.as_str())
                .ok_or("missing part id argument")?;
            let part = library
                .get(id)
                .ok_or_else(|| format!("unknown library part '{id}'"))?;
            let mut out = seda_library::part_summary(part);
            out["pins"] = json!(part
                .symbol
                .pins
                .iter()
                .map(|p| json!({
                    "number": p.number, "name": p.name,
                    "electrical_type": p.electrical_type, "x": p.x, "y": p.y,
                }))
                .collect::<Vec<_>>());
            let default_id = part.default_footprint().map(|f| f.id.clone()).unwrap_or_default();
            out["footprints"] = json!(part
                .footprints
                .iter()
                .map(|f| json!({
                    "id": f.id, "package": f.package, "pads": f.pads.len(),
                    "pin_map": f.pin_map, "default": f.id == default_id,
                }))
                .collect::<Vec<_>>());
            Ok(out)
        }
        other => Err(format!("unknown project tool '{other}'")),
    }
}

#[derive(Debug, Clone, Default)]
struct ToolCall {
    id: String,
    name: String,
    arguments: String,
}

fn normalize_tool_calls(raw: &[Value]) -> Vec<ToolCall> {
    let mut out = Vec::new();
    for tc in raw {
        let id = tc.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let name = tc
            .pointer("/function/name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let arguments = match tc.pointer("/function/arguments") {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Null) | None => String::new(),
            Some(other) => other.to_string(),
        };
        if !name.is_empty() {
            out.push(ToolCall { id, name, arguments });
        }
    }
    out
}

fn assistant_tool_message(content: Value, calls: &[ToolCall]) -> Value {
    let tool_calls: Vec<Value> = calls
        .iter()
        .map(|c| {
            json!({
                "id": c.id, "type": "function",
                "function": {"name": c.name, "arguments": c.arguments}
            })
        })
        .collect();
    json!({"role": "assistant", "content": content, "tool_calls": tool_calls})
}

/// Build the initial system+history message array and validate config/messages.
fn build_initial_messages(
    cfg: &AiConfig,
    project: &Project,
    library: &Library,
    messages: &Value,
) -> Result<Vec<Value>, String> {
    if !cfg.configured() {
        return Err(not_configured_message());
    }
    let history = sanitize_messages(messages)?;
    let mut sys = build_system_prompt(project, library);
    if let Some(extra) = &cfg.system_prompt {
        sys.push_str("\nAdditional project/system instructions:\n");
        sys.push_str(extra);
        sys.push('\n');
    }
    let mut chat: Vec<Value> = Vec::with_capacity(history.len() + 1);
    chat.push(json!({"role": "system", "content": sys}));
    chat.extend(history);
    Ok(chat)
}

fn build_body_from_messages(cfg: &AiConfig, chat: &[Value], stream: bool, with_tools: bool) -> Value {
    let mut body = json!({
        "model": cfg.model,
        "messages": chat,
        "temperature": cfg.temperature,
        "stream": stream,
    });
    if let Some(mt) = cfg.max_tokens {
        body["max_tokens"] = json!(mt);
    }
    if with_tools {
        body["tools"] = tool_specs();
        body["tool_choice"] = json!("auto");
    }
    body
}

enum PostError {
    Http(String),
    Transport(String),
}

impl PostError {
    fn message(self) -> String {
        match self {
            PostError::Http(m) => m,
            PostError::Transport(m) => m,
        }
    }
}

fn status_error_text(code: u16, response: ureq::Response) -> String {
    let text = response.into_string().unwrap_or_default();
    let msg = extract_error_message(&text).unwrap_or_else(|| truncate(text.trim(), 300));
    format!("AI API HTTP {code}: {msg}")
}

fn post_chat(
    cfg: &AiConfig,
    agent: &ureq::Agent,
    body: &Value,
    stream: bool,
) -> Result<ureq::Response, PostError> {
    let endpoint = cfg.endpoint();
    let mut req = agent
        .post(&endpoint)
        .set("Content-Type", "application/json")
        .set(
            "Accept",
            if stream { "text/event-stream, application/json" } else { "application/json" },
        );
    if !cfg.api_key.is_empty() {
        req = req.set("Authorization", &format!("Bearer {}", cfg.api_key));
    }
    let payload = body.to_string();
    match req.send_string(&payload) {
        Ok(r) => Ok(r),
        Err(ureq::Error::Status(code, response)) => {
            Err(PostError::Http(status_error_text(code, response)))
        }
        Err(e) => Err(PostError::Transport(format!("AI request failed: {e}"))),
    }
}

fn validate_proposal(
    args: &Value,
    project: &Project,
    library: &Library,
) -> Result<(Value, Option<Value>), String> {
    let summary = args
        .get("summary")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if summary.is_empty() {
        return Err("proposal summary must not be empty".into());
    }
    let actions = args
        .get("actions")
        .and_then(|v| v.as_array())
        .ok_or("missing actions array")?;
    let mut trial = project.clone();
    crate::actions::apply_edit_actions(&mut trial, library, actions)?;
    let canonical = serde_json::to_string(actions).map_err(|e| e.to_string())?;
    let id = format!(
        "p-{}",
        &seda_core::sha256_hex_str(&format!("{summary}|{canonical}"))[..8]
    );
    let n = actions.len();
    let proposal = json!({
        "id": id,
        "summary": summary,
        "actions": actions,
        "action_count": n,
    });
    let content = json!({
        "ok": true,
        "proposal_id": id,
        "validated": true,
        "committed": false,
        "action_count": n,
        "note": "Validated on a copy only. NOT applied. The user must explicitly confirm/Apply this proposal."
    });
    Ok((content, Some(proposal)))
}

fn run_tool_call(
    call: &ToolCall,
    project: &Project,
    library: &Library,
    proposals: &mut Vec<Value>,
) -> (String, String) {
    let args: Value = if call.arguments.trim().is_empty() {
        json!({})
    } else {
        match serde_json::from_str(&call.arguments) {
            Ok(v) => v,
            Err(e) => {
                let msg = json!({"error": format!("invalid tool arguments JSON: {e}")});
                return (tool_result_text(&msg), format!("error: {}", call.name));
            }
        }
    };
    if call.name == "seda_propose_edit" {
        return match validate_proposal(&args, project, library) {
            Ok((content, Some(proposal))) => {
                let id = proposal
                    .get("id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                if !proposals
                    .iter()
                    .any(|p| p.get("id").and_then(|v| v.as_str()) == Some(id.as_str()))
                {
                    if proposals.len() >= 5 {
                        let msg = json!({"ok": false, "error": "proposal limit exceeded (max 5 per reply)"});
                        return (tool_result_text(&msg), "error: seda_propose_edit".to_string());
                    }
                    proposals.push(proposal);
                }
                (tool_result_text(&content), "seda_propose_edit".to_string())
            }
            Ok((_, None)) => (
                tool_result_text(&json!({"ok": false, "error": "proposal was empty"})),
                "error: seda_propose_edit".to_string(),
            ),
            Err(e) => (
                tool_result_text(&json!({"ok": false, "error": e})),
                "error: seda_propose_edit".to_string(),
            ),
        };
    }
    match execute_tool(&call.name, &args, project, library) {
        Ok(v) => (tool_result_text(&v), call.name.clone()),
        Err(e) => (tool_result_text(&json!({"error": e})), format!("error: {}", call.name)),
    }
}

/// Send chat messages to the configured OpenAI-compatible endpoint. Read-only project tools
/// may be called in a loop (up to `MAX_TOOL_ROUNDS` rounds / `MAX_TOOL_CALLS` calls); if the
/// endpoint rejects the `tools` field the request falls back to a plain completion.
pub fn ask_with_config(
    cfg: &AiConfig,
    _project_dir: &Path,
    project: &Project,
    library: &Library,
    messages: &Value,
) -> Result<Value, String> {
    let mut chat = build_initial_messages(cfg, project, library, messages)?;
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .timeout(Duration::from_secs(cfg.timeout_secs))
        .build();
    let mut use_tools = true;
    let mut tools_used: Vec<String> = Vec::new();
    let mut proposals: Vec<Value> = Vec::new();
    let mut model = cfg.model.clone();
    let mut usage = Value::Null;
    for round in 0..=MAX_TOOL_ROUNDS {
        let body = build_body_from_messages(cfg, &chat, false, use_tools);
        let response = match post_chat(cfg, &agent, &body, false) {
            Ok(r) => r,
            Err(e) => {
                if use_tools && matches!(e, PostError::Http(..)) {
                    use_tools = false;
                    let body2 = build_body_from_messages(cfg, &chat, false, false);
                    match post_chat(cfg, &agent, &body2, false) {
                        Ok(r) => r,
                        Err(e2) => return Err(e2.message()),
                    }
                } else {
                    return Err(e.message());
                }
            }
        };
        let text = response
            .into_string()
            .map_err(|e| format!("cannot read AI response: {e}"))?;
        let value: Value = serde_json::from_str(&text)
            .map_err(|e| format!("invalid AI response JSON ({e}): {}", truncate(&text, 200)))?;
        if let Some(m) = value.get("model").and_then(|v| v.as_str()) {
            if !m.is_empty() {
                model = m.to_string();
            }
        }
        if let Some(u) = value.get("usage") {
            if !u.is_null() {
                usage = u.clone();
            }
        }
        let msg = value.pointer("/choices/0/message");
        let raw_calls = msg
            .and_then(|m| m.get("tool_calls"))
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        if use_tools && !raw_calls.is_empty() {
            let mut calls = normalize_tool_calls(&raw_calls);
            for (i, c) in calls.iter_mut().enumerate() {
                if c.id.is_empty() {
                    c.id = format!("call_{round}_{i}");
                }
            }
            if tools_used.len() + calls.len() > MAX_TOOL_CALLS {
                return Err("AI tool call limit exceeded".into());
            }
            let content = msg
                .and_then(|m| m.get("content"))
                .cloned()
                .unwrap_or(Value::Null);
            chat.push(assistant_tool_message(content, &calls));
            for c in &calls {
                let (result, label) = run_tool_call(c, project, library, &mut proposals);
                tools_used.push(label);
                chat.push(json!({"role": "tool", "tool_call_id": c.id, "content": result}));
            }
            continue;
        }
        let reply = extract_reply(&value)
            .ok_or_else(|| format!("AI response has no assistant message: {}", truncate(&text, 300)))?;
        let mut out = json!({"ok": true, "reply": reply, "model": model, "usage": usage});
        if !tools_used.is_empty() {
            out["tools_used"] = json!(tools_used);
        }
        if !proposals.is_empty() {
            out["proposals"] = json!(proposals);
        }
        return Ok(out);
    }
    Err("AI tool loop exceeded the maximum number of rounds".into())
}

fn extract_stream_delta(value: &Value) -> Option<String> {
    let choice = value.pointer("/choices/0");
    let content = choice
        .and_then(|c| c.pointer("/delta/content"))
        .or_else(|| choice.and_then(|c| c.pointer("/message/content")))
        .or_else(|| choice.and_then(|c| c.get("text")));
    match content {
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        Some(Value::Array(parts)) => {
            let mut text = String::new();
            for p in parts {
                if let Some(t) = p.get("text").and_then(|x| x.as_str()) {
                    text.push_str(t);
                } else if let Some(t) = p.as_str() {
                    text.push_str(t);
                }
            }
            if text.is_empty() { None } else { Some(text) }
        }
        _ => None,
    }
}

fn extract_stream_progress(value: &Value) -> Option<String> {
    value
        .pointer("/choices/0/delta/seda_progress")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn accumulate_tool_call_deltas(chunk: &Value, acc: &mut BTreeMap<usize, ToolCall>) {
    let Some(tcs) = chunk
        .pointer("/choices/0/delta/tool_calls")
        .and_then(|v| v.as_array())
    else {
        return;
    };
    for (pos, tc) in tcs.iter().enumerate() {
        let idx = tc
            .get("index")
            .and_then(|v| v.as_u64())
            .map(|v| v as usize)
            .unwrap_or(pos);
        let entry = acc.entry(idx).or_default();
        if let Some(id) = tc.get("id").and_then(|v| v.as_str()) {
            if !id.is_empty() {
                entry.id = id.to_string();
            }
        }
        if let Some(name) = tc.pointer("/function/name").and_then(|v| v.as_str()) {
            if !name.is_empty() {
                if entry.name.is_empty() {
                    entry.name = name.to_string();
                } else if !entry.name.ends_with(name) {
                    entry.name.push_str(name);
                }
            }
        }
        if let Some(args) = tc.pointer("/function/arguments") {
            match args {
                Value::String(s) => entry.arguments.push_str(s),
                Value::Null => {}
                other => entry.arguments.push_str(&other.to_string()),
            }
        }
    }
}

/// Event emitted while streaming (content delta or read-only project tool invocation).
pub enum StreamEvent<'a> {
    Delta(&'a str),
    Tool(&'a str),
}

/// Streaming chat completion (SSE `text/event-stream`). Calls `on_event` for every content
/// chunk as it arrives and for project tool calls (`StreamEvent::Tool(name)`); if the upstream
/// ignores `stream: true` and returns plain JSON, the whole reply is passed once. Tool calls
/// are executed locally and the conversation loops until the model produces a final answer
/// (or the endpoint rejects tools, in which case a plain completion is requested).
/// Returns the same envelope as `ask_with_config` plus `streamed: true|false`.
pub fn ask_stream_with_config(
    cfg: &AiConfig,
    project: &Project,
    library: &Library,
    messages: &Value,
    on_event: &mut dyn FnMut(StreamEvent) -> Result<(), String>,
) -> Result<Value, String> {
    let mut chat = build_initial_messages(cfg, project, library, messages)?;
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(cfg.timeout_secs))
        .build();
    let mut use_tools = true;
    let mut tools_used: Vec<String> = Vec::new();
    let mut proposals: Vec<Value> = Vec::new();
    let mut streamed_text = String::new();
    let mut model = cfg.model.clone();
    let mut usage = Value::Null;
    for round in 0..=MAX_TOOL_ROUNDS {
        let body = build_body_from_messages(cfg, &chat, true, use_tools);
        let response = match post_chat(cfg, &agent, &body, true) {
            Ok(r) => r,
            Err(e) => {
                if use_tools && matches!(e, PostError::Http(..)) {
                    use_tools = false;
                    let body2 = build_body_from_messages(cfg, &chat, true, false);
                    match post_chat(cfg, &agent, &body2, true) {
                        Ok(r) => r,
                        Err(e2) => return Err(e2.message()),
                    }
                } else {
                    return Err(e.message());
                }
            }
        };
        let content_type = response
            .header("content-type")
            .unwrap_or("")
            .to_ascii_lowercase();
        let mut round_content = String::new();
        let mut round_calls: Vec<ToolCall> = Vec::new();
        let mut streamed_flag = false;
        if !content_type.contains("text/event-stream") {
            // Upstream ignored stream mode: handle as a single JSON response.
            let text = response
                .into_string()
                .map_err(|e| format!("cannot read AI response: {e}"))?;
            let value: Value = serde_json::from_str(&text)
                .map_err(|e| format!("invalid AI response JSON ({e}): {}", truncate(&text, 200)))?;
            if let Some(m) = value.get("model").and_then(|v| v.as_str()) {
                if !m.is_empty() {
                    model = m.to_string();
                }
            }
            if let Some(u) = value.get("usage") {
                if !u.is_null() {
                    usage = u.clone();
                }
            }
            let msg = value.pointer("/choices/0/message");
            let raw_calls = msg
                .and_then(|m| m.get("tool_calls"))
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            if use_tools && !raw_calls.is_empty() {
                round_calls = normalize_tool_calls(&raw_calls);
            } else {
                round_content = extract_reply(&value).ok_or_else(|| {
                    format!("AI response has no assistant message: {}", truncate(&text, 300))
                })?;
            }
        } else {
            streamed_flag = true;
            let reader = response.into_reader();
            let mut buf = std::io::BufReader::new(reader);
            let mut line = String::new();
            let mut acc: BTreeMap<usize, ToolCall> = BTreeMap::new();
            loop {
                line.clear();
                let n = buf
                    .read_line(&mut line)
                    .map_err(|e| format!("AI stream read failed: {e}"))?;
                if n == 0 {
                    break;
                }
                let trimmed = line.trim();
                let data = match trimmed.strip_prefix("data:") {
                    Some(d) => d.trim(),
                    None => continue,
                };
                if data.is_empty() {
                    continue;
                }
                if data == "[DONE]" {
                    break;
                }
                let chunk: Value = match serde_json::from_str(data) {
                    Ok(v) => v,
                    Err(_) => continue,
                };
                if chunk.get("error").is_some() {
                    let msg = chunk
                        .pointer("/error/message")
                        .and_then(|x| x.as_str())
                        .or_else(|| chunk.get("error").and_then(|x| x.as_str()))
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| truncate(data, 200));
                    return Err(format!("AI stream error: {msg}"));
                }
                if let Some(m) = chunk.get("model").and_then(|x| x.as_str()) {
                    if !m.is_empty() {
                        model = m.to_string();
                    }
                }
                if let Some(u) = chunk.get("usage") {
                    if !u.is_null() {
                        usage = u.clone();
                    }
                }
                if let Some(delta) = extract_stream_delta(&chunk) {
                    if !delta.is_empty() {
                        round_content.push_str(&delta);
                        streamed_text.push_str(&delta);
                        on_event(StreamEvent::Delta(&delta))?;
                    }
                }
                if let Some(progress) = extract_stream_progress(&chunk) {
                    let label = progress.clone();
                    on_event(StreamEvent::Tool(&label))?;
                }
                accumulate_tool_call_deltas(&chunk, &mut acc);
            }
            if !acc.is_empty() {
                round_calls = acc.into_values().filter(|c| !c.name.is_empty()).collect();
            }
        }
        if use_tools && !round_calls.is_empty() {
            for (i, c) in round_calls.iter_mut().enumerate() {
                if c.id.is_empty() {
                    c.id = format!("call_{round}_{i}");
                }
            }
            if tools_used.len() + round_calls.len() > MAX_TOOL_CALLS {
                return Err("AI tool call limit exceeded".into());
            }
            let content = if round_content.trim().is_empty() {
                Value::Null
            } else {
                json!(round_content)
            };
            chat.push(assistant_tool_message(content, &round_calls));
            for c in &round_calls {
                on_event(StreamEvent::Tool(&c.name))?;
                let (result, label) = run_tool_call(c, project, library, &mut proposals);
                tools_used.push(label);
                chat.push(json!({"role": "tool", "tool_call_id": c.id, "content": result}));
            }
            continue;
        }
        let reply = if streamed_text.is_empty() && !round_content.is_empty() {
            // Plain JSON reply was not streamed yet: emit it once.
            on_event(StreamEvent::Delta(&round_content))?;
            round_content
        } else {
            streamed_text.clone()
        };
        if reply.trim().is_empty() {
            return Err("AI stream ended with no assistant content".into());
        }
        let mut out = json!({
            "ok": true,
            "reply": reply,
            "model": model,
            "usage": usage,
            "streamed": streamed_flag,
        });
        if !tools_used.is_empty() {
            out["tools_used"] = json!(tools_used);
        }
        if !proposals.is_empty() {
            out["proposals"] = json!(proposals);
        }
        return Ok(out);
    }
    Err("AI tool loop exceeded the maximum number of rounds".into())
}

/// Derive the OpenAI-compatible model list URL (`<root>/models`) from the configured base URL.
pub fn models_url(cfg: &AiConfig) -> String {
    let base = cfg.base_url.trim().trim_end_matches('/');
    let root = base.strip_suffix("/chat/completions").unwrap_or(base);
    format!("{root}/models")
}

/// List model ids exposed by the configured OpenAI-compatible endpoint (`GET /models`).
pub fn list_models_with_config(cfg: &AiConfig) -> Result<Value, String> {
    if cfg.base_url.trim().is_empty() {
        return Err("AI assistant base_url is not configured. Run `seda ai setup --base-url ... --model ...` or set SEDA_AI_BASE_URL.".into());
    }
    let url = models_url(cfg);
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout(Duration::from_secs(20))
        .build();
    let mut req = agent.get(&url).set("Accept", "application/json");
    if !cfg.api_key.is_empty() {
        req = req.set("Authorization", &format!("Bearer {}", cfg.api_key));
    }
    let response = match req.call() {
        Ok(r) => r,
        Err(ureq::Error::Status(code, response)) => {
            let text = response.into_string().unwrap_or_default();
            let msg = extract_error_message(&text).unwrap_or_else(|| truncate(text.trim(), 300));
            return Err(format!("AI models HTTP {code}: {msg}"));
        }
        Err(e) => return Err(format!("AI models request failed: {e}")),
    };
    let text = response
        .into_string()
        .map_err(|e| format!("cannot read AI models response: {e}"))?;
    let value: Value = serde_json::from_str(&text)
        .map_err(|e| format!("invalid AI models JSON ({e}): {}", truncate(&text, 200)))?;
    let mut models: Vec<String> = Vec::new();
    for key in ["data", "models"] {
        if let Some(arr) = value.get(key).and_then(|v| v.as_array()) {
            for item in arr {
                let id = item
                    .get("id")
                    .and_then(|v| v.as_str())
                    .or_else(|| item.get("name").and_then(|v| v.as_str()))
                    .or_else(|| item.get("model").and_then(|v| v.as_str()))
                    .or_else(|| item.as_str());
                if let Some(id) = id {
                    let id = id.trim();
                    if !id.is_empty() && !models.iter().any(|m| m == id) {
                        models.push(id.to_string());
                    }
                }
            }
        }
    }
    models.sort();
    Ok(json!({"ok": true, "url": url, "models": models}))
}

/// Load project config and list upstream models.
pub fn list_models(project_dir: &Path) -> Result<Value, String> {
    let cfg = load_config(project_dir)?;
    list_models_with_config(&cfg)
}

/// Load config and ask the configured model.
pub fn ask(
    project_dir: &Path,
    project: &Project,
    library: &Library,
    messages: &Value,
) -> Result<Value, String> {
    let cfg = load_config(project_dir)?;
    ask_with_config(&cfg, project_dir, project, library, messages)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn tmp(tag: &str) -> PathBuf {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("seda-ai-{tag}-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn base_config(base_url: &str) -> AiConfig {
        AiConfig {
            base_url: base_url.into(),
            model: "m".into(),
            path: String::new(),
            api_key: String::new(),
            temperature: DEFAULT_TEMPERATURE,
            max_tokens: None,
            timeout_secs: DEFAULT_TIMEOUT_SECS,
            system_prompt: None,
            file_exists: false,
            env_overrides: Vec::new(),
            key_source: "none".into(),
        }
    }

    #[test]
    fn endpoint_normalization() {
        let mut cfg = base_config("https://api.example.com/v1/");
        assert_eq!(cfg.endpoint(), "https://api.example.com/v1/chat/completions");
        cfg.path = "custom/chat".into();
        assert_eq!(cfg.endpoint(), "https://api.example.com/v1/custom/chat");
        cfg.base_url = "http://localhost:8080/v1/chat/completions".into();
        assert_eq!(cfg.endpoint(), "http://localhost:8080/v1/chat/completions");
        cfg.base_url = "http://localhost:11434/v1".into();
        cfg.path = "/api/chat".into();
        assert_eq!(cfg.endpoint(), "http://localhost:11434/v1/api/chat");
        assert!(cfg.configured());
        cfg.model.clear();
        assert!(!cfg.configured());
    }

    #[test]
    fn stream_progress_delta_is_extracted() {
        let chunk = json!({"choices":[{"delta":{"seda_progress":"OpenCode: shell (completed)"}}]});
        assert_eq!(extract_stream_progress(&chunk).as_deref(), Some("OpenCode: shell (completed)"));
        assert!(extract_stream_progress(&json!({"choices":[{"delta":{"content":"x"}}]})).is_none());
        assert!(extract_stream_progress(&json!({"choices":[{"delta":{"seda_progress":"  "}}]})).is_none());
    }

    #[test]
    fn sanitize_messages_filters_and_requires_user() {
        let raw = json!([
            {"role": "system", "content": "ignore me"},
            {"role": "user", "content": "  hello  "},
            {"role": "assistant", "content": ""},
            {"role": "assistant", "content": [{"type": "text", "text": "world"}]},
            {"role": "tool", "content": "nope"}
        ]);
        let out = sanitize_messages(&raw).unwrap();
        assert_eq!(out.len(), 2);
        assert_eq!(out[0], json!({"role": "user", "content": "hello"}));
        assert_eq!(out[1], json!({"role": "assistant", "content": "world"}));
        assert!(sanitize_messages(&json!([{"role": "assistant", "content": "no user"}])).is_err());
        assert!(sanitize_messages(&json!("not an array")).is_err());
        let many: Vec<Value> = (0..40)
            .map(|i| {
                let role = if i % 2 == 0 { "user" } else { "assistant" };
                json!({"role": role, "content": format!("m{i}")})
            })
            .collect();
        let out = sanitize_messages(&Value::Array(many)).unwrap();
        assert_eq!(out.len(), 30);
        assert_eq!(out[0]["content"], "m10");
        assert_eq!(out[29]["content"], "m39");
    }

    #[test]
    fn stream_delta_and_models_url() {
        assert_eq!(
            extract_stream_delta(&json!({"choices": [{"delta": {"content": "hi"}}]})),
            Some("hi".into())
        );
        assert_eq!(
            extract_stream_delta(&json!({"choices": [{"delta": {"content": null}}]})),
            None
        );
        assert_eq!(
            extract_stream_delta(&json!({"choices": [{"delta": {"content": [{"text": "a"}, "b"]}}]})),
            Some("ab".into())
        );
        assert_eq!(
            extract_stream_delta(&json!({"choices": [{"text": "legacy"}]})),
            Some("legacy".into())
        );
        assert_eq!(extract_stream_delta(&json!({"choices": []})), None);
        let mut cfg = base_config("https://api.example.com/v1/");
        assert_eq!(models_url(&cfg), "https://api.example.com/v1/models");
        cfg.base_url = "https://api.example.com/v1/chat/completions".into();
        assert_eq!(models_url(&cfg), "https://api.example.com/v1/models");
        cfg.base_url = "http://localhost:11434/v1".into();
        cfg.path = "/custom".into();
        assert_eq!(models_url(&cfg), "http://localhost:11434/v1/models");
    }

    #[test]
    fn response_parsing_handles_string_array_and_errors() {
        assert_eq!(
            extract_reply(&json!({"choices": [{"message": {"content": "hi"}}]})),
            Some("hi".into())
        );
        assert_eq!(
            extract_reply(&json!({"choices": [{"message": {"content": [{"type": "text", "text": "a"}, {"text": "b"}]}}]})),
            Some("ab".into())
        );
        assert_eq!(
            extract_reply(&json!({"choices": [{"text": "legacy"}]})),
            Some("legacy".into())
        );
        assert_eq!(extract_reply(&json!({"choices": [{"message": {"content": "   "}}]})), None);
        assert_eq!(
            extract_error_message(r#"{"error": {"message": "bad key"}}"#),
            Some("bad key".into())
        );
        assert_eq!(extract_error_message("plain text"), None);
    }

    #[test]
    fn save_config_redacts_key_and_validates() {
        let dir = tmp("cfg");
        let summary = save_config(
            &dir,
            &json!({
                "base_url": "https://api.example.com/v1",
                "model": "test-model",
                "api_key": "unit-secret-key-xyz",
                "temperature": 0.4,
                "timeout_secs": 30,
                "system_prompt": "be brief"
            }),
        )
        .unwrap();
        assert_eq!(summary["configured"], true);
        assert_eq!(summary["has_api_key"], true);
        assert_eq!(summary["has_system_prompt"], true);
        let text = serde_json::to_string(&summary).unwrap();
        assert!(!text.contains("unit-secret-key-xyz"));
        let path = config_path(&dir);
        assert!(path.is_file());
        let saved: AiFileConfig = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved.api_key, "unit-secret-key-xyz");
        assert_eq!(saved.model, "test-model");
        assert_eq!(saved.temperature, Some(0.4));
        assert_eq!(saved.timeout_secs, Some(30));
        assert_eq!(saved.system_prompt.as_deref(), Some("be brief"));

        let cleared = save_config(&dir, &json!({"clear_api_key": true, "clear_system_prompt": true})).unwrap();
        assert_eq!(cleared["has_system_prompt"], false);
        let saved: AiFileConfig = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(saved.api_key.is_empty());
        assert!(saved.system_prompt.is_none());
        assert_eq!(saved.model, "test-model");

        assert!(save_config(&dir, &json!({"base_url": "ftp://bad"})).is_err());
        assert!(save_config(&dir, &json!({"temperature": 9.0})).is_err());
        assert!(save_config(&dir, &json!({"timeout_secs": 0})).is_err());
        assert!(save_config(&dir, &json!({"max_tokens": 0})).is_err());

        let reset = save_config(
            &dir,
            &json!({"reset": true, "base_url": "http://localhost:11434/v1", "model": "llama"}),
        )
        .unwrap();
        assert_eq!(reset["configured"], true);
        let saved: AiFileConfig = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(saved.api_key.is_empty());
        assert!(saved.system_prompt.is_none());
        assert_eq!(saved.temperature, None);
        assert_eq!(saved.timeout_secs, None);
        assert_eq!(saved.model, "llama");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tool_specs_and_execute_tool_cover_all_read_only_tools() {
        let specs = tool_specs();
        let arr = specs.as_array().unwrap();
        let names: Vec<&str> = arr
            .iter()
            .filter_map(|s| s.pointer("/function/name").and_then(|v| v.as_str()))
            .collect();
        for expected in [
            "seda_erc",
            "seda_drc",
            "seda_bom",
            "seda_netlist",
            "seda_board",
            "seda_board_stats",
            "seda_schematic",
            "seda_search_library",
            "seda_get_part",
            "seda_propose_edit",
        ] {
            assert!(names.contains(&expected), "missing tool spec {expected}");
        }
        assert_eq!(names.len(), 10);
        let lib = Library::builtin();
        let mut project = Project::new("tooltest");
        let part = lib.get("R_0603").unwrap();
        project.schematic.symbols.push(seda_core::SchSymbol {
            id: "sym-r1".into(),
            part_id: part.id.clone(),
            reference: "R1".into(),
            value: "10k".into(),
            footprint_id: part.default_footprint().map(|f| f.id.clone()).unwrap_or_default(),
            x: 25.0,
            y: 40.0,
            rotation: 0.0,
            unit: 1,
            dnp: false,
            locked: false,
        });
        let erc = execute_tool("seda_erc", &json!({}), &project, &lib).unwrap();
        assert!(erc.get("violations").is_some(), "{erc}");
        let drc = execute_tool("seda_drc", &json!({}), &project, &lib).unwrap();
        assert!(!drc["checks"].as_array().unwrap().is_empty(), "{drc}");
        let bom = execute_tool("seda_bom", &json!({}), &project, &lib).unwrap();
        assert_eq!(bom["rows"].as_array().unwrap().len(), 1);
        assert_eq!(bom["rows"][0]["refs"][0], "R1");
        let netlist = execute_tool("seda_netlist", &json!({}), &project, &lib).unwrap();
        assert!(netlist["nets"].is_array());
        assert!(netlist["pin_nets"].is_object());
        assert!(netlist["warnings"].is_array());
        let board = execute_tool("seda_board", &json!({}), &project, &lib).unwrap();
        assert_eq!(board["summary"]["footprints"], 0);
        assert!(board["layers"].as_array().unwrap().len() >= 2);
        let stats = execute_tool("seda_board_stats", &json!({}), &project, &lib).unwrap();
        assert_eq!(stats["components"]["footprints"], 0);
        assert!(stats["nets"].is_array());
        assert!(stats["drc"]["total_checks"].as_u64().unwrap() >= 14, "{stats}");
        let sch = execute_tool("seda_schematic", &json!({}), &project, &lib).unwrap();
        assert_eq!(sch["symbols"].as_array().unwrap().len(), 1);
        assert_eq!(sch["symbols"][0]["reference"], "R1");
        assert_eq!(sch["counts"]["wires"], 0);
        let search = execute_tool(
            "seda_search_library",
            &json!({"query": "resistor 0603", "limit": 3}),
            &project,
            &lib,
        )
        .unwrap();
        let parts = search["parts"].as_array().unwrap();
        assert!(!parts.is_empty() && parts.len() <= 3, "{search}");
        assert!(search["total"].as_u64().unwrap() >= parts.len() as u64);
        let part_info = execute_tool("seda_get_part", &json!({"id": "R_0603"}), &project, &lib).unwrap();
        assert_eq!(part_info["id"], "R_0603");
        assert_eq!(part_info["pins"].as_array().unwrap().len(), 2);
        assert_eq!(part_info["footprints"][0]["default"], true);
        assert!(execute_tool("seda_get_part", &json!({"id": "NOPE"}), &project, &lib).is_err());
        assert!(execute_tool("seda_get_part", &json!({}), &project, &lib).is_err());
        assert!(execute_tool("seda_no_such", &json!({}), &project, &lib).is_err());
    }

    #[test]
    fn tool_call_normalization_messages_and_truncation() {
        let raw = json!([
            {"id": "call_1", "type": "function", "function": {"name": "seda_erc", "arguments": "{\"x\":1}"}},
            {"function": {"name": "seda_get_part", "arguments": {"id": "R_0603"}}},
            {"id": "call_bad", "function": {"name": ""}}
        ]);
        let calls = normalize_tool_calls(raw.as_array().unwrap());
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].id, "call_1");
        assert_eq!(calls[0].name, "seda_erc");
        assert_eq!(calls[0].arguments, "{\"x\":1}");
        assert_eq!(calls[1].id, "");
        assert_eq!(calls[1].arguments, "{\"id\":\"R_0603\"}");
        let msg = assistant_tool_message(Value::Null, &calls);
        assert_eq!(msg["role"], "assistant");
        assert!(msg["content"].is_null());
        assert_eq!(msg["tool_calls"].as_array().unwrap().len(), 2);
        assert_eq!(msg["tool_calls"][0]["function"]["name"], "seda_erc");
        assert_eq!(msg["tool_calls"][0]["type"], "function");
        let long = json!({"blob": "x".repeat(MAX_TOOL_RESULT_CHARS + 500)});
        let text = tool_result_text(&long);
        assert!(text.chars().count() <= MAX_TOOL_RESULT_CHARS + 3);
        assert!(text.ends_with("..."));
    }
}
