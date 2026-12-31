//! Serializable board, rules and plan models (schema `seda-routing/1`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::geometry::PadGeometry;

fn schema_default() -> String {
    crate::SCHEMA_VERSION.to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Point2 {
    pub x: f64,
    pub y: f64,
}

impl Point2 {
    pub fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    pub fn add(self, other: Point2) -> Point2 {
        Point2::new(self.x + other.x, self.y + other.y)
    }

    pub fn sub(self, other: Point2) -> Point2 {
        Point2::new(self.x - other.x, self.y - other.y)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Top,
    Bottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayerRole {
    Signal,
    Plane,
    Mixed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CopperLayer {
    /// KiCad layer name, e.g. `F.Cu`, `In1.Cu`, `B.Cu`.
    pub name: String,
    /// Position in the top-to-bottom copper stack (0 = top).
    pub stack_index: usize,
    pub thickness_mm: f64,
    pub role: LayerRole,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StackupItem {
    pub name: String,
    /// `copper` or `dielectric`.
    pub kind: String,
    pub thickness_mm: f64,
    pub epsilon_r: Option<f64>,
    pub material: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Body3d {
    /// Body height above the board surface (mm).
    pub height_mm: f64,
    /// Source of the height: `step_bbox`, `footprint`, or `none`.
    pub source: String,
    pub model: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Footprint {
    pub reference: String,
    pub value: String,
    pub lib_id: String,
    pub x: f64,
    pub y: f64,
    /// Rotation in degrees, KiCad convention (counter-clockwise on screen).
    pub rotation: f64,
    pub side: Side,
    pub locked: bool,
    /// Courtyard bounding box in board coordinates: [min_x, min_y, max_x, max_y].
    pub courtyard_bbox: Option<[f64; 4]>,
    /// Convex hull of the courtyard graphics in board coordinates (empty when
    /// the footprint has no courtyard).
    #[serde(default)]
    pub courtyard_polygon: Vec<Point2>,
    pub body: Body3d,
    /// Footprint attributes (`smd`, `through_hole`, `board_only`, ...).
    pub attributes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Pad {
    /// Unique id: `<reference>.<number>`.
    pub id: String,
    pub reference: String,
    pub number: String,
    /// Net name, empty for no-net copper.
    pub net: String,
    pub x: f64,
    pub y: f64,
    /// World rotation of the pad shape, degrees.
    pub rotation: f64,
    pub shape: String,
    pub drill_mm: f64,
    /// Copper stack indices this pad exists on.
    pub layers: Vec<usize>,
    pub smd: bool,
    pub geometry: PadGeometry,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Net {
    pub name: String,
    /// Pad ids (`<ref>.<pad>`).
    pub pads: Vec<String>,
}

fn bool_is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Track {
    pub net: String,
    /// Copper stack index.
    pub layer: usize,
    pub width: f64,
    pub points: Vec<Point2>,
    pub uuid: Option<String>,
    /// True for a short pad-exit/entry stub narrowed to fit fine-pitch pads.
    /// Stubs are still clearance-checked but are excluded from netclass-wide
    /// minimum-width / power-width requirements (per-pin neck-down).
    #[serde(default, skip_serializing_if = "bool_is_false")]
    pub pad_entry: bool,
}

impl Track {
    pub fn segments(&self) -> Vec<(Point2, Point2)> {
        self.points
            .windows(2)
            .map(|w| (w[0], w[1]))
            .filter(|(a, b)| (a.x - b.x).abs() > 1e-9 || (a.y - b.y).abs() > 1e-9)
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ViaKind {
    #[default]
    Through,
    Blind,
    Buried,
    Micro,
}

fn via_kind_is_through(kind: &ViaKind) -> bool {
    matches!(kind, ViaKind::Through)
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Via {
    pub net: String,
    pub x: f64,
    pub y: f64,
    pub diameter: f64,
    pub drill: f64,
    /// Copper stack indices the via connects (contiguous, top..bottom).
    pub layers: Vec<usize>,
    pub uuid: Option<String>,
    /// Through (default, omitted from JSON), blind, buried or microvia.
    #[serde(default, skip_serializing_if = "via_kind_is_through")]
    pub kind: ViaKind,
}

/// Filled copper polygon of a zone on one layer (one island per entry, as saved
/// by KiCad in `(filled_polygon (layer ...) (pts ...))`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ZoneFill {
    pub layer: usize,
    pub polygon: Vec<Point2>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Zone {
    pub net: String,
    pub layers: Vec<usize>,
    pub name: Option<String>,
    pub keepout: bool,
    /// Zone clearance to other-net copper (`connect_pads.clearance`).
    #[serde(default = "default_zone_clearance")]
    pub clearance_mm: f64,
    /// Zone outline (outer polygon).
    pub polygon: Vec<Point2>,
    /// Saved filled copper islands (empty when the board was never refilled or
    /// for old board JSON; callers fall back to the outline polygon).
    #[serde(default)]
    pub filled: Vec<ZoneFill>,
}

fn default_zone_clearance() -> f64 {
    0.5
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetClass {
    pub name: String,
    pub width: f64,
    pub clearance: f64,
    pub via_diameter: f64,
    pub via_drill: f64,
    pub nets: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DesignRules {
    pub min_track_width: f64,
    pub min_clearance: f64,
    pub min_via_diameter: f64,
    pub min_via_drill: f64,
    pub hole_clearance: f64,
    pub copper_edge_clearance: f64,
    pub min_annular_ring: f64,
}

impl Default for DesignRules {
    fn default() -> Self {
        Self {
            min_track_width: 0.1,
            min_clearance: 0.1,
            min_via_diameter: 0.5,
            min_via_drill: 0.3,
            hole_clearance: 0.25,
            copper_edge_clearance: 0.3,
            min_annular_ring: 0.13,
        }
    }
}

/// Resolved KiCad custom DRC rule (`.kicad_dru`) for per-net electrical
/// constraints. Only rules whose condition matches a net with a supported
/// constraint are stored; `nets` is the resolved target net list.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CustomDruRule {
    pub name: String,
    /// `clearance`, `track_width`, `via_diameter`, `via_drill` or `hole_size`.
    pub constraint: String,
    #[serde(default)]
    pub min_mm: Option<f64>,
    #[serde(default)]
    pub max_mm: Option<f64>,
    #[serde(default)]
    pub opt_mm: Option<f64>,
    #[serde(default)]
    pub nets: Vec<String>,
    /// Resolved unordered net pairs for pair-conditioned clearance rules.
    #[serde(default)]
    pub pairs: Vec<(String, String)>,
    /// Layer filter resolved to copper stack indices (empty = all layers).
    #[serde(default)]
    pub layers: Vec<usize>,
    #[serde(default)]
    pub raw_condition: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Board {
    #[serde(default = "schema_default")]
    pub schema: String,
    pub source: String,
    /// SHA-256 of the source `.kicad_pcb` bytes at extraction time.
    pub revision: String,
    /// KiCad board file version token (e.g. `20241229`).
    pub kicad_version: Option<u32>,
    /// KiCad generator version (e.g. `10.0.9`, `11.0.0`).
    pub generator_version: Option<String>,
    pub thickness_mm: f64,
    pub copper_layers: Vec<CopperLayer>,
    pub stackup: Vec<StackupItem>,
    /// Closed outline loops in board coordinates; loops after the first
    /// largest one are cutouts.
    pub outline: Vec<Vec<Point2>>,
    pub outline_closed: bool,
    pub footprints: Vec<Footprint>,
    pub pads: Vec<Pad>,
    pub nets: Vec<Net>,
    pub tracks: Vec<Track>,
    pub vias: Vec<Via>,
    pub zones: Vec<Zone>,
    pub netclasses: Vec<NetClass>,
    pub rules: DesignRules,
    /// Resolved custom DRC rules from `<board>.kicad_dru` (supported subset).
    #[serde(default)]
    pub dru_rules: Vec<CustomDruRule>,
    pub warnings: Vec<String>,
}

impl Board {
    pub fn copper_names(&self) -> Vec<String> {
        self.copper_layers.iter().map(|l| l.name.clone()).collect()
    }

    pub fn layer_index(&self, name: &str) -> Option<usize> {
        self.copper_layers.iter().position(|l| l.name == name)
    }

    pub fn footprint(&self, reference: &str) -> Option<&Footprint> {
        self.footprints.iter().find(|f| f.reference == reference)
    }

    pub fn net_pads(&self, net: &str) -> Vec<&Pad> {
        self.pads.iter().filter(|p| p.net == net).collect()
    }
}

// ---------------------------------------------------------------------------
// Routing rules
// ---------------------------------------------------------------------------

fn default_tolerance_pct() -> f64 {
    10.0
}

/// Enforced single-ended impedance target compiled from an
/// `ImpedanceRequirement`: target copper layer, impedance, and tolerance.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImpedanceTarget {
    /// Copper layer name from the requirement, e.g. `F.Cu`.
    pub layer: String,
    /// Stack index of `layer` recorded at rule compile time.
    #[serde(default)]
    pub layer_index: usize,
    pub target_ohm: f64,
    #[serde(default = "default_tolerance_pct")]
    pub tolerance_pct: f64,
    #[serde(default)]
    pub differential: bool,
    /// Optional explicit dielectric height (microstrip h / stripline b, mm)
    /// overriding board stackup data for this impedance requirement.
    #[serde(default)]
    pub dielectric_height_mm: Option<f64>,
    /// Optional explicit dielectric Er overriding board stackup data.
    #[serde(default)]
    pub dielectric_er: Option<f64>,
    /// Optional explicit copper thickness (mm) overriding layer thickness.
    #[serde(default)]
    pub copper_thickness_mm: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RouteRule {
    pub width_mm: f64,
    pub clearance_mm: f64,
    pub via_diameter_mm: f64,
    pub via_drill_mm: f64,
    /// Allowed signal layer stack indices. `None` means every signal layer.
    #[serde(default)]
    pub layers: Option<Vec<usize>>,
    /// Higher values are routed earlier and are ripped up less often.
    pub priority: u8,
    /// Human-readable derivation of the final values.
    pub source: String,
    #[serde(default)]
    pub current_a: Option<f64>,
    #[serde(default)]
    pub target_ohm: Option<f64>,
    /// Required IPC-2221 power width (mm) before overrides, if a power
    /// requirement targeted this net. Kept separately so overrides/neck-down
    /// that thin the net can be detected.
    #[serde(default)]
    pub power_width_mm: Option<f64>,
    #[serde(default)]
    pub power_copper_oz: Option<f64>,
    #[serde(default)]
    pub power_temp_rise_c: Option<f64>,
    #[serde(default)]
    pub power_external: Option<bool>,
    /// Optional IR-drop budget (mV) for a power net.
    #[serde(default)]
    pub max_voltage_drop_mv: Option<f64>,
    /// Enforced impedance target (target layer restricted for routing).
    #[serde(default)]
    pub impedance: Option<ImpedanceTarget>,
    /// Optional maximum planned through-via count for this net.
    #[serde(default)]
    pub max_vias: Option<usize>,
    /// Optional maximum planned layer-transition count for this net
    /// (Phase 1: counted as through vias).
    #[serde(default)]
    pub max_layer_transitions: Option<usize>,
    /// Pairwise clearance overrides from custom DRC rules with `B.*`
    /// conditions: other net name -> required clearance (mm). Combined with
    /// `max(clearance_a, clearance_b)` via `RouteRules::clearance_between`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pair_clearance_mm: BTreeMap<String, f64>,
}

/// Crosstalk limit for a victim net: maximum parallel run length within a
/// spacing limit against selected aggressor nets (empty = any other net).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CrosstalkRequirement {
    pub net: String,
    pub max_parallel_mm: f64,
    /// Optional edge-to-edge spacing limit (mm). When omitted, uses the 3W rule
    /// as an edge gap of 2.0 * victim track width.
    #[serde(default)]
    pub spacing_mm: Option<f64>,
    #[serde(default)]
    pub aggressor_nets: Vec<String>,
}

/// Record of an external skill pack applied while compiling rules.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppliedSkill {
    pub id: String,
    pub version: String,
    /// Path of the skill file relative to the `.seda-routing` directory.
    pub file: String,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RouteRules {
    #[serde(default = "schema_default")]
    pub schema: String,
    pub board_revision: String,
    /// Copper stack indices reserved as planes (never used for signal tracks).
    pub plane_layers: Vec<usize>,
    /// Nets intentionally left to copper zones (not routed as tracks).
    pub zone_nets: Vec<String>,
    pub default: RouteRule,
    pub nets: BTreeMap<String, RouteRule>,
    #[serde(default)]
    pub length_groups: Vec<LengthGroup>,
    #[serde(default)]
    pub diff_pairs: Vec<ResolvedDiffPair>,
    /// Optional victim-net parallel-run/crosstalk limits.
    #[serde(default)]
    pub crosstalk: Vec<CrosstalkRequirement>,
    /// External skill packs applied when this rule table was compiled.
    #[serde(default)]
    pub applied_skills: Vec<AppliedSkill>,
    /// Optional neck-down floor (mm): tracks may be thinner than the netclass
    /// width down to this value (still at least the board minimum track width)
    /// when nets cannot be routed at full width. Validation accepts this floor
    /// and reports the affected nets.
    #[serde(default)]
    pub neck_down_width_mm: Option<f64>,
    /// Allow vias whose drill hole overlaps SMD pad copper (via-in-pad). Off
    /// by default: standard reflow wicks solder into open via holes; enable
    /// only when filled/capped via processing is specified.
    #[serde(default)]
    pub allow_via_in_pad: bool,
    pub notes: Vec<String>,
}

impl RouteRules {
    pub fn rule(&self, net: &str) -> &RouteRule {
        self.nets.get(net).unwrap_or(&self.default)
    }

    /// Required clearance between two different nets: the larger of the two
    /// netclass clearances or any custom-rule pairwise clearance override.
    pub fn clearance_between(&self, net_a: &str, net_b: &str) -> f64 {
        let ra = self.rule(net_a);
        let rb = self.rule(net_b);
        let mut c = ra.clearance_mm.max(rb.clearance_mm);
        if let Some(v) = ra.pair_clearance_mm.get(net_b) {
            c = c.max(*v);
        }
        if let Some(v) = rb.pair_clearance_mm.get(net_a) {
            c = c.max(*v);
        }
        c
    }

    /// Nets whose width is electrically constrained (impedance target, power
    /// current, or differential pair member) must not be thinned by neck-down.
    pub fn is_neck_down_protected(&self, net: &str) -> bool {
        let rule = self.rule(net);
        rule.impedance.is_some()
            || rule.current_a.is_some()
            || self
                .diff_pairs
                .iter()
                .any(|p| p.p_net == net || p.n_net == net)
    }
}

// ---------------------------------------------------------------------------
// Plans
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FootprintMove {
    pub reference: String,
    pub x: f64,
    pub y: f64,
    pub rotation: f64,
    pub side: Side,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PlacementMetrics {
    pub movable: usize,
    pub fixed: usize,
    pub moved: usize,
    pub hpwl_before_mm: f64,
    pub hpwl_after_mm: f64,
    pub iterations: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlacementPlan {
    #[serde(default = "schema_default")]
    pub schema: String,
    pub board_revision: String,
    pub seed: u64,
    pub moves: Vec<FootprintMove>,
    /// Footprints treated as immovable anchors (KiCad locked + explicit).
    pub fixed: Vec<String>,
    pub metrics: PlacementMetrics,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnroutedNet {
    pub net: String,
    pub reason: String,
}

/// Length constraint for a group of nets (verification, not enforcement).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LengthGroup {
    pub name: String,
    pub nets: Vec<String>,
    #[serde(default)]
    pub min_length_mm: Option<f64>,
    #[serde(default)]
    pub max_length_mm: Option<f64>,
    /// Maximum allowed difference between the longest and shortest net in the group.
    #[serde(default)]
    pub max_skew_mm: Option<f64>,
    /// Optional maximum electrical-delay skew (ps) using stackup-dependent
    /// propagation delay per layer/width plus through-via delay.
    #[serde(default)]
    pub max_skew_ps: Option<f64>,
}

/// User-provided differential pair request.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffPairSpec {
    pub name: String,
    pub p_net: String,
    pub n_net: String,
    /// Desired edge-to-edge gap between the two traces (mm). Raised to the
    /// larger netclass clearance when it would otherwise violate DRC.
    #[serde(default)]
    pub gap_mm: Option<f64>,
    /// Optional geometric skew limit; adds an automatic length group for the pair.
    #[serde(default)]
    pub max_skew_mm: Option<f64>,
    /// Optional electrical-delay skew limit (ps); adds an automatic delay group
    /// for the pair (stackup-dependent propagation + via delay).
    #[serde(default)]
    pub max_skew_ps: Option<f64>,
    /// Optional maximum uncoupled length (mm) on either P or N: routed length
    /// that does not have a parallel partner segment within the coupling band.
    #[serde(default)]
    pub max_uncoupled_mm: Option<f64>,
}

/// Differential pair after rule resolution.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolvedDiffPair {
    pub name: String,
    pub p_net: String,
    pub n_net: String,
    pub gap_mm: f64,
    #[serde(default)]
    pub max_skew_mm: Option<f64>,
    #[serde(default)]
    pub max_skew_ps: Option<f64>,
    #[serde(default)]
    pub max_uncoupled_mm: Option<f64>,
}

/// Wall-clock breakdown of a routing run (milliseconds).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RouteTimings {
    #[serde(default)]
    pub setup_ms: f64,
    #[serde(default)]
    pub congestion_ms: f64,
    #[serde(default)]
    pub legalization_ms: f64,
    #[serde(default)]
    pub repair_ms: f64,
    #[serde(default)]
    pub cleanup_ms: f64,
    #[serde(default)]
    pub length_tuning_ms: f64,
    #[serde(default)]
    pub finalize_ms: f64,
    /// Wall time of the selected attempt (sum of its stage timings).
    #[serde(default)]
    pub attempt_ms: f64,
    /// Wall time of the whole `route_board` call (includes parallel attempts).
    #[serde(default)]
    pub total_ms: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RouteStats {
    pub nets_total: usize,
    pub nets_routed: usize,
    pub nets_skipped_existing: usize,
    /// Nets skipped by `include_nets` / `exclude_nets` selection filters.
    #[serde(default)]
    pub nets_skipped_filter: usize,
    pub nets_skipped_zone: usize,
    pub nets_skipped_plane: usize,
    pub nets_unrouted: usize,
    pub tracks: usize,
    pub vias: usize,
    pub routed_length_mm: f64,
    pub passes: usize,
    pub ripped: usize,
    pub grid_cells: usize,
    /// Routed track length per net (mm), sum of all track segments on all layers.
    #[serde(default)]
    pub net_lengths_mm: BTreeMap<String, f64>,
    /// Per-stage wall-clock timings (ms); zero when loaded from older plans.
    #[serde(default)]
    pub timings: RouteTimings,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoutePlan {
    #[serde(default = "schema_default")]
    pub schema: String,
    pub board_revision: String,
    pub seed: u64,
    pub grid_mm: f64,
    pub signal_layers: Vec<usize>,
    /// Nets selected for routing by this plan whose existing board copper is
    /// replaced on apply (even when the net ended up unrouted). Older plans
    /// omit this list; apply/validation then fall back to the nets present in
    /// `tracks` / `vias`.
    #[serde(default)]
    pub replaced_nets: Vec<String>,
    pub tracks: Vec<Track>,
    pub vias: Vec<Via>,
    pub unrouted: Vec<UnroutedNet>,
    pub stats: RouteStats,
    pub warnings: Vec<String>,
}
