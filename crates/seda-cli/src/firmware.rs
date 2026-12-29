//! Firmware / behavior logic design (build 61+).
//!
//! The project's `firmware` document maps logical signals to schematic MCU pins/nets and
//! describes board behavior as small reactive rules (`when` condition -> assignments).
//! This module validates the document against the schematic netlist, simulates it
//! deterministically per tick and generates Arduino / C / MicroPython firmware skeletons.
//!
//! Condition grammar (`when`):
//! - empty / `always` : every tick; `start` : once in setup (simulation step 1)
//! - terms joined by `&&`: `NAME`, `!NAME`, `NAME == 0|1|high|low|true|false`,
//!   `NAME != ...`, `rise(NAME)` (input 0 -> 1), `fall(NAME)` (input 1 -> 0)
//! Action grammar: `NAME = 0|1|low|high|off|on|true|false|toggle`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::{json, Value};
use seda_core::{
    FirmwareBehavior, FirmwareDoc, FirmwareSignal, PinType, Project, SchSymbol,
};
use seda_library::Library;
use seda_schematic::extract_netlist;

pub const LANGUAGES: [&str; 3] = ["arduino", "c", "micropython"];
pub const DIRECTIONS: [&str; 3] = ["output", "input", "input_pullup"];
const DEFAULT_LANGUAGE: &str = "arduino";
const DEFAULT_NAME: &str = "firmware";

const C_KEYWORDS: [&str; 40] = [
    "break", "case", "char", "const", "continue", "default", "do", "double", "else", "enum",
    "extern", "float", "for", "goto", "if", "inline", "int", "long", "register", "restrict",
    "return", "short", "signed", "sizeof", "static", "struct", "switch", "typedef", "union",
    "unsigned", "void", "volatile", "while", "bool", "true", "false", "NULL", "def", "import",
    "from",
];

// ---------------------------------------------------------------------------
// Schematic helpers
// ---------------------------------------------------------------------------

fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    if !chars.all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return false;
    }
    !C_KEYWORDS.iter().any(|k| k.eq_ignore_ascii_case(name))
}

/// `(reference, pin number)` -> net name for every connected schematic pin.
fn pin_net_map(project: &Project, library: &Library) -> BTreeMap<(String, String), String> {
    let mut map = BTreeMap::new();
    let netlist = extract_netlist(project, library);
    for net in &netlist.nets {
        let name = net.name.trim();
        if name.is_empty() || name.starts_with("unconnected-") {
            continue;
        }
        for pin in &net.pins {
            if pin.reference.starts_with('#') {
                continue;
            }
            map.insert((pin.reference.clone(), pin.pin.clone()), name.to_string());
        }
    }
    map
}

fn find_symbol<'a>(project: &'a Project, reference: &str) -> Option<&'a SchSymbol> {
    project
        .schematic
        .symbols
        .iter()
        .find(|s| s.reference.eq_ignore_ascii_case(reference.trim()))
}

fn pin_is_signal_capable(t: PinType) -> bool {
    !matches!(
        t,
        PinType::Passive
            | PinType::Free
            | PinType::Unspecified
            | PinType::PowerIn
            | PinType::PowerOut
            | PinType::NoConnect
    )
}

fn pin_is_power(t: PinType) -> bool {
    matches!(t, PinType::PowerIn | PinType::PowerOut)
}

/// Controller-like symbols in the schematic (parts with input/output/bidirectional pins).
pub fn mcu_candidates(project: &Project, library: &Library) -> Vec<Value> {
    let nets = pin_net_map(project, library);
    let mut out = Vec::new();
    for sym in &project.schematic.symbols {
        if sym.reference.starts_with('#') {
            continue;
        }
        let Some(part) = library.get(&sym.part_id) else {
            continue;
        };
        let pins = part.symbol.pin_world(sym);
        if !pins.iter().any(|p| pin_is_signal_capable(p.electrical_type)) {
            continue;
        }
        let pin_values: Vec<Value> = pins
            .iter()
            .map(|p| {
                json!({
                    "number": p.number,
                    "name": p.name,
                    "electrical_type": p.electrical_type.kicad_name(),
                    "net": nets.get(&(sym.reference.clone(), p.number.clone())).cloned(),
                    "signal_capable": pin_is_signal_capable(p.electrical_type) && !pin_is_power(p.electrical_type),
                })
            })
            .collect();
        out.push(json!({
            "reference": sym.reference,
            "part_id": sym.part_id,
            "value": sym.value,
            "mpn": part.mpn,
            "package": part.footprint(&sym.footprint_id).map(|f| f.package.clone()).unwrap_or_default(),
            "pins": pin_values,
        }));
    }
    out
}

struct TargetPin {
    number: String,
    name: String,
    electrical_type: PinType,
    net: Option<String>,
}

struct TargetInfo {
    reference: String,
    part_id: String,
    value: String,
    mpn: String,
    pins: Vec<TargetPin>,
}

fn target_info(project: &Project, library: &Library, reference: &str) -> Option<TargetInfo> {
    let sym = find_symbol(project, reference)?;
    let part = library.get(&sym.part_id)?;
    let nets = pin_net_map(project, library);
    let pins = part
        .symbol
        .pin_world(sym)
        .into_iter()
        .map(|p| TargetPin {
            net: nets.get(&(sym.reference.clone(), p.number.clone())).cloned(),
            number: p.number,
            name: p.name,
            electrical_type: p.electrical_type,
        })
        .collect();
    Some(TargetInfo {
        reference: sym.reference.clone(),
        part_id: sym.part_id.clone(),
        value: sym.value.clone(),
        mpn: part.mpn.clone(),
        pins,
    })
}

/// Schematic net connected to `reference`'s `pin` (pin number or pin name), if any.
pub fn target_pin_net(project: &Project, library: &Library, reference: &str, pin: &str) -> Option<String> {
    let info = target_info(project, library, reference)?;
    let key = pin.trim();
    info.pins
        .iter()
        .find(|p| p.number == key)
        .or_else(|| info.pins.iter().find(|p| !p.name.is_empty() && p.name.eq_ignore_ascii_case(key)))
        .and_then(|p| p.net.clone())
}

// ---------------------------------------------------------------------------
// Document normalization
// ---------------------------------------------------------------------------

pub fn normalize_language(doc: &FirmwareDoc) -> String {
    match doc.language.as_deref().map(|s| s.trim().to_ascii_lowercase()) {
        Some(l) if LANGUAGES.contains(&l.as_str()) => l,
        _ => DEFAULT_LANGUAGE.to_string(),
    }
}

pub fn effective_name(doc: &FirmwareDoc) -> String {
    let raw = doc.name.as_deref().unwrap_or("").trim();
    let cleaned: String = raw
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
        .collect();
    let cleaned = cleaned.trim_matches('_').to_string();
    if cleaned.is_empty() {
        DEFAULT_NAME.to_string()
    } else {
        cleaned
    }
}

fn is_input_signal(direction: &str) -> bool {
    direction == "input" || direction == "input_pullup"
}

pub fn split_action_spec(spec: &str) -> Vec<String> {
    spec.split([';', ',', '\n'])
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

// ---------------------------------------------------------------------------
// Condition / action parsing
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum CondTerm {
    Level { signal: String, value: bool },
    Rise(String),
    Fall(String),
}

#[derive(Debug, Clone, PartialEq)]
struct ParsedCondition {
    start: bool,
    terms: Vec<CondTerm>,
}

fn parse_bool_literal(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "high" | "true" | "on" => Some(true),
        "0" | "low" | "false" | "off" => Some(false),
        _ => None,
    }
}

fn parse_condition(src: &str) -> Result<ParsedCondition, String> {
    let s = src.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("always") {
        return Ok(ParsedCondition { start: false, terms: Vec::new() });
    }
    if s.eq_ignore_ascii_case("start") {
        return Ok(ParsedCondition { start: true, terms: Vec::new() });
    }
    let mut terms = Vec::new();
    for raw in s.split("&&") {
        let mut t = raw.trim();
        if t.is_empty() {
            return Err(format!("empty condition term in '{src}'"));
        }
        if t.len() >= 2 && t.starts_with('!') && !t.starts_with("!=") {
            let name = t[1..].trim();
            if !is_identifier(name) {
                return Err(format!("invalid signal name '{name}' in '{src}'"));
            }
            terms.push(CondTerm::Level { signal: name.to_string(), value: false });
            continue;
        }
        let lower = t.to_ascii_lowercase();
        if lower.starts_with("rise(") || lower.starts_with("fall(") {
            let rise = lower.starts_with("rise(");
            if !t.ends_with(')') {
                return Err(format!("missing ')' in '{t}'"));
            }
            let name = t[if rise { 5 } else { 5 }..t.len() - 1].trim();
            if !is_identifier(name) {
                return Err(format!("invalid signal name '{name}' in '{src}'"));
            }
            terms.push(if rise { CondTerm::Rise(name.to_string()) } else { CondTerm::Fall(name.to_string()) });
            continue;
        }
        // NAME [==|!= VALUE]
        for op in ["==", "!="] {
            if let Some((lhs, rhs)) = t.split_once(op) {
                let name = lhs.trim();
                if !is_identifier(name) {
                    return Err(format!("invalid signal name '{name}' in '{src}'"));
                }
                let Some(v) = parse_bool_literal(rhs) else {
                    return Err(format!("invalid value '{}' in '{src}' (use 0/1/high/low)", rhs.trim()));
                };
                let value = if op == "==" { v } else { !v };
                terms.push(CondTerm::Level { signal: name.to_string(), value });
                t = "";
                break;
            }
        }
        if t.is_empty() {
            continue;
        }
        if !is_identifier(t) {
            return Err(format!("invalid condition term '{t}' in '{src}'"));
        }
        terms.push(CondTerm::Level { signal: t.to_string(), value: true });
    }
    Ok(ParsedCondition { start: false, terms })
}

