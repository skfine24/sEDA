//! Trace-width and clearance rule compiler.
//!
//! Sources merged per net:
//! - KiCad netclass defaults (`.kicad_pro` / board fallback)
//! - IPC-2221 current-based width for power nets (external layer formula)
//! - IPC-2141/Hammerstad impedance estimate from the board stackup
//! - explicit user overrides
//!
//! The widest requirement wins; conflicts and assumptions are reported, never
//! silently resolved.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::model::{
    Board, CrosstalkRequirement, DiffPairSpec, ImpedanceTarget, LayerRole, LengthGroup, NetClass,
    ResolvedDiffPair, RouteRule, RouteRules, StackupItem,
};

fn default_width() -> f64 {
    0.2
}
fn default_clearance() -> f64 {
    0.2
}
fn default_via_diameter() -> f64 {
    0.6
}
fn default_via_drill() -> f64 {
    0.3
}
fn default_priority() -> u8 {
    20
}
fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PowerRequirement {
    pub net: String,
    pub current_a: f64,
    #[serde(default)]
    pub copper_oz: Option<f64>,
    #[serde(default)]
    pub temp_rise_c: Option<f64>,
    /// `Some(true)` = external layer, `Some(false)` = internal, `None` = external.
    #[serde(default)]
    pub external: Option<bool>,
    /// Optional allowed DC IR drop (mV). When set, validation computes the
    /// conservative total copper + via resistance of the routed net.
    #[serde(default)]
    pub max_voltage_drop_mv: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImpedanceRequirement {
    pub net: String,
    /// Copper layer name, e.g. `F.Cu`.
    pub layer: String,
    pub target_ohm: f64,
    #[serde(default)]
    pub differential: Option<bool>,
    /// Target differential pair gap (informational; coupled routing unsupported).
    #[serde(default)]
    pub gap_mm: Option<f64>,
    /// Allowed impedance tolerance in percent (default 10%).
    #[serde(default)]
    pub tolerance_pct: Option<f64>,
    /// Optional explicit dielectric height (microstrip h / stripline b, mm)
    /// overriding board stackup data for this requirement.
    #[serde(default)]
    pub dielectric_height_mm: Option<f64>,
    /// Optional explicit dielectric Er overriding board stackup data.
    #[serde(default)]
    pub dielectric_er: Option<f64>,
    /// Optional explicit copper thickness (mm) overriding layer thickness.
    #[serde(default)]
    pub copper_thickness_mm: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RuleOverride {
    pub net: String,
    #[serde(default)]
    pub width_mm: Option<f64>,
    #[serde(default)]
    pub clearance_mm: Option<f64>,
    #[serde(default)]
    pub via_diameter_mm: Option<f64>,
    #[serde(default)]
    pub via_drill_mm: Option<f64>,
    #[serde(default)]
    pub priority: Option<u8>,
    /// Optional maximum planned through-via count for this net.
    #[serde(default)]
    pub max_vias: Option<usize>,
    /// Optional maximum planned layer-transition count (counted as through vias).
    #[serde(default)]
    pub max_layer_transitions: Option<usize>,
    /// Optional allowed routing layer names (e.g. `["F.Cu", "B.Cu"]`).
    #[serde(default)]
    pub layers: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Requirements {
    #[serde(default)]
    pub power: Vec<PowerRequirement>,
    #[serde(default)]
    pub impedance: Vec<ImpedanceRequirement>,
    #[serde(default)]
    pub overrides: Vec<RuleOverride>,
    /// Length verification groups (checked after routing; not enforced by A*).
    #[serde(default)]
    pub length_groups: Vec<LengthGroup>,
    /// Differential pair requests. Pairs ending in `_P`/`_N` are also detected
    /// automatically when both nets exist on the board.
    #[serde(default)]
    pub diff_pairs: Vec<DiffPairSpec>,
    /// Victim-net crosstalk / parallel-run limits.
    #[serde(default)]
    pub crosstalk: Vec<CrosstalkRequirement>,
    /// Auto-detect `_P`/`_N` diff pairs by name (default true; set false to
    /// require explicit `diff_pairs` entries).
    #[serde(default)]
    pub auto_diff_pairs: Option<bool>,
    /// Pair base names or net names excluded from automatic `_P`/`_N` diff-pair
    /// detection (e.g. `["XTAL", "XTAL_P", "XTAL_N"]`).
    #[serde(default)]
    pub exclude_diff_pairs: Vec<String>,
    #[serde(default = "default_true")]
    pub skip_zone_nets: bool,
}

#[derive(Debug, Clone)]
struct Derivation {
    width: f64,
    clearance: f64,
    via_diameter: f64,
    via_drill: f64,
    priority: u8,
    sources: Vec<String>,
    power_width: Option<f64>,
    power_copper_oz: Option<f64>,
    power_temp_rise_c: Option<f64>,
    power_external: Option<bool>,
    max_voltage_drop_mv: Option<f64>,
    impedance: Option<ImpedanceTarget>,
    impedance_width: Option<f64>,
    max_vias: Option<usize>,
    max_layer_transitions: Option<usize>,
    layers: Option<Vec<usize>>,
    pair_clearance_mm: BTreeMap<String, f64>,
}

/// IPC-2221 external/internal conductor width for a current and temperature rise.
pub fn ipc2221_width_mm(current_a: f64, temp_rise_c: f64, copper_oz: f64, external: bool) -> f64 {
    let k = if external { 0.048 } else { 0.024 };
    let i = current_a.max(0.0);
    let dt = temp_rise_c.max(0.1);
    let oz = copper_oz.max(0.25);
    let area_mil2 = (i / (k * dt.powf(0.44))).powf(1.0 / 0.725);
    let thickness_mil = oz * 1.378;
    area_mil2 / thickness_mil * 0.0254
}

/// Effective width ratio u = W/h including Hammerstad-Jensen finite copper
/// thickness correction.
fn microstrip_u_eff(width_mm: f64, h_mm: f64, t_mm: f64) -> f64 {
    let w = width_mm.max(1e-4);
    let h = h_mm.max(1e-4);
    let u = w / h;
    if t_mm <= 0.0 {
        return u;
    }
    let th = t_mm / h;
    let coth = 1.0 / (6.517 * u).sqrt().tanh();
    u + (th / std::f64::consts::PI)
        * (1.0 + 4.0 * std::f64::consts::E / (th * coth * coth)).ln()
}

/// Hammerstad-Jensen microstrip impedance estimate (ohm), including the finite
/// copper thickness correction to the effective width.
pub fn microstrip_z0(width_mm: f64, h_mm: f64, er: f64, t_mm: f64) -> f64 {
    let u_eff = microstrip_u_eff(width_mm, h_mm, t_mm);
    let a = 1.0
        + (1.0 / 49.0) * ((u_eff.powi(4) + (u_eff / 52.0).powi(2)) / (u_eff.powi(4) + 0.432)).ln()
        + (1.0 / 18.7) * (1.0 + (u_eff / 18.1).powi(3)).ln();
    let b = 0.564 * ((er - 0.9) / (er + 3.0)).powf(0.053);
    let er_eff = (er + 1.0) / 2.0 + (er - 1.0) / 2.0 * (1.0 + 10.0 / u_eff).powf(-a * b);
    let z0 = if u_eff <= 1.0 {
        (60.0 / er_eff.sqrt()) * (8.0 / u_eff + u_eff / 4.0).ln()
    } else {
        120.0 * std::f64::consts::PI
            / (er_eff.sqrt() * (u_eff + 1.393 + 0.667 * (u_eff + 1.444).ln()))
    };
    z0
}

/// IPC-2141 stripline impedance estimate (ohm). `b_mm` is the total dielectric
/// spacing between the two reference planes.
pub fn stripline_z0(width_mm: f64, b_mm: f64, er: f64, t_mm: f64) -> f64 {
    let w = width_mm.max(1e-4);
    let b = b_mm.max(1e-4);
    let t = t_mm.max(0.0);
    (60.0 / er.sqrt()) * (4.0 * b / (0.67 * std::f64::consts::PI * (0.8 * w + t))).ln()
}

fn solve_width(mut z_of_width: impl FnMut(f64) -> f64, target: f64) -> (f64, bool) {
    let (mut lo, mut hi) = (0.02_f64, 5.0_f64);
    let z_lo = z_of_width(lo);
    let z_hi = z_of_width(hi);
    if target >= z_lo {
        return (lo, true);
    }
    if target <= z_hi {
        return (hi, true);
    }
    for _ in 0..80 {
        let mid = 0.5 * (lo + hi);
        if z_of_width(mid) > target {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (0.5 * (lo + hi), false)
}

/// Dielectric parameters with optional requirement-level overrides:
/// returns `(h, er, b, synthesized, is_outer)`.
fn dielectric_params(
    board: &Board,
    layer_index: usize,
    height_override: Option<f64>,
    er_override: Option<f64>,
) -> Option<(f64, f64, f64, bool, bool)> {
    let _layer = board.copper_layers.get(layer_index)?;
    let is_outer = layer_index == 0 || layer_index + 1 == board.copper_layers.len();
    let (mut h, mut er, mut b, mut synthesized) = layer_dielectric(board, layer_index);
    let hov = height_override.filter(|v| v.is_finite() && *v > 0.0);
    let erov = er_override.filter(|v| v.is_finite() && *v > 0.0);
    if let Some(v) = hov {
        if is_outer {
            h = v;
        } else {
            b = v;
        }
    }
    if let Some(v) = erov {
        er = v;
    }
    if hov.is_some() && erov.is_some() {
        synthesized = false;
    }
    Some((h, er, b, synthesized, is_outer))
}

/// Estimated characteristic impedance (ohm) and whether stackup dielectric data
/// had to be synthesized, for a track of `width_mm` on `layer_index`.
pub fn track_impedance_ohm(
    board: &Board,
    layer_index: usize,
    width_mm: f64,
) -> Option<(f64, bool)> {
    track_impedance_ohm_with(board, layer_index, width_mm, None, None, None)
}

/// Like `track_impedance_ohm` with optional explicit dielectric height/Er and
/// copper thickness overrides from an impedance requirement.
pub fn track_impedance_ohm_with(
    board: &Board,
    layer_index: usize,
    width_mm: f64,
    height_override: Option<f64>,
    er_override: Option<f64>,
    thickness_override: Option<f64>,
) -> Option<(f64, bool)> {
    let layer = board.copper_layers.get(layer_index)?;
    let (h, er, b, synthesized, is_outer) =
        dielectric_params(board, layer_index, height_override, er_override)?;
    let t = thickness_override
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(layer.thickness_mm);
    let z = if is_outer {
        microstrip_z0(width_mm, h, er, t)
    } else {
        stripline_z0(width_mm, b, er, t)
    };
    Some((z, synthesized))
}

/// Approximate edge-coupled microstrip differential impedance (ohm):
/// `2*Z0*(1 - 0.48*exp(-0.96*s/h))`.
pub fn microstrip_differential_z0(
    width_mm: f64,
    h_mm: f64,
    er: f64,
    t_mm: f64,
    gap_mm: f64,
) -> f64 {
    let z0 = microstrip_z0(width_mm, h_mm, er, t_mm);
    let s = gap_mm.max(0.0);
    (2.0 * z0 * (1.0 - 0.48 * (-0.96 * s / h_mm.max(1e-4)).exp())).max(0.0)
}

/// Approximate edge-coupled stripline differential impedance (ohm):
/// `2*Z0*(1 - 0.347*exp(-2.9*s/b))`.
pub fn stripline_differential_z0(
    width_mm: f64,
    b_mm: f64,
    er: f64,
    t_mm: f64,
    gap_mm: f64,
) -> f64 {
    let z0 = stripline_z0(width_mm, b_mm, er, t_mm);
    let s = gap_mm.max(0.0);
    (2.0 * z0 * (1.0 - 0.347 * (-2.9 * s / b_mm.max(1e-4)).exp())).max(0.0)
}

/// Approximate edge-coupled differential impedance (ohm) and whether stackup
/// dielectric data was synthesized.
pub fn differential_impedance_ohm(
    board: &Board,
    layer_index: usize,
    width_mm: f64,
    gap_mm: f64,
) -> Option<(f64, bool)> {
    differential_impedance_ohm_with(board, layer_index, width_mm, gap_mm, None, None, None)
}

/// Like `differential_impedance_ohm` with optional explicit dielectric
/// height/Er and copper thickness overrides.
pub fn differential_impedance_ohm_with(
    board: &Board,
    layer_index: usize,
    width_mm: f64,
    gap_mm: f64,
    height_override: Option<f64>,
    er_override: Option<f64>,
    thickness_override: Option<f64>,
) -> Option<(f64, bool)> {
    let layer = board.copper_layers.get(layer_index)?;
    let (h, er, b, synthesized, is_outer) =
        dielectric_params(board, layer_index, height_override, er_override)?;
    let t = thickness_override
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(layer.thickness_mm);
    let z = if is_outer {
        microstrip_differential_z0(width_mm, h, er, t, gap_mm)
    } else {
        stripline_differential_z0(width_mm, b, er, t, gap_mm)
    };
    Some((z, synthesized))
}

/// Propagation delay (ps/mm) and whether stackup dielectric data was
/// synthesized, for a track of `width_mm` on `layer_index`. Outer layers use
/// the microstrip effective Er (width-dependent); inner layers use stripline Er.
pub fn track_delay_ps_per_mm(
    board: &Board,
    layer_index: usize,
    width_mm: f64,
) -> Option<(f64, bool)> {
    track_delay_ps_per_mm_with(board, layer_index, width_mm, None, None, None)
}

/// Like `track_delay_ps_per_mm` with optional explicit dielectric height/Er
/// and copper thickness overrides.
pub fn track_delay_ps_per_mm_with(
    board: &Board,
    layer_index: usize,
    width_mm: f64,
    height_override: Option<f64>,
    er_override: Option<f64>,
    thickness_override: Option<f64>,
) -> Option<(f64, bool)> {
    let layer = board.copper_layers.get(layer_index)?;
    let (h, er, _b, synthesized, is_outer) =
        dielectric_params(board, layer_index, height_override, er_override)?;
    let t = thickness_override
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(layer.thickness_mm);
    let er_eff = if is_outer {
        let u = microstrip_u_eff(width_mm, h, t);
        let a = 1.0
            + (1.0 / 49.0)
                * ((u.powi(4) + (u / 52.0).powi(2)) / (u.powi(4) + 0.432)).ln()
            + (1.0 / 18.7) * (1.0 + (u / 18.1).powi(3)).ln();
        let b = 0.564 * ((er - 0.9) / (er + 3.0)).powf(0.053);
        (er + 1.0) / 2.0 + (er - 1.0) / 2.0 * (1.0 + 10.0 / u).powf(-a * b)
    } else {
        er
    };
    Some((3.33564 * er_eff.sqrt(), synthesized))
}

/// Approximate through-via propagation delay (ps) using board thickness and
/// thickness-weighted average dielectric Er (4.5 assumed if stackup is absent).
pub fn via_delay_ps(board: &Board) -> (f64, bool) {
    let mut weighted_er = 0.0;
    let mut total = 0.0;
    for item in &board.stackup {
        if item.kind == "copper" {
            continue;
        }
        let t = item.thickness_mm.max(0.0);
        if t <= 0.0 {
            continue;
        }
        let er = item.epsilon_r.unwrap_or(4.5);
        weighted_er += t * er;
        total += t;
    }
    let (er, synthesized) = if total > 0.0 {
        (weighted_er / total, false)
    } else {
        (4.5, true)
    };
    (
        3.33564 * er.sqrt() * board.thickness_mm.max(0.0),
        synthesized,
    )
}

/// Copper resistivity at ~20 C (ohm-metre).
pub const COPPER_RESISTIVITY_OHM_M: f64 = 1.724e-8;
/// Assumed via barrel plating thickness (metres).
pub const VIA_PLATING_THICKNESS_M: f64 = 25e-6;

/// Conservative IPC-2221-style current capacity (A) of one via barrel at
/// `temp_rise_c`, using an internal-layer coefficient and 25 um plating.
pub fn via_current_capacity_a(drill_mm: f64, temp_rise_c: f64) -> f64 {
    let drill = drill_mm.max(0.05);
    let dt = temp_rise_c.max(0.1);
    // VIA_PLATING_THICKNESS_M is in metres; convert to mils for IPC-2221.
    let plating_mil = (VIA_PLATING_THICKNESS_M * 1000.0) / 0.0254;
    let area_mil2 = std::f64::consts::PI * (drill / 0.0254) * plating_mil;
    0.024 * dt.powf(0.44) * area_mil2.powf(0.725)
}

/// DC resistance (ohm) of a rectangular copper track.
pub fn track_resistance_ohm(length_mm: f64, width_mm: f64, thickness_mm: f64) -> f64 {
    let area_m2 = (width_mm.max(1e-4) * 1e-3) * (thickness_mm.max(1e-4) * 1e-3);
    COPPER_RESISTIVITY_OHM_M * (length_mm.max(0.0) * 1e-3) / area_m2
}

/// Approximate DC resistance (ohm) of one through-via barrel.
pub fn via_resistance_ohm(board: &Board, drill_mm: f64) -> f64 {
    let barrel_area_m2 = std::f64::consts::PI
        * (drill_mm.max(0.05) * 1e-3)
        * VIA_PLATING_THICKNESS_M;
    COPPER_RESISTIVITY_OHM_M * (board.thickness_mm.max(0.1) * 1e-3) / barrel_area_m2.max(1e-12)
}

/// Dielectric height and weighted Er seen by `layer_index`.
/// Returns `(h_mm, er, b_mm, synthesized)` where `h_mm` is the dielectric to
/// the nearest reference for microstrip and `b_mm` the plane-to-plane spacing
/// for stripline.
fn layer_dielectric(board: &Board, layer_index: usize) -> (f64, f64, f64, bool) {
    let layer_name = board.copper_layers.get(layer_index).map(|l| l.name.as_str());
    if board.stackup.is_empty() || layer_name.is_none() {
        let is_outer = layer_index == 0 || layer_index + 1 == board.copper_layers.len();
        return if is_outer {
            (0.2, 4.5, 0.2, true)
        } else {
            (0.4, 4.5, 0.4, true)
        };
    }
    // Locate this copper layer inside the stackup sequence.
    let items: &[StackupItem] = &board.stackup;
    let mut pos = None;
    for (i, item) in items.iter().enumerate() {
        if item.kind == "copper" && Some(item.name.as_str()) == layer_name {
            pos = Some(i);
            break;
        }
    }
    let Some(pos) = pos else {
        return (0.2, 4.5, 0.2, true);
    };
    let is_outer = layer_index == 0 || layer_index + 1 == board.copper_layers.len();
    let mut sum_er = 0.0;
    let mut total = 0.0;
    let mut b_total = 0.0;
    let mut b_er = 0.0;
    // Walk outward from this copper item collecting dielectrics.
    for dir in [-1_i32, 1_i32] {
        let mut idx = pos as i32 + dir;
        let mut side_t = 0.0;
        let mut side_er = 0.0;
        while idx >= 0 && (idx as usize) < items.len() {
            let item = &items[idx as usize];
            if item.kind == "copper" {
                break;
            }
            let t = item.thickness_mm.max(0.0);
            let er = item.epsilon_r.unwrap_or(4.5);
            side_t += t;
            side_er += t * er;
            if is_outer {
                break; // outer layers reference the first dielectric only
            }
            idx += dir as i32;
        }
        if !is_outer {
            b_total += side_t;
            b_er += side_er;
        }
        if side_t > 0.0 {
            total += side_t;
            sum_er += side_er;
        }
    }
    let syn_h = 0.2;
    let er = if sum_er > 0.0 && total > 0.0 {
        sum_er / total
    } else {
        4.5
    };
    if total <= 0.0 {
        return (syn_h, 4.5, syn_h, true);
    }
    if is_outer {
        (total, er, total, false)
    } else {
        let b = if b_total > 0.0 { b_total } else { total };
        let b_er = if b_total > 0.0 && b_er > 0.0 {
            b_er / b_total
        } else {
            er
        };
        (total, b_er, b, false)
    }
}

fn find_netclass<'a>(board: &'a Board, net: &str) -> Option<&'a NetClass> {
    board
        .netclasses
        .iter()
        .find(|nc| nc.name != "Default" && nc.nets.iter().any(|n| n == net))
        .or_else(|| board.netclasses.iter().find(|nc| nc.name == "Default"))
}

/// Compile the per-net rule table from board netclasses and user requirements.
pub fn compile_rules(
    board: &Board,
    req: &Requirements,
    plane_layer_names: &[String],
) -> RouteRules {
    let mut notes: Vec<String> = Vec::new();
    let mut plane_layers: Vec<usize> = Vec::new();
    for layer in &board.copper_layers {
        let forced = plane_layer_names.iter().any(|n| n == &layer.name);
        if forced || layer.role == LayerRole::Plane {
            plane_layers.push(layer.stack_index);
        }
    }
    let signal_layers: Vec<usize> = board
        .copper_layers
        .iter()
        .map(|l| l.stack_index)
        .filter(|i| !plane_layers.contains(i))
        .collect();
    if signal_layers.is_empty() {
        notes.push("all copper layers are marked as planes; no signal layer is available".into());
    }

    let default_class = board
        .netclasses
        .iter()
        .find(|nc| nc.name == "Default")
        .cloned()
        .unwrap_or(NetClass {
            name: "Default".into(),
            width: default_width(),
            clearance: default_clearance(),
            via_diameter: default_via_diameter(),
            via_drill: default_via_drill(),
            nets: vec![],
        });
    let base_default = Derivation {
        width: default_class.width.max(board.rules.min_track_width),
        clearance: default_class.clearance.max(board.rules.min_clearance),
        via_diameter: default_class.via_diameter.max(board.rules.min_via_diameter),
        via_drill: default_class.via_drill.max(board.rules.min_via_drill),
        priority: default_priority(),
        sources: vec![format!("netclass:{}", default_class.name)],
        power_width: None,
        power_copper_oz: None,
        power_temp_rise_c: None,
        power_external: None,
        max_voltage_drop_mv: None,
        impedance: None,
        impedance_width: None,
        max_vias: None,
        max_layer_transitions: None,
        layers: None,
        pair_clearance_mm: BTreeMap::new(),
    };

    let mut derivations: BTreeMap<String, Derivation> = BTreeMap::new();
    for net in &board.nets {
        let nc = find_netclass(board, &net.name);
        let d = match nc {
            Some(nc) => Derivation {
                width: nc.width.max(board.rules.min_track_width),
                clearance: nc.clearance.max(board.rules.min_clearance),
                via_diameter: nc.via_diameter.max(board.rules.min_via_diameter),
                via_drill: nc.via_drill.max(board.rules.min_via_drill),
                priority: default_priority(),
                sources: vec![format!("netclass:{}", nc.name)],
                power_width: None,
                power_copper_oz: None,
                power_temp_rise_c: None,
                power_external: None,
                max_voltage_drop_mv: None,
                impedance: None,
                impedance_width: None,
                max_vias: None,
                max_layer_transitions: None,
                layers: None,
                pair_clearance_mm: BTreeMap::new(),
            },
            None => base_default.clone(),
        };
        derivations.insert(net.name.clone(), d);
    }
    // Requirements may name a net that has no pads yet; still produce a rule.
    for p in &req.power {
        derivations.entry(p.net.clone()).or_insert_with(|| base_default.clone());
    }
    for i in &req.impedance {
        derivations.entry(i.net.clone()).or_insert_with(|| base_default.clone());
    }
    for o in &req.overrides {
        derivations.entry(o.net.clone()).or_insert_with(|| base_default.clone());
    }

    for p in &req.power {
        if p.current_a <= 0.0 {
            notes.push(format!("power net {}: current_a <= 0 ignored", p.net));
            continue;
        }
        let oz = p.copper_oz.unwrap_or(1.0);
        let dt = p.temp_rise_c.unwrap_or(10.0);
        let external = p.external.unwrap_or(true);
        if p.copper_oz.is_none() || p.temp_rise_c.is_none() {
            notes.push(format!(
                "power net {}: missing copper_oz/temp_rise_c assumed 1 oz / 10 C rise",
                p.net
            ));
        }
        let w = ipc2221_width_mm(p.current_a, dt, oz, external);
        if let Some(d) = derivations.get_mut(&p.net) {
            if w > d.width {
                d.width = w;
            }
            if d.power_width.map(|prev| w >= prev - 1e-12).unwrap_or(true) {
                d.power_copper_oz = Some(oz);
                d.power_temp_rise_c = Some(dt);
                d.power_external = Some(external);
            }
            d.power_width = Some(d.power_width.map(|prev| prev.max(w)).unwrap_or(w));
            if let Some(budget) = p.max_voltage_drop_mv.filter(|v| v.is_finite() && *v > 0.0) {
                d.max_voltage_drop_mv = Some(match d.max_voltage_drop_mv {
                    Some(prev) => prev.min(budget),
                    None => budget,
                });
            }
            d.priority = d.priority.max(70);
            d.sources.push(format!(
                "ipc2221:{}A/{}C/{}oz/{}",
                p.current_a,
                dt,
                oz,
                if external { "ext" } else { "int" }
            ));
        }
    }

    for imp in &req.impedance {
        let differential = imp.differential.unwrap_or(false);
        let tol = imp
            .tolerance_pct
            .filter(|t| t.is_finite() && *t > 0.0)
            .unwrap_or(10.0);
        let pair_spec = if differential {
            req.diff_pairs
                .iter()
                .find(|s| s.p_net == imp.net || s.n_net == imp.net)
        } else {
            None
        };
        let pair_partner = pair_spec.map(|s| {
            if s.p_net == imp.net {
                s.n_net.as_str()
            } else {
                s.p_net.as_str()
            }
        });
        let clearance_gap = derivations
            .get(&imp.net)
            .map(|d| d.clearance)
            .unwrap_or(default_clearance())
            .max(
                pair_partner
                    .and_then(|n| derivations.get(n).map(|d| d.clearance))
                    .unwrap_or(0.0),
            );
        let differential_gap = imp
            .gap_mm
            .or_else(|| pair_spec.and_then(|s| s.gap_mm))
            .unwrap_or(0.2)
            .max(clearance_gap);
        if differential {
            notes.push(format!(
                "impedance net {}: differential target {} ohm uses approximate edge-coupled model at gap {:.3} mm; simultaneous coupled routing is not implemented",
                imp.net, imp.target_ohm, differential_gap
            ));
        }
        let Some(layer_idx) = board.layer_index(&imp.layer) else {
            notes.push(format!(
                "impedance net {}: layer {} not found in stackup; requirement skipped",
                imp.net, imp.layer
            ));
            continue;
        };
        let is_plane_target = plane_layers.contains(&layer_idx);
        if is_plane_target {
            notes.push(format!(
                "impedance net {}: layer {} is a plane layer; width computed for reference only and impedance validation is skipped",
                imp.net, imp.layer
            ));
        }
        let is_outer = layer_idx == 0 || layer_idx + 1 == board.copper_layers.len();
        let (mut h, mut er, mut b, mut synthesized) = layer_dielectric(board, layer_idx);
        let height_ov = imp
            .dielectric_height_mm
            .filter(|v| v.is_finite() && *v > 0.0);
        let er_ov = imp.dielectric_er.filter(|v| v.is_finite() && *v > 0.0);
        let thick_ov = imp
            .copper_thickness_mm
            .filter(|v| v.is_finite() && *v > 0.0);
        if let Some(v) = height_ov {
            if is_outer {
                h = v;
            } else {
                b = v;
            }
        }
        if let Some(v) = er_ov {
            er = v;
        }
        if height_ov.is_some() && er_ov.is_some() {
            synthesized = false;
        }
        if synthesized {
            notes.push(format!(
                "impedance net {}: stackup dielectric missing for {}; assumed h={} mm er={}",
                imp.net, imp.layer, h, er
            ));
        }
        let t = thick_ov
            .or_else(|| {
                board
                    .copper_layers
                    .get(layer_idx)
                    .map(|l| l.thickness_mm)
            })
            .unwrap_or(0.035);
        if height_ov.is_some() || er_ov.is_some() || thick_ov.is_some() {
            notes.push(format!(
                "impedance net {}: stackup overrides applied for {} (h/b={:.3} mm, er={:.2}, t={:.3} mm)",
                imp.net, imp.layer, if is_outer { h } else { b }, er, t
            ));
        }
        let (w, clamped) = if differential {
            if is_outer {
                solve_width(
                    |w| microstrip_differential_z0(w, h, er, t, differential_gap),
                    imp.target_ohm,
                )
            } else {
                solve_width(
                    |w| stripline_differential_z0(w, b, er, t, differential_gap),
                    imp.target_ohm,
                )
            }
        } else if is_outer {
            solve_width(|w| microstrip_z0(w, h, er, t), imp.target_ohm)
        } else {
            solve_width(|w| stripline_z0(w, b, er, t), imp.target_ohm)
        };
        if clamped {
            notes.push(format!(
                "impedance net {}: target {} ohm is outside the achievable width range 0.02-5.0 mm on {}; clamped to {:.3} mm",
                imp.net, imp.target_ohm, imp.layer, w
            ));
        }
        if let Some(d) = derivations.get_mut(&imp.net) {
            if is_plane_target {
                if w > d.width {
                    d.width = w;
                }
                d.priority = d.priority.max(85);
                d.sources.push(format!(
                    "impedance-reference:{}ohm@{}={:.3}mm",
                    imp.target_ohm, imp.layer, w
                ));
                continue;
            }
            let target = ImpedanceTarget {
                layer: imp.layer.clone(),
                layer_index: layer_idx,
                target_ohm: imp.target_ohm,
                tolerance_pct: tol,
                differential,
                dielectric_height_mm: height_ov,
                dielectric_er: er_ov,
                copper_thickness_mm: thick_ov,
            };
            let replace = match d.impedance_width {
                None => true,
                Some(cur) => w > cur + 1e-9,
            };
            if replace {
                if let Some(prev) = &d.impedance {
                    if prev.layer_index != layer_idx
                        || (prev.target_ohm - imp.target_ohm).abs() > 1e-9
                    {
                        notes.push(format!(
                            "impedance net {}: multiple targets; selected {} ohm on {} ({} ohm on {} superseded)",
                            imp.net, imp.target_ohm, imp.layer, prev.target_ohm, prev.layer
                        ));
                    }
                }
                d.impedance = Some(target);
                d.impedance_width = Some(w);
                // Impedance control needs the exact solved width, not the widest
                // requirement (a wider netclass trace would miss Z0).
                d.width = w;
                notes.push(format!(
                    "impedance net {}: routing restricted to layer {} for target {} ohm +/-{}% ({:.3} mm)",
                    imp.net, imp.layer, imp.target_ohm, tol, w
                ));
            } else if let Some(prev) = &d.impedance {
                if prev.layer_index != layer_idx
                    || (prev.target_ohm - imp.target_ohm).abs() > 1e-9
                {
                    notes.push(format!(
                        "impedance net {}: additional target {} ohm on {} ignored; keeping {} ohm on {}",
                        imp.net, imp.target_ohm, imp.layer, prev.target_ohm, prev.layer
                    ));
                }
            }
            d.priority = d.priority.max(85);
            d.sources.push(format!(
                "impedance:{}ohm@{}={:.3}mm",
                imp.target_ohm, imp.layer, w
            ));
        }
    }

    // Resolved KiCad custom DRC rules (.kicad_dru). User requirements
    // overrides below still take final precedence.
    if !board.dru_rules.is_empty() {
        let effective_layers = |name: &str, d: &Derivation| -> Vec<usize> {
            if let Some(imp) = &d.impedance {
                return vec![imp.layer_index];
            }
            if let Some(ov) = req
                .overrides
                .iter()
                .rev()
                .find(|o| o.net == name && o.layers.is_some())
            {
                if let Some(names) = &ov.layers {
                    let mut out = Vec::new();
                    for lname in names {
                        if let Some(i) = board.layer_index(lname) {
                            if signal_layers.contains(&i) {
                                out.push(i);
                            }
                        }
                    }
                    if !out.is_empty() {
                        return out;
                    }
                }
            }
            signal_layers.clone()
        };
        let layer_cover = |rule_layers: &[usize], eff: &[usize]| -> bool {
            rule_layers.is_empty() || eff.iter().all(|l| rule_layers.contains(l))
        };
        let mut applied_rules = 0usize;
        let mut applied_net_rules = 0usize;
        let mut applied_pairs = 0usize;
        let mut pair_updates: Vec<(String, String, f64)> = Vec::new();
        for dru in &board.dru_rules {
            if matches!(
                dru.constraint.as_str(),
                "diff_pair_gap" | "diff_pair_uncoupled" | "length" | "skew"
            ) {
                // Applied when resolved diff pairs / length groups are built below.
                continue;
            }
            if dru.constraint == "clearance" && !dru.pairs.is_empty() {
                let Some(required) = dru.min_mm.or(dru.opt_mm).or(dru.max_mm) else {
                    continue;
                };
                let mut matched_pairs = 0usize;
                for (a, b) in &dru.pairs {
                    let a_ok = derivations
                        .get(a)
                        .map(|d| layer_cover(&dru.layers, &effective_layers(a, d)))
                        .unwrap_or(false);
                    let b_ok = derivations
                        .get(b)
                        .map(|d| layer_cover(&dru.layers, &effective_layers(b, d)))
                        .unwrap_or(false);
                    if a_ok && b_ok {
                        pair_updates.push((a.clone(), b.clone(), required));
                        matched_pairs += 1;
                    }
                }
                if matched_pairs > 0 {
                    applied_rules += 1;
                    applied_pairs += matched_pairs;
                    notes.push(format!(
                        "custom DRC rule '{}' (clearance pair min {:.3} mm) applied to {} net pair(s)",
                        dru.name, required, matched_pairs
                    ));
                }
                continue;
            }
            let mut matched = 0usize;
            let mut layer_skipped = 0usize;
            for net in &dru.nets {
                let Some(d_pre) = derivations.get(net) else {
                    continue;
                };
                if !layer_cover(&dru.layers, &effective_layers(net, d_pre)) {
                    layer_skipped += 1;
                    continue;
                }
                let Some(d) = derivations.get_mut(net) else {
                    continue;
                };
                let mut source: Option<String> = None;
                match dru.constraint.as_str() {
                    "clearance" => {
                        let mut c = d.clearance;
                        if let Some(min) = dru.min_mm {
                            c = c.max(min);
                        }
                        if let Some(max) = dru.max_mm {
                            c = c.min(max);
                        }
                        d.clearance = c;
                        source = Some(format!("dru:{}={:.3}mm", dru.name, c));
                    }
                    "track_width" => {
                        let mut w = d.width;
                        if let Some(opt) = dru.opt_mm {
                            w = opt;
                        }
                        if let Some(max) = dru.max_mm {
                            w = w.min(max);
                        }
                        if let Some(min) = dru.min_mm {
                            w = w.max(min);
                        }
                        d.width = w;
                        source = Some(format!("dru:{}={:.3}mm", dru.name, w));
                    }
                    "via_diameter" => {
                        let mut v = d.via_diameter;
                        if let Some(opt) = dru.opt_mm {
                            v = opt;
                        }
                        if let Some(max) = dru.max_mm {
                            v = v.min(max);
                        }
                        if let Some(min) = dru.min_mm {
                            v = v.max(min);
                        }
                        d.via_diameter = v;
                        source = Some(format!("dru:{}={:.3}mm", dru.name, v));
                    }
                    "via_drill" => {
                        let mut v = d.via_drill;
                        if let Some(opt) = dru.opt_mm {
                            v = opt;
                        }
                        if let Some(max) = dru.max_mm {
                            v = v.min(max);
                        }
                        if let Some(min) = dru.min_mm {
                            v = v.max(min);
                        }
                        d.via_drill = v;
                        source = Some(format!("dru:{}={:.3}mm", dru.name, v));
                    }
                    _ => {}
                }
                if let Some(src) = source {
                    d.sources.push(src);
                    matched += 1;
                }
            }
            if matched > 0 {
                applied_rules += 1;
                applied_net_rules += matched;
                notes.push(format!(
                    "custom DRC rule '{}' ({} min={:?} max={:?} opt={:?}) applied to {} net(s)",
                    dru.name, dru.constraint, dru.min_mm, dru.max_mm, dru.opt_mm, matched
                ));
            } else if layer_skipped > 0 {
                notes.push(format!(
                    "custom DRC rule '{}' skipped: layer filter {:?} does not cover all routing layers of its target net(s)",
                    dru.name, dru.layers
                ));
            }
        }
        for (a, b, required) in pair_updates {
            if let Some(d) = derivations.get_mut(&a) {
                let e = d.pair_clearance_mm.entry(b.clone()).or_insert(required);
                if required > *e {
                    *e = required;
                }
                d.sources.push(format!("dru:pair:{b}={required:.3}mm"));
            }
            if let Some(d) = derivations.get_mut(&b) {
                let e = d.pair_clearance_mm.entry(a.clone()).or_insert(required);
                if required > *e {
                    *e = required;
                }
                d.sources.push(format!("dru:pair:{a}={required:.3}mm"));
            }
        }
        if applied_rules > 0 {
            notes.push(format!(
                "custom DRC rules: {applied_rules} rule(s) applied across {applied_net_rules} net rule(s) and {applied_pairs} net pair(s)"
            ));
        }
    }

    for o in &req.overrides {
        let Some(d) = derivations.get_mut(&o.net) else {
            continue;
        };
        if let Some(w) = o.width_mm {
            d.width = w;
            d.sources.push(format!("override:width={w}"));
        }
        if let Some(c) = o.clearance_mm {
            d.clearance = c;
            d.sources.push(format!("override:clearance={c}"));
        }
        if let Some(v) = o.via_diameter_mm {
            d.via_diameter = v;
        }
        if let Some(v) = o.via_drill_mm {
            d.via_drill = v;
        }
        if let Some(p) = o.priority {
            d.priority = p;
        }
        if let Some(v) = o.max_vias {
            d.max_vias = Some(v);
            d.sources.push(format!("override:max_vias={v}"));
        }
        if let Some(v) = o.max_layer_transitions {
            d.max_layer_transitions = Some(v);
            d.sources
                .push(format!("override:max_layer_transitions={v}"));
        }
        if let Some(layer_names) = &o.layers {
            let mut indices = Vec::new();
            for name in layer_names {
                match board.layer_index(name) {
                    Some(i) if signal_layers.contains(&i) => indices.push(i),
                    Some(_) => notes.push(format!(
                        "net {}: layer override '{}' is not a signal layer; ignored",
                        o.net, name
                    )),
                    None => notes.push(format!(
                        "net {}: layer override '{}' not found in stackup; ignored",
                        o.net, name
                    )),
                }
            }
            indices.sort_unstable();
            indices.dedup();
            if indices.is_empty() {
                notes.push(format!(
                    "net {}: layer override has no valid signal layers; ignored",
                    o.net
                ));
            } else {
                d.layers = Some(indices);
                d.sources.push(format!("override:layers={}", layer_names.join(",")));
            }
        }
    }

    let mut nets = BTreeMap::new();
    for (name, d) in &derivations {
        if d.width < board.rules.min_track_width {
            notes.push(format!(
                "net {}: width {:.3} mm is below board minimum {:.3} mm; raised",
                name, d.width, board.rules.min_track_width
            ));
        }
        let width = d.width.max(board.rules.min_track_width);
        let clearance = d.clearance.max(board.rules.min_clearance);
        let via_drill = d.via_drill.max(board.rules.min_via_drill);
        let via_diameter = d
            .via_diameter
            .max(board.rules.min_via_diameter)
            .max(via_drill + 2.0 * board.rules.min_annular_ring);
        if let (Some(imp), Some(imp_w)) = (&d.impedance, d.impedance_width) {
            if (width - imp_w).abs() > 1e-6 {
                notes.push(format!(
                    "impedance net {}: final width {:.3} mm differs from impedance-derived {:.3} mm for {} ohm on {}; impedance validation will check the actual track width",
                    name, width, imp_w, imp.target_ohm, imp.layer
                ));
            }
        }
        if let Some(power_w) = d.power_width {
            if width + 1e-6 < power_w {
                notes.push(format!(
                    "power net {}: final width {:.3} mm is below IPC-2221 required {:.3} mm",
                    name, width, power_w
                ));
            }
        }
        if let (Some(imp), Some(ls)) = (&d.impedance, &d.layers) {
            if ls != &vec![imp.layer_index] {
                notes.push(format!(
                    "net {}: layer override {:?} conflicts with impedance target layer {}; impedance target layer wins",
                    name, ls, imp.layer_index
                ));
            }
        }
        let layers = if signal_layers.is_empty() {
            None
        } else if let Some(imp) = &d.impedance {
            Some(vec![imp.layer_index])
        } else if let Some(ls) = &d.layers {
            Some(ls.clone())
        } else {
            Some(signal_layers.clone())
        };
        let rule = RouteRule {
            width_mm: round3(width),
            clearance_mm: round3(clearance),
            via_diameter_mm: round3(via_diameter),
            via_drill_mm: round3(via_drill),
            layers,
            priority: d.priority,
            source: d.sources.join("; "),
            current_a: req.power.iter().find(|p| &p.net == name).map(|p| p.current_a),
            power_copper_oz: d.power_copper_oz,
            power_temp_rise_c: d.power_temp_rise_c,
            power_external: d.power_external,
            max_voltage_drop_mv: d.max_voltage_drop_mv,
            target_ohm: d
                .impedance
                .as_ref()
                .map(|i| i.target_ohm)
                .or_else(|| {
                    req.impedance
                        .iter()
                        .find(|i| &i.net == name)
                        .map(|i| i.target_ohm)
                }),
            power_width_mm: d.power_width.map(round3),
            impedance: d.impedance.clone(),
            max_vias: d.max_vias,
            max_layer_transitions: d.max_layer_transitions,
            pair_clearance_mm: d.pair_clearance_mm.clone(),
        };
        nets.insert(name.clone(), rule);
    }

    let default = RouteRule {
        width_mm: round3(base_default.width),
        clearance_mm: round3(base_default.clearance),
        via_diameter_mm: round3(base_default.via_diameter),
        via_drill_mm: round3(base_default.via_drill),
        layers: if signal_layers.is_empty() {
            None
        } else {
            Some(signal_layers.clone())
        },
        priority: base_default.priority,
        source: base_default.sources.join("; "),
        current_a: None,
        power_copper_oz: None,
        power_temp_rise_c: None,
        power_external: None,
        max_voltage_drop_mv: None,
        target_ohm: None,
        power_width_mm: None,
        impedance: None,
        max_vias: None,
        max_layer_transitions: None,
        pair_clearance_mm: BTreeMap::new(),
    };

    let zone_nets: Vec<String> = if req.skip_zone_nets {
        let mut z: Vec<String> = board
            .zones
            .iter()
            .filter(|z| !z.keepout && !z.net.is_empty())
            .filter(|z| {
                // Only nets that actually have pads on the board.
                board.pads.iter().any(|p| p.net == z.net)
            })
            .map(|z| z.net.clone())
            .collect();
        z.sort();
        z.dedup();
        z
    } else {
        vec![]
    };
    if !zone_nets.is_empty() {
        notes.push(format!(
            "zone nets left to copper pour (refill required): {}",
            zone_nets.join(", ")
        ));
    }
    if !plane_layers.is_empty() {
        let names: Vec<String> = plane_layers
            .iter()
            .filter_map(|i| board.copper_layers.get(*i).map(|l| l.name.clone()))
            .collect();
        notes.push(format!("plane layers reserved (no signal routing): {}", names.join(", ")));
    }
    if !req.overrides.is_empty() {
        notes.push("user overrides applied last and take precedence".into());
    }
    for group in &req.length_groups {
        for net in &group.nets {
            if !board.pads.iter().any(|p| &p.net == net) {
                notes.push(format!(
                    "length group {}: net {} has no pads on this board",
                    group.name, net
                ));
            }
        }
    }
    if !req.length_groups.is_empty() {
        notes.push(format!(
            "{} length group(s) configured for post-route verification",
            req.length_groups.len()
        ));
    }

    // Differential pairs: explicit specs plus automatic `_P`/`_N` name pairs.
    let mut specs: Vec<DiffPairSpec> = req.diff_pairs.clone();
    let mut known_pairs: std::collections::BTreeSet<(String, String)> = specs
        .iter()
        .map(|s| (s.p_net.clone(), s.n_net.clone()))
        .collect();
    let net_names: Vec<String> = nets.keys().cloned().collect();
    if req.auto_diff_pairs.unwrap_or(true) {
        for name in &net_names {
            if let Some(base) = name.strip_suffix("_P") {
                let n_name = format!("{base}_N");
                let excluded = req.exclude_diff_pairs.iter().any(|e| {
                    e == base || e == name || e == &n_name
                });
                if !excluded
                    && net_names.iter().any(|n| n == &n_name)
                    && known_pairs.insert((name.clone(), n_name.clone()))
                {
                    specs.push(DiffPairSpec {
                        name: base.to_string(),
                        p_net: name.clone(),
                        n_net: n_name,
                        gap_mm: None,
                        max_skew_mm: None,
                        max_skew_ps: None,
                        max_uncoupled_mm: None,
                    });
                }
            }
        }
    } else {
        notes.push(
            "automatic _P/_N diff-pair detection disabled (auto_diff_pairs=false)".into(),
        );
    }
    let mut length_groups = req.length_groups.clone();
    // `.kicad_dru` length / skew constraints.
    for dru in &board.dru_rules {
        if dru.constraint != "length" && dru.constraint != "skew" {
            continue;
        }
        if dru.nets.is_empty() {
            continue;
        }
        let layers_ok = dru.layers.is_empty()
            || dru.nets.iter().all(|n| {
                let eff = nets
                    .get(n)
                    .and_then(|r| r.layers.clone())
                    .unwrap_or_else(|| signal_layers.clone());
                eff.iter().all(|l| dru.layers.contains(l))
            });
        if !layers_ok {
            notes.push(format!(
                "custom DRC rule '{}' skipped: layer filter {:?} does not cover routing layers of target net(s)",
                dru.name, dru.layers
            ));
            continue;
        }
        if dru.constraint == "length" {
            let (min_mm, max_mm) =
                if dru.min_mm.is_none() && dru.max_mm.is_none() {
                    (dru.opt_mm, dru.opt_mm)
                } else {
                    (dru.min_mm, dru.max_mm)
                };
            if min_mm.is_none() && max_mm.is_none() {
                continue;
            }
            let mut added = 0usize;
            for net in &dru.nets {
                if !nets.contains_key(net) {
                    continue;
                }
                let group_name = format!("dru:{}:{}", dru.name, net);
                if length_groups.iter().any(|g| g.name == group_name) {
                    continue;
                }
                length_groups.push(LengthGroup {
                    name: group_name,
                    nets: vec![net.clone()],
                    min_length_mm: min_mm,
                    max_length_mm: max_mm,
                    max_skew_mm: None,
                    max_skew_ps: None,
                });
                added += 1;
            }
            if added > 0 {
                notes.push(format!(
                    "custom DRC rule '{}' (length min={:?} max={:?}) applied to {} net(s)",
                    dru.name, min_mm, max_mm, added
                ));
            }
        } else {
            let Some(limit) = dru.max_mm.or(dru.opt_mm).or(dru.min_mm) else {
                continue;
            };
            let nets_in_group: Vec<String> = dru
                .nets
                .iter()
                .filter(|n| nets.contains_key(*n))
                .cloned()
                .collect();
            if nets_in_group.len() < 2 {
                continue;
            }
            let group_name = format!("dru:{}", dru.name);
            if !length_groups.iter().any(|g| g.name == group_name) {
                length_groups.push(LengthGroup {
                    name: group_name,
                    nets: nets_in_group.clone(),
                    min_length_mm: None,
                    max_length_mm: None,
                    max_skew_mm: Some(limit),
                    max_skew_ps: None,
                });
                notes.push(format!(
                    "custom DRC rule '{}' (skew max {:.3} mm) applied to {} net(s)",
                    dru.name,
                    limit,
                    nets_in_group.len()
                ));
            }
        }
    }
    let mut diff_pairs: Vec<ResolvedDiffPair> = Vec::new();
    for spec in specs {
        let (Some(p_rule), Some(n_rule)) = (
            nets.get(&spec.p_net).cloned(),
            nets.get(&spec.n_net).cloned(),
        ) else {
            notes.push(format!(
                "diff pair {}: net {} or {} not present on this board; skipped",
                spec.name, spec.p_net, spec.n_net
            ));
            continue;
        };
        // Apply `.kicad_dru` diff_pair_gap / diff_pair_uncoupled constraints
        // whose resolved net condition covers either pair member and whose
        // layer filter covers both members' routing layers.
        let pair_effective_layers = |n: &str| -> Vec<usize> {
            nets.get(n)
                .and_then(|r| r.layers.clone())
                .unwrap_or_else(|| signal_layers.clone())
        };
        let p_layers = pair_effective_layers(&spec.p_net);
        let n_layers = pair_effective_layers(&spec.n_net);
        let mut requested_gap_opt = spec.gap_mm;
        let mut max_uncoupled_opt = spec.max_uncoupled_mm;
        let mut dru_pair_rules_applied = 0usize;
        for dru in &board.dru_rules {
            let targets_pair = dru.nets.iter().any(|n| n == &spec.p_net)
                || dru.nets.iter().any(|n| n == &spec.n_net)
                || (!dru.nets.is_empty()
                    && dru.nets.iter().any(|pattern| {
                        crate::glob::glob_match(pattern, &spec.p_net)
                            || crate::glob::glob_match(pattern, &spec.n_net)
                    }));
            if !targets_pair {
                continue;
            }
            let layer_ok = dru.layers.is_empty()
                || (p_layers.iter().all(|l| dru.layers.contains(l))
                    && n_layers.iter().all(|l| dru.layers.contains(l)));
            if !layer_ok {
                continue;
            }
            match dru.constraint.as_str() {
                "diff_pair_gap" => {
                    if spec.gap_mm.is_none() {
                        if let Some(opt) = dru.opt_mm {
                            requested_gap_opt =
                                Some(requested_gap_opt.map_or(opt, |g| g.max(opt)));
                            dru_pair_rules_applied += 1;
                        }
                    }
                    if let Some(min) = dru.min_mm {
                        requested_gap_opt =
                            Some(requested_gap_opt.map_or(min, |g| g.max(min)));
                        dru_pair_rules_applied += 1;
                    }
                    if let Some(max) = dru.max_mm {
                        requested_gap_opt =
                            Some(requested_gap_opt.map_or(max, |g| g.min(max)));
                        dru_pair_rules_applied += 1;
                    }
                }
                "diff_pair_uncoupled" => {
                    let limit = dru.max_mm.or(dru.opt_mm).or(dru.min_mm);
                    if let Some(limit) = limit {
                        max_uncoupled_opt = Some(
                            max_uncoupled_opt.map_or(limit, |cur| cur.min(limit)),
                        );
                        dru_pair_rules_applied += 1;
                    }
                }
                _ => {}
            }
        }
        if dru_pair_rules_applied > 0 {
            notes.push(format!(
                "diff pair {}: {} .kicad_dru constraint value(s) applied",
                spec.name, dru_pair_rules_applied
            ));
        }
        let requested_gap = requested_gap_opt.unwrap_or(0.2);
        let min_gap = p_rule.clearance_mm.max(n_rule.clearance_mm);
        let gap = requested_gap.max(min_gap);
        if requested_gap + 1e-9 < min_gap {
            notes.push(format!(
                "diff pair {}: gap {:.3} mm raised to netclass clearance {:.3} mm so KiCad DRC stays clean",
                spec.name, requested_gap, min_gap
            ));
        }
        // P is routed first, N follows hugging P at the resolved gap.
        if let Some(r) = nets.get_mut(&spec.p_net) {
            r.priority = r.priority.max(61);
            r.source.push_str(&format!("; diffpair:{}:P", spec.name));
        }
        if let Some(r) = nets.get_mut(&spec.n_net) {
            r.priority = r.priority.max(60);
            r.source.push_str(&format!("; diffpair:{}:N", spec.name));
        }
        if let Some(skew) = spec.max_skew_mm {
            let exists = length_groups.iter().any(|g| {
                g.nets.len() == 2
                    && g.nets.contains(&spec.p_net)
                    && g.nets.contains(&spec.n_net)
                    && g.max_skew_mm.is_some()
            });
            if !exists {
                length_groups.push(LengthGroup {
                    name: format!("diffpair:{}", spec.name),
                    nets: vec![spec.p_net.clone(), spec.n_net.clone()],
                    min_length_mm: None,
                    max_length_mm: None,
                    max_skew_mm: Some(skew),
                    max_skew_ps: None,
                });
            }
        }
        if let Some(skew_ps) = spec.max_skew_ps {
            let exists_ps = length_groups.iter().any(|g| {
                g.nets.len() == 2
                    && g.nets.contains(&spec.p_net)
                    && g.nets.contains(&spec.n_net)
                    && g.max_skew_ps.is_some()
            });
            if !exists_ps {
                length_groups.push(LengthGroup {
                    name: format!("diffpair-delay:{}", spec.name),
                    nets: vec![spec.p_net.clone(), spec.n_net.clone()],
                    min_length_mm: None,
                    max_length_mm: None,
                    max_skew_mm: None,
                    max_skew_ps: Some(skew_ps),
                });
            }
        }
        notes.push(format!(
            "diff pair {}: {} (first) / {} follow at gap {:.3} mm{}{}",
            spec.name,
            spec.p_net,
            spec.n_net,
            gap,
            spec.max_skew_mm
                .map(|s| format!(", auto skew group {:.3} mm", s))
                .unwrap_or_default(),
            spec.max_skew_ps
                .map(|s| format!(", auto delay group {:.1} ps", s))
                .unwrap_or_default()
        ));
        diff_pairs.push(ResolvedDiffPair {
            name: spec.name,
            p_net: spec.p_net,
            n_net: spec.n_net,
            gap_mm: round3(gap),
            max_skew_mm: spec.max_skew_mm,
            max_skew_ps: spec.max_skew_ps,
            max_uncoupled_mm: max_uncoupled_opt,
        });
    }

    let mut crosstalk: Vec<CrosstalkRequirement> = Vec::new();
    for spec in &req.crosstalk {
        if !(spec.max_parallel_mm.is_finite() && spec.max_parallel_mm > 0.0) {
            notes.push(format!(
                "crosstalk net {}: max_parallel_mm must be > 0; requirement skipped",
                spec.net
            ));
            continue;
        }
        let mut clean = spec.clone();
        if let Some(spacing) = spec.spacing_mm {
            if !(spacing.is_finite() && spacing > 0.0) {
                notes.push(format!(
                    "crosstalk net {}: spacing_mm must be > 0; using default 3W edge gap",
                    spec.net
                ));
                clean.spacing_mm = None;
            }
        }
        if !board.pads.iter().any(|p| p.net == clean.net) {
            notes.push(format!(
                "crosstalk net {}: victim net has no pads on this board",
                clean.net
            ));
        }
        crosstalk.push(clean);
    }
    if !crosstalk.is_empty() {
        notes.push(format!(
            "{} crosstalk/parallel-run requirement(s) configured for post-route validation",
            crosstalk.len()
        ));
    }

    RouteRules {
        schema: crate::SCHEMA_VERSION.to_string(),
        board_revision: board.revision.clone(),
        plane_layers,
        zone_nets,
        default,
        nets,
        length_groups,
        diff_pairs,
        crosstalk,
        applied_skills: Vec::new(),
        neck_down_width_mm: None,
        allow_via_in_pad: false,
        notes,
    }
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

/// Report nets whose required width cannot fit next to an adjacent pad of the
/// same footprint (rough feasibility gate before routing).
pub fn width_feasibility_warnings(board: &Board, rules: &RouteRules) -> Vec<String> {
    let mut warnings = Vec::new();
    for fp in &board.footprints {
        // Adjacent-pad gap uses actual copper-to-copper geometry (including
        // parsed custom pad primitives); pads without copper (paste-only /
        // drill-only) are ignored.
        let pads: Vec<&crate::model::Pad> = board
            .pads
            .iter()
            .filter(|p| {
                p.reference == fp.reference
                    && p.drill_mm == 0.0
                    && !p.layers.is_empty()
            })
            .collect();
        if pads.len() < 2 {
            continue;
        }
        let mut min_gap = f64::INFINITY;
        for i in 0..pads.len() {
            for j in (i + 1)..pads.len() {
                let a = &pads[i];
                let b = &pads[j];
                let gap = a.geometry.distance_to(&b.geometry);
                min_gap = min_gap.min(gap);
            }
        }
        if !min_gap.is_finite() {
            continue;
        }
        for p in &pads {
            if p.net.is_empty() {
                continue;
            }
            let rule = rules.rule(&p.net);
            let needed = rule.width_mm + rule.clearance_mm;
            if needed > min_gap + 1e-6 {
                warnings.push(format!(
                    "{}: net {} needs width+clearance {:.3} mm but smallest adjacent pad gap on {} is {:.3} mm; fan-out may require neck-down or a finer grid",
                    fp.reference, p.net, needed, fp.reference, min_gap
                ));
            }
        }
    }
    warnings.sort();
    warnings.dedup();
    warnings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipc2221_one_amp_external_is_about_0_3mm() {
        let w = ipc2221_width_mm(1.0, 10.0, 1.0, true);
        assert!((w - 0.304).abs() < 0.02, "w={w}");
        let wi = ipc2221_width_mm(1.0, 10.0, 1.0, false);
        assert!(wi > w);
    }

    #[test]
    fn microstrip_50_ohm_width_is_sane() {
        let (w, clamped) = solve_width(|w| microstrip_z0(w, 0.2, 4.5, 0.035), 50.0);
        assert!(!clamped);
        assert!(w > 0.2 && w < 0.5, "w={w}");
        let z = microstrip_z0(w, 0.2, 4.5, 0.035);
        assert!((z - 50.0).abs() < 0.1);
    }

    #[test]
    fn stripline_50_ohm_width_is_sane() {
        let (w, clamped) = solve_width(|w| stripline_z0(w, 0.4, 4.5, 0.035), 50.0);
        assert!(!clamped);
        assert!(w > 0.02 && w < 0.5, "w={w}");
    }

    #[test]
    fn microstrip_thickness_correction_is_active() {
        let z_thin = microstrip_z0(0.2, 0.2, 4.5, 0.0);
        let z_thick = microstrip_z0(0.2, 0.2, 4.5, 0.07);
        assert!(z_thick < z_thin - 1.0, "thin={z_thin} thick={z_thick}");
        let (w_thin, _) = solve_width(|w| microstrip_z0(w, 0.2, 4.5, 0.0), 50.0);
        let (w_thick, _) = solve_width(|w| microstrip_z0(w, 0.2, 4.5, 0.07), 50.0);
        assert!(w_thick < w_thin, "w_thin={w_thin} w_thick={w_thick}");
    }
}