#[derive(Debug, Clone, PartialEq)]
enum ActionValue {
    Const(bool),
    Toggle,
}

#[derive(Debug, Clone, PartialEq)]
struct ParsedAction {
    signal: String,
    value: ActionValue,
}

fn parse_action(src: &str) -> Result<ParsedAction, String> {
    let s = src.trim();
    let Some((lhs, rhs)) = s.split_once('=') else {
        return Err(format!("action '{s}' must look like 'NAME = value'"));
    };
    let name = lhs.trim();
    if !is_identifier(name) {
        return Err(format!("invalid signal name '{name}' in action '{s}'"));
    }
    let v = rhs.trim();
    let value = if v.eq_ignore_ascii_case("toggle") {
        ActionValue::Toggle
    } else if let Some(b) = parse_bool_literal(v) {
        ActionValue::Const(b)
    } else {
        return Err(format!("invalid action value '{v}' in '{s}' (use 0/1/toggle)"));
    };
    Ok(ParsedAction { signal: name.to_string(), value })
}

/// Compiled behavior for simulation and code generation.
#[derive(Debug, Clone)]
struct CompiledBehavior {
    index: usize,
    label: String,
    when_src: String,
    condition: ParsedCondition,
    actions: Vec<ParsedAction>,
    action_srcs: Vec<String>,
    comment: Option<String>,
}

#[derive(Debug, Clone)]
struct CompiledSignal {
    name: String,
    pin: String,
    net: Option<String>,
    direction: String,
    active_low: bool,
    initial: bool,
    input: bool,
    comment: Option<String>,
    pin_name: Option<String>,
}

#[derive(Debug, Clone)]
struct CompiledLogic {
    signals: Vec<CompiledSignal>,
    behaviors: Vec<CompiledBehavior>,
}

/// Schema-level compile independent of the schematic (signals, names, rules).
fn compile_doc(doc: &FirmwareDoc) -> Result<CompiledLogic, Vec<String>> {
    let mut errors: Vec<String> = Vec::new();
    let mut signals: Vec<CompiledSignal> = Vec::new();
    let mut by_name: BTreeMap<String, usize> = BTreeMap::new();
    let mut pins_seen: BTreeMap<String, String> = BTreeMap::new();
    for (i, sig) in doc.signals.iter().enumerate() {
        let name = sig.name.trim().to_string();
        let label = if name.is_empty() { format!("#{}", i + 1) } else { name.clone() };
        if name.is_empty() {
            errors.push(format!("signal #{label}: name is required"));
            continue;
        }
        if !is_identifier(&name) {
            errors.push(format!("signal '{name}': name must be a C-style identifier (letters, digits, _)"));
            continue;
        }
        if by_name.contains_key(&name) {
            errors.push(format!("signal '{name}': duplicate signal name"));
            continue;
        }
        let direction_raw = sig.direction.as_deref().unwrap_or("").trim().to_ascii_lowercase();
        let direction = if direction_raw.is_empty() { "output".to_string() } else { direction_raw.clone() };
        if !DIRECTIONS.contains(&direction.as_str()) {
            errors.push(format!("signal '{name}': unknown direction '{direction_raw}' (use output, input or input_pullup)"));
        }
        let pin = sig.pin.trim().to_string();
        if pin.is_empty() {
            errors.push(format!("signal '{name}': pin is required (MCU pin number or name)"));
        } else if !pins_seen.contains_key(&pin.to_ascii_lowercase()) {
            pins_seen.insert(pin.to_ascii_lowercase(), name.clone());
        } else {
            errors.push(format!(
                "signal '{name}': pin {pin} is already assigned to signal '{}'",
                pins_seen.get(&pin.to_ascii_lowercase()).cloned().unwrap_or_default()
            ));
        }
        let input = is_input_signal(&direction);
        by_name.insert(name.clone(), signals.len());
        signals.push(CompiledSignal {
            name,
            pin,
            net: sig.net.clone().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
            direction,
            active_low: sig.active_low,
            initial: sig.initial.unwrap_or(false),
            input,
            comment: sig.comment.clone(),
            pin_name: None,
        });
    }
    let signal_index = |name: &str| by_name.get(name).copied();
    let mut behaviors: Vec<CompiledBehavior> = Vec::new();
    for (i, b) in doc.behaviors.iter().enumerate() {
        let label = b
            .name
            .as_deref()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("#{}", i + 1));
        let when_src = b.when.clone().unwrap_or_default();
        let condition = match parse_condition(&when_src) {
            Ok(c) => c,
            Err(e) => {
                errors.push(format!("behavior '{label}': {e}"));
                continue;
            }
        };
        for term in &condition.terms {
            match term {
                CondTerm::Level { signal, .. } => {
                    if signal_index(signal).is_none() {
                        errors.push(format!("behavior '{label}': condition references unknown signal '{signal}'"));
                    }
                }
                CondTerm::Rise(s) | CondTerm::Fall(s) => match signal_index(s) {
                    None => errors.push(format!("behavior '{label}': condition references unknown signal '{s}'")),
                    Some(idx) => {
                        if !signals[idx].input {
                            errors.push(format!("behavior '{label}': rise({s})/fall({s}) needs an input signal (signal '{s}' is {})", signals[idx].direction));
                        }
                    }
                },
            }
        }
        let mut action_srcs: Vec<String> = Vec::new();
        for raw in &b.actions {
            if raw.contains(';') || raw.contains('\n') || raw.contains(',') {
                action_srcs.extend(split_action_spec(raw));
            } else if !raw.trim().is_empty() {
                action_srcs.push(raw.trim().to_string());
            }
        }
        if action_srcs.is_empty() {
            errors.push(format!("behavior '{label}': at least one action is required (e.g. \"LED = toggle\")"));
        }
        let mut actions = Vec::new();
        for src in &action_srcs {
            match parse_action(src) {
                Ok(a) => match signal_index(&a.signal) {
                    None => errors.push(format!("behavior '{label}': action '{src}' assigns unknown signal '{}'", a.signal)),
                    Some(idx) => {
                        if signals[idx].input {
                            errors.push(format!(
                                "behavior '{label}': action '{src}' writes to input signal '{}' (direction {})",
                                a.signal, signals[idx].direction
                            ));
                        } else {
                            actions.push(a);
                        }
                    }
                },
                Err(e) => errors.push(format!("behavior '{label}': {e}")),
            }
        }
        behaviors.push(CompiledBehavior {
            index: i,
            label,
            when_src,
            condition,
            actions,
            action_srcs,
            comment: b.comment.clone().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
        });
    }
    if errors.is_empty() {
        Ok(CompiledLogic { signals, behaviors })
    } else {
        Err(errors)
    }
}

// ---------------------------------------------------------------------------
// Validation (schema + schematic consistency)
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
pub struct Validation {
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

impl Validation {
    pub fn ok(&self) -> bool {
        self.errors.is_empty()
    }
    pub fn to_json(&self) -> Value {
        json!({
            "ok": self.errors.is_empty(),
            "errors": self.errors,
            "warnings": self.warnings,
        })
    }
}

pub fn validate_doc(project: &Project, library: &Library) -> Validation {
    validate_firmware(project, library, &project.firmware)
}

/// Validate an arbitrary firmware document against `project`'s schematic (used by the Web
/// dialog for unsaved edits and by `generate` when a document override is supplied).
pub fn validate_firmware(project: &Project, library: &Library, doc: &FirmwareDoc) -> Validation {
    let mut v = Validation::default();
    match compile_doc(doc) {
        Ok(logic) => {
            let target = doc
                .target
                .as_deref()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty());
            if let Some(lang) = doc.language.as_deref().map(|s| s.trim()).filter(|s| !s.is_empty()) {
                if !LANGUAGES.contains(&lang.to_ascii_lowercase().as_str()) {
                    v.errors.push(format!(
                        "firmware: unknown language '{lang}' (use arduino, c or micropython)"
                    ));
                }
            } else {
                v.warnings.push(format!("firmware: language is not set (defaults to {DEFAULT_LANGUAGE})"));
            }
            if let Some(t) = target {
                let Some(info) = target_info(project, library, t) else {
                    let msg = match find_symbol(project, t) {
                        Some(sym) => format!("firmware target '{}' ({}) has no library part", sym.reference, sym.part_id),
                        None => format!("firmware target '{t}' is not a schematic symbol reference"),
                    };
                    v.errors.push(msg.clone());
                    return v;
                };
                if !info.pins.iter().any(|p| pin_is_signal_capable(p.electrical_type)) {
                    v.warnings.push(format!(
                        "firmware target {} ({}) has no input/output/bidirectional pins",
                        info.reference, info.part_id
                    ));
                }
                for sig in &logic.signals {
                    let pin_key = sig.pin.trim();
                    let found = info
                        .pins
                        .iter()
                        .find(|p| p.number == pin_key)
                        .or_else(|| {
                            info.pins
                                .iter()
                                .find(|p| !p.name.is_empty() && p.name.eq_ignore_ascii_case(pin_key))
                        });
                    let Some(pin) = found else {
                        v.errors.push(format!(
                            "signal '{}': pin '{}' does not exist on target {} ({})",
                            sig.name, sig.pin, info.reference, info.part_id
                        ));
                        continue;
                    };
                    if pin_is_power(pin.electrical_type) {
                        v.errors.push(format!(
                            "signal '{}': pin {} ({}) of {} is a power pin and cannot be a GPIO signal",
                            sig.name, pin.number, pin.name, info.reference
                        ));
                        continue;
                    }
                    match (&pin.net, &sig.net) {
                        (Some(actual), Some(want)) => {
                            if !actual.eq_ignore_ascii_case(want) {
                                v.errors.push(format!(
                                    "signal '{}': pin {} ({}) of {} is on net '{actual}', not '{want}'",
                                    sig.name, pin.number, pin.name, info.reference
                                ));
                            }
                        }
                        (Some(actual), None) => {
                            v.warnings.push(format!(
                                "signal '{}': pin {} ({}) is on schematic net '{actual}' but the signal has no net set",
                                sig.name, pin.number, pin.name
                            ));
                        }
                        (None, Some(want)) => {
                            v.errors.push(format!(
                                "signal '{}': pin {} ({}) of {} is not connected in the schematic (expected net '{want}')",
                                sig.name, pin.number, pin.name, info.reference
                            ));
                        }
                        (None, None) => {
                            v.warnings.push(format!(
                                "signal '{}': pin {} ({}) of {} is not connected to a schematic net",
                                sig.name, pin.number, pin.name, info.reference
                            ));
                        }
                    }
                }
            } else if !logic.signals.is_empty() || !logic.behaviors.is_empty() {
                v.warnings.push("firmware: target MCU is not set (schematic pin/net checks skipped)".into());
            }
            if logic.signals.is_empty() {
                v.warnings.push("firmware: no signals defined".into());
            }
            if logic.behaviors.is_empty() {
                v.warnings.push("firmware: no behaviors defined".into());
            }
        }
        Err(errs) => v.errors.extend(errs),
    }
    v
}

/// Rich description: current document, validation, MCU candidates and target pin map.
pub fn describe(project: &Project, library: &Library) -> Value {
    let doc = &project.firmware;
    let validation = validate_doc(project, library);
    let target = doc.target.as_deref().map(|s| s.trim()).filter(|s| !s.is_empty());
    let target_detail = target.and_then(|t| {
        target_info(project, library, t).map(|info| {
            let pins: Vec<Value> = info
                .pins
                .iter()
                .map(|p| {
                    json!({
                        "number": p.number,
                        "name": p.name,
                        "electrical_type": p.electrical_type.kicad_name(),
                        "net": p.net,
                        "signal_capable": pin_is_signal_capable(p.electrical_type) && !pin_is_power(p.electrical_type),
                    })
                })
                .collect();
            json!({
                "reference": info.reference,
                "part_id": info.part_id,
                "value": info.value,
                "mpn": info.mpn,
                "pins": pins,
            })
        })
    });
    json!({
        "ok": validation.ok(),
        "firmware": doc,
        "language": normalize_language(doc),
        "name": effective_name(doc),
        "target": target_detail,
        "mcu_candidates": mcu_candidates(project, library),
        "validation": validation.to_json(),
        "generate_dir": "firmware",
    })
}

// ---------------------------------------------------------------------------
// Simulation
// ---------------------------------------------------------------------------

fn cond_term_true(
    term: &CondTerm,
    state: &BTreeMap<String, bool>,
    prev_inputs: &BTreeMap<String, bool>,
    inputs: &BTreeMap<String, bool>,
    is_input: &BTreeMap<String, bool>,
) -> bool {
    match term {
        CondTerm::Level { signal, value } => {
            let cur = if is_input.get(signal).copied().unwrap_or(false) {
                inputs.get(signal).copied().unwrap_or(false)
            } else {
                state.get(signal).copied().unwrap_or(false)
            };
            cur == *value
        }
        CondTerm::Rise(signal) => {
            let cur = inputs.get(signal).copied().unwrap_or(false);
            let prev = prev_inputs.get(signal).copied().unwrap_or(false);
            cur && !prev
        }
        CondTerm::Fall(signal) => {
            let cur = inputs.get(signal).copied().unwrap_or(false);
            let prev = prev_inputs.get(signal).copied().unwrap_or(false);
            !cur && prev
        }
    }
}

fn bool_map_json(names: &[String], values: &BTreeMap<String, bool>) -> Value {
    let mut m = serde_json::Map::new();
    for n in names {
        m.insert(n.clone(), json!(if values.get(n).copied().unwrap_or(false) { 1 } else { 0 }));
    }
    Value::Object(m)
}

/// Deterministic tick simulation of the firmware document (independent of the schematic).
///
/// `inputs` maps input signal names to per-step levels (missing values are 0). With
/// `steps = None` the number of steps is the longest stimulus (at least 1).
pub fn simulate(
    doc: &FirmwareDoc,
    steps: Option<usize>,
    inputs: &BTreeMap<String, Vec<u8>>,
) -> Result<Value, String> {
    let logic = compile_doc(doc).map_err(|e| format!("firmware has errors: {}", e.join("; ")))?;
    let input_names: Vec<String> = logic.signals.iter().filter(|s| s.input).map(|s| s.name.clone()).collect();
    let output_names: Vec<String> = logic.signals.iter().filter(|s| !s.input).map(|s| s.name.clone()).collect();
    let is_input: BTreeMap<String, bool> = logic.signals.iter().map(|s| (s.name.clone(), s.input)).collect();
    for key in inputs.keys() {
        match logic.signals.iter().find(|s| &s.name == key) {
            None => return Err(format!("input '{key}' is not a defined signal")),
            Some(sig) if !sig.input => {
                return Err(format!(
                    "input '{key}' is an {} signal; stimulus can only drive input signals",
                    sig.direction
                ))
            }
            _ => {}
        }
    }
    if steps == Some(0) {
        return Err("steps must be >= 1".into());
    }
    let max_input_len = inputs.values().map(|v| v.len()).max().unwrap_or(0);
    let step_count = match steps {
        Some(n) => n.max(1),
        None => max_input_len.max(1),
    };
    if step_count > 100_000 {
        return Err("steps is limited to 100000".into());
    }
    let mut state: BTreeMap<String, bool> = BTreeMap::new();
    for sig in &logic.signals {
        state.insert(sig.name.clone(), if sig.input { false } else { sig.initial });
    }
    let mut prev_inputs: BTreeMap<String, bool> = BTreeMap::new();
    for name in &input_names {
        prev_inputs.insert(name.clone(), false);
    }
    let mut out_steps: Vec<Value> = Vec::new();
    for step in 0..step_count {
        let mut cur_inputs: BTreeMap<String, bool> = BTreeMap::new();
        for name in &input_names {
            let v = inputs
                .get(name)
                .and_then(|vec| vec.get(step).copied())
                .unwrap_or(0);
            let b = v != 0;
            cur_inputs.insert(name.clone(), b);
            state.insert(name.clone(), b);
        }
        let mut fired: Vec<String> = Vec::new();
        for b in &logic.behaviors {
            let active = if b.condition.start {
                step == 0
            } else {
                b.condition.terms.iter().all(|t| cond_term_true(t, &state, &prev_inputs, &cur_inputs, &is_input))
            };
            if !active {
                continue;
            }
            fired.push(b.label.clone());
            for a in &b.actions {
                let cur = state.get(&a.signal).copied().unwrap_or(false);
                let next = match a.value {
                    ActionValue::Const(v) => v,
                    ActionValue::Toggle => !cur,
                };
                state.insert(a.signal.clone(), next);
            }
        }
        prev_inputs = cur_inputs.clone();
        let mut step_obj = serde_json::Map::new();
        step_obj.insert("step".into(), json!(step + 1));
        step_obj.insert("inputs".into(), bool_map_json(&input_names, &cur_inputs));
        step_obj.insert("outputs".into(), bool_map_json(&output_names, &state));
        step_obj.insert("fired".into(), json!(fired));
        out_steps.push(Value::Object(step_obj));
    }
    Ok(json!({
        "ok": true,
        "steps": out_steps,
        "steps_count": step_count,
        "inputs": input_names,
        "outputs": output_names,
        "final_outputs": bool_map_json(&output_names, &state),
        "signal_count": logic.signals.len(),
        "behavior_count": logic.behaviors.len(),
    }))
}

// ---------------------------------------------------------------------------
// Firmware skeleton generation
// ---------------------------------------------------------------------------

fn c_ident_upper(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            out.push(c.to_ascii_uppercase());
        } else {
            out.push('_');
        }
    }
    out
}

fn normalize_pin_token(pin: &str) -> String {
    let p = pin.trim();
    if p.parse::<u32>().is_ok() || is_identifier(p) {
        p.to_string()
    } else {
        let cleaned: String = p
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' })
            .collect();
        if cleaned.is_empty() {
            "0".to_string()
        } else {
            cleaned
        }
    }
}

struct GenContext<'a> {
    project_name: &'a str,
    language: String,
    target_desc: String,
    signals: Vec<CompiledSignal>,
    behaviors: Vec<CompiledBehavior>,
    custom_code: Option<String>,
}

fn signal_header_lines(ctx: &GenContext) -> Vec<String> {
    let mut lines = vec![
        format!("sEDA firmware skeleton ({}) - generated from project \"{}\".", ctx.language, ctx.project_name),
        format!("Target: {}  |  Signals: {}  |  Behaviors: {}", ctx.target_desc, ctx.signals.len(), ctx.behaviors.len()),
    ];
    if ctx.signals.iter().any(|s| s.pin_name.is_some()) {
        lines.push("PIN_* values are schematic pin numbers/names; align them with your board core before flashing.".into());
    }
    lines
}

fn wiring_lines(ctx: &GenContext) -> Vec<String> {
    let mut out = Vec::new();
    for s in &ctx.signals {
        let net = s.net.clone().unwrap_or_else(|| "-".into());
        let pn = s.pin_name.clone().unwrap_or_default();
        let pin_txt = if pn.is_empty() || pn == s.pin {
            format!("pin {}", s.pin)
        } else {
            format!("pin {} ({})", s.pin, pn)
        };
        out.push(format!(
            "  {:<10} {}  net {}  {}{}{}",
            s.name,
            pin_txt,
            net,
            s.direction,
            if s.active_low { "  active-low" } else { "" },
            s.comment.as_deref().map(|c| format!("  # {c}")).unwrap_or_default()
        ));
    }
    out
}

fn cond_c(cond: &ParsedCondition, ctx: &GenContext) -> String {
    if cond.start {
        return String::new();
    }
    if cond.terms.is_empty() {
        return "true".into();
    }
    let is_input = |name: &str| ctx.signals.iter().any(|s| s.name == name && s.input);
    let mut parts = Vec::new();
    for t in &cond.terms {
        match t {
            CondTerm::Level { signal, value } => {
                let expr = if is_input(signal) {
                    format!("cur_{signal}")
                } else {
                    format!("sig_{signal}")
                };
                parts.push(if *value { expr } else { format!("(!{expr})") });
            }
            CondTerm::Rise(s) => parts.push(format!("(cur_{s} && !prev_{s})")),
            CondTerm::Fall(s) => parts.push(format!("(!cur_{s} && prev_{s})")),
        }
    }
    parts.join(" && ")
}

fn gen_arduino(ctx: &GenContext) -> String {
    let mut out = String::new();
    for l in signal_header_lines(ctx) {
        out.push_str(&format!("// {l}\n"));
    }
    out.push_str("//\n// Wiring:\n");
    for l in wiring_lines(ctx) {
        out.push_str(&format!("//{l}\n"));
    }
    out.push('\n');
    for s in &ctx.signals {
        let pn = s.pin_name.as_deref().unwrap_or("");
        let extra = if !pn.is_empty() && pn != s.pin { format!(" ({pn})") } else { String::new() };
        let net = s.net.as_deref().unwrap_or("-");
        out.push_str(&format!(
            "#define PIN_{} {}  // pin {}{}, net {}\n",
            c_ident_upper(&s.name),
            normalize_pin_token(&s.pin),
            s.pin,
            extra,
            net
        ));
    }
    out.push('\n');
    for s in &ctx.signals {
        if !s.input {
            out.push_str(&format!("static bool sig_{} = {};\n", s.name, if s.initial { "true" } else { "false" }));
        }
    }
    for s in &ctx.signals {
        if s.input {
            out.push_str(&format!("static bool prev_{} = false;\n", s.name));
        }
    }
    out.push_str(
        "\nstatic void write_signal(int pin, bool active_low, bool value) {\n\
         \x20 digitalWrite(pin, (active_low ? !value : value) ? HIGH : LOW);\n\
         }\n\nstatic bool read_signal(int pin, bool active_low) {\n\
         \x20 bool v = digitalRead(pin) == HIGH;\n\
         \x20 return active_low ? !v : v;\n\
         }\n\n",
    );
    // setup()
    out.push_str("void setup() {\n");
    for s in &ctx.signals {
        let pin = format!("PIN_{}", c_ident_upper(&s.name));
        if s.input {
            if s.direction == "input_pullup" {
                out.push_str(&format!("  pinMode({pin}, INPUT_PULLUP);\n"));
            } else {
                out.push_str(&format!("  pinMode({pin}, INPUT);\n"));
            }
        } else {
            out.push_str(&format!("  pinMode({pin}, OUTPUT);\n"));
            out.push_str(&format!(
                "  write_signal({pin}, {}, sig_{});\n",
                if s.active_low { "true" } else { "false" },
                s.name
            ));
        }
    }
    for b in &ctx.behaviors {
        if !b.condition.start {
            continue;
        }
        out.push_str(&format!("  // behavior {} ({}): start -> {}\n", b.index + 1, b.label, b.action_srcs.join("; ")));
        for a in &b.actions {
            match a.value {
                ActionValue::Const(v) => out.push_str(&format!("  sig_{} = {};\n", a.signal, if v { "true" } else { "false" })),
                ActionValue::Toggle => out.push_str(&format!("  sig_{} = !sig_{};\n", a.signal, a.signal)),
            }
        }
    }
    for s in &ctx.signals {
        if !s.input {
            out.push_str(&format!(
                "  write_signal(PIN_{}, {}, sig_{});\n",
                c_ident_upper(&s.name),
                if s.active_low { "true" } else { "false" },
                s.name
            ));
        }
    }
    out.push_str("}\n\n");
    // loop()
    out.push_str("void loop() {\n");
    for s in &ctx.signals {
        if s.input {
            out.push_str(&format!(
                "  bool cur_{} = read_signal(PIN_{}, {});\n",
                s.name,
                c_ident_upper(&s.name),
                if s.active_low { "true" } else { "false" }
            ));
        }
    }
    for b in &ctx.behaviors {
        if b.condition.start {
            continue;
        }
        let cond = cond_c(&b.condition, ctx);
        out.push_str(&format!(
            "  // behavior {} ({}): {} -> {}\n",
            b.index + 1,
            b.label,
            if b.when_src.trim().is_empty() { "always" } else { b.when_src.trim() },
            b.action_srcs.join("; ")
        ));
        out.push_str(&format!("  if ({cond}) {{\n"));
        for a in &b.actions {
            match a.value {
                ActionValue::Const(v) => out.push_str(&format!("    sig_{} = {};\n", a.signal, if v { "true" } else { "false" })),
                ActionValue::Toggle => out.push_str(&format!("    sig_{} = !sig_{};\n", a.signal, a.signal)),
            }
        }
        out.push_str("  }\n");
    }
    for s in &ctx.signals {
        if !s.input {
            out.push_str(&format!(
                "  write_signal(PIN_{}, {}, sig_{});\n",
                c_ident_upper(&s.name),
                if s.active_low { "true" } else { "false" },
                s.name
            ));
        }
    }
    for s in &ctx.signals {
        if s.input {
            out.push_str(&format!("  prev_{} = cur_{};\n", s.name, s.name));
        }
    }
    out.push_str("  delay(10);\n}\n");
    if let Some(code) = &ctx.custom_code {
        if !code.trim().is_empty() {
            out.push_str("\n// --- custom code (appended by sEDA) ---\n");
            out.push_str(code.trim_end());
            out.push('\n');
        }
    }
    out
}

fn gen_c(ctx: &GenContext) -> String {
    let mut out = String::new();
    out.push_str("/*\n");
    for l in signal_header_lines(ctx) {
        out.push_str(&format!(" * {l}\n"));
    }
    out.push_str(" *\n * Wiring:\n");
    for l in wiring_lines(ctx) {
        out.push_str(&format!(" *{l}\n"));
    }
    out.push_str(" */\n#include <stdbool.h>\n#include <stdint.h>\n\n");
    out.push_str("/* Hardware abstraction: replace these stubs with your MCU SDK / registers. */\n");
    for s in &ctx.signals {
        let pn = s.pin_name.as_deref().unwrap_or("");
        let extra = if !pn.is_empty() && pn != s.pin { format!(" ({pn})") } else { String::new() };
        let net = s.net.as_deref().unwrap_or("-");
        out.push_str(&format!(
            "#define PIN_{} {} /* pin {}{}, net {} */\n",
            c_ident_upper(&s.name),
            normalize_pin_token(&s.pin),
            s.pin,
            extra,
            net
        ));
    }
    out.push_str(
        "static void hw_pin_mode_output(int pin) { (void)pin; }\n\
         static void hw_pin_mode_input(int pin, bool pullup) { (void)pin; (void)pullup; }\n\
         static bool hw_pin_read(int pin) { (void)pin; return false; }\n\
         static void hw_pin_write(int pin, bool level) { (void)pin; (void)level; }\n\
         static void hw_delay_ms(uint32_t ms) { (void)ms; }\n\n",
    );
    for s in &ctx.signals {
        if !s.input {
            out.push_str(&format!("static bool sig_{} = {};\n", s.name, if s.initial { "true" } else { "false" }));
        }
    }
    for s in &ctx.signals {
        if s.input {
            out.push_str(&format!("static bool prev_{} = false;\n", s.name));
        }
    }
    out.push_str(
        "\nstatic void write_signal(int pin, bool active_low, bool value) {\n\
         \x20 hw_pin_write(pin, active_low ? !value : value);\n\
         }\n\nstatic bool read_signal(int pin, bool active_low) {\n\
         \x20 bool v = hw_pin_read(pin);\n\
         \x20 return active_low ? !v : v;\n\
         }\n\n",
    );
    out.push_str("void firmware_setup(void) {\n");
    for s in &ctx.signals {
        let pin = format!("PIN_{}", c_ident_upper(&s.name));
        if s.input {
            out.push_str(&format!(
                "  hw_pin_mode_input({pin}, {});\n",
                if s.direction == "input_pullup" { "true" } else { "false" }
            ));
        } else {
            out.push_str(&format!("  hw_pin_mode_output({pin});\n"));
        }
    }
    for b in &ctx.behaviors {
        if !b.condition.start {
            continue;
        }
        out.push_str(&format!("  /* behavior {} ({}): start -> {} */\n", b.index + 1, b.label, b.action_srcs.join("; ")));
        for a in &b.actions {
            match a.value {
                ActionValue::Const(v) => out.push_str(&format!("  sig_{} = {};\n", a.signal, if v { "true" } else { "false" })),
                ActionValue::Toggle => out.push_str(&format!("  sig_{} = !sig_{};\n", a.signal, a.signal)),
            }
        }
    }
    for s in &ctx.signals {
        if !s.input {
            out.push_str(&format!(
                "  write_signal(PIN_{}, {}, sig_{});\n",
                c_ident_upper(&s.name),
                if s.active_low { "true" } else { "false" },
                s.name
            ));
        }
    }
    out.push_str("}\n\n");
    out.push_str("void firmware_tick(void) {\n");
    for s in &ctx.signals {
        if s.input {
            out.push_str(&format!(
                "  bool cur_{} = read_signal(PIN_{}, {});\n",
                s.name,
                c_ident_upper(&s.name),
                if s.active_low { "true" } else { "false" }
            ));
        }
    }
    for b in &ctx.behaviors {
        if b.condition.start {
            continue;
        }
        let cond = cond_c(&b.condition, ctx);
        out.push_str(&format!(
            "  /* behavior {} ({}): {} -> {} */\n",
            b.index + 1,
            b.label,
            if b.when_src.trim().is_empty() { "always" } else { b.when_src.trim() },
            b.action_srcs.join("; ")
        ));
        out.push_str(&format!("  if ({cond}) {{\n"));
        for a in &b.actions {
            match a.value {
                ActionValue::Const(v) => out.push_str(&format!("    sig_{} = {};\n", a.signal, if v { "true" } else { "false" })),
                ActionValue::Toggle => out.push_str(&format!("    sig_{} = !sig_{};\n", a.signal, a.signal)),
            }
        }
        out.push_str("  }\n");
    }
    for s in &ctx.signals {
        if !s.input {
            out.push_str(&format!(
                "  write_signal(PIN_{}, {}, sig_{});\n",
                c_ident_upper(&s.name),
                if s.active_low { "true" } else { "false" },
                s.name
            ));
        }
    }
    for s in &ctx.signals {
        if s.input {
            out.push_str(&format!("  prev_{} = cur_{};\n", s.name, s.name));
        }
    }
    out.push_str("  hw_delay_ms(10);\n}\n");
    if let Some(code) = &ctx.custom_code {
        if !code.trim().is_empty() {
            out.push_str("\n/* --- custom code (appended by sEDA) --- */\n");
            out.push_str(code.trim_end());
            out.push('\n');
        }
    }
    out
}

fn py_pin_arg(pin: &str) -> String {
    let p = pin.trim();
    if p.parse::<u32>().is_ok() {
        p.to_string()
    } else if is_identifier(p) {
        format!("\"{p}\"")
    } else {
        let cleaned: String = p.chars().filter(|c| c.is_ascii_digit()).collect();
        if cleaned.is_empty() {
            "0".to_string()
        } else {
            cleaned
        }
    }
}

fn cond_py(cond: &ParsedCondition, ctx: &GenContext) -> String {
    if cond.start {
        return String::new();
    }
    if cond.terms.is_empty() {
        return "True".into();
    }
    let is_input = |name: &str| ctx.signals.iter().any(|s| s.name == name && s.input);
    let mut parts = Vec::new();
    for t in &cond.terms {
        match t {
            CondTerm::Level { signal, value } => {
                let expr = if is_input(signal) {
                    format!("cur[\"{signal}\"]")
                } else {
                    format!("state[\"{signal}\"]")
                };
                parts.push(if *value { expr } else { format!("(not {expr})") });
            }
            CondTerm::Rise(s) => parts.push(format!("(cur[\"{s}\"] and not prev[\"{s}\"])")),
            CondTerm::Fall(s) => parts.push(format!("(not cur[\"{s}\"] and prev[\"{s}\"])")),
        }
    }
    parts.join(" and ")
}

fn gen_micropython(ctx: &GenContext) -> String {
    let mut out = String::new();
    for l in signal_header_lines(ctx) {
        out.push_str(&format!("# {l}\n"));
    }
    out.push_str("#\n# Wiring:\n");
    for l in wiring_lines(ctx) {
        out.push_str(&format!("#{l}\n"));
    }
    out.push_str("\nfrom machine import Pin\nimport time\n\n");
    for s in &ctx.signals {
        let pin = py_pin_arg(&s.pin);
        let mode = match s.direction.as_str() {
            "input" => "Pin.IN",
            "input_pullup" => "Pin.IN, Pin.PULL_UP",
            _ => "Pin.OUT",
        };
        let pn = s.pin_name.as_deref().unwrap_or("");
        let extra = if !pn.is_empty() && pn != s.pin { format!(" ({pn})") } else { String::new() };
        let net = s.net.as_deref().unwrap_or("-");
        out.push_str(&format!(
            "{} = Pin({}, {})  # pin {}{}, net {}, {}\n",
            s.name, pin, mode, s.pin, extra, net, s.direction
        ));
    }
    out.push_str("\nstate = {");
    let outs: Vec<String> = ctx
        .signals
        .iter()
        .filter(|s| !s.input)
        .map(|s| format!("\"{}\": {}", s.name, if s.initial { "True" } else { "False" }))
        .collect();
    out.push_str(&outs.join(", "));
    out.push_str("}\nprev = {");
    let ins: Vec<String> = ctx
        .signals
        .iter()
        .filter(|s| s.input)
        .map(|s| format!("\"{}\": False", s.name))
        .collect();
    out.push_str(&ins.join(", "));
    out.push_str("}\n\n");
    out.push_str(
        "def write_signal(pin, active_low, value):\n\
         \x20   pin.value((not value) if active_low else bool(value))\n\n\
         def read_signal(pin, active_low):\n\
         \x20   v = bool(pin.value())\n\
         \x20   return (not v) if active_low else v\n\n",
    );
    out.push_str("def setup():\n");
    let mut setup_lines: Vec<String> = Vec::new();
    for b in &ctx.behaviors {
        if !b.condition.start {
            continue;
        }
        setup_lines.push(format!("    # behavior {} ({}): start -> {}", b.index + 1, b.label, b.action_srcs.join("; ")));
        for a in &b.actions {
            match a.value {
                ActionValue::Const(v) => setup_lines.push(format!("    state[\"{}\"] = {}", a.signal, if v { "True" } else { "False" })),
                ActionValue::Toggle => setup_lines.push(format!("    state[\"{}\"] = not state[\"{}\"]", a.signal, a.signal)),
            }
        }
    }
    for s in &ctx.signals {
        if !s.input {
            setup_lines.push(format!(
                "    write_signal({}, {}, state[\"{}\"])",
                s.name,
                if s.active_low { "True" } else { "False" },
                s.name
            ));
        }
    }
    if setup_lines.is_empty() {
        out.push_str("    pass\n");
    } else {
        for l in setup_lines {
            out.push_str(&l);
            out.push('\n');
        }
    }
    out.push_str("\n\ndef tick():\n");
    let mut tick_lines: Vec<String> = Vec::new();
    for s in &ctx.signals {
        if s.input {
            tick_lines.push(format!(
                "    cur[\"{}\"] = read_signal({}, {})",
                s.name,
                s.name,
                if s.active_low { "True" } else { "False" }
            ));
        }
    }
    let mut cur_init: Vec<String> = Vec::new();
    for s in &ctx.signals {
        if s.input {
            cur_init.push(format!("\"{}\": False", s.name));
        }
    }
    for b in &ctx.behaviors {
        if b.condition.start {
            continue;
        }
        let cond = cond_py(&b.condition, ctx);
        tick_lines.push(format!(
            "    # behavior {} ({}): {} -> {}",
            b.index + 1,
            b.label,
            if b.when_src.trim().is_empty() { "always" } else { b.when_src.trim() },
            b.action_srcs.join("; ")
        ));
        tick_lines.push(format!("    if {cond}:"));
        for a in &b.actions {
            match a.value {
                ActionValue::Const(v) => tick_lines.push(format!("        state[\"{}\"] = {}", a.signal, if v { "True" } else { "False" })),
                ActionValue::Toggle => tick_lines.push(format!("        state[\"{}\"] = not state[\"{}\"]", a.signal, a.signal)),
            }
        }
    }
    for s in &ctx.signals {
        if !s.input {
            tick_lines.push(format!(
                "    write_signal({}, {}, state[\"{}\"])",
                s.name,
                if s.active_low { "True" } else { "False" },
                s.name
            ));
        }
    }
    for s in &ctx.signals {
        if s.input {
            tick_lines.push(format!("    prev[\"{}\"] = cur[\"{}\"]", s.name, s.name));
        }
    }
    if !cur_init.is_empty() {
        // `cur` is created before the first read; keep the declaration at the top of tick().
        let decl = format!("    cur = {{{}}}", cur_init.join(", "));
        let mut all = vec![decl];
        all.extend(tick_lines);
        for l in all {
            out.push_str(&l);
            out.push('\n');
        }
    } else {
        if tick_lines.is_empty() {
            out.push_str("    pass\n");
        } else {
            for l in tick_lines {
                out.push_str(&l);
                out.push('\n');
            }
        }
    }
    out.push_str("\n\nsetup()\nwhile True:\n    tick()\n    time.sleep_ms(10)\n");
    if let Some(code) = &ctx.custom_code {
        if !code.trim().is_empty() {
            out.push_str("\n# --- custom code (appended by sEDA) ---\n");
            out.push_str(code.trim_end());
            out.push('\n');
        }
    }
    out
}

/// Generate firmware skeleton + pin map into `out_dir`. Validation errors abort generation.
pub fn generate(
    project: &Project,
    library: &Library,
    doc: &FirmwareDoc,
    out_dir: &Path,
) -> Result<Value, String> {
    let validation = validate_firmware(project, library, doc);
    if !validation.ok() {
        return Err(format!("firmware validation failed: {}", validation.errors.join("; ")));
    }
    let logic = compile_doc(doc).map_err(|e| format!("firmware has errors: {}", e.join("; ")))?;
    let language = normalize_language(doc);
    let name = effective_name(doc);
    let target_ref = doc.target.as_deref().map(|s| s.trim()).filter(|s| !s.is_empty());
    let target = target_ref.and_then(|t| target_info(project, library, t));
    let mut signals = logic.signals;
    for sig in &mut signals {
        if let Some(info) = &target {
            let key = sig.pin.trim();
            if let Some(pin) = info
                .pins
                .iter()
                .find(|p| p.number == key)
                .or_else(|| info.pins.iter().find(|p| !p.name.is_empty() && p.name.eq_ignore_ascii_case(key)))
            {
                sig.pin_name = Some(pin.name.clone());
            }
        }
    }
    let target_desc = match (&target, target_ref) {
        (Some(info), _) => format!(
            "{} ({}{})",
            info.reference,
            info.part_id,
            if info.mpn.is_empty() { String::new() } else { format!(", {}", info.mpn) }
        ),
        (None, Some(t)) => t.to_string(),
        (None, None) => "(no target MCU)".to_string(),
    };
    let ctx = GenContext {
        project_name: &project.name,
        language: language.clone(),
        target_desc,
        signals,
        behaviors: logic.behaviors,
        custom_code: doc.custom_code.clone(),
    };
    let (file_name, source) = match language.as_str() {
        "c" => (format!("{name}.c"), gen_c(&ctx)),
        "micropython" => (format!("{name}.py"), gen_micropython(&ctx)),
        _ => (format!("{name}.ino"), gen_arduino(&ctx)),
    };
    // pinmap.md
    let mut pinmap = String::new();
    pinmap.push_str(&format!("# Firmware pin map - {}\n\n", project.name));
    pinmap.push_str(&format!("- Target: {}\n- Language: {}\n- File: `{file_name}`\n\n", ctx.target_desc, language));
    pinmap.push_str("| Signal | Pin | MCU pin name | Net | Direction | Active low | Initial | Comment |\n|---|---|---|---|---|---|---|---|\n");
    for s in &ctx.signals {
        pinmap.push_str(&format!(
            "| {} | {} | {} | {} | {}{} | {} | {} |\n",
            s.name,
            s.pin,
            s.pin_name.clone().unwrap_or_default(),
            s.net.clone().unwrap_or_else(|| "-".into()),
            s.direction,
            if s.active_low { " (active-low)" } else { "" },
            if s.initial { "high" } else { "low" },
            s.comment.clone().unwrap_or_default()
        ));
    }
    pinmap.push_str("\n## Behaviors\n\n");
    if ctx.behaviors.is_empty() {
        pinmap.push_str("(none)\n");
    } else {
        for b in &ctx.behaviors {
            let when = if b.when_src.trim().is_empty() { "always" } else { b.when_src.trim() };
            pinmap.push_str(&format!(
                "{}. **{}** - when `{}` -> {}{}\n",
                b.index + 1,
                b.label,
                when,
                b.action_srcs.join("; "),
                b.comment.as_ref().map(|c| format!(" ({c})")).unwrap_or_default()
            ));
        }
    }
    std::fs::create_dir_all(out_dir).map_err(|e| format!("cannot create {}: {e}", out_dir.display()))?;
    let src_path = out_dir.join(&file_name);
    let map_path = out_dir.join("pinmap.md");
    std::fs::write(&src_path, source.as_bytes()).map_err(|e| format!("cannot write {}: {e}", src_path.display()))?;
    std::fs::write(&map_path, pinmap.as_bytes()).map_err(|e| format!("cannot write {}: {e}", map_path.display()))?;
    Ok(json!({
        "ok": true,
        "out_dir": out_dir,
        "language": language,
        "name": name,
        "target": target_ref,
        "source_file": src_path,
        "pinmap_file": map_path,
        "files": [
            {"path": src_path, "bytes": source.len()},
            {"path": map_path, "bytes": pinmap.len()},
        ],
        "bytes": source.len() + pinmap.len(),
        "validation": validation.to_json(),
    }))
}

/// Normalize behaviors from a JSON request (`when`/`do` aliases are accepted).
pub fn behavior_from_json(v: &Value) -> Result<FirmwareBehavior, String> {
    let obj = v.as_object().ok_or("behavior must be an object")?;
    let str_field = |keys: &[&str]| -> Option<String> {
        keys.iter()
            .find_map(|k| obj.get(*k).and_then(|x| x.as_str()))
            .map(|s| s.to_string())
    };
    let name = str_field(&["name"]).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let when = str_field(&["when", "condition"]).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let comment = str_field(&["comment"]).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let mut actions: Vec<String> = Vec::new();
    if let Some(arr) = obj.get("actions").and_then(|v| v.as_array()) {
        for a in arr {
            if let Some(s) = a.as_str() {
                actions.push(s.trim().to_string());
            }
        }
    } else if let Some(s) = str_field(&["do", "actions", "action"]) {
        actions = split_action_spec(&s);
    }
    Ok(FirmwareBehavior { name, when, actions, comment })
}

/// Normalize signals from a JSON request.
pub fn signal_from_json(v: &Value) -> Result<FirmwareSignal, String> {
    let obj = v.as_object().ok_or("signal must be an object")?;
    let s = |key: &str| obj.get(key).and_then(|x| x.as_str()).map(|x| x.trim().to_string());
    let name = s("name").or_else(|| s("signal")).unwrap_or_default();
    let pin = s("pin").unwrap_or_default();
    let net = s("net").filter(|x| !x.is_empty());
    let direction = s("direction").filter(|x| !x.is_empty());
    let active_low = obj.get("active_low").and_then(|x| x.as_bool()).unwrap_or(false);
    let initial = match obj.get("initial") {
        None => None,
        Some(Value::Null) => None,
        Some(Value::Bool(b)) => Some(*b),
        Some(Value::Number(n)) => Some(n.as_u64().map(|v| v != 0).unwrap_or(false)),
        Some(Value::String(t)) => parse_bool_literal(t),
        Some(_) => return Err("initial must be a boolean".into()),
    };
    let comment = s("comment").filter(|x| !x.is_empty());
    Ok(FirmwareSignal { name, pin, net, direction, active_low, initial, comment })
}

/// Extract a `FirmwareDoc` from a JSON request object (snake_case fields).
pub fn doc_from_json(v: &Value) -> Result<FirmwareDoc, String> {
    let obj = v.as_object().ok_or("firmware must be an object")?;
    let mut doc = FirmwareDoc::default();
    if let Some(t) = obj.get("target") {
        doc.target = match t {
            Value::Null => None,
            Value::String(s) => Some(s.trim().to_string()).filter(|s| !s.is_empty()),
            _ => return Err("firmware.target must be a string".into()),
        };
    }
    if let Some(l) = obj.get("language") {
        doc.language = match l {
            Value::Null => None,
            Value::String(s) => Some(s.trim().to_string()).filter(|s| !s.is_empty()),
            _ => return Err("firmware.language must be a string".into()),
        };
    }
    if let Some(n) = obj.get("name") {
        doc.name = match n {
            Value::Null => None,
            Value::String(s) => Some(s.trim().to_string()).filter(|s| !s.is_empty()),
            _ => return Err("firmware.name must be a string".into()),
        };
    }
    if let Some(c) = obj.get("custom_code") {
        doc.custom_code = match c {
            Value::Null => None,
            Value::String(s) => Some(s.clone()).filter(|s| !s.trim().is_empty()),
            _ => return Err("firmware.custom_code must be a string".into()),
        };
    }
    if let Some(arr) = obj.get("signals") {
        let arr = arr.as_array().ok_or("firmware.signals must be an array")?;
        for item in arr {
            doc.signals.push(signal_from_json(item)?);
        }
    }
    if let Some(arr) = obj.get("behaviors") {
        let arr = arr.as_array().ok_or("firmware.behaviors must be an array")?;
        for item in arr {
            doc.behaviors.push(behavior_from_json(item)?);
        }
    }
    Ok(doc)
}

/// Parse `--input "BTN=0,1,0"` style stimulus specs into per-signal step lists.
pub fn parse_input_specs(specs: &[String]) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let mut out: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for spec in specs {
        let Some((name, vals)) = spec.split_once('=') else {
            return Err(format!("input '{spec}' must look like NAME=0,1,0"));
        };
        let name = name.trim();
        if !is_identifier(name) {
            return Err(format!("invalid input signal name '{name}'"));
        }
        let mut levels: Vec<u8> = Vec::new();
        for raw in vals.split(',') {
            let t = raw.trim();
            if t.is_empty() {
                continue;
            }
            match parse_bool_literal(t) {
                Some(b) => levels.push(if b { 1 } else { 0 }),
                None => return Err(format!("invalid input level '{t}' for '{name}' (use 0/1)")),
            }
        }
        if levels.is_empty() {
            return Err(format!("input '{name}' has no levels"));
        }
        if let Some(prev) = out.get(name) {
            if prev.len() != levels.len() {
                return Err(format!("input '{name}' is specified more than once with different lengths"));
            }
        }
        out.insert(name.to_string(), levels);
    }
    Ok(out)
}

/// Parse a JSON stimulus map `{"BTN": [0, 1, 0]}` (numbers, booleans or 0/1/high/low strings).
pub fn inputs_from_json(v: &Value) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let obj = v.as_object().ok_or("inputs must be an object of NAME -> [0,1,...]")?;
    let mut out = BTreeMap::new();
    for (name, arr) in obj {
        if !is_identifier(name) {
            return Err(format!("invalid input signal name '{name}'"));
        }
        let Some(items) = arr.as_array() else {
            return Err(format!("stimulus for '{name}' must be an array of 0/1 levels"));
        };
        let mut levels: Vec<u8> = Vec::new();
        for item in items {
            let b = match item {
                Value::Bool(b) => *b,
                Value::Number(n) => n.as_u64().map(|v| v != 0).unwrap_or(false),
                Value::String(t) => parse_bool_literal(t)
                    .ok_or_else(|| format!("invalid stimulus level '{t}' for '{name}'"))?,
                _ => return Err(format!("invalid stimulus level for '{name}'")),
            };
            levels.push(if b { 1 } else { 0 });
        }
        out.insert(name.clone(), levels);
    }
    Ok(out)
}

/// Ensure a set of signal names is only referenced through compiled logic (used by tests).
#[allow(dead_code)]
fn referenced_signals(logic: &CompiledLogic) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    for b in &logic.behaviors {
        for t in &b.condition.terms {
            match t {
                CondTerm::Level { signal, .. } => set.insert(signal.clone()),
                CondTerm::Rise(s) | CondTerm::Fall(s) => set.insert(s.clone()),
            };
        }
        for a in &b.actions {
            set.insert(a.signal.clone());
        }
    }
    set
}


#[cfg(test)]
mod tests {
    use super::*;
    use seda_core::{LabelKind, NetLabel, Project, SchSymbol};
    use seda_library::Library;

    fn attiny_project() -> (Project, Library) {
        let lib = Library::builtin();
        let mut project = Project::new("fwt");
        let sym = SchSymbol {
            id: "s1".into(),
            part_id: "ATtiny85-20SU".into(),
            reference: "U2".into(),
            value: "ATtiny85".into(),
            footprint_id: String::new(),
            x: 60.0,
            y: 40.0,
            rotation: 0.0,
            unit: 1,
            dnp: false,
            locked: false,
        };
        project.schematic.symbols.push(sym);
        if let Some(part) = lib.get("ATtiny85-20SU") {
            let pins = part.symbol.pin_world(&project.schematic.symbols[0]);
            for (num, net) in [("5", "LED"), ("6", "BTN")] {
                if let Some(p) = pins.iter().find(|p| p.number == num) {
                    project.schematic.labels.push(NetLabel {
                        id: format!("l{num}"),
                        name: net.into(),
                        x: p.x,
                        y: p.y,
                        rotation: 0.0,
                        kind: LabelKind::Local,
                    });
                }
            }
        }
        (project, lib)
    }

    fn sample_doc() -> FirmwareDoc {
        FirmwareDoc {
            target: Some("U2".into()),
            language: Some("arduino".into()),
            name: Some("blinky_fw".into()),
            signals: vec![
                FirmwareSignal {
                    name: "LED".into(),
                    pin: "5".into(),
                    net: Some("LED".into()),
                    direction: Some("output".into()),
                    ..Default::default()
                },
                FirmwareSignal {
                    name: "BTN".into(),
                    pin: "6".into(),
                    net: Some("BTN".into()),
                    direction: Some("input_pullup".into()),
                    ..Default::default()
                },
            ],
            behaviors: vec![
                FirmwareBehavior {
                    name: Some("init".into()),
                    when: Some("start".into()),
                    actions: vec!["LED = 0".into()],
                    comment: None,
                },
                FirmwareBehavior {
                    name: Some("toggle".into()),
                    when: Some("rise(BTN)".into()),
                    actions: vec!["LED = toggle".into()],
                    comment: None,
                },
            ],
            custom_code: Some("// custom marker".into()),
        }
    }

    fn sim_values(doc: &FirmwareDoc, steps: usize, btn: &[u8]) -> (Vec<i64>, Vec<Vec<String>>) {
        let mut inputs = BTreeMap::new();
        inputs.insert("BTN".to_string(), btn.to_vec());
        let r = simulate(doc, Some(steps), &inputs).expect("simulate");
        let arr = r["steps"].as_array().unwrap();
        let vals = arr
            .iter()
            .map(|s| s["outputs"]["LED"].as_i64().unwrap())
            .collect::<Vec<_>>();
        let fired = arr
            .iter()
            .map(|s| {
                s["fired"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|f| f.as_str().unwrap().to_string())
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        (vals, fired)
    }

    #[test]
    fn parse_condition_and_action_grammar() {
        let c = parse_condition("BTN == 1 && !MUTE && rise(CLK)").unwrap();
        assert_eq!(
            c.terms,
            vec![
                CondTerm::Level { signal: "BTN".into(), value: true },
                CondTerm::Level { signal: "MUTE".into(), value: false },
                CondTerm::Rise("CLK".into()),
            ]
        );
        let c2 = parse_condition("LED != high && fall(BTN) && MODE == 0").unwrap();
        assert_eq!(c2.terms[0], CondTerm::Level { signal: "LED".into(), value: false });
        assert_eq!(c2.terms[1], CondTerm::Fall("BTN".into()));
        assert_eq!(c2.terms[2], CondTerm::Level { signal: "MODE".into(), value: false });
        assert!(parse_condition("start").unwrap().start);
        assert!(parse_condition("").unwrap().terms.is_empty());
        assert!(parse_condition("always").unwrap().terms.is_empty());
        for bad in ["BTN == maybe", "1abc", "BTN || LED", "rise(BTN", "BTN =="] {
            assert!(parse_condition(bad).is_err(), "expected error for {bad}");
        }
        let a = parse_action("LED = toggle").unwrap();
        assert_eq!(a.signal, "LED");
        assert_eq!(a.value, ActionValue::Toggle);
        let a = parse_action("led = high").unwrap();
        assert_eq!(a.value, ActionValue::Const(true));
        assert_eq!(parse_action("LED = 0").unwrap().value, ActionValue::Const(false));
        for bad in ["LED", "LED = blink", "= 1"] {
            assert!(parse_action(bad).is_err(), "expected error for {bad}");
        }
        assert_eq!(
            split_action_spec("LED = 1; LED = toggle, BUZZ = 0"),
            vec!["LED = 1", "LED = toggle", "BUZZ = 0"]
        );
    }

    #[test]
    fn validate_attiny_pins_nets_and_power_pins() {
        let (mut project, lib) = attiny_project();
        project.firmware = sample_doc();
        let v = validate_doc(&project, &lib);
        assert!(v.ok(), "errors: {:?}", v.errors);
        assert_eq!(target_pin_net(&project, &lib, "U2", "5").as_deref(), Some("LED"));
        assert_eq!(target_pin_net(&project, &lib, "U2", "PB0").as_deref(), Some("LED"));

        let cands = mcu_candidates(&project, &lib);
        assert!(cands.iter().any(|c| c["reference"] == "U2" && c["part_id"] == "ATtiny85-20SU"));
        let desc = describe(&project, &lib);
        assert_eq!(desc["target"]["reference"], "U2");
        let pins = desc["target"]["pins"].as_array().unwrap();
        let pb0 = pins.iter().find(|p| p["number"] == "5").unwrap();
        assert_eq!(pb0["name"], "PB0");
        assert_eq!(pb0["net"], "LED");
        assert_eq!(pb0["signal_capable"], true);
        let gnd = pins.iter().find(|p| p["number"] == "4").unwrap();
        assert_eq!(gnd["signal_capable"], false);

        // wrong net
        project.firmware.signals[0].net = Some("WRONG".into());
        let e = validate_doc(&project, &lib).errors.join("|");
        assert!(e.contains("net 'LED'"), "{e}");
        project.firmware.signals[0].net = Some("LED".into());

        // power pin rejected
        project.firmware.signals.push(FirmwareSignal {
            name: "PWR".into(),
            pin: "8".into(),
            direction: Some("output".into()),
            ..Default::default()
        });
        let e = validate_doc(&project, &lib).errors.join("|");
        assert!(e.contains("power pin"), "{e}");
        project.firmware.signals.pop();

        // unknown pin and duplicate pin
        project.firmware.signals.push(FirmwareSignal {
            name: "BAD".into(),
            pin: "99".into(),
            direction: Some("output".into()),
            ..Default::default()
        });
        let e = validate_doc(&project, &lib).errors.join("|");
        assert!(e.contains("pin '99' does not exist"), "{e}");
        project.firmware.signals.pop();
        project.firmware.signals.push(FirmwareSignal {
            name: "LED2".into(),
            pin: "5".into(),
            direction: Some("output".into()),
            ..Default::default()
        });
        let e = validate_doc(&project, &lib).errors.join("|");
        assert!(e.contains("already assigned"), "{e}");
        project.firmware.signals.pop();
        assert!(validate_doc(&project, &lib).ok());

        // unknown target
        project.firmware.target = Some("U9".into());
        let e = validate_doc(&project, &lib).errors.join("|");
        assert!(e.contains("U9"), "{e}");
    }

    #[test]
    fn compile_reports_rule_and_signal_errors() {
        let mut doc = sample_doc();
        doc.behaviors.push(FirmwareBehavior {
            name: Some("bad_write".into()),
            when: None,
            actions: vec!["BTN = 1".into()],
            comment: None,
        });
        doc.behaviors.push(FirmwareBehavior {
            name: Some("bad_cond".into()),
            when: Some("NOPE == 1".into()),
            actions: vec!["LED = 1".into()],
            comment: None,
        });
        doc.behaviors.push(FirmwareBehavior {
            name: Some("bad_rise".into()),
            when: Some("rise(LED)".into()),
            actions: vec!["LED = 0".into()],
            comment: None,
        });
        doc.behaviors.push(FirmwareBehavior {
            name: Some("empty".into()),
            when: None,
            actions: vec!["  ".into()],
            comment: None,
        });
        doc.signals.push(FirmwareSignal {
            name: "9bad".into(),
            pin: "7".into(),
            direction: Some("output".into()),
            ..Default::default()
        });
        doc.signals.push(FirmwareSignal {
            name: "X".into(),
            pin: "7".into(),
            direction: Some("weird".into()),
            ..Default::default()
        });
        let errs = compile_doc(&doc).unwrap_err().join("\n");
        assert!(errs.contains("writes to input signal 'BTN'"), "{errs}");
        assert!(errs.contains("unknown signal 'NOPE'"), "{errs}");
        assert!(errs.contains("rise(LED)/fall(LED) needs an input signal"), "{errs}");
        assert!(errs.contains("at least one action"), "{errs}");
        assert!(errs.contains("C-style identifier"), "{errs}");
        assert!(errs.contains("unknown direction 'weird'"), "{errs}");
        // empty behavior actions from JSON string are also caught
        let b = behavior_from_json(&serde_json::json!({"name": "x", "when": "start", "actions": "LED = 1; LED = toggle"})).unwrap();
        assert_eq!(b.actions, vec!["LED = 1", "LED = toggle"]);
    }

    #[test]
    fn simulate_toggle_rise_fall_start_and_always() {
        let doc = sample_doc();
        let (vals, fired) = sim_values(&doc, 5, &[0, 1, 1, 0, 1]);
        assert_eq!(vals, vec![0, 1, 1, 1, 0]);
        assert_eq!(fired[0], vec!["init"]);
        assert_eq!(fired[1], vec!["toggle"]);
        assert!(fired[2].is_empty());
        assert!(fired[3].is_empty());
        assert_eq!(fired[4], vec!["toggle"]);

        // fall() + level condition + always toggle
        let mut d2 = doc.clone();
        d2.behaviors.clear();
        d2.behaviors.push(FirmwareBehavior {
            name: Some("on_release".into()),
            when: Some("fall(BTN)".into()),
            actions: vec!["LED = 1".into()],
            comment: None,
        });
        d2.behaviors.push(FirmwareBehavior {
            name: Some("clr".into()),
            when: Some("LED && !BTN".into()),
            actions: vec!["LED = 0".into()],
            comment: None,
        });
        let (v2, f2) = sim_values(&d2, 4, &[1, 0, 0, 1]);
        assert_eq!(v2, vec![0, 0, 0, 0], "fall sets LED=1 then level rule clears it in the same tick");
        assert_eq!(f2[1], vec!["on_release", "clr"]);

        // always toggle + start seeding high
        let mut d3 = doc.clone();
        d3.behaviors = vec![
            FirmwareBehavior { name: Some("seed".into()), when: Some("start".into()), actions: vec!["LED = 1".into()], comment: None },
            FirmwareBehavior { name: Some("tick".into()), when: None, actions: vec!["LED = toggle".into()], comment: None },
        ];
        let (v3, f3) = sim_values(&d3, 3, &[0, 0, 0]);
        assert_eq!(v3, vec![0, 1, 0]);
        assert_eq!(f3[0], vec!["seed", "tick"]);

        // step count defaults to the longest stimulus
        let mut inputs = BTreeMap::new();
        inputs.insert("BTN".to_string(), vec![0, 1, 0]);
        let r = simulate(&doc, None, &inputs).unwrap();
        assert_eq!(r["steps_count"], 3);
    }

    #[test]
    fn simulate_rejects_bad_stimulus() {
        let doc = sample_doc();
        let mut inputs = BTreeMap::new();
        inputs.insert("LED".to_string(), vec![1, 0]);
        let e = simulate(&doc, Some(2), &inputs).unwrap_err();
        assert!(e.contains("stimulus can only drive input signals"), "{e}");
        let mut inputs = BTreeMap::new();
        inputs.insert("NOPE".to_string(), vec![1]);
        let e = simulate(&doc, None, &inputs).unwrap_err();
        assert!(e.contains("not a defined signal"), "{e}");
        assert!(simulate(&doc, Some(0), &BTreeMap::new()).is_err());
        assert!(parse_input_specs(&["BTN=0,1,2".into()]).is_err());
        assert!(parse_input_specs(&["BTN".into()]).is_err());
        let parsed = parse_input_specs(&["BTN=0,1,high".into()]).unwrap();
        assert_eq!(parsed["BTN"], vec![0, 1, 1]);
        let j = inputs_from_json(&serde_json::json!({"BTN": [0, true, "low"]})).unwrap();
        assert_eq!(j["BTN"], vec![0, 1, 0]);
    }

    #[test]
    fn generate_three_languages_and_pinmap() {
        let (mut project, lib) = attiny_project();
        let base = std::env::temp_dir().join(format!("seda_fw_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        for (lang, ext, needles) in [
            ("arduino", "ino", vec!["#define PIN_LED 5", "cur_BTN && !prev_BTN", "digitalWrite", "PIN_BTN, INPUT_PULLUP", "// custom marker", "behavior 1 (init)"]),
            ("c", "c", vec!["#define PIN_LED 5", "firmware_setup(void)", "firmware_tick(void)", "hw_pin_write", "cur_BTN && !prev_BTN", "// custom marker"]),
            ("micropython", "py", vec!["from machine import Pin", "LED = Pin(5, Pin.OUT)", "BTN = Pin(6, Pin.IN, Pin.PULL_UP)", "cur[\"BTN\"] and not prev[\"BTN\"]", "def tick():", "# --- custom code (appended by sEDA) ---", "// custom marker"]),
        ] {
            let mut doc = sample_doc();
            doc.language = Some(lang.into());
            project.firmware = doc.clone();
            let out = base.join(lang);
            let rep = generate(&project, &lib, &doc, &out).expect("generate");
            assert_eq!(rep["ok"], true);
            assert_eq!(rep["language"], lang);
            let src = std::fs::read_to_string(out.join(format!("blinky_fw.{ext}"))).expect("source file");
            for n in &needles {
                assert!(src.contains(n), "{lang}: missing {n:?} in:\n{src}");
            }
            let pinmap = std::fs::read_to_string(out.join("pinmap.md")).expect("pinmap");
            assert!(pinmap.contains("| LED | 5 | PB0 | LED | output |"));
            assert!(pinmap.contains("**toggle** - when `rise(BTN)` -> LED = toggle"));
            assert!(pinmap.contains("ATtiny85-20SU"));
        }
        // validation failure aborts generation
        let mut bad = sample_doc();
        bad.signals[0].pin = "8".into();
        let err = generate(&project, &lib, &bad, &base.join("bad")).unwrap_err();
        assert!(err.contains("validation failed"), "{err}");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn doc_json_roundtrip_and_aliases() {
        let v = serde_json::json!({
            "target": "U2",
            "language": "c",
            "name": "",
            "signals": [{"name": "LED", "pin": "5", "net": "LED", "direction": "output", "initial": "high"}],
            "behaviors": [{"name": "b1", "when": "start", "do": "LED = 1; LED = toggle"}]
        });
        let doc = doc_from_json(&v).unwrap();
        assert_eq!(doc.language.as_deref(), Some("c"));
        assert_eq!(doc.signals[0].initial, Some(true));
        assert_eq!(doc.behaviors[0].actions, vec!["LED = 1", "LED = toggle"]);
        assert_eq!(effective_name(&doc), "firmware");
        assert_eq!(normalize_language(&doc), "c");
        // defaults for old/empty documents
        let empty: FirmwareDoc = serde_json::from_str("{}").unwrap();
        assert!(empty.signals.is_empty() && empty.behaviors.is_empty() && empty.target.is_none());
        assert_eq!(normalize_language(&empty), "arduino");
        assert!(doc_from_json(&serde_json::json!({"signals": "bad"})).is_err());
    }
}
