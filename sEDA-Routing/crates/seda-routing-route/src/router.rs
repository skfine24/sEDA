//! Negotiated-congestion 3D grid router (implementation).

use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap, VecDeque};
use std::rc::Rc;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use seda_routing_core::{
    dist, distance_to_outline, glob_match_any, point_in_board, point_in_polygon, point_seg_distance,
    point_to_polygon_distance, polygon_bbox, seg_seg_distance, segment_to_outline_distance,
    segment_to_polygon_distance, track_delay_ps_per_mm, track_delay_ps_per_mm_with, via_delay_ps,
    Board, CrosstalkRequirement, ImpedanceTarget, PadGeometry, Point2, RoutePlan, RouteRule,
    RouteRules, Track, UnroutedNet, Via, ViaKind, SCHEMA_VERSION,
};

const SQRT2: f64 = std::f64::consts::SQRT_2;
/// Maximum partner-distance BFS radius (grid cells) for diff-pair coupling cost.
const MAX_PARTNER_DIST_CELLS: u16 = 16;

#[derive(Debug, thiserror::Error)]
pub enum RouterError {
    #[error("no signal layers available for routing (all layers are planes)")]
    NoSignalLayers,
    #[error("no nets require routing ({0})")]
    NoRoutableNets(String),
    #[error("routing grid too large: {nodes} nodes (limit {limit}); increase --grid or raise max_cells")]
    GridTooLarge { nodes: usize, limit: usize },
    #[error("invalid grid size {0} mm")]
    InvalidGrid(f64),
    #[error("board revision mismatch between board and rule table")]
    RevisionMismatch,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RouteOptions {
    /// Grid pitch in mm. `None` selects an automatic pitch from the finest
    /// width+clearance rule, clamped to 0.10-0.25 mm.
    pub grid_mm: Option<f64>,
    pub seed: u64,
    pub max_iterations: usize,
    /// Via transition cost in grid steps.
    pub via_cost: f64,
    /// Cost multiplier for temporarily crossing another router-owned net.
    pub soft_penalty: f64,
    /// Preserve nets that already have tracks/vias on the board.
    pub skip_existing: bool,
    /// Optional net selection filter (names or glob patterns): when non-empty,
    /// only matching nets are routed. Matching nets are re-routed (their
    /// existing copper is replaced by the plan) even when `skip_existing` is
    /// true; unmatched nets keep their existing copper untouched.
    #[serde(default)]
    pub include_nets: Vec<String>,
    /// Nets matching these names or glob patterns are never routed.
    #[serde(default)]
    pub exclude_nets: Vec<String>,
    /// Leave nets with copper zones to the zone pour.
    pub skip_zone_nets: bool,
    /// Expand at most this many nodes per A* call.
    pub max_expansions: usize,
    /// Hard memory guard for the layer x grid node count.
    pub max_cells: usize,
    /// History cost added to each conflicting node per pass.
    #[serde(default = "default_history_increment")]
    pub history_increment: f64,
    /// Multiplier applied to accumulated history cost in A*.
    #[serde(default = "default_history_weight")]
    pub history_weight: f64,
    /// Present-congestion penalty growth per pass: penalty * (1 + growth * pass).
    #[serde(default = "default_present_growth")]
    pub present_growth: f64,
    /// Number of seeded net-order attempts; the best plan is returned and the
    /// loop stops early when an attempt routes every net.
    #[serde(default = "default_attempts")]
    pub attempts: usize,
    /// Grid lattice offset in grid-cell fractions (0..1). Changing it moves
    /// cell centres relative to pads and channels, which can change which nets
    /// fit; multi-attempt runs cycle through several offsets.
    #[serde(default = "default_grid_offset_cells")]
    pub grid_offset_cells: [f64; 2],
    /// Extra cost for moving perpendicular to a layer's preferred direction
    /// (even signal slots prefer horizontal, odd prefer vertical). 1.0 disables.
    #[serde(default = "default_direction_penalty")]
    pub direction_penalty: f64,
    /// Allow free layer changes inside the routed net's own through-hole pads
    /// (uses the existing plated hole instead of placing a new via).
    #[serde(default)]
    pub pth_transitions: bool,
    /// Optional cap on every net's routing width (mm): nets wider than this are
    /// routed thinner from the start (explicit global neck-down, paired with
    /// `RouteRules.neck_down_width_mm` for validation).
    #[serde(default)]
    pub max_width_mm: Option<f64>,
    /// Automatically add plane-net return/stitching vias within 2.0 mm of
    /// impedance / differential-pair net vias when plane zones exist.
    #[serde(default = "default_auto_stitch_vias")]
    pub auto_stitch_vias: bool,
    /// Experimental: when a dense pad has no hard-free escape anchor, allow
    /// soft (router-owned) anchors during congestion passes so rip-up can
    /// resolve them. Trades runtime for +1-2 nets on very dense boards.
    #[serde(default)]
    pub soft_pad_escape: bool,
    /// Allow adjacent-layer microvia transitions (laser microvias).
    #[serde(default)]
    pub microvias: bool,
    /// Optional microvia diameter/drill overrides (mm); derived from the rule
    /// when omitted.
    #[serde(default)]
    pub microvia_diameter_mm: Option<f64>,
    #[serde(default)]
    pub microvia_drill_mm: Option<f64>,
    /// Microvia transition cost multiplier relative to `via_cost` (default 0.75).
    #[serde(default = "default_microvia_cost_factor")]
    pub microvia_cost_factor: f64,
    /// Additional blind/buried via layer pairs as copper stack indices (lo, hi).
    #[serde(default)]
    pub via_pairs: Vec<(usize, usize)>,
    /// Keep impedance / differential-pair tracks on cells covered by an
    /// adjacent reference plane's zone copper (avoid split/void regions).
    #[serde(default = "default_avoid_plane_voids")]
    pub avoid_plane_voids: bool,
    /// Allow placing vias inside SMD pads (default false: open via holes in
    /// pads wick solder during reflow; enable only for filled/capped vias).
    #[serde(default)]
    pub allow_via_in_pad: bool,
}

fn default_avoid_plane_voids() -> bool {
    true
}

fn default_microvia_cost_factor() -> f64 {
    0.75
}

fn default_auto_stitch_vias() -> bool {
    true
}

fn default_direction_penalty() -> f64 {
    1.0
}

fn default_attempts() -> usize {
    1
}
fn default_grid_offset_cells() -> [f64; 2] {
    [0.0, 0.0]
}

fn default_history_increment() -> f64 {
    1.0
}
fn default_history_weight() -> f64 {
    0.5
}
fn default_present_growth() -> f64 {
    0.35
}

impl Default for RouteOptions {
    fn default() -> Self {
        Self {
            grid_mm: None,
            seed: 1,
            max_iterations: 12,
            via_cost: 12.0,
            soft_penalty: 40.0,
            skip_existing: true,
            include_nets: Vec::new(),
            exclude_nets: Vec::new(),
            // Route zone nets as tracks too by default so connectivity never
            // depends on a fragile pour; zones remain supplementary copper.
            skip_zone_nets: false,
            max_expansions: 4_000_000,
            max_cells: 40_000_000,
            history_increment: default_history_increment(),
            history_weight: default_history_weight(),
            present_growth: default_present_growth(),
            attempts: default_attempts(),
            grid_offset_cells: default_grid_offset_cells(),
            direction_penalty: default_direction_penalty(),
            pth_transitions: false,
            max_width_mm: None,
            auto_stitch_vias: true,
            soft_pad_escape: false,
            microvias: false,
            microvia_diameter_mm: None,
            microvia_drill_mm: None,
            microvia_cost_factor: default_microvia_cost_factor(),
            via_pairs: Vec::new(),
            avoid_plane_voids: true,
            allow_via_in_pad: false,
        }
    }
}

#[derive(Debug, Clone)]
struct Grid {
    x0: f64,
    y0: f64,
    g: f64,
    cols: usize,
    rows: usize,
    n: usize,
}

impl Grid {
    fn center(&self, ix: usize, iy: usize) -> Point2 {
        Point2::new(
            self.x0 + (ix as f64 + 0.5) * self.g,
            self.y0 + (iy as f64 + 0.5) * self.g,
        )
    }

    fn cell_of_xy(&self, x: f64, y: f64) -> (usize, usize) {
        let ix = (((x - self.x0) / self.g).floor() as i64).clamp(0, self.cols as i64 - 1) as usize;
        let iy = (((y - self.y0) / self.g).floor() as i64).clamp(0, self.rows as i64 - 1) as usize;
        (ix, iy)
    }

    fn center_of_cell(&self, cell: usize) -> Point2 {
        let ix = cell % self.cols;
        let iy = cell / self.cols;
        self.center(ix, iy)
    }
}

#[derive(Debug, Clone)]
struct NetJob {
    name: String,
    rule: RouteRule,
    /// Indices into `board.pads`.
    pads: Vec<usize>,
    /// Optional per-signal-slot allowed mask (1 = allowed). `None` = all slots.
    allowed_layers: Option<Vec<u8>>,
}

#[derive(Debug, Clone, Default)]
struct NetRoute {
    /// Unique id of this route version; caches keyed by it never alias a
    /// replaced route with a different geometry.
    id: u64,
    tracks: Vec<Track>,
    vias: Vec<Via>,
    /// Grid nodes used by the route centreline (for congestion/collision checks).
    used_nodes: Vec<u32>,
}

struct Ctx<'a> {
    board: &'a Board,
    rules: &'a RouteRules,
    grid: Grid,
    signal_layers: Vec<usize>,
    jobs: Vec<NetJob>,
    inside: &'a [u8],
    edge_dist: &'a [f32],
    /// For a differential pair follower (N) net: (P net job index, edge gap mm).
    partner: &'a [Option<(usize, f64)>],
    /// Crosstalk victim requirements (routing-time spacing-band penalty).
    crosstalk: &'a [CrosstalkRequirement],
    /// Nets whose existing board copper is being replaced by this plan; their
    /// old tracks/vias are not fixed obstacles for the other routed nets.
    replaced_nets: &'a std::collections::BTreeSet<String>,
    /// Per-slot/cell reference-plane coverage mask (1 = covered by an adjacent
    /// plane zone, or no plane constraint); used for critical nets when
    /// `avoid_plane_voids` is enabled.
    plane_cover: &'a [u8],
    /// Whether critical nets must stay on covered reference-plane cells.
    avoid_plane_voids: bool,
    /// Full routing options (microvia sizes / flags for layer-aware via masks).
    opts: &'a RouteOptions,
    /// Free layer changes inside own through-hole pads (opt-in).
    pth_transitions: bool,
    /// Lazily computed board-only obstacle masks per net (rule + own-net
    /// exclusions do not change between passes, repair calls or cleanup).
    static_obstacles: RefCell<Vec<Option<StaticObstacles>>>,
    /// Lazily rasterized obstacle cell lists for router-owned route versions,
    /// keyed by route id and the current net's inflation signature.
    route_masks: RefCell<HashMap<RouteMaskKey, Rc<RouteMask>>>,
    next_route_id: Cell<u64>,
}

/// Board-only obstacles for one net, stored as bitsets so caching all nets
/// stays small (the full working masks are rebuilt per call).
struct StaticObstacles {
    blocked: Vec<u64>,
    via_blocked: Vec<u64>,
    free_via: Vec<u64>,
    /// Layer-slot-major microvia copper clearance cells (empty unless
    /// `microvias` is enabled and a microvia size is available).
    micro_via_layers: Vec<u64>,
    /// 2D microvia edge / hole / keepout blocked cells (empty unless enabled).
    micro_via_2d: Vec<u64>,
    /// Layer-slot-major blind/buried via copper clearance cells (empty unless
    /// `via_pairs` is configured; A* checks only the via's spanned layers).
    pair_via_layers: Vec<u64>,
    /// 2D blind/buried via edge / hole / keepout blocked cells.
    pair_via_2d: Vec<u64>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct RouteMaskKey {
    route_id: u64,
    inflate_g: u64,
    clear_via_r: u64,
    via_drill_hole: u64,
}

/// Rasterized obstacle cells of one router-owned route for a given rule
/// signature: layer-major `blocked` cells and 2D `via_blocked` cells.
struct RouteMask {
    blocked: Vec<u32>,
    via: Vec<u32>,
}

impl Ctx<'_> {
    fn slot_of(&self, board_layer: usize) -> Option<usize> {
        self.signal_layers.iter().position(|l| *l == board_layer)
    }

    fn l_count(&self) -> usize {
        self.signal_layers.len()
    }

    fn make_route(&self, tracks: Vec<Track>, vias: Vec<Via>, used_nodes: Vec<u32>) -> NetRoute {
        let id = self.next_route_id.get();
        self.next_route_id.set(id + 1);
        NetRoute {
            id,
            tracks,
            vias,
            used_nodes,
        }
    }

    fn route_mask(
        &self,
        route: &NetRoute,
        inflate_g: f64,
        clear_via_r: f64,
        via_drill_hole: f64,
    ) -> Rc<RouteMask> {
        let key = RouteMaskKey {
            route_id: route.id,
            inflate_g: inflate_g.to_bits(),
            clear_via_r: clear_via_r.to_bits(),
            via_drill_hole: via_drill_hole.to_bits(),
        };
        if let Some(mask) = self.route_masks.borrow().get(&key) {
            return mask.clone();
        }
        let mask = Rc::new(build_route_mask(
            self,
            route,
            inflate_g,
            clear_via_r,
            via_drill_hole,
        ));
        self.route_masks.borrow_mut().insert(key, mask.clone());
        mask
    }
}

struct Obstacles {
    /// layer-slot-major, length L*N
    blocked: Vec<u8>,
    /// Ownership of blocked cells: `-2` = hard board copper (never soft-eligible),
    /// `-1` = free, `>= 0` = router-owned copper of another net (soft-eligible),
    /// `-3` = hard differential-pair block.
    owner: Vec<i16>,
    /// cell-major, length N; non-zero blocks a via at that cell
    via_blocked: Vec<u8>,
    /// Optional layer-slot-major microvia copper mask and 2D microvia
    /// edge/hole/keepout mask (empty unless microvias are enabled).
    micro_via_layer_blocked: Vec<u8>,
    micro_via_blocked: Vec<u8>,
    /// Optional layer-slot-major blind/buried via copper mask and 2D
    /// edge/hole/keepout mask (empty unless `via_pairs` is configured).
    pair_via_layer_blocked: Vec<u8>,
    pair_via_blocked: Vec<u8>,
    /// layer-slot-major preferred cells for a differential-pair follower net
    /// (running parallel at the resolved gap beside its partner); empty when
    /// `has_preferred` is false.
    preferred: Vec<u8>,
    /// True when `preferred` contains cells for this net.
    has_preferred: bool,
    /// Cell-major preferred via cells near the partner's vias (diff-pair
    /// follower; empty unless `has_preferred_via` is true).
    preferred_via: Vec<u8>,
    has_preferred_via: bool,
    /// Layer-major distance (grid cells, capped at MAX_PARTNER_DIST_CELLS) from
    /// the partner's routed centerline; empty unless `has_partner_dist`.
    partner_dist: Vec<u16>,
    partner_layer_used: Vec<u8>,
    partner_ideal_cells: u16,
    has_partner_dist: bool,
    /// Layer-major cells inside a configured crosstalk spacing band of
    /// aggressor tracks for this victim net (empty unless `has_crosstalk_mask`).
    crosstalk_mask: Vec<u8>,
    has_crosstalk_mask: bool,
    /// Cells inside the routed net's own through-hole pads: layer changes there
    /// use the existing plated hole instead of placing a new via; empty when
    /// `has_free_via` is false.
    free_via: Vec<u8>,
    has_free_via: bool,
}

/// Record a blocker. Hard board blockers (`-2`) are never overwritten by router
/// copper, and router copper only claims cells that were free.
fn set_owner(o: &mut [i16], idx: usize, oid: i16) {
    if oid == -2 {
        o[idx] = -2;
    } else if o[idx] == -1 || (oid >= 0 && o[idx] == -3) {
        // Normal router copper can still claim a cell that was only hard-blocked
        // for a differential-pair follower (-3), matching the previous semantics
        // where that block left the free-owner marker intact.
        o[idx] = oid;
    }
}

// ---------------------------------------------------------------------------
// Rasterization helpers
// ---------------------------------------------------------------------------

fn cell_bounds(grid: &Grid, bb: [f64; 4], r: f64) -> Option<(usize, usize, usize, usize)> {
    let x_lo = bb[0] - r;
    let x_hi = bb[2] + r;
    let y_lo = bb[1] - r;
    let y_hi = bb[3] + r;
    if x_hi < grid.x0 || y_hi < grid.y0 {
        return None;
    }
    let ix0 = (((x_lo - grid.x0) / grid.g).floor() as i64).max(0) as usize;
    let iy0 = (((y_lo - grid.y0) / grid.g).floor() as i64).max(0) as usize;
    let ix1 = (((x_hi - grid.x0) / grid.g).floor() as i64).min(grid.cols as i64 - 1);
    let iy1 = (((y_hi - grid.y0) / grid.g).floor() as i64).min(grid.rows as i64 - 1);
    if ix1 < ix0 as i64 || iy1 < iy0 as i64 {
        return None;
    }
    Some((ix0, iy0, ix1 as usize, iy1 as usize))
}

fn mark_circle(
    blocked: &mut [u8],
    mut owner: Option<&mut [i16]>,
    base: usize,
    grid: &Grid,
    c: Point2,
    r: f64,
    oid: i16,
) {
    let bb = [c.x - r, c.y - r, c.x + r, c.y + r];
    let Some((ix0, iy0, ix1, iy1)) = cell_bounds(grid, bb, 0.0) else {
        return;
    };
    for iy in iy0..=iy1 {
        for ix in ix0..=ix1 {
            let p = grid.center(ix, iy);
            if dist(p, c) < r {
                let idx = base + iy * grid.cols + ix;
                blocked[idx] = 1;
                if let Some(o) = owner.as_deref_mut() {
                    set_owner(o, idx, oid);
                }
            }
        }
    }
}

fn mark_capsule(
    blocked: &mut [u8],
    mut owner: Option<&mut [i16]>,
    base: usize,
    grid: &Grid,
    a: Point2,
    b: Point2,
    r: f64,
    oid: i16,
) {
    let bb = [
        a.x.min(b.x) - r,
        a.y.min(b.y) - r,
        a.x.max(b.x) + r,
        a.y.max(b.y) + r,
    ];
    let Some((ix0, iy0, ix1, iy1)) = cell_bounds(grid, bb, 0.0) else {
        return;
    };
    for iy in iy0..=iy1 {
        for ix in ix0..=ix1 {
            let p = grid.center(ix, iy);
            if point_seg_distance(p, a, b) < r {
                let idx = base + iy * grid.cols + ix;
                blocked[idx] = 1;
                if let Some(o) = owner.as_deref_mut() {
                    set_owner(o, idx, oid);
                }
            }
        }
    }
}

fn mark_pad(
    blocked: &mut [u8],
    mut owner: Option<&mut [i16]>,
    base: usize,
    grid: &Grid,
    geom: &PadGeometry,
    inflate: f64,
    oid: i16,
) {
    let bb = geom.bbox();
    let Some((ix0, iy0, ix1, iy1)) = cell_bounds(grid, bb, inflate) else {
        return;
    };
    for iy in iy0..=iy1 {
        for ix in ix0..=ix1 {
            let p = grid.center(ix, iy);
            if geom.distance_point(p) < inflate {
                let idx = base + iy * grid.cols + ix;
                blocked[idx] = 1;
                if let Some(o) = owner.as_deref_mut() {
                    set_owner(o, idx, oid);
                }
            }
        }
    }
}

fn mark_polygon(
    blocked: &mut [u8],
    mut owner: Option<&mut [i16]>,
    base: usize,
    grid: &Grid,
    poly: &[Point2],
    inflate: f64,
    oid: i16,
) {
    if poly.len() < 3 {
        return;
    }
    let bb = polygon_bbox(poly);
    let Some((ix0, iy0, ix1, iy1)) = cell_bounds(grid, bb, inflate) else {
        return;
    };
    for iy in iy0..=iy1 {
        for ix in ix0..=ix1 {
            let p = grid.center(ix, iy);
            if point_to_polygon_distance(p, poly) < inflate {
                let idx = base + iy * grid.cols + ix;
                blocked[idx] = 1;
                if let Some(o) = owner.as_deref_mut() {
                    set_owner(o, idx, oid);
                }
            }
        }
    }
}

/// Extra inflation that guarantees a segment between two free cell centres
/// keeps `r` clearance to convex obstacles: any point on the segment is at
/// most half its length (grid * sqrt(2) / 2 for a diagonal step) from an
/// endpoint, so `sqrt((r + guard)^2 - g^2/2) = r`.
fn cell_guard(r: f64, g: f64) -> f64 {
    let half_diag_sq = g * g * 0.5;
    if r * r <= half_diag_sq {
        0.0
    } else {
        r - (r * r - half_diag_sq).sqrt()
    }
}

fn collect_circle_cells(
    grid: &Grid,
    c: Point2,
    r: f64,
    base: usize,
    out: &mut Vec<u32>,
) {
    let bb = [c.x - r, c.y - r, c.x + r, c.y + r];
    let Some((ix0, iy0, ix1, iy1)) = cell_bounds(grid, bb, 0.0) else {
        return;
    };
    for iy in iy0..=iy1 {
        for ix in ix0..=ix1 {
            if dist(grid.center(ix, iy), c) < r {
                out.push((base + iy * grid.cols + ix) as u32);
            }
        }
    }
}

fn collect_capsule_cells(
    grid: &Grid,
    a: Point2,
    b: Point2,
    r: f64,
    base: usize,
    out: &mut Vec<u32>,
) {
    let bb = [
        a.x.min(b.x) - r,
        a.y.min(b.y) - r,
        a.x.max(b.x) + r,
        a.y.max(b.y) + r,
    ];
    let Some((ix0, iy0, ix1, iy1)) = cell_bounds(grid, bb, 0.0) else {
        return;
    };
    for iy in iy0..=iy1 {
        for ix in ix0..=ix1 {
            if point_seg_distance(grid.center(ix, iy), a, b) < r {
                out.push((base + iy * grid.cols + ix) as u32);
            }
        }
    }
}

fn build_route_mask(
    ctx: &Ctx,
    route: &NetRoute,
    inflate_g: f64,
    clear_via_r: f64,
    via_drill_hole: f64,
) -> RouteMask {
    let grid = &ctx.grid;
    let n = grid.n;
    let mut blocked_cells: Vec<u32> = Vec::new();
    let mut via_cells: Vec<u32> = Vec::new();
    for track in &route.tracks {
        let slot = ctx.slot_of(track.layer);
        for (a, b) in track.segments() {
            if let Some(slot) = slot {
                collect_capsule_cells(
                    grid,
                    a,
                    b,
                    track.width * 0.5 + inflate_g,
                    slot * n,
                    &mut blocked_cells,
                );
            }
            collect_capsule_cells(
                grid,
                a,
                b,
                track.width * 0.5 + clear_via_r,
                0,
                &mut via_cells,
            );
        }
    }
    for via in &route.vias {
        let c = Point2::new(via.x, via.y);
        for &li in &via.layers {
            if let Some(slot) = ctx.slot_of(li) {
                collect_circle_cells(
                    grid,
                    c,
                    via.diameter * 0.5 + inflate_g,
                    slot * n,
                    &mut blocked_cells,
                );
            }
        }
        collect_circle_cells(grid, c, via.diameter * 0.5 + clear_via_r, 0, &mut via_cells);
        collect_circle_cells(grid, c, via.drill * 0.5 + via_drill_hole, 0, &mut via_cells);
    }
    blocked_cells.sort_unstable();
    blocked_cells.dedup();
    via_cells.sort_unstable();
    via_cells.dedup();
    RouteMask {
        blocked: blocked_cells,
        via: via_cells,
    }
}

fn pack_bits(bytes: &[u8]) -> Vec<u64> {
    let mut bits = vec![0u64; (bytes.len() + 63) / 64];
    for (i, &b) in bytes.iter().enumerate() {
        if b != 0 {
            bits[i / 64] |= 1u64 << (i % 64);
        }
    }
    bits
}

fn expand_bits(bits: &[u64], out: &mut [u8]) {
    for (wi, &word) in bits.iter().enumerate() {
        let mut w = word;
        while w != 0 {
            let bit = w.trailing_zeros() as usize;
            let idx = wi * 64 + bit;
            if idx < out.len() {
                out[idx] = 1;
            }
            w &= w - 1;
        }
    }
}

fn expand_blocked(bits: &[u64], blocked: &mut [u8], owner: &mut [i16]) {
    for (wi, &word) in bits.iter().enumerate() {
        let mut w = word;
        while w != 0 {
            let bit = w.trailing_zeros() as usize;
            let idx = wi * 64 + bit;
            if idx < blocked.len() {
                blocked[idx] = 1;
                owner[idx] = -2;
            }
            w &= w - 1;
        }
    }
}

fn net_is_plane_critical(rules: &RouteRules, net: &str) -> bool {
    rules.rule(net).impedance.is_some()
        || rules
            .diff_pairs
            .iter()
            .any(|p| p.p_net == net || p.n_net == net)
}

/// Reference-plane copper coverage at `p` on `layer` (zone fill islands when
/// present, outline fallback; keepouts void; no zone = solid plane).
fn board_plane_covers_point(board: &Board, layer: usize, p: Point2) -> bool {
    let zone_on = |z: &seda_routing_core::Zone| z.layers.is_empty() || z.layers.contains(&layer);
    if board
        .zones
        .iter()
        .any(|z| z.keepout && zone_on(z) && point_in_polygon(p, &z.polygon))
    {
        return false;
    }
    let zones: Vec<&seda_routing_core::Zone> = board
        .zones
        .iter()
        .filter(|z| !z.keepout && zone_on(z))
        .collect();
    if zones.is_empty() {
        return true;
    }
    zones.iter().any(|z| {
        if z.filled.is_empty() {
            point_in_polygon(p, &z.polygon)
        } else {
            z.filled
                .iter()
                .any(|f| f.layer == layer && f.polygon.len() >= 3 && point_in_polygon(p, &f.polygon))
        }
    })
}

/// Per-slot/cell reference-plane coverage mask for critical nets. Cells are 1
/// when at least one adjacent designated plane layer covers the cell, or when
/// plane avoidance is disabled / no critical nets exist.
fn build_plane_cover_mask(
    board: &Board,
    rules: &RouteRules,
    grid: &Grid,
    signal_layers: &[usize],
    avoid: bool,
) -> Vec<u8> {
    let l_count = signal_layers.len();
    let n = grid.n;
    let mut mask = vec![1u8; l_count * n];
    if !avoid || rules.plane_layers.is_empty() {
        return mask;
    }
    let has_critical = rules.nets.values().any(|r| r.impedance.is_some())
        || !rules.diff_pairs.is_empty();
    if !has_critical {
        return mask;
    }
    let plane_set: std::collections::BTreeSet<usize> =
        rules.plane_layers.iter().copied().collect();
    let mut cu: Vec<usize> = board.copper_layers.iter().map(|c| c.stack_index).collect();
    cu.sort_unstable();
    let mut cover_cache: HashMap<usize, Vec<u8>> = HashMap::new();
    for (slot, layer) in signal_layers.iter().enumerate() {
        let base = slot * n;
        for cell in 0..n {
            mask[base + cell] = 0;
        }
        let lower = cu.iter().copied().filter(|i| *i < *layer).max();
        let upper = cu.iter().copied().filter(|i| *i > *layer).min();
        let candidates: Vec<usize> = [lower, upper]
            .into_iter()
            .flatten()
            .filter(|i| plane_set.contains(i))
            .collect();
        for pl in candidates {
            let cov = cover_cache.entry(pl).or_insert_with(|| {
                let mut v = vec![0u8; n];
                for (cell, val) in v.iter_mut().enumerate() {
                    if board_plane_covers_point(board, pl, grid.center_of_cell(cell)) {
                        *val = 1;
                    }
                }
                v
            });
            for cell in 0..n {
                if cov[cell] == 1 {
                    mask[base + cell] = 1;
                }
            }
        }
    }
    mask
}

/// Accurate layer-major copper clearance mask and shared 2D edge/hole/keepout
/// mask for a via variant with the given diameter/drill. The caller checks the
/// layer mask only on the via's spanned signal layers.
fn build_via_variant_masks(
    ctx: &Ctx,
    ni: usize,
    via_dia: f64,
    via_drill: f64,
) -> (Vec<u8>, Vec<u8>) {
    let board = ctx.board;
    let grid = &ctx.grid;
    let l_count = ctx.l_count();
    let n = grid.n;
    let rule = &ctx.jobs[ni].rule;
    let net_name = &ctx.jobs[ni].name;
    let clear = rule.clearance_mm;
    let edge_clear = board.rules.copper_edge_clearance;
    let hole_clear = board.rules.hole_clearance;
    let m_r = via_dia * 0.5;
    let mut ml = vec![0u8; l_count * n];
    let mut m2 = vec![0u8; n];
    for cell in 0..n {
        if ctx.inside[cell] == 0 || (ctx.edge_dist[cell] as f64) < edge_clear + m_r {
            m2[cell] = 1;
        }
    }
    for zone in &board.zones {
        if zone.keepout && zone.polygon.len() >= 3 {
            mark_polygon(&mut m2, None, 0, grid, &zone.polygon, clear + m_r, 0);
        }
    }
    for pad in &board.pads {
        if pad.net != *net_name {
            let pad_clear = if pad.net.is_empty() {
                clear
            } else {
                ctx.rules.clearance_between(net_name, &pad.net)
            };
            for &li in &pad.layers {
                if let Some(slot) = ctx.slot_of(li) {
                    mark_pad(&mut ml, None, slot * n, grid, &pad.geometry, pad_clear + m_r, 0);
                }
            }
        }
        // No via-in-pad by default: an open via drill hole inside an SMD pad
        // wicks solder during reflow. Mark the hole-overlap zone per pad layer.
        if !ctx.opts.allow_via_in_pad
            && pad.net == *net_name
            && pad.smd
            && pad.drill_mm <= 0.0
        {
            for &li in &pad.layers {
                if let Some(slot) = ctx.slot_of(li) {
                    mark_pad(
                        &mut ml,
                        None,
                        slot * n,
                        grid,
                        &pad.geometry,
                        via_drill * 0.5 + 1e-6,
                        0,
                    );
                }
            }
        }
        if pad.drill_mm > 0.0 {
            mark_circle(
                &mut m2,
                None,
                0,
                grid,
                Point2::new(pad.x, pad.y),
                via_drill * 0.5 + pad.drill_mm * 0.5 + hole_clear,
                0,
            );
        }
    }
    for track in &board.tracks {
        if track.net == *net_name || ctx.replaced_nets.contains(&track.net) {
            continue;
        }
        let track_clear = if track.net.is_empty() {
            clear
        } else {
            ctx.rules.clearance_between(net_name, &track.net)
        };
        let slot = ctx.slot_of(track.layer);
        for (a, b) in track.segments() {
            if let Some(slot) = slot {
                mark_capsule(
                    &mut ml,
                    None,
                    slot * n,
                    grid,
                    a,
                    b,
                    track.width * 0.5 + track_clear + m_r,
                    0,
                );
            }
        }
    }
    for via in &board.vias {
        if via.net == *net_name || ctx.replaced_nets.contains(&via.net) {
            continue;
        }
        let via_clear = if via.net.is_empty() {
            clear
        } else {
            ctx.rules.clearance_between(net_name, &via.net)
        };
        let c = Point2::new(via.x, via.y);
        for &li in &via.layers {
            if let Some(slot) = ctx.slot_of(li) {
                mark_circle(
                    &mut ml,
                    None,
                    slot * n,
                    grid,
                    c,
                    via.diameter * 0.5 + via_clear + m_r,
                    0,
                );
            }
        }
        mark_circle(
            &mut m2,
            None,
            0,
            grid,
            c,
            via.drill * 0.5 + via_drill * 0.5 + hole_clear,
            0,
        );
    }
    (ml, m2)
}

fn build_static_obstacles(ctx: &Ctx, ni: usize) -> StaticObstacles {
    let board = ctx.board;
    let grid = &ctx.grid;
    let l_count = ctx.l_count();
    let n = grid.n;
    let rule = &ctx.jobs[ni].rule;
    let net_name = &ctx.jobs[ni].name;
    let halfw = rule.width_mm * 0.5;
    let clear = rule.clearance_mm;
    let inflate = clear + halfw;
    let via_r = rule.via_diameter_mm * 0.5;
    let via_drill = rule.via_drill_mm;
    let hole_clear = board.rules.hole_clearance;
    let edge_clear = board.rules.copper_edge_clearance;

    let mut blocked = vec![0u8; l_count * n];
    let mut owner = vec![-1i16; l_count * n];
    let mut via_blocked = vec![0u8; n];

    // Board edges.
    let edge_allow = edge_clear + halfw;
    let edge_allow_g = edge_allow + cell_guard(edge_allow, grid.g);
    let guard = cell_guard(inflate, grid.g);
    let inflate_g = inflate + guard;
    let via_edge_allow = edge_clear + via_r;
    for slot in 0..l_count {
        let base = slot * n;
        for cell in 0..n {
            if ctx.inside[cell] == 0 || (ctx.edge_dist[cell] as f64) < edge_allow_g {
                blocked[base + cell] = 1;
                owner[base + cell] = -2;
            }
        }
    }
    for cell in 0..n {
        if ctx.inside[cell] == 0 || (ctx.edge_dist[cell] as f64) < via_edge_allow {
            via_blocked[cell] = 1;
        }
    }
    // Critical nets (impedance / differential pair) avoid reference-plane
    // voids: block cells without adjacent plane-zone copper coverage.
    if ctx.avoid_plane_voids && net_is_plane_critical(ctx.rules, net_name) {
        for slot in 0..l_count {
            let base = slot * n;
            for cell in 0..n {
                if ctx.inside[cell] != 0 && ctx.plane_cover[base + cell] == 0 {
                    blocked[base + cell] = 1;
                    owner[base + cell] = -2;
                }
            }
        }
    }

    // Own through-hole pads allow free layer changes (existing plated hole)
    // when the opt-in PTH transition mode is enabled.
    let mut free_via = Vec::new();
    if ctx.pth_transitions {
        free_via = vec![0u8; n];
        for pad in &board.pads {
            if pad.net != *net_name || pad.drill_mm <= 0.0 {
                continue;
            }
            let touches_all_signal = ctx
                .signal_layers
                .iter()
                .all(|l| pad.layers.contains(l));
            if !touches_all_signal {
                continue;
            }
            let bb = pad.geometry.bbox();
            if let Some((ix0, iy0, ix1, iy1)) = cell_bounds(grid, bb, 0.0) {
                for iy in iy0..=iy1 {
                    for ix in ix0..=ix1 {
                        let p = grid.center(ix, iy);
                        if pad.geometry.contains(p) {
                            free_via[iy * grid.cols + ix] = 1;
                        }
                    }
                }
            }
        }
    }

    // Pads (foreign copper blocks movement; drilled holes block vias for every
    // net, including the routed net's own through-hole pads).
    for pad in &board.pads {
        if pad.net != *net_name {
            // Neighbouring net's netclass clearance must also be respected.
            let pad_clear = if pad.net.is_empty() {
                clear
            } else {
                ctx.rules.clearance_between(net_name, &pad.net)
            };
            let pad_inflate = pad_clear + halfw;
            let pad_inflate_g = pad_inflate + cell_guard(pad_inflate, grid.g);
            // Zone-net pad clearance inflation is intentionally NOT added here:
            // extra margin around zone-net pads blocked fine-pitch (0.5 mm)
            // neighbours; thermal spoke quality is checked after zone refill.
            for &li in &pad.layers {
                if let Some(slot) = ctx.slot_of(li) {
                    mark_pad(
                        &mut blocked,
                        Some(&mut owner),
                        slot * n,
                        grid,
                        &pad.geometry,
                        pad_inflate_g,
                        -2,
                    );
                }
            }
            // A through via must clear copper on every layer (copper pads only;
            // NPTH pads have an empty layer list and are handled by holes).
            if !pad.layers.is_empty() {
                mark_pad(&mut via_blocked, None, 0, grid, &pad.geometry, pad_clear + via_r, 0);
            }
            // Track copper must also keep hole clearance to drilled holes
            // (especially NPTH holes with no copper pad).
            if pad.drill_mm > 0.0 {
                let hr = hole_clear + pad.drill_mm * 0.5 + halfw + guard;
                for slot in 0..l_count {
                    mark_circle(
                        &mut blocked,
                        Some(&mut owner),
                        slot * n,
                        grid,
                        Point2::new(pad.x, pad.y),
                        hr,
                        -2,
                    );
                }
            }
        }
        // No through via-in-pad by default (same hole-overlap rule as tracks).
        if !ctx.opts.allow_via_in_pad
            && pad.net == *net_name
            && pad.smd
            && pad.drill_mm <= 0.0
        {
            mark_pad(
                &mut via_blocked,
                None,
                0,
                grid,
                &pad.geometry,
                via_drill * 0.5 + 1e-6,
                0,
            );
        }
        if pad.drill_mm > 0.0 {
            mark_circle(
                &mut via_blocked,
                None,
                0,
                grid,
                Point2::new(pad.x, pad.y),
                via_drill * 0.5 + pad.drill_mm * 0.5 + hole_clear,
                0,
            );
        }
    }

    // Keepout zones.
    for zone in &board.zones {
        if !zone.keepout || zone.polygon.len() < 3 {
            continue;
        }
        let all = zone.layers.is_empty();
        for slot in 0..l_count {
            if all || zone.layers.contains(&ctx.signal_layers[slot]) {
                mark_polygon(&mut blocked, Some(&mut owner), slot * n, grid, &zone.polygon, inflate_g, -2);
            }
        }
        mark_polygon(&mut via_blocked, None, 0, grid, &zone.polygon, clear + via_r, 0);
    }

    // Existing board tracks. Copper of nets being re-routed by this plan is
    // replaced on apply, so it must not block the new routes of sibling nets.
    for track in &board.tracks {
        if track.net == *net_name || ctx.replaced_nets.contains(&track.net) {
            continue;
        }
        let track_clear = if track.net.is_empty() {
            clear
        } else {
            ctx.rules.clearance_between(net_name, &track.net)
        };
        let track_inflate = track_clear + halfw;
        let track_inflate_g = track_inflate + cell_guard(track_inflate, grid.g);
        let slot = ctx.slot_of(track.layer);
        for (a, b) in track.segments() {
            if let Some(slot) = slot {
                mark_capsule(
                    &mut blocked,
                    Some(&mut owner),
                    slot * n,
                    grid,
                    a,
                    b,
                    track.width * 0.5 + track_inflate_g,
                    -2,
                );
            }
            mark_capsule(
                &mut via_blocked,
                None,
                0,
                grid,
                a,
                b,
                track.width * 0.5 + track_clear + via_r,
                0,
            );
        }
    }

    // Existing board vias (same replacement rule as tracks above).
    for via in &board.vias {
        if via.net == *net_name || ctx.replaced_nets.contains(&via.net) {
            continue;
        }
        let via_clear = if via.net.is_empty() {
            clear
        } else {
            ctx.rules.clearance_between(net_name, &via.net)
        };
        let via_inflate = via_clear + halfw;
        let via_inflate_g = via_inflate + cell_guard(via_inflate, grid.g);
        let c = Point2::new(via.x, via.y);
        for &li in &via.layers {
            if let Some(slot) = ctx.slot_of(li) {
                mark_circle(
                    &mut blocked,
                    Some(&mut owner),
                    slot * n,
                    grid,
                    c,
                    via.diameter * 0.5 + via_inflate_g,
                    -2,
                );
            }
        }
        mark_circle(&mut via_blocked, None, 0, grid, c, via.diameter * 0.5 + via_clear + via_r, 0);
        mark_circle(
            &mut via_blocked,
            None,
            0,
            grid,
            c,
            via.drill * 0.5 + via_drill * 0.5 + hole_clear,
            0,
        );
    }

    // Accurate layer/radius-aware microvia obstacles: a microvia only spans
    // two adjacent layers and uses microvia diameter/drill, so foreign copper
    // on other layers (or a larger through-via radius) must not block it.
    let mut micro_layers = Vec::new();
    let mut micro_2d = Vec::new();
    if let Some((micro_dia, micro_drill)) = micro_via_size(board, rule, ctx.opts) {
        let (ml, m2) = build_via_variant_masks(ctx, ni, micro_dia, micro_drill);
        micro_layers = pack_bits(&ml);
        micro_2d = pack_bits(&m2);
    }
    // Accurate blind/buried pair obstacles: same rule via size but A* checks
    // the layer mask only across the pair's spanned signal layers.
    let mut pair_layers = Vec::new();
    let mut pair_2d = Vec::new();
    if !ctx.opts.via_pairs.is_empty() {
        let (pl, p2) =
            build_via_variant_masks(ctx, ni, rule.via_diameter_mm, rule.via_drill_mm);
        pair_layers = pack_bits(&pl);
        pair_2d = pack_bits(&p2);
    }

    StaticObstacles {
        blocked: pack_bits(&blocked),
        via_blocked: pack_bits(&via_blocked),
        free_via: pack_bits(&free_via),
        micro_via_layers: micro_layers,
        micro_via_2d: micro_2d,
        pair_via_layers: pair_layers,
        pair_via_2d: pair_2d,
    }
}

fn build_obstacles(ctx: &Ctx, ni: usize, done: &[Option<NetRoute>]) -> Obstacles {
    let board = ctx.board;
    let grid = &ctx.grid;
    let l_count = ctx.l_count();
    let n = grid.n;
    let rule = &ctx.jobs[ni].rule;
    let net_name = &ctx.jobs[ni].name;
    let halfw = rule.width_mm * 0.5;
    let clear = rule.clearance_mm;
    let inflate = clear + halfw;
    let via_r = rule.via_diameter_mm * 0.5;
    let via_drill = rule.via_drill_mm;
    let hole_clear = board.rules.hole_clearance;
    let guard = cell_guard(inflate, grid.g);

    let missing = { ctx.static_obstacles.borrow()[ni].is_none() };
    if missing {
        let st = build_static_obstacles(ctx, ni);
        ctx.static_obstacles.borrow_mut()[ni] = Some(st);
    }
    let mut blocked = vec![0u8; l_count * n];
    let mut owner = vec![-1i16; l_count * n];
    let mut via_blocked = vec![0u8; n];
    let mut micro_layer_blocked: Vec<u8> = Vec::new();
    let mut micro_via_blocked: Vec<u8> = Vec::new();
    let mut pair_layer_blocked: Vec<u8> = Vec::new();
    let mut pair_via_blocked: Vec<u8> = Vec::new();
    let mut free_via = if ctx.pth_transitions {
        vec![0u8; n]
    } else {
        Vec::new()
    };
    {
        let cache = ctx.static_obstacles.borrow();
        let st = cache[ni].as_ref().expect("static obstacles cached");
        expand_blocked(&st.blocked, &mut blocked, &mut owner);
        expand_bits(&st.via_blocked, &mut via_blocked);
        if ctx.pth_transitions {
            expand_bits(&st.free_via, &mut free_via);
        }
        if !st.micro_via_layers.is_empty() {
            let mut ml = vec![0u8; l_count * n];
            expand_bits(&st.micro_via_layers, &mut ml);
            let mut m2 = vec![0u8; n];
            expand_bits(&st.micro_via_2d, &mut m2);
            micro_layer_blocked = ml;
            micro_via_blocked = m2;
        }
        if !st.pair_via_layers.is_empty() {
            let mut pl = vec![0u8; l_count * n];
            expand_bits(&st.pair_via_layers, &mut pl);
            let mut p2 = vec![0u8; n];
            expand_bits(&st.pair_via_2d, &mut p2);
            pair_layer_blocked = pl;
            pair_via_blocked = p2;
        }
    }
    // Router-owned copper of other nets (soft-eligible: owner >= 0).
    // For a differential-pair follower, its partner's copper is hard-blocked at
    // the resolved pair gap instead of the netclass clearance.
    let partner_info = ctx.partner.get(ni).copied().flatten();
    let via_drill_hole = via_drill * 0.5 + hole_clear;
    for (j, route) in done.iter().enumerate() {
        if j == ni {
            continue;
        }
        let Some(route) = route else { continue };
        let partner_gap = partner_info.and_then(|(p, gap)| if p == j { Some(gap) } else { None });
        let oid = j as i16;
        // Neighbouring routed net's netclass clearance must also be honoured.
        let foreign_clear = ctx.rules.clearance_between(net_name, &ctx.jobs[j].name);
        let foreign_clear_via_r = foreign_clear + via_r;
        if partner_gap.is_none() {
            let foreign_inflate = foreign_clear + halfw;
            let foreign_inflate_g =
                foreign_inflate + cell_guard(foreign_inflate, grid.g);
            // Common case: apply the cached inflated cell lists of this route
            // version instead of re-rasterizing every capsule/circle per net.
            let mask = ctx.route_mask(
                route,
                foreign_inflate_g,
                foreign_clear_via_r,
                via_drill_hole,
            );
            for &idx in &mask.blocked {
                let idx = idx as usize;
                blocked[idx] = 1;
                set_owner(&mut owner, idx, oid);
            }
            for &idx in &mask.via {
                via_blocked[idx as usize] = 1;
            }
            continue;
        }
        let gap = partner_gap.unwrap().max(foreign_clear);
        let gap_inflate = gap + halfw;
        let gap_inflate_g = gap_inflate + cell_guard(gap_inflate, grid.g);
        for track in &route.tracks {
            let slot = ctx.slot_of(track.layer);
            for (a, b) in track.segments() {
                if let Some(slot) = slot {
                    mark_capsule(
                        &mut blocked,
                        Some(&mut owner),
                        slot * n,
                        grid,
                        a,
                        b,
                        track.width * 0.5 + gap_inflate_g,
                        -3,
                    );
                }
                mark_capsule(
                    &mut via_blocked,
                    None,
                    0,
                    grid,
                    a,
                    b,
                    track.width * 0.5 + foreign_clear_via_r,
                    0,
                );
            }
        }
        for via in &route.vias {
            let c = Point2::new(via.x, via.y);
            for &li in &via.layers {
                if let Some(slot) = ctx.slot_of(li) {
                    mark_circle(
                        &mut blocked,
                        Some(&mut owner),
                        slot * n,
                        grid,
                        c,
                        via.diameter * 0.5 + gap_inflate_g,
                        -3,
                    );
                }
            }
            mark_circle(&mut via_blocked, None, 0, grid, c, via.diameter * 0.5 + foreign_clear_via_r, 0);
            mark_circle(
                &mut via_blocked,
                None,
                0,
                grid,
                c,
                via.drill * 0.5 + via_drill_hole,
                0,
            );
        }
    }

    // Dynamic microvia obstacles: per-layer copper clearance uses the smaller
    // microvia radius (reusing the route-mask cache with its own key) and only
    // on layers spanned by an adjacent-layer microvia; via-drill hole spacing
    // is tracked in the 2D micro mask.
    if !micro_layer_blocked.is_empty() {
        if let Some((micro_dia, micro_drill)) = micro_via_size(board, rule, ctx.opts) {
            let micro_r = micro_dia * 0.5;
            let micro_via_drill_hole = micro_drill * 0.5 + hole_clear;
            for (j, route) in done.iter().enumerate() {
                if j == ni {
                    continue;
                }
                let Some(route) = route else { continue };
                let foreign_clear = ctx.rules.clearance_between(net_name, &ctx.jobs[j].name);
                let mask = ctx.route_mask(
                    route,
                    foreign_clear + micro_r,
                    foreign_clear + micro_r,
                    micro_via_drill_hole,
                );
                for &idx in &mask.blocked {
                    if (idx as usize) < micro_layer_blocked.len() {
                        micro_layer_blocked[idx as usize] = 1;
                    }
                }
                for via in &route.vias {
                    mark_circle(
                        &mut micro_via_blocked,
                        None,
                        0,
                        grid,
                        Point2::new(via.x, via.y),
                        via.drill * 0.5 + micro_via_drill_hole,
                        0,
                    );
                }
            }
        }
    }

    // Dynamic blind/buried pair obstacles: rule via radius/drill on copper of
    // router-owned routes, but A* later checks only the pair's spanned layers.
    if !pair_layer_blocked.is_empty() {
        let pair_r = via_r;
        let pair_via_drill_hole = via_drill * 0.5 + hole_clear;
        for (j, route) in done.iter().enumerate() {
            if j == ni {
                continue;
            }
            let Some(route) = route else { continue };
            let foreign_clear = ctx.rules.clearance_between(net_name, &ctx.jobs[j].name);
            let mask = ctx.route_mask(
                route,
                foreign_clear + pair_r,
                foreign_clear + pair_r,
                pair_via_drill_hole,
            );
            for &idx in &mask.blocked {
                if (idx as usize) < pair_layer_blocked.len() {
                    pair_layer_blocked[idx as usize] = 1;
                }
            }
            for via in &route.vias {
                mark_circle(
                    &mut pair_via_blocked,
                    None,
                    0,
                    grid,
                    Point2::new(via.x, via.y),
                    via.drill * 0.5 + pair_via_drill_hole,
                    0,
                );
            }
        }
    }

    // Preferred cells for a differential-pair follower: free cells parallel to
    // the partner at the grid-snapped target centre spacing, plus preferred via
    // cells beside the partner's vias so layer changes stay coupled/symmetric.
    let mut preferred = Vec::new();
    let mut has_preferred = false;
    let mut preferred_via = Vec::new();
    let mut has_preferred_via = false;
    let mut partner_dist = Vec::new();
    let mut partner_layer_used = Vec::new();
    let mut partner_ideal_cells = 0u16;
    let mut has_partner_dist = false;
    if let Some((pj, gap)) = partner_info {
        if let Some(Some(p_route)) = done.get(pj) {
            preferred = vec![0u8; l_count * n];
            let tol = (grid.g * 0.55).max(0.02);
            for track in &p_route.tracks {
                let Some(slot) = ctx.slot_of(track.layer) else {
                    continue;
                };
                let base = slot * n;
                let target = gap + halfw + track.width * 0.5;
                let snapped = ((target + guard) / grid.g - 1e-9).ceil().max(1.0) * grid.g;
                for (a, b) in track.segments() {
                    let bb = [
                        a.x.min(b.x) - snapped - tol,
                        a.y.min(b.y) - snapped - tol,
                        a.x.max(b.x) + snapped + tol,
                        a.y.max(b.y) + snapped + tol,
                    ];
                    let Some((ix0, iy0, ix1, iy1)) = cell_bounds(grid, bb, 0.0) else {
                        continue;
                    };
                    for iy in iy0..=iy1 {
                        for ix in ix0..=ix1 {
                            let p = grid.center(ix, iy);
                            let d = point_seg_distance(p, a, b);
                            if (d - snapped).abs() <= tol {
                                let idx = base + iy * grid.cols + ix;
                                if blocked[idx] == 0 {
                                    preferred[idx] = 1;
                                    has_preferred = true;
                                }
                            }
                        }
                    }
                }
            }
            // Distance field from the partner's routed centerline (multi-source
            // BFS band) so follower A* can penalise moves far from the pair.
            if !p_route.used_nodes.is_empty() {
                let mut dist = vec![u16::MAX; l_count * n];
                let mut layer_used = vec![0u8; l_count];
                let mut queue: VecDeque<u32> = VecDeque::new();
                for &node in &p_route.used_nodes {
                    let idx = node as usize;
                    if idx < dist.len() && dist[idx] != 0 {
                        dist[idx] = 0;
                        layer_used[idx / n] = 1;
                        queue.push_back(node);
                    }
                }
                if !queue.is_empty() {
                    let cols_i = grid.cols as i32;
                    let rows_i = grid.rows as i32;
                    while let Some(node) = queue.pop_front() {
                        let idx = node as usize;
                        let d = dist[idx];
                        if d >= MAX_PARTNER_DIST_CELLS {
                            continue;
                        }
                        let layer = idx / n;
                        let cell = idx % n;
                        let ix = (cell % grid.cols) as i32;
                        let iy = (cell / grid.cols) as i32;
                        for dy in -1i32..=1 {
                            for dx in -1i32..=1 {
                                if dx == 0 && dy == 0 {
                                    continue;
                                }
                                let nx = ix + dx;
                                let ny = iy + dy;
                                if nx < 0 || ny < 0 || nx >= cols_i || ny >= rows_i {
                                    continue;
                                }
                                let ncell =
                                    ny as usize * grid.cols + nx as usize;
                                let nid = layer * n + ncell;
                                if dist[nid] > d + 1 {
                                    dist[nid] = d + 1;
                                    queue.push_back(nid as u32);
                                }
                            }
                        }
                    }
                    partner_ideal_cells = (((gap + rule.width_mm + guard) / grid.g
                        - 1e-9)
                        .ceil()
                        .max(1.0)) as u16;
                    partner_dist = dist;
                    partner_layer_used = layer_used;
                    has_partner_dist = true;
                }
            }
            if !p_route.vias.is_empty() {
                preferred_via = vec![0u8; n];
                for p_via in &p_route.vias {
                    let c = Point2::new(p_via.x, p_via.y);
                    let target = gap
                        + rule.via_diameter_mm * 0.5
                        + p_via.diameter * 0.5;
                    let snapped = ((target + guard) / grid.g - 1e-9).ceil().max(1.0) * grid.g;
                    let bb = [
                        c.x - snapped - tol,
                        c.y - snapped - tol,
                        c.x + snapped + tol,
                        c.y + snapped + tol,
                    ];
                    let Some((ix0, iy0, ix1, iy1)) = cell_bounds(grid, bb, 0.0) else {
                        continue;
                    };
                    for iy in iy0..=iy1 {
                        for ix in ix0..=ix1 {
                            let p = grid.center(ix, iy);
                            if (dist(p, c) - snapped).abs() <= tol {
                                let cell = iy * grid.cols + ix;
                                preferred_via[cell] = 1;
                                has_preferred_via = true;
                            }
                        }
                    }
                }
            }
        }
    }

    // Crosstalk victim nets: mark cells inside the spacing band of aggressor
    // tracks (board tracks + other router routes) so A* pays a cost to run
    // parallel within that band and prefers separation/crossing.
    let mut crosstalk_mask = Vec::new();
    let mut has_crosstalk_mask = false;
    if ctx.crosstalk.iter().any(|s| s.net == *net_name) {
        let mask = &mut crosstalk_mask;
        *mask = vec![0u8; l_count * n];
        let mut marked = false;
        for spec in ctx.crosstalk.iter().filter(|s| s.net == *net_name) {
            let spacing_limit = spec.spacing_mm.unwrap_or(rule.width_mm * 2.0);
            let is_aggressor = |name: &str| -> bool {
                name != net_name
                    && (spec.aggressor_nets.is_empty()
                        || spec.aggressor_nets.iter().any(|a| a == name))
            };
            for track in board.tracks.iter().filter(|t| is_aggressor(&t.net)) {
                let Some(slot) = ctx.slot_of(track.layer) else {
                    continue;
                };
                let radius =
                    spacing_limit + halfw + track.width * 0.5 + guard;
                for (a, b) in track.segments() {
                    mark_capsule(mask, None, slot * n, grid, a, b, radius, 0);
                    marked = true;
                }
            }
            for (j, route) in done.iter().enumerate() {
                if j == ni {
                    continue;
                }
                if !is_aggressor(&ctx.jobs[j].name) {
                    continue;
                }
                let Some(route) = route else { continue };
                for track in &route.tracks {
                    let Some(slot) = ctx.slot_of(track.layer) else {
                        continue;
                    };
                    let radius =
                        spacing_limit + halfw + track.width * 0.5 + guard;
                    for (a, b) in track.segments() {
                        mark_capsule(mask, None, slot * n, grid, a, b, radius, 0);
                        marked = true;
                    }
                }
            }
        }
        has_crosstalk_mask = marked;
        if !has_crosstalk_mask {
            crosstalk_mask.clear();
        }
    }

    Obstacles {
        blocked,
        owner,
        via_blocked,
        micro_via_layer_blocked: micro_layer_blocked,
        micro_via_blocked,
        pair_via_layer_blocked: pair_layer_blocked,
        pair_via_blocked,
        preferred,
        has_preferred,
        preferred_via,
        has_preferred_via,
        partner_dist,
        partner_layer_used,
        partner_ideal_cells,
        has_partner_dist,
        crosstalk_mask,
        has_crosstalk_mask,
        free_via,
        has_free_via: ctx.pth_transitions,
    }
}

// ---------------------------------------------------------------------------
// A* search
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
struct HeapItem {
    f: f32,
    g: f32,
    node: u32,
}

impl PartialEq for HeapItem {
    fn eq(&self, other: &Self) -> bool {
        self.f == other.f && self.node == other.node
    }
}
impl Eq for HeapItem {}
impl Ord for HeapItem {
    fn cmp(&self, other: &Self) -> Ordering {
        // Reverse order: BinaryHeap is a max-heap. All costs are finite
        // positive values, so plain comparisons match total_cmp order.
        if other.f < self.f {
            return Ordering::Less;
        }
        if other.f > self.f {
            return Ordering::Greater;
        }
        if other.g < self.g {
            return Ordering::Less;
        }
        if other.g > self.g {
            return Ordering::Greater;
        }
        other.node.cmp(&self.node)
    }
}
impl PartialOrd for HeapItem {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

struct AStarWorkspace {
    g: Vec<f32>,
    parent: Vec<i32>,
    heap: BinaryHeap<HeapItem>,
}

impl AStarWorkspace {
    fn new(nodes: usize) -> Self {
        Self {
            g: vec![f32::INFINITY; nodes],
            parent: vec![-1; nodes],
            heap: BinaryHeap::new(),
        }
    }
}

#[derive(Clone)]
struct ViaSpec {
    kind: ViaKind,
    layers: Vec<usize>,
    diameter: f64,
    drill: f64,
}

/// Which obstacle mask applies to a via transition in A*.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ViaCheck {
    Through,
    Micro,
    /// Blind/buried via: check the pair layer mask for these signal slots
    /// (inclusive) plus the 2D edge/hole/keepout mask.
    Span { lo: usize, hi: usize },
}

fn micro_via_size(board: &Board, rule: &RouteRule, opts: &RouteOptions) -> Option<(f64, f64)> {
    if !opts.microvias {
        return None;
    }
    let ann = board.rules.min_annular_ring.max(0.0);
    let default_drill = (rule.via_drill_mm * 0.5).max(0.05);
    let drill = opts.microvia_drill_mm.unwrap_or(default_drill);
    let default_dia = drill + 2.0 * ann.max(0.05);
    let diameter = opts.microvia_diameter_mm.unwrap_or(default_dia);
    if !(drill.is_finite()
        && drill > 0.0
        && diameter.is_finite()
        && diameter > drill + 2.0 * ann - 1e-9)
    {
        return None;
    }
    Some((diameter, drill))
}

/// Best (lowest cost factor, via spec) transition between two board copper
/// layers: through via (factor 1.0), adjacent-layer microvia (configured cost
/// factor, when enabled) or an explicit blind/buried pair (factor 0.9).
fn via_transition_spec(
    board: &Board,
    rule: &RouteRule,
    opts: &RouteOptions,
    from_board_layer: usize,
    to_board_layer: usize,
) -> (f32, ViaSpec) {
    let lo = from_board_layer.min(to_board_layer);
    let hi = from_board_layer.max(to_board_layer);
    let mut all_layers: Vec<usize> = board
        .copper_layers
        .iter()
        .map(|l| l.stack_index)
        .collect();
    all_layers.sort_unstable();
    let last = all_layers.last().copied().unwrap_or(hi);
    let mut best_cost = 1.0f32;
    let mut best = ViaSpec {
        kind: ViaKind::Through,
        layers: all_layers,
        diameter: rule.via_diameter_mm,
        drill: rule.via_drill_mm,
    };
    if opts.microvias && hi == lo + 1 {
        if let Some((diameter, drill)) = micro_via_size(board, rule, opts) {
            let factor = opts.microvia_cost_factor.clamp(0.05, 1.0) as f32;
            if factor < best_cost {
                best_cost = factor;
                best = ViaSpec {
                    kind: ViaKind::Micro,
                    layers: vec![lo, hi],
                    diameter,
                    drill,
                };
            }
        }
    }
    if opts
        .via_pairs
        .iter()
        .any(|&(a, b)| (a.min(b), a.max(b)) == (lo, hi))
    {
        let factor = 0.9f32;
        if factor < best_cost {
            best_cost = factor;
            let kind = if lo > 0 && hi < last {
                ViaKind::Buried
            } else {
                ViaKind::Blind
            };
            best = ViaSpec {
                kind,
                layers: (lo..=hi).collect(),
                diameter: rule.via_diameter_mm,
                drill: rule.via_drill_mm,
            };
        }
    }
    (best_cost, best)
}

struct AStarParams<'a> {
    /// Ownership encodes passability: `-1` free, `-2` hard board blocker,
    /// `-3` hard differential-pair blocker, `>= 0` soft router copper of that
    /// net index (same invariant as `blocked[idx] == 0` iff `owner[idx] == -1`).
    owner: &'a [i16],
    history: &'a [f32],
    /// Non-zero cells block a via at that cell.
    via_blocked: &'a [u8],
    /// Cells excluded for new rule-drill vias of the net being routed (its own
    /// vias already placed in this route, keeping hole-to-hole spacing).
    via_exclude: &'a [u8],
    /// Tighter exclusion mask for adjacent-layer microvia candidates (microvia
    /// drill); `None` falls back to `via_exclude`.
    micro_via_exclude: Option<&'a [u8]>,
    /// Cells inside the routed net's own through-hole pads (free layer change);
    /// empty unless `has_free_via` is true.
    free_via: &'a [u8],
    has_free_via: bool,
    /// Preferred cells (differential-pair follower running beside its partner).
    preferred: Option<&'a [u8]>,
    /// Optional per-signal-slot layer mask (1 = allowed); `None` = all slots.
    allowed_layers: Option<&'a [u8]>,
    /// Preferred via cells beside the diff-pair partner's vias (cell-major).
    preferred_via: Option<&'a [u8]>,
    /// Partner centerline distance field (layer-major, capped) and layer mask.
    partner_dist: Option<&'a [u16]>,
    partner_layer_used: Option<&'a [u8]>,
    partner_ideal_cells: u16,
    coupling_penalty: f32,
    /// Crosstalk spacing-band mask for victim nets (soft per-cell penalty).
    crosstalk_mask: Option<&'a [u8]>,
    crosstalk_penalty: f32,
    prefer_factor: f32,
    prefer_via_factor: f32,
    direction_penalty: f32,
    soft_penalty: f32,
    history_weight: f32,
    /// Allowed layer transitions per source slot: `(target_slot, cost, mask)`.
    via_targets: &'a [Vec<(usize, f32, ViaCheck)>],
    /// Optional layer-aware microvia masks (empty unless microvias enabled).
    micro_via_blocked: Option<&'a [u8]>,
    micro_via_layer_blocked: Option<&'a [u8]>,
    /// Optional layer-aware blind/buried via masks (empty unless via_pairs set).
    pair_via_blocked: Option<&'a [u8]>,
    pair_via_layer_blocked: Option<&'a [u8]>,
    goal_mask: &'a [u8],
    goal_center: Point2,
    max_expansions: usize,
}

#[allow(clippy::too_many_arguments)]
fn astar<const SOFT: bool, const HAS_HISTORY: bool>(
    grid: &Grid,
    l_count: usize,
    params: &AStarParams<'_>,
    sources: &[u32],
    ws: &mut AStarWorkspace,
) -> Option<Vec<u32>> {
    let n = grid.n;
    let node_count = l_count * n;
    let cols = grid.cols as i32;
    let rows = grid.rows as i32;
    debug_assert_eq!(params.owner.len(), node_count);
    debug_assert_eq!(params.history.len(), node_count);
    debug_assert_eq!(params.goal_mask.len(), node_count);
    debug_assert_eq!(ws.g.len(), node_count);
    debug_assert_eq!(ws.parent.len(), node_count);
    debug_assert_eq!(params.via_blocked.len(), n);
    debug_assert_eq!(params.via_exclude.len(), n);
    if params.has_free_via {
        debug_assert_eq!(params.free_via.len(), n);
    }
    if let Some(pref) = params.preferred {
        debug_assert_eq!(pref.len(), node_count);
    }
    if let Some(allow) = params.allowed_layers {
        debug_assert_eq!(allow.len(), l_count);
    }
    if let Some(pv) = params.preferred_via {
        debug_assert_eq!(pv.len(), n);
    }
    if let Some(pd) = params.partner_dist {
        debug_assert_eq!(pd.len(), node_count);
    }
    if let Some(pl) = params.partner_layer_used {
        debug_assert_eq!(pl.len(), l_count);
    }
    if let Some(cm) = params.crosstalk_mask {
        debug_assert_eq!(cm.len(), node_count);
    }

    ws.g.fill(f32::INFINITY);

    // Raw slice pointers keep the hot expansion loop free of bounds checks;
    // every index is validated below (node < node_count, nx/ny in grid bounds,
    // layer < l_count) and all masks are sized exactly as asserted above.
    let owner_ptr = params.owner.as_ptr();
    let history_ptr = params.history.as_ptr();
    let preferred_ptr = params.preferred.map(|p| p.as_ptr());
    let preferred_via_ptr = params.preferred_via.map(|p| p.as_ptr());
    let partner_dist_ptr = params.partner_dist.map(|p| p.as_ptr());
    let partner_layer_ptr = params.partner_layer_used.map(|p| p.as_ptr());
    let crosstalk_ptr = params.crosstalk_mask.map(|p| p.as_ptr());
    let goal_ptr = params.goal_mask.as_ptr();
    let via_blocked_ptr = params.via_blocked.as_ptr();
    let via_exclude_ptr = params.via_exclude.as_ptr();
    let free_via_ptr = params.free_via.as_ptr();
    let g_ptr = ws.g.as_mut_ptr();
    let parent_ptr = ws.parent.as_mut_ptr();

    let passable = |o: i16| -> bool {
        if SOFT {
            o > -2
        } else {
            o == -1
        }
    };
    // Callers pass grid indices they already hold (neighbour coordinates or the
    // popped cell); the goal offset is precomputed so the heuristic is just
    // abs/subtract per call (equivalent to the old centre/divide formula).
    let goal_fx = (params.goal_center.x - grid.x0) / grid.g - 0.5;
    let goal_fy = (params.goal_center.y - grid.y0) / grid.g - 0.5;
    let octile = |ix: usize, iy: usize| -> f32 {
        let dx = (ix as f64 - goal_fx).abs();
        let dy = (iy as f64 - goal_fy).abs();
        let (a, b) = if dx > dy { (dx, dy) } else { (dy, dx) };
        (a + (SQRT2 - 1.0) * b) as f32
    };

    ws.heap.clear();
    for &src in sources {
        let node = src as usize;
        if node >= node_count || !passable(unsafe { *owner_ptr.add(node) }) {
            continue;
        }
        let g0 = 0.0f32;
        if g0 < unsafe { *g_ptr.add(node) } {
            unsafe {
                *g_ptr.add(node) = g0;
                *parent_ptr.add(node) = -1;
            }
            let cell = node % n;
            let ix = cell % grid.cols;
            let iy = cell / grid.cols;
            ws.heap.push(HeapItem {
                f: octile(ix, iy),
                g: g0,
                node: src,
            });
        }
    }
    let mut expansions = 0usize;
    while let Some(item) = ws.heap.pop() {
        let node = item.node as usize;
        if item.g > unsafe { *g_ptr.add(node) } + 1e-6 {
            continue;
        }
        if unsafe { *goal_ptr.add(node) } != 0 {
            let mut path = vec![item.node];
            let mut cur = item.node as i32;
            while unsafe { *parent_ptr.add(cur as usize) } >= 0 {
                cur = unsafe { *parent_ptr.add(cur as usize) };
                path.push(cur as u32);
            }
            path.reverse();
            return Some(path);
        }
        expansions += 1;
        if expansions > params.max_expansions {
            return None;
        }
        let layer = node / n;
        let cell = node % n;
        let ix = (cell % grid.cols) as i32;
        let iy = (cell / grid.cols) as i32;
        let coupling_here = match (partner_dist_ptr, partner_layer_ptr) {
            (Some(_), Some(pl)) => (unsafe { *pl.add(layer) } != 0),
            _ => false,
        };

        // 8-neighbour moves on this layer.
        let cell_i = cell as isize;
        let cols_i = grid.cols as isize;
        let layer_base = (layer * n) as isize;
        for dy in -1i32..=1 {
            let row_off = cell_i + dy as isize * cols_i;
            for dx in -1i32..=1 {
                if dx == 0 && dy == 0 {
                    continue;
                }
                let nx = ix + dx;
                let ny = iy + dy;
                if nx < 0 || ny < 0 || nx >= cols || ny >= rows {
                    continue;
                }
                let ncell = (row_off + dx as isize) as usize;
                let nid = (layer_base + ncell as isize) as usize;
                let n_owner = unsafe { *owner_ptr.add(nid) };
                if !passable(n_owner) {
                    continue;
                }
                if dx != 0 && dy != 0 {
                    // No corner cutting through blocked cells.
                    let c1 = (layer_base + cell_i + dx as isize) as usize;
                    let c2 = (layer_base + row_off) as usize;
                    if !passable(unsafe { *owner_ptr.add(c1) })
                        || !passable(unsafe { *owner_ptr.add(c2) })
                    {
                        continue;
                    }
                }
                let mut step = if dx != 0 && dy != 0 { SQRT2 } else { 1.0 } as f32;
                if params.direction_penalty > 1.0 && (dx == 0) != (dy == 0) {
                    // Even layers prefer horizontal movement, odd layers vertical.
                    let prefers_horizontal = layer % 2 == 0;
                    let vertical_move = dx == 0;
                    if vertical_move == prefers_horizontal {
                        step *= params.direction_penalty;
                    }
                }
                let factor = match preferred_ptr {
                    Some(pref) if unsafe { *pref.add(nid) } != 0 && n_owner == -1 => {
                        params.prefer_factor
                    }
                    _ => 1.0,
                };
                let mut cost = step * factor;
                if HAS_HISTORY {
                    cost += unsafe { *history_ptr.add(nid) } * params.history_weight;
                }
                if n_owner >= 0 {
                    cost += params.soft_penalty;
                }
                if coupling_here {
                    if let Some(pd) = partner_dist_ptr {
                        let raw = unsafe { *pd.add(nid) };
                        let d = if raw == u16::MAX {
                            MAX_PARTNER_DIST_CELLS
                        } else {
                            raw
                        };
                        if d > params.partner_ideal_cells {
                            cost += params.coupling_penalty
                                * (d - params.partner_ideal_cells) as f32;
                        }
                    }
                }
                if let Some(cm) = crosstalk_ptr {
                    if unsafe { *cm.add(nid) } != 0 {
                        cost += params.crosstalk_penalty;
                    }
                }
                let ng = item.g + cost;
                if ng + 1e-6 < unsafe { *g_ptr.add(nid) } {
                    unsafe {
                        *g_ptr.add(nid) = ng;
                        *parent_ptr.add(nid) = item.node as i32;
                    }
                    ws.heap.push(HeapItem {
                        f: ng + octile(nx as usize, ny as usize),
                        g: ng,
                        node: nid as u32,
                    });
                }
            }
        }

        // Layer transition at the same cell: free inside one of the routed
        // net's own through-hole pads, otherwise through/micro/blind via
        // transitions permitted by `via_targets`.
        let free_transition =
            params.has_free_via && unsafe { *free_via_ptr.add(cell) } != 0;
        if free_transition {
            for other_layer in 0..l_count {
                if other_layer == layer {
                    continue;
                }
                if let Some(allow) = params.allowed_layers {
                    if allow[other_layer] == 0 {
                        continue;
                    }
                }
                let nid = other_layer * n + cell;
                let n_owner = unsafe { *owner_ptr.add(nid) };
                if !passable(n_owner) {
                    continue;
                }
                let mut cost = 0.25f32;
                if HAS_HISTORY {
                    cost += unsafe { *history_ptr.add(nid) } * params.history_weight;
                }
                if n_owner >= 0 {
                    cost += params.soft_penalty;
                }
                let ng = item.g + cost;
                if ng + 1e-6 < unsafe { *g_ptr.add(nid) } {
                    unsafe {
                        *g_ptr.add(nid) = ng;
                        *parent_ptr.add(nid) = item.node as i32;
                    }
                    ws.heap.push(HeapItem {
                        f: ng + octile(ix as usize, iy as usize),
                        g: ng,
                        node: nid as u32,
                    });
                }
            }
        } else if let Some(targets) = params.via_targets.get(layer) {
            let preferred_factor = match preferred_via_ptr {
                Some(pv) if unsafe { *pv.add(cell) } != 0 => params.prefer_via_factor,
                _ => 1.0,
            };
            for &(other_layer, base_cost, check) in targets {
                if other_layer == layer {
                    continue;
                }
                if let Some(allow) = params.allowed_layers {
                    if allow[other_layer] == 0 {
                        continue;
                    }
                }
                // Hole-to-hole exclusion against vias already placed for this net,
                // using the candidate via's drill (microvias use a tighter mask).
                let excluded = match check {
                    ViaCheck::Micro => match params.micro_via_exclude {
                        Some(m) => m[cell] != 0,
                        None => (unsafe { *via_exclude_ptr.add(cell) }) != 0,
                    },
                    ViaCheck::Through | ViaCheck::Span { .. } => {
                        (unsafe { *via_exclude_ptr.add(cell) }) != 0
                    }
                };
                if excluded {
                    continue;
                }
                let via_blocked_here = match check {
                    ViaCheck::Through => (unsafe { *via_blocked_ptr.add(cell) }) != 0,
                    ViaCheck::Micro => {
                        match (params.micro_via_blocked, params.micro_via_layer_blocked) {
                            (Some(m2), Some(ml)) => {
                                m2[cell] != 0
                                    || ml[layer * n + cell] != 0
                                    || ml[other_layer * n + cell] != 0
                            }
                            _ => (unsafe { *via_blocked_ptr.add(cell) }) != 0,
                        }
                    }
                    ViaCheck::Span { lo, hi } => {
                        match (params.pair_via_blocked, params.pair_via_layer_blocked) {
                            (Some(p2), Some(pl)) => {
                                p2[cell] != 0
                                    || (lo..=hi).any(|slot| pl[slot * n + cell] != 0)
                            }
                            _ => (unsafe { *via_blocked_ptr.add(cell) }) != 0,
                        }
                    }
                };
                if via_blocked_here {
                    continue;
                }
                let nid = other_layer * n + cell;
                let n_owner = unsafe { *owner_ptr.add(nid) };
                if !passable(n_owner) {
                    continue;
                }
                let base = base_cost * preferred_factor;
                let mut cost = base;
                if HAS_HISTORY {
                    cost += unsafe { *history_ptr.add(nid) } * params.history_weight;
                }
                if n_owner >= 0 {
                    cost += params.soft_penalty;
                }
                let ng = item.g + cost;
                if ng + 1e-6 < unsafe { *g_ptr.add(nid) } {
                    unsafe {
                        *g_ptr.add(nid) = ng;
                        *parent_ptr.add(nid) = item.node as i32;
                    }
                    ws.heap.push(HeapItem {
                        f: ng + octile(ix as usize, iy as usize),
                        g: ng,
                        node: nid as u32,
                    });
                }
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Path to copper geometry
// ---------------------------------------------------------------------------

fn compress_collinear(points: &[Point2]) -> Vec<Point2> {
    let mut pts: Vec<Point2> = Vec::new();
    for &p in points {
        if pts.last().map(|q| dist(*q, p) < 1e-9).unwrap_or(false) {
            continue;
        }
        pts.push(p);
    }
    if pts.len() <= 2 {
        return pts;
    }
    let mut out: Vec<Point2> = vec![pts[0]];
    for i in 1..pts.len() - 1 {
        let a = *out.last().unwrap();
        let b = pts[i];
        let c = pts[i + 1];
        let cross = (b.x - a.x) * (c.y - b.y) - (b.y - a.y) * (c.x - b.x);
        let dot = (b.x - a.x) * (c.x - b.x) + (b.y - a.y) * (c.y - b.y);
        if cross.abs() < 1e-9 && dot > 0.0 {
            continue;
        }
        out.push(b);
    }
    out.push(*pts.last().unwrap());
    out
}

struct RoutedPath {
    tracks: Vec<Track>,
    vias: Vec<Via>,
    used_nodes: Vec<u32>,
    /// Nodes where this path crosses router-owned copper of another net.
    conflict_nodes: Vec<u32>,
}

fn plane_zone_covers_for_net(
    board: &Board,
    net: &str,
    plane_layers: &std::collections::BTreeSet<usize>,
    p: Point2,
) -> bool {
    for z in &board.zones {
        if z.keepout || z.net != net || z.polygon.len() < 3 {
            continue;
        }
        if !z.layers.is_empty() && !z.layers.iter().any(|l| plane_layers.contains(l)) {
            continue;
        }
        if z.filled.is_empty() {
            if point_in_polygon(p, &z.polygon) {
                return true;
            }
        } else if z.filled.iter().any(|f| {
            plane_layers.contains(&f.layer)
                && f.polygon.len() >= 3
                && point_in_polygon(p, &f.polygon)
        }) {
            return true;
        }
    }
    false
}

/// Geometric legality check for a candidate plane-net stitching via, mirroring
/// `check_planned_clearance` (foreign pads/tracks/vias, drilled-hole spacing,
/// keepouts, board edge and already planned copper).
#[allow(clippy::too_many_arguments)]
fn via_candidate_legal(
    board: &Board,
    rules: &RouteRules,
    tracks: &[Track],
    vias: &[Via],
    net: &str,
    x: f64,
    y: f64,
    diameter: f64,
    drill: f64,
    allow_via_in_pad: bool,
) -> bool {
    let c = Point2::new(x, y);
    let vr = diameter * 0.5;
    let hr = drill * 0.5;
    let clr = rules.rule(net).clearance_mm;
    let hole_clear = board.rules.hole_clearance;
    let edge_clear = board.rules.copper_edge_clearance;
    let tol = 1e-4;
    if !board.outline.is_empty() && distance_to_outline(c, &board.outline) + tol < edge_clear + vr
    {
        return false;
    }
    for pad in &board.pads {
        if pad.net != net {
            let clr_eff = if pad.net.is_empty() {
                clr
            } else {
                rules.clearance_between(net, &pad.net)
            };
            if pad.geometry.distance_point(c) + tol < clr_eff + vr {
                return false;
            }
        } else if !allow_via_in_pad
            && pad.smd
            && pad.drill_mm <= 0.0
            && pad.geometry.distance_point(c) + tol < hr
        {
            return false;
        }
        if pad.drill_mm > 0.0 {
            let pc = Point2::new(pad.x, pad.y);
            if dist(c, pc) + tol < hr + pad.drill_mm * 0.5 + hole_clear {
                return false;
            }
        }
    }
    for z in board.zones.iter().filter(|z| z.keepout && z.polygon.len() >= 3) {
        if point_to_polygon_distance(c, &z.polygon) + tol < vr {
            return false;
        }
    }
    for track in &board.tracks {
        if track.net == net {
            continue;
        }
        let clr_eff = if track.net.is_empty() {
            clr
        } else {
            rules.clearance_between(net, &track.net)
        };
        for (a, b) in track.segments() {
            if point_seg_distance(c, a, b) + tol < clr_eff + vr + track.width * 0.5 {
                return false;
            }
        }
    }
    for other in &board.vias {
        if other.net == net {
            continue;
        }
        let oc = Point2::new(other.x, other.y);
        let d = dist(c, oc);
        let clr_eff = rules.clearance_between(net, &other.net);
        if d + tol < clr_eff + vr + other.diameter * 0.5 {
            return false;
        }
        if d + tol < hr + other.drill * 0.5 + hole_clear {
            return false;
        }
    }
    for t in tracks {
        if t.net == net {
            continue;
        }
        let clr_eff = rules.clearance_between(net, &t.net);
        for (a, b) in t.segments() {
            if point_seg_distance(c, a, b) + tol < clr_eff + vr + t.width * 0.5 {
                return false;
            }
        }
    }
    for other in vias {
        let oc = Point2::new(other.x, other.y);
        let d = dist(c, oc);
        if other.net != net {
            let clr_eff = rules.clearance_between(net, &other.net);
            if d + tol < clr_eff + vr + other.diameter * 0.5 {
                return false;
            }
        }
        if d + tol < hr + other.drill * 0.5 + hole_clear {
            return false;
        }
    }
    true
}

/// Automatically add plane-net return/stitching vias near vias of critical
/// nets (impedance targets and differential pairs) that have no plane-net via
/// within 2.0 mm. New vias are placed on a grid cell inside a plane zone and
/// must be legally clear of all board and planned copper.
fn add_stitching_vias(
    board: &Board,
    rules: &RouteRules,
    grid: &Grid,
    tracks: &[Track],
    vias: &mut Vec<Via>,
    replaced_nets: &std::collections::BTreeSet<String>,
    allow_via_in_pad: bool,
) -> usize {
    if rules.plane_layers.is_empty() {
        return 0;
    }
    let mut critical: std::collections::BTreeSet<String> = rules
        .nets
        .iter()
        .filter(|(_, r)| r.impedance.is_some())
        .map(|(n, _)| n.clone())
        .collect();
    for pair in &rules.diff_pairs {
        critical.insert(pair.p_net.clone());
        critical.insert(pair.n_net.clone());
    }
    if critical.is_empty() {
        return 0;
    }
    let plane_layers: std::collections::BTreeSet<usize> =
        rules.plane_layers.iter().copied().collect();
    let plane_nets: std::collections::BTreeSet<String> = board
        .zones
        .iter()
        .filter(|z| {
            !z.keepout
                && !z.net.is_empty()
                && (z.layers.is_empty()
                    || z.layers.iter().any(|l| plane_layers.contains(l)))
        })
        .map(|z| z.net.clone())
        .collect();
    if plane_nets.is_empty() {
        return 0;
    }
    let mut target_vias: Vec<(f64, f64)> = Vec::new();
    let mut seen: std::collections::BTreeSet<(String, i64, i64)> = Default::default();
    for v in board.vias.iter().filter(|v| {
        critical.contains(&v.net) && !replaced_nets.contains(&v.net)
    }) {
        let key = (
            v.net.clone(),
            (v.x * 1000.0).round() as i64,
            (v.y * 1000.0).round() as i64,
        );
        if seen.insert(key) {
            target_vias.push((v.x, v.y));
        }
    }
    for v in vias.iter().filter(|v| critical.contains(&v.net)) {
        let key = (
            v.net.clone(),
            (v.x * 1000.0).round() as i64,
            (v.y * 1000.0).round() as i64,
        );
        if seen.insert(key) {
            target_vias.push((v.x, v.y));
        }
    }
    if target_vias.is_empty() {
        return 0;
    }
    let mut plane_vias: Vec<(f64, f64)> = board
        .vias
        .iter()
        .filter(|v| plane_nets.contains(&v.net) && !replaced_nets.contains(&v.net))
        .map(|v| (v.x, v.y))
        .collect();
    for v in vias.iter().filter(|v| plane_nets.contains(&v.net)) {
        plane_vias.push((v.x, v.y));
    }
    const RETURN_VIA_MAX_MM: f64 = 2.0;
    let radius_cells = (RETURN_VIA_MAX_MM / grid.g).ceil() as isize;
    let all_layers: Vec<usize> = (0..board.copper_layers.len()).collect();
    let mut added = 0usize;
    for (tx, ty) in target_vias {
        let target = Point2::new(tx, ty);
        if plane_vias
            .iter()
            .any(|(px, py)| dist(target, Point2::new(*px, *py)) <= RETURN_VIA_MAX_MM + 1e-9)
        {
            continue;
        }
        let (cix, ciy) = grid.cell_of_xy(tx, ty);
        let mut cells: Vec<(f64, f64, f64)> = Vec::new();
        let iy0 = (ciy as isize - radius_cells).max(0) as usize;
        let iy1 = (ciy as isize + radius_cells).min(grid.rows as isize - 1) as usize;
        let ix0 = (cix as isize - radius_cells).max(0) as usize;
        let ix1 = (cix as isize + radius_cells).min(grid.cols as isize - 1) as usize;
        for iy in iy0..=iy1 {
            for ix in ix0..=ix1 {
                let c = grid.center(ix, iy);
                let d = dist(target, c);
                if d > 1e-9 && d <= RETURN_VIA_MAX_MM {
                    cells.push((d, c.x, c.y));
                }
            }
        }
        cells.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(Ordering::Equal));
        'cells: for (_, cx, cy) in cells {
            for pnet in &plane_nets {
                let rule = rules.rule(pnet);
                let diameter = rule.via_diameter_mm.max(board.rules.min_via_diameter);
                let drill = rule.via_drill_mm.max(board.rules.min_via_drill);
                if diameter <= 0.0 || drill <= 0.0 {
                    continue;
                }
                if !plane_zone_covers_for_net(board, pnet, &plane_layers, Point2::new(cx, cy)) {
                    continue;
                }
                if via_candidate_legal(
                    board,
                    rules,
                    tracks,
                    vias,
                    pnet,
                    cx,
                    cy,
                    diameter,
                    drill,
                    allow_via_in_pad,
                ) {
                    vias.push(Via {
                        net: pnet.clone(),
                        x: cx,
                        y: cy,
                        diameter,
                        drill,
                        layers: all_layers.clone(),
                        uuid: None,
                        kind: ViaKind::Through,
                    });
                    plane_vias.push((cx, cy));
                    added += 1;
                    break 'cells;
                }
            }
        }
    }
    added
}

/// Narrow escape stub from a fine-pitch pad centre to a full-width free grid
/// anchor cell. The stub track is emitted with `pad_entry` when narrower than
/// the netclass width.
#[derive(Clone)]
struct PadStub {
    anchor: Point2,
    width: f64,
    board_layer: usize,
    pad_entry: bool,
}

/// Find up to `max_anchors` full-width free grid cells reachable from a pad
/// centre by a straight thin stub (`max_escape_mm`), for pads whose own cells
/// are all blocked at full netclass width (e.g. 0.4 mm-pitch QFN pins with a
/// wide power rule).
#[allow(clippy::too_many_arguments)]
fn find_pad_escapes(
    ctx: &Ctx,
    job: &NetJob,
    obs: &Obstacles,
    pad: &seda_routing_core::Pad,
    max_anchors: usize,
    soft_ok: bool,
    soft_escape: bool,
) -> Vec<(u32, PadStub)> {
    let board = ctx.board;
    let grid = &ctx.grid;
    let n = grid.n;
    let rule = &job.rule;
    let slot_ok = |slot: usize| match &job.allowed_layers {
        Some(flags) => flags.get(slot).copied().unwrap_or(0) != 0,
        None => true,
    };
    let max_escape_mm = 2.0f64;
    let max_r_cells = (max_escape_mm / grid.g).ceil() as isize;
    let (cix, ciy) = grid.cell_of_xy(pad.x, pad.y);
    let pad_center = Point2::new(pad.x, pad.y);
    let mut cells: Vec<(f64, usize, usize)> = Vec::new();
    let iy0 = (ciy as isize - max_r_cells).max(0) as usize;
    let iy1 = (ciy as isize + max_r_cells).min(grid.rows as isize - 1) as usize;
    let ix0 = (cix as isize - max_r_cells).max(0) as usize;
    let ix1 = (cix as isize + max_r_cells).min(grid.cols as isize - 1) as usize;
    for iy in iy0..=iy1 {
        for ix in ix0..=ix1 {
            let c = grid.center(ix, iy);
            let d = dist(pad_center, c);
            if d > 1e-9 && d <= max_escape_mm {
                cells.push((d, ix, iy));
            }
        }
    }
    cells.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(Ordering::Equal));
    let min_w = board.rules.min_track_width.max(1e-3);
    let mut out: Vec<(u32, PadStub)> = Vec::new();
    let mut used_angles: Vec<f64> = Vec::new();
    // First pass only accepts hard-free anchors (stable, fast). Only when no
    // hard-free anchor exists at all and soft routing is active, retry allowing
    // anchors/corridors on router-owned cells; those conflicts are recorded and
    // resolved by congestion/rip-up instead of blocking dense pad escape.
    for allow_soft in [false, true] {
        if allow_soft && (!(soft_ok && soft_escape) || !out.is_empty()) {
            break;
        }
        let limit = if allow_soft {
            max_anchors.min(2)
        } else {
            max_anchors
        };
        for &(d, ix, iy) in &cells {
            if out.len() >= limit {
                break;
            }
            let anchor = grid.center(ix, iy);
            let ang = (anchor.y - pad_center.y).atan2(anchor.x - pad_center.x);
            const TAU: f64 = 2.0 * std::f64::consts::PI;
            let near_existing = used_angles.iter().any(|a| {
                let mut diff = (a - ang).abs() % TAU;
                if diff > std::f64::consts::PI {
                    diff = TAU - diff;
                }
                diff < std::f64::consts::FRAC_PI_4
            });
            if near_existing {
                // Keep anchors in distinct 45-degree directions so A* has options.
                continue;
            }
            for &layer in &pad.layers {
                let Some(slot) = ctx.slot_of(layer) else {
                    continue;
                };
                if !slot_ok(slot) {
                    continue;
                }
                let cell = iy * grid.cols + ix;
                let node = (slot * n + cell) as u32;
                if obs.blocked[node as usize] != 0
                    && !(allow_soft && obs.owner[node as usize] >= 0)
                {
                    continue;
                }
                // Reject stubs whose corridor touches router-owned copper cells,
                // unless soft escape is allowed (tracked as a conflict).
                let steps = ((d / (grid.g * 0.5)).ceil() as usize).max(1);
                let mut corridor_ok = true;
                for s in 1..=steps {
                    let t = s as f64 / steps as f64;
                    let p = Point2::new(
                        pad_center.x + (anchor.x - pad_center.x) * t,
                        pad_center.y + (anchor.y - pad_center.y) * t,
                    );
                    let (tx, ty) = grid.cell_of_xy(p.x, p.y);
                    let idx = ty * grid.cols + tx;
                    if !allow_soft && obs.owner[slot * n + idx] >= 0 {
                        corridor_ok = false;
                        break;
                    }
                }
                if !corridor_ok {
                    continue;
                }
                let legal_half = max_legal_halfwidth_on_segment(
                    board,
                    ctx.rules,
                    &job.name,
                    layer,
                    pad_center,
                    anchor,
                );
                if legal_half <= 0.0 {
                    continue;
                }
                let mut w = ((2.0 * legal_half - 1e-6) * 100.0).floor() / 100.0;
                if !w.is_finite() {
                    w = rule.width_mm;
                }
                w = w.min(rule.width_mm);
                if w + 1e-9 < min_w {
                    continue;
                }
                out.push((
                    node,
                    PadStub {
                        anchor,
                        width: w,
                        board_layer: layer,
                        pad_entry: w + 1e-6 < rule.width_mm,
                    },
                ));
                used_angles.push(ang);
                break;
            }
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn pad_terminal_nodes(
    ctx: &Ctx,
    job: &NetJob,
    obs: &Obstacles,
    pad_index: usize,
    soft_ok: bool,
    soft_escape: bool,
    terminal_stubs: &mut HashMap<u32, PadStub>,
) -> Vec<u32> {
    let board = ctx.board;
    let grid = &ctx.grid;
    let n = grid.n;
    let pad = &board.pads[pad_index];
    let slot_allowed = |slot: usize| -> bool {
        match &job.allowed_layers {
            Some(allow) => allow.get(slot).copied().unwrap_or(0) != 0,
            None => true,
        }
    };
    let (cix, ciy) = grid.cell_of_xy(pad.x, pad.y);
    let center_cell = ciy * grid.cols + cix;
    let mut center_nodes: Vec<u32> = Vec::new();
    for &li in &pad.layers {
        if let Some(slot) = ctx.slot_of(li) {
            if !slot_allowed(slot) {
                continue;
            }
            let nid = slot * n + center_cell;
            if obs.blocked[nid] == 0 || (soft_ok && obs.owner[nid] >= 0) {
                center_nodes.push(nid as u32);
            }
        }
    }
    if !center_nodes.is_empty() {
        return center_nodes;
    }
    let mut cells: Vec<usize> = Vec::new();
    let bb = pad.geometry.bbox();
    if let Some((ix0, iy0, ix1, iy1)) = cell_bounds(grid, bb, 0.0) {
        for iy in iy0..=iy1 {
            for ix in ix0..=ix1 {
                if pad.geometry.contains(grid.center(ix, iy)) {
                    cells.push(iy * grid.cols + ix);
                }
            }
        }
    }
    if cells.is_empty() {
        cells.push(center_cell);
    }
    cells.sort_unstable();
    cells.dedup();
    let mut nodes = Vec::new();
    for &li in &pad.layers {
        if let Some(slot) = ctx.slot_of(li) {
            if !slot_allowed(slot) {
                continue;
            }
            for &cell in &cells {
                nodes.push((slot * n + cell) as u32);
            }
        }
    }
    nodes.sort_unstable();
    nodes.dedup();
    let any_passable = nodes.iter().any(|&node| {
        let idx = node as usize;
        obs.blocked[idx] == 0 || (soft_ok && obs.owner[idx] >= 0)
    });
    if any_passable {
        return nodes;
    }
    // Dense fine-pitch pad: no full-width passable cell inside the pad copper.
    // Try a short narrowed pad-exit stub to a nearby full-width free cell.
    let escapes = find_pad_escapes(ctx, job, obs, pad, 4, soft_ok, soft_escape);
    if !escapes.is_empty() {
        let mut escape_nodes = Vec::with_capacity(escapes.len());
        for (node, stub) in escapes {
            terminal_stubs.insert(node, stub);
            escape_nodes.push(node);
        }
        escape_nodes.sort_unstable();
        escape_nodes.dedup();
        return escape_nodes;
    }
    nodes
}

#[allow(clippy::too_many_arguments)]
#[allow(clippy::too_many_arguments)]
fn route_net(
    ctx: &Ctx,
    ni: usize,
    obs: &Obstacles,
    history: &[f32],
    soft_ok: bool,
    soft_penalty: f32,
    opts: &RouteOptions,
    ws: &mut AStarWorkspace,
) -> Result<RoutedPath, String> {
    route_net_impl(ctx, ni, obs, history, soft_ok, soft_penalty, opts, ws, false).map(|(p, _)| p)
}

/// Like `route_net`, but when a multi-pad net cannot reach a later pad, returns the already
/// routed partial tree plus the id of the first failed pad instead of discarding the net.
#[allow(clippy::too_many_arguments)]
fn route_net_partial(
    ctx: &Ctx,
    ni: usize,
    obs: &Obstacles,
    history: &[f32],
    soft_ok: bool,
    soft_penalty: f32,
    opts: &RouteOptions,
    ws: &mut AStarWorkspace,
) -> Result<(RoutedPath, Option<String>), String> {
    route_net_impl(ctx, ni, obs, history, soft_ok, soft_penalty, opts, ws, true)
}

#[allow(clippy::too_many_arguments)]
fn route_net_impl(
    ctx: &Ctx,
    ni: usize,
    obs: &Obstacles,
    history: &[f32],
    soft_ok: bool,
    soft_penalty: f32,
    opts: &RouteOptions,
    ws: &mut AStarWorkspace,
    allow_partial: bool,
) -> Result<(RoutedPath, Option<String>), String> {
    let board = ctx.board;
    let grid = &ctx.grid;
    let n = grid.n;
    let l_count = ctx.l_count();
    let job = &ctx.jobs[ni];
    let rule = &job.rule;
    let pads = &job.pads;
    if pads.len() < 2 {
        return Err("net has fewer than two pads".into());
    }

    // Order pads: start from the first, then nearest-to-start order. (A
    // Prim-like order closest to the growing tree was tried but produced
    // longer routes and more vias on the 2-layer benchmark without improving
    // completion, so the simpler static order is kept.)
    let start_pad = pads[0];
    let mut rest: Vec<usize> = pads[1..].to_vec();
    let start_center = Point2::new(board.pads[start_pad].x, board.pads[start_pad].y);
    rest.sort_by(|a, b| {
        let da = dist(start_center, Point2::new(board.pads[*a].x, board.pads[*a].y));
        let db = dist(start_center, Point2::new(board.pads[*b].x, board.pads[*b].y));
        da.partial_cmp(&db).unwrap_or(Ordering::Equal)
    });

    let mut terminal_stubs: HashMap<u32, PadStub> = HashMap::new();
    let mut tree_nodes: Vec<u32> = pad_terminal_nodes(
        ctx,
        job,
        obs,
        start_pad,
        soft_ok,
        opts.soft_pad_escape,
        &mut terminal_stubs,
    );
    tree_nodes.sort_unstable();
    tree_nodes.dedup();
    if tree_nodes.is_empty() {
        return Err(format!(
            "pad {} has no layer accessible from signal layers",
            board.pads[start_pad].id
        ));
    }
    let start_has_stubs = tree_nodes
        .iter()
        .any(|node| terminal_stubs.contains_key(node));

    let mut tracks: Vec<Track> = Vec::new();
    let mut vias: Vec<Via> = Vec::new();
    let mut used_all: Vec<u32> = Vec::new();
    let mut conflict_nodes: Vec<u32> = Vec::new();
    let mut goal_mask = vec![0u8; l_count * n];
    // Cells where a new via of this net would violate hole-to-hole spacing
    // against vias already placed for this net.
    let hole_clear = board.rules.hole_clearance;
    let micro_size = micro_via_size(board, rule, opts);
    let micro_candidate_drill = micro_size.map(|(_, d)| d).unwrap_or(rule.via_drill_mm);
    // Cells where a new via of this net would violate hole-to-hole spacing
    // against vias already placed for this net: one mask for rule-drill vias
    // (through/blind/buried) and a tighter one for microvia candidates.
    let mut via_exclude = vec![0u8; n];
    let mut micro_via_exclude = if micro_size.is_some() {
        vec![0u8; n]
    } else {
        Vec::new()
    };
    let via_targets: Vec<Vec<(usize, f32, ViaCheck)>> = (0..l_count)
        .map(|from| {
            let from_layer = ctx.signal_layers[from];
            (0..l_count)
                .filter(|&to| to != from)
                .map(|to| {
                    let to_layer = ctx.signal_layers[to];
                    let (factor, spec) =
                        via_transition_spec(board, rule, opts, from_layer, to_layer);
                    let check = match spec.kind {
                        ViaKind::Through => ViaCheck::Through,
                        ViaKind::Micro => ViaCheck::Micro,
                        ViaKind::Blind | ViaKind::Buried => {
                            let mut lo = from.min(to);
                            let mut hi = from.max(to);
                            for &board_layer in &spec.layers {
                                if let Some(slot) = ctx.slot_of(board_layer) {
                                    lo = lo.min(slot);
                                    hi = hi.max(slot);
                                }
                            }
                            ViaCheck::Span { lo, hi }
                        }
                    };
                    (to, (opts.via_cost as f32) * factor, check)
                })
                .collect()
        })
        .collect();
    let mut processed = 1usize;

    for pad_index in rest {
        let pad = &board.pads[pad_index];
        let goal_nodes = pad_terminal_nodes(
            ctx,
            job,
            obs,
            pad_index,
            soft_ok,
            opts.soft_pad_escape,
            &mut terminal_stubs,
        );
        if goal_nodes.is_empty() {
            if allow_partial && !tracks.is_empty() && processed >= 2 {
                return Ok((
                    RoutedPath {
                        tracks,
                        vias,
                        used_nodes: used_all,
                        conflict_nodes,
                    },
                    Some(pad.id.clone()),
                ));
            }
            return Err(format!("pad {} has no signal-layer access", pad.id));
        }
        for &g in &goal_nodes {
            goal_mask[g as usize] = 1;
        }
        let params = AStarParams {
            owner: &obs.owner,
            history,
            via_blocked: &obs.via_blocked,
            via_exclude: &via_exclude,
            micro_via_exclude: if micro_via_exclude.is_empty() {
                None
            } else {
                Some(&micro_via_exclude)
            },
            free_via: &obs.free_via,
            has_free_via: obs.has_free_via,
            preferred: if obs.has_preferred {
                Some(&obs.preferred)
            } else {
                None
            },
            allowed_layers: job.allowed_layers.as_deref(),
            preferred_via: if obs.has_preferred_via {
                Some(&obs.preferred_via)
            } else {
                None
            },
            partner_dist: if obs.has_partner_dist {
                Some(&obs.partner_dist)
            } else {
                None
            },
            partner_layer_used: if obs.has_partner_dist {
                Some(&obs.partner_layer_used)
            } else {
                None
            },
            partner_ideal_cells: obs.partner_ideal_cells,
            coupling_penalty: 0.35,
            crosstalk_mask: if obs.has_crosstalk_mask {
                Some(&obs.crosstalk_mask)
            } else {
                None
            },
            crosstalk_penalty: 0.6,
            prefer_factor: 0.8,
            prefer_via_factor: 0.25,
            direction_penalty: opts.direction_penalty as f32,
            soft_penalty,
            history_weight: opts.history_weight as f32,
            via_targets: &via_targets,
            micro_via_blocked: if obs.micro_via_blocked.is_empty() {
                None
            } else {
                Some(&obs.micro_via_blocked)
            },
            micro_via_layer_blocked: if obs.micro_via_layer_blocked.is_empty() {
                None
            } else {
                Some(&obs.micro_via_layer_blocked)
            },
            pair_via_blocked: if obs.pair_via_blocked.is_empty() {
                None
            } else {
                Some(&obs.pair_via_blocked)
            },
            pair_via_layer_blocked: if obs.pair_via_layer_blocked.is_empty() {
                None
            } else {
                Some(&obs.pair_via_layer_blocked)
            },
            goal_mask: &goal_mask,
            goal_center: Point2::new(pad.x, pad.y),
            max_expansions: opts.max_expansions,
        };
        let result = match (soft_ok, opts.history_weight != 0.0) {
            (true, true) => astar::<true, true>(grid, l_count, &params, &tree_nodes, ws),
            (true, false) => astar::<true, false>(grid, l_count, &params, &tree_nodes, ws),
            (false, true) => astar::<false, true>(grid, l_count, &params, &tree_nodes, ws),
            (false, false) => astar::<false, false>(grid, l_count, &params, &tree_nodes, ws),
        };
        for &g in &goal_nodes {
            goal_mask[g as usize] = 0;
        }
        let Some(path) = result else {
            if std::env::var("SEDA_ROUTING_DEBUG").is_ok() || std::env::var("SPCB_DEBUG").is_ok() {
                let passable_src = tree_nodes
                    .iter()
                    .filter(|s| {
                        let idx = **s as usize;
                        idx < obs.blocked.len()
                            && (obs.blocked[idx] == 0 || (soft_ok && obs.owner[idx] >= 0))
                    })
                    .count();
                let passable_goal = goal_nodes
                    .iter()
                    .filter(|s| {
                        let idx = **s as usize;
                        idx < obs.blocked.len()
                            && (obs.blocked[idx] == 0 || (soft_ok && obs.owner[idx] >= 0))
                    })
                    .count();
                eprintln!(
                    "A* failed net {} pad {}: soft={} sources={} passable_sources={} goals={} passable_goals={}",
                    job.name,
                    pad.id,
                    soft_ok,
                    tree_nodes.len(),
                    passable_src,
                    goal_nodes.len(),
                    passable_goal
                );
            }
            if allow_partial && !tracks.is_empty() && processed >= 2 {
                // Keep the connected subset of this multi-pad net as partial copper; the
                // caller reports the net as unrouted with the missing pad id.
                return Ok((
                    RoutedPath {
                        tracks,
                        vias,
                        used_nodes: used_all,
                        conflict_nodes,
                    },
                    Some(pad.id.clone()),
                ));
            }
            return Err(format!("no path to pad {}", pad.id));
        };

        // Track soft conflicts and used nodes.
        for &node in &path {
            let idx = node as usize;
            used_all.push(node);
            if soft_ok && obs.blocked[idx] != 0 && obs.owner[idx] >= 0 {
                conflict_nodes.push(node);
            }
        }

        // Pad-exit stub tracks when a pad connected through an escape anchor.
        let start_stub = if processed == 1 {
            terminal_stubs.get(&path[0]).cloned()
        } else {
            None
        };
        let goal_stub = path
            .last()
            .and_then(|node| terminal_stubs.get(node).cloned());
        {
            let emit_stub = |stub: &PadStub,
                             center: Point2,
                             tracks: &mut Vec<Track>,
                             used_all: &mut Vec<u32>,
                             conflict_nodes: &mut Vec<u32>| {
                if dist(center, stub.anchor) <= 1e-9 {
                    return;
                }
                tracks.push(Track {
                    net: job.name.clone(),
                    layer: stub.board_layer,
                    width: stub.width,
                    points: vec![center, stub.anchor],
                    uuid: None,
                    pad_entry: stub.pad_entry,
                });
                if let Some(slot) = ctx.slot_of(stub.board_layer) {
                    let steps =
                        ((dist(center, stub.anchor) / (grid.g * 0.5)).ceil() as usize).max(1);
                    for s in 0..=steps {
                        let t = s as f64 / steps as f64;
                        let p = Point2::new(
                            center.x + (stub.anchor.x - center.x) * t,
                            center.y + (stub.anchor.y - center.y) * t,
                        );
                        let (tx, ty) = grid.cell_of_xy(p.x, p.y);
                        if tx < grid.cols && ty < grid.rows {
                            let node = (slot * n + ty * grid.cols + tx) as u32;
                            used_all.push(node);
                            let idx = node as usize;
                            if soft_ok && obs.blocked[idx] != 0 && obs.owner[idx] >= 0 {
                                conflict_nodes.push(node);
                            }
                        }
                    }
                }
            };
            if let Some(stub) = &start_stub {
                let center = Point2::new(board.pads[start_pad].x, board.pads[start_pad].y);
                emit_stub(stub, center, &mut tracks, &mut used_all, &mut conflict_nodes);
            }
            if let Some(stub) = &goal_stub {
                let center = Point2::new(pad.x, pad.y);
                emit_stub(stub, center, &mut tracks, &mut used_all, &mut conflict_nodes);
            }
        }

        // Decompose path into per-layer runs separated by vias. A layer change
        // inside one of the net's own through-hole pads is free (existing hole).
        let mut runs: Vec<(usize, Vec<Point2>)> = Vec::new();
        let mut run_vias: Vec<(Point2, bool, usize, usize)> = Vec::new();
        let mut cur_slot = (path[0] as usize) / n;
        let mut cur_pts: Vec<Point2> = vec![grid.center_of_cell((path[0] as usize) % n)];
        for &node in path.iter().skip(1) {
            let nu = node as usize;
            let slot = nu / n;
            let cell = nu % n;
            let c = grid.center_of_cell(cell);
            if slot == cur_slot {
                cur_pts.push(c);
            } else {
                runs.push((cur_slot, std::mem::take(&mut cur_pts)));
                run_vias.push((
                    c,
                    obs.has_free_via && obs.free_via[cell] != 0,
                    cur_slot,
                    slot,
                ));
                cur_slot = slot;
                cur_pts.push(c);
            }
        }
        runs.push((cur_slot, cur_pts));

        // Attach pad centres to the first/last run (not needed when the pad was
        // reached through an explicit escape stub, which already ends there).
        if processed == 1 && start_stub.is_none() {
            let start_pad = &board.pads[start_pad];
            if let Some((_, pts)) = runs.first_mut() {
                let first = Point2::new(start_pad.x, start_pad.y);
                if dist(first, pts[0]) > 1e-9 {
                    pts.insert(0, first);
                }
            }
        }
        if goal_stub.is_none() {
            if let Some((_, pts)) = runs.last_mut() {
                let last = Point2::new(pad.x, pad.y);
                if dist(last, *pts.last().unwrap()) > 1e-9 {
                    pts.push(last);
                }
            }
        }

        for (run_idx, (slot, pts)) in runs.iter().enumerate() {
            let pts = compress_collinear(pts);
            if pts.len() >= 2 {
                let length: f64 = pts.windows(2).map(|w| dist(w[0], w[1])).sum();
                if length > 1e-6 {
                    tracks.push(Track {
                        net: job.name.clone(),
                        layer: ctx.signal_layers[*slot],
                        width: rule.width_mm,
                        points: pts,
                        uuid: None,
                        pad_entry: false,
                    });
                }
            }
            if run_idx < run_vias.len() {
                let (c, is_free_pad_transition, from_slot, to_slot) = run_vias[run_idx];
                if !is_free_pad_transition {
                    let (_, spec) = via_transition_spec(
                        board,
                        rule,
                        opts,
                        ctx.signal_layers[from_slot],
                        ctx.signal_layers[to_slot],
                    );
                    let placed_drill = spec.drill;
                    vias.push(Via {
                        net: job.name.clone(),
                        x: c.x,
                        y: c.y,
                        diameter: spec.diameter,
                        drill: placed_drill,
                        layers: spec.layers,
                        uuid: None,
                        kind: spec.kind,
                    });
                    mark_circle(
                        &mut via_exclude,
                        None,
                        0,
                        grid,
                        c,
                        placed_drill * 0.5 + hole_clear + rule.via_drill_mm * 0.5 + 1e-6,
                        0,
                    );
                    if !micro_via_exclude.is_empty() {
                        mark_circle(
                            &mut micro_via_exclude,
                            None,
                            0,
                            grid,
                            c,
                            placed_drill * 0.5
                                + hole_clear
                                + micro_candidate_drill * 0.5
                                + 1e-6,
                            0,
                        );
                    }
                }
            }
        }

        // Grow the tree with the routed path and the goal pad terminals.
        // Escape-anchor terminals are only connected when their stub was
        // emitted for the actually chosen path endpoint; never add unused
        // candidate anchors to the tree (they are not copper).
        let goal_has_stubs = goal_nodes
            .iter()
            .any(|node| terminal_stubs.contains_key(node));
        if processed == 1 && start_has_stubs {
            tree_nodes = path.clone();
        } else {
            tree_nodes.extend_from_slice(&path);
        }
        if goal_has_stubs {
            tree_nodes.push(*path.last().unwrap());
        } else {
            tree_nodes.extend_from_slice(&goal_nodes);
        }
        tree_nodes.sort_unstable();
        tree_nodes.dedup();
        processed += 1;
    }

    Ok((
        RoutedPath {
            tracks,
            vias,
            used_nodes: used_all,
            conflict_nodes,
        },
        None,
    ))
}

/// Place net `ni` into `kept`, ripping nets its soft path crosses and
/// recursively re-placing them. Nets already on the recursion stack may not be
/// displaced again (prevents mutual-swap cycles); several soft penalties are
/// tried to find alternative paths. The trial is transactional: on failure
/// `kept` is restored to its state before the call.
#[allow(clippy::too_many_arguments)]
fn place_with_ripups(
    ctx: &Ctx,
    ni: usize,
    kept: &mut Vec<Option<NetRoute>>,
    history: &[f32],
    opts: &RouteOptions,
    soft_pen: f32,
    ws: &mut AStarWorkspace,
    depth: usize,
    budget: &mut usize,
    stack: &mut Vec<usize>,
) -> bool {
    let obs = build_obstacles(ctx, ni, kept);
    if let Ok(r) = route_net(ctx, ni, &obs, history, false, 0.0, opts, ws) {
        kept[ni] = Some(ctx.make_route(r.tracks, r.vias, r.used_nodes));
        return true;
    }
    if depth == 0 || *budget == 0 {
        return false;
    }
    stack.push(ni);
    let mut success = false;
    for &pen in &[soft_pen, soft_pen * 3.0, soft_pen * 10.0] {
        if *budget == 0 {
            break;
        }
        *budget -= 1;
        let Ok(soft) = route_net(ctx, ni, &obs, history, true, pen, opts, ws) else {
            continue;
        };
        let mut victims: Vec<usize> = soft
            .conflict_nodes
            .iter()
            .filter_map(|node| {
                let idx = *node as usize;
                if idx < obs.blocked.len() && obs.blocked[idx] != 0 && obs.owner[idx] >= 0 {
                    Some(obs.owner[idx] as usize)
                } else {
                    None
                }
            })
            .collect();
        victims.sort_unstable();
        victims.dedup();
        victims.retain(|&v| v != ni && kept[v].is_some());
        if victims.iter().any(|v| stack.contains(v)) {
            // This path would displace a net already waiting in the chain.
            continue;
        }
        if victims.is_empty() {
            kept[ni] = Some(ctx.make_route(soft.tracks, soft.vias, soft.used_nodes));
            success = true;
            break;
        }
        victims.sort_by(|a, b| {
            ctx.jobs[*b]
                .rule
                .priority
                .cmp(&ctx.jobs[*a].rule.priority)
                .then_with(|| ctx.jobs[*a].name.cmp(&ctx.jobs[*b].name))
        });
        if std::env::var("SEDA_ROUTING_DEBUG").is_ok() || std::env::var("SPCB_DEBUG").is_ok() {
            let names: Vec<&str> = victims.iter().map(|v| ctx.jobs[*v].name.as_str()).collect();
            eprintln!(
                "ripup-chain depth={} net {} displaces {:?} (budget {} pen {})",
                depth, ctx.jobs[ni].name, names, *budget, pen
            );
        }
        let snapshot = kept.clone();
        for &v in &victims {
            kept[v] = None;
        }
        kept[ni] = Some(ctx.make_route(soft.tracks, soft.vias, soft.used_nodes));
        let mut all_ok = true;
        for &v in &victims {
            if kept[v].is_some() {
                continue;
            }
            if !place_with_ripups(
                ctx,
                v,
                kept,
                history,
                opts,
                soft_pen,
                ws,
                depth - 1,
                budget,
                stack,
            ) {
                all_ok = false;
                break;
            }
        }
        if all_ok && victims.iter().all(|&v| kept[v].is_some()) {
            success = true;
            break;
        }
        *kept = snapshot;
    }
    stack.pop();
    success
}

/// Total routed track length of a net route (mm).
fn net_route_length(route: &NetRoute) -> f64 {
    route
        .tracks
        .iter()
        .flat_map(|t| t.segments())
        .map(|(a, b)| dist(a, b))
        .sum()
}

/// Estimated electrical delay (ps) of a net route using stackup-dependent
/// propagation delay per layer/width plus through-via delay.
fn net_route_delay_ps(
    board: &Board,
    route: &NetRoute,
    impedance: Option<&ImpedanceTarget>,
) -> Option<f64> {
    let mut delay = 0.0f64;
    for t in &route.tracks {
        let (ps_per_mm, _) = match impedance.filter(|imp| imp.layer_index == t.layer) {
            Some(imp) => track_delay_ps_per_mm_with(
                board,
                t.layer,
                t.width,
                imp.dielectric_height_mm,
                imp.dielectric_er,
                imp.copper_thickness_mm,
            )?,
            None => track_delay_ps_per_mm(board, t.layer, t.width)?,
        };
        let len: f64 = t
            .segments()
            .into_iter()
            .map(|(a, b)| dist(a, b))
            .sum();
        delay += len * ps_per_mm;
    }
    let (via_ps, _) = via_delay_ps(board);
    delay += route.vias.len() as f64 * via_ps;
    Some(delay)
}

/// Insert one 45-degree chamfered octilinear meander bump into a grid-aligned
/// straight segment of net `ni` to add at least `need_mm` of length. All new
/// cells (vertical legs, chamfer corners, ridge) must be free for this net
/// (`blocked == 0`), so the bump is clearance-safe by the same guard used by
/// A*. Returns the exact added length in mm, or `None` if no legal bump exists.
fn add_meander(
    ctx: &Ctx,
    ni: usize,
    kept: &mut Vec<Option<NetRoute>>,
    need_mm: f64,
) -> Option<f64> {
    if need_mm <= 0.0 {
        return None;
    }
    let grid = &ctx.grid;
    let g = grid.g;
    let n = grid.n;
    let obs = build_obstacles(ctx, ni, kept);
    // 45-degree chamfered bump with a 2-cell base: added length is
    // (2*h - (4 - 2*sqrt(2))) * grid compared with the straight segment.
    let chamfer_loss = 4.0 - 2.0 * SQRT2;
    let h_cells = ((need_mm / g + chamfer_loss) / 2.0).ceil() as i64;
    if !(1..=500).contains(&h_cells) {
        return None;
    }
    let width_cells: i64 = 2;
    let cols = grid.cols as i64;
    let rows = grid.rows as i64;
    let route = kept[ni].as_ref()?.clone();
    let free = |ix: i64, iy: i64, base: usize| -> bool {
        if ix < 0 || iy < 0 || ix >= cols || iy >= rows {
            return false;
        }
        let idx = base + iy as usize * grid.cols + ix as usize;
        obs.blocked[idx] == 0
    };
    let cell_x = |ix: i64| grid.x0 + (ix as f64 + 0.5) * g;
    let cell_y = |iy: i64| grid.y0 + (iy as f64 + 0.5) * g;

    for t_idx in 0..route.tracks.len() {
        let track = &route.tracks[t_idx];
        let Some(slot) = ctx.slot_of(track.layer) else {
            continue;
        };
        let base = slot * n;
        let pts = &track.points;
        for seg_idx in 0..pts.len().saturating_sub(1) {
            let a = pts[seg_idx];
            let b = pts[seg_idx + 1];
            let horizontal = (a.y - b.y).abs() < 1e-6 && (a.x - b.x).abs() > 1e-6;
            let vertical = (a.x - b.x).abs() < 1e-6 && (a.y - b.y).abs() > 1e-6;
            if !horizontal && !vertical {
                continue;
            }
            let (origin_fixed, fixed) = if horizontal {
                (grid.y0, a.y)
            } else {
                (grid.x0, a.x)
            };
            let fidx_f = (fixed - origin_fixed) / g - 0.5;
            let fidx = fidx_f.round() as i64;
            if (fidx_f - fidx as f64).abs() > 1e-4 {
                continue;
            }
            let (var_a, var_b, origin_var) = if horizontal {
                (a.x, b.x, grid.x0)
            } else {
                (a.y, b.y, grid.y0)
            };
            let vmin = var_a.min(var_b);
            let vmax = var_a.max(var_b);
            let k_min = ((vmin - origin_var) / g - 0.5 - 1e-9).ceil() as i64;
            let k_max = ((vmax - origin_var) / g - 0.5 + 1e-9).floor() as i64;
            if k_max - k_min < width_cells {
                continue;
            }
            for k1 in k_min..=(k_max - width_cells) {
                let k2 = k1 + width_cells;
                for side in [1i64, -1i64] {
                    let ridge = fidx + side * h_cells;
                    let mut ok = true;
                    // Vertical legs (perpendicular to the segment) and ridge.
                    for hstep in 1..=h_cells {
                        let f = fidx + side * hstep;
                        if horizontal {
                            if !free(k1, f, base) || !free(k2, f, base) {
                                ok = false;
                                break;
                            }
                        } else if !free(f, k1, base) || !free(f, k2, base) {
                            ok = false;
                            break;
                        }
                    }
                    if !ok {
                        continue;
                    }
                    for k in (k1 + 1)..k2 {
                        if horizontal {
                            if !free(k, ridge, base) {
                                ok = false;
                                break;
                            }
                        } else if !free(ridge, k, base) {
                            ok = false;
                            break;
                        }
                    }
                    if !ok {
                        continue;
                    }
                    // 45-degree chamfer cells just below the ridge corners.
                    let inner = ridge - side;
                    if horizontal {
                        if !free(k1 + 1, inner, base) || !free(k2 - 1, inner, base) {
                            continue;
                        }
                    } else if !free(inner, k1 + 1, base) || !free(inner, k2 - 1, base) {
                        continue;
                    }
                    // Build the chamfered bump in the direction from a to b:
                    // vertical leg -> 45-degree shoulder -> ridge -> 45-degree
                    // shoulder -> vertical leg.
                    let sh = fidx + side * (h_cells - 1);
                    let (c1, c1_sh, c1_top, c2_top, c2_sh, c2) = if horizontal {
                        (
                            Point2::new(cell_x(k1), cell_y(fidx)),
                            Point2::new(cell_x(k1), cell_y(sh)),
                            Point2::new(cell_x(k1 + 1), cell_y(ridge)),
                            Point2::new(cell_x(k2 - 1), cell_y(ridge)),
                            Point2::new(cell_x(k2), cell_y(sh)),
                            Point2::new(cell_x(k2), cell_y(fidx)),
                        )
                    } else {
                        (
                            Point2::new(cell_x(fidx), cell_y(k1)),
                            Point2::new(cell_x(sh), cell_y(k1)),
                            Point2::new(cell_x(ridge), cell_y(k1 + 1)),
                            Point2::new(cell_x(ridge), cell_y(k2 - 1)),
                            Point2::new(cell_x(sh), cell_y(k2)),
                            Point2::new(cell_x(fidx), cell_y(k2)),
                        )
                    };
                    let forward = var_b > var_a;
                    let inserted = if forward {
                        vec![c1, c1_sh, c1_top, c2_top, c2_sh, c2]
                    } else {
                        vec![c2, c2_sh, c2_top, c1_top, c1_sh, c1]
                    };
                    let mut route_mut = route.clone();
                    let points = &mut route_mut.tracks[t_idx].points;
                    let tail: Vec<Point2> = points.split_off(seg_idx + 1);
                    for &p in &inserted {
                        if points.last().map(|q| dist(*q, p) < 1e-9).unwrap_or(false) {
                            continue;
                        }
                        points.push(p);
                    }
                    // Avoid a zero-length segment when the bump ends exactly
                    // on the original segment endpoint.
                    let mut tail_iter = tail.into_iter();
                    if let Some(first_tail) = tail_iter.next() {
                        let duplicate = points
                            .last()
                            .map(|q| dist(*q, first_tail) < 1e-9)
                            .unwrap_or(false);
                        if !duplicate {
                            points.push(first_tail);
                        }
                    }
                    points.extend(tail_iter);
                    let new_chain: f64 = inserted
                        .windows(2)
                        .map(|w| dist(w[0], w[1]))
                        .sum();
                    let added = (new_chain - dist(c1, c2)).max(0.0);
                    kept[ni] = Some(route_mut);
                    return Some(added);
                }
            }
        }
    }
    None
}

/// Post-route length-group tuning: add 45-degree chamfered meanders to shorter
/// nets of each group so that min-length and skew constraints are met where free
/// space allows. Only accepts bumps that keep group limits (max length/skew) valid.
fn tune_length_groups(
    ctx: &Ctx,
    rules: &RouteRules,
    kept: &mut Vec<Option<NetRoute>>,
) -> Vec<String> {
    let mut notes = Vec::new();
    if rules.length_groups.is_empty() {
        return notes;
    }
    let net_index: HashMap<&str, usize> = ctx
        .jobs
        .iter()
        .enumerate()
        .map(|(i, j)| (j.name.as_str(), i))
        .collect();
    let mut total = 0usize;
    for group in &rules.length_groups {
        let mut ids: Vec<usize> = Vec::new();
        let mut missing = false;
        for name in &group.nets {
            match net_index.get(name.as_str()) {
                Some(&i) if kept[i].is_some() => ids.push(i),
                _ => {
                    missing = true;
                    break;
                }
            }
        }
        if missing || ids.is_empty() {
            continue;
        }
        for _pass in 0..2 {
            let lengths: Vec<(usize, f64)> = ids
                .iter()
                .map(|&i| (i, net_route_length(kept[i].as_ref().unwrap())))
                .collect();
            let max_len = lengths
                .iter()
                .map(|x| x.1)
                .fold(f64::NEG_INFINITY, f64::max);
            let mut target_min = group.min_length_mm.unwrap_or(0.0);
            if let Some(skew) = group.max_skew_mm {
                target_min = target_min.max(max_len - skew);
            }
            if let Some(max_allowed) = group.max_length_mm {
                target_min = target_min.min(max_allowed);
            }
            let mut changed = false;
            for &(i, len) in &lengths {
                let need = target_min - len;
                if need <= 1e-6 {
                    continue;
                }
                let old_route = kept[i].clone();
                let Some(added) = add_meander(ctx, i, kept, need) else {
                    continue;
                };
                let new_len = len + added;
                // Only accept when the group's own limits remain satisfied.
                let mut ok = true;
                if let Some(max_allowed) = group.max_length_mm {
                    if new_len > max_allowed + 1e-6 {
                        ok = false;
                    }
                }
                if let Some(skew) = group.max_skew_mm {
                    let mn = lengths
                        .iter()
                        .map(|&(j, l)| if j == i { new_len } else { l })
                        .fold(f64::INFINITY, f64::min);
                    let mx = lengths
                        .iter()
                        .map(|&(j, l)| if j == i { new_len } else { l })
                        .fold(f64::NEG_INFINITY, f64::max);
                    if mx - mn > skew + 1e-6 {
                        ok = false;
                    }
                }
                if ok {
                    total += 1;
                    changed = true;
                    notes.push(format!(
                        "length tuning: added {:.2} mm meander to {}",
                        added, ctx.jobs[i].name
                    ));
                } else {
                    kept[i] = old_route;
                }
            }
            if !changed {
                break;
            }
        }

        // Delay-aware tuning for groups with max_skew_ps: shorten the delay
        // deficit with 45-degree meanders on the faster net(s), keeping any
        // geometric length/skew limits satisfied as well.
        if let Some(max_skew_ps) = group.max_skew_ps {
            for _pass in 0..2 {
                let delays: Vec<(usize, f64)> = ids
                    .iter()
                    .filter_map(|&i| {
                        kept[i]
                            .as_ref()
                            .and_then(|r| {
                                net_route_delay_ps(
                                    ctx.board,
                                    r,
                                    ctx.jobs[i].rule.impedance.as_ref(),
                                )
                            })
                            .map(|d| (i, d))
                    })
                    .collect();
                if delays.len() < 2 {
                    break;
                }
                let max_delay = delays
                    .iter()
                    .map(|(_, d)| *d)
                    .fold(f64::NEG_INFINITY, f64::max);
                let target_min = max_delay - max_skew_ps;
                let mut changed = false;
                for &(i, delay) in &delays {
                    let need_ps = target_min - delay;
                    if need_ps <= 1e-6 {
                        continue;
                    }
                    let Some(route_ref) = kept[i].as_ref() else {
                        continue;
                    };
                    let old_len = net_route_length(route_ref);
                    if old_len <= 1e-9 {
                        continue;
                    }
                    let ps_per_mm = delay / old_len;
                    if !(ps_per_mm.is_finite() && ps_per_mm > 0.0) {
                        continue;
                    }
                    let need_mm = need_ps / ps_per_mm;
                    let old_route = kept[i].clone();
                    let Some(added) = add_meander(ctx, i, kept, need_mm) else {
                        continue;
                    };
                    let Some(new_delay) = kept[i].as_ref().and_then(|r| {
                        net_route_delay_ps(ctx.board, r, ctx.jobs[i].rule.impedance.as_ref())
                    }) else {
                        kept[i] = old_route;
                        continue;
                    };
                    // Accept a monotonic delay increase that does not overshoot
                    // the slowest net by more than the allowed skew budget.
                    let mut ok = new_delay > delay + 1e-9
                        && new_delay <= max_delay + max_skew_ps + 1e-6;
                    if let Some(max_allowed) = group.max_length_mm {
                        let new_len = kept[i]
                            .as_ref()
                            .map(net_route_length)
                            .unwrap_or(old_len);
                        if new_len > max_allowed + 1e-6 {
                            ok = false;
                        }
                    }
                    if let Some(max_skew) = group.max_skew_mm {
                        let lengths_now: Vec<f64> = ids
                            .iter()
                            .filter_map(|&j| kept[j].as_ref().map(net_route_length))
                            .collect();
                        if lengths_now.len() >= 2 {
                            let mn = lengths_now
                                .iter()
                                .copied()
                                .fold(f64::INFINITY, f64::min);
                            let mx = lengths_now
                                .iter()
                                .copied()
                                .fold(f64::NEG_INFINITY, f64::max);
                            if mx - mn > max_skew + 1e-6 {
                                ok = false;
                            }
                        }
                    }
                    if ok {
                        total += 1;
                        changed = true;
                        notes.push(format!(
                            "length tuning: added {:.2} mm meander to {} (delay tuning)",
                            added, ctx.jobs[i].name
                        ));
                    } else {
                        kept[i] = old_route;
                    }
                }
                if !changed {
                    break;
                }
            }
        }
    }
    if total > 0 {
        notes.push(format!(
            "length tuning inserted {total} meander(s) for length groups"
        ));
    }
    notes
}

// ---------------------------------------------------------------------------
// Public entry point
// ---------------------------------------------------------------------------

pub fn route_board(
    board: &Board,
    rules: &RouteRules,
    opts: &RouteOptions,
) -> Result<RoutePlan, RouterError> {
    let wall_start = Instant::now();
    let attempts = opts.attempts.clamp(1, 16);
    if attempts == 1 {
        let mut plan = route_board_attempt(board, rules, opts)?;
        plan.stats.timings.total_ms = ms_since(wall_start);
        return Ok(plan);
    }
    // Seeded attempts are independent full routings: run them in parallel
    // (capped at 4 concurrent attempts to bound memory) and pick the best in
    // deterministic attempt order. Attempts vary only the seeded net order; the
    // grid offset stays explicit.
    use rayon::prelude::*;
    let run_all = || {
        (0..attempts)
            .into_par_iter()
            .map(|a| {
                let mut o = opts.clone();
                o.seed = opts.seed.wrapping_add(a as u64);
                (a, route_board_attempt(board, rules, &o))
            })
            .collect::<Vec<_>>()
    };
    let results = match rayon::ThreadPoolBuilder::new()
        .num_threads(attempts.min(4))
        .build()
    {
        Ok(pool) => pool.install(run_all),
        Err(_) => run_all(),
    };
    let mut best: Option<(usize, RoutePlan)> = None;
    let mut last_err: Option<RouterError> = None;
    let mut ran = 0usize;
    for (a, res) in results {
        match res {
            Ok(plan) => {
                ran += 1;
                let key = |p: &RoutePlan| {
                    (
                        p.unrouted.len(),
                        p.stats.vias,
                        (p.stats.routed_length_mm * 1000.0).round() as i64,
                    )
                };
                let better = match &best {
                    None => true,
                    Some((_, b)) => key(&plan) < key(b),
                };
                if better {
                    best = Some((a, plan));
                }
            }
            Err(e) => last_err = Some(e),
        }
    }
    let best = best.map(|(_, plan)| plan);
    match best {
        Some(mut plan) => {
            plan.stats.timings.total_ms = ms_since(wall_start);
            if ran > 1 {
                plan.warnings.push(format!(
                    "best of {ran} seeded attempt(s) selected (base seed {})",
                    opts.seed
                ));
            }
            plan.warnings.retain(|w| !w.starts_with("best of "));
            plan.warnings.push(format!(
                "best of {ran} seeded attempt(s) selected (base seed {})",
                opts.seed
            ));
            Ok(plan)
        }
        None => Err(last_err.unwrap_or_else(|| {
            RouterError::NoRoutableNets("all routing attempts failed".into())
        })),
    }
}

fn ms_since(start: Instant) -> f64 {
    ((start.elapsed().as_secs_f64() * 1000.0) * 1000.0).round() / 1000.0
}

fn pad_contains_point(board: &Board, net: &str, layer: usize, p: Point2) -> bool {
    board.pads.iter().any(|pad| {
        pad.net == net
            && pad.layers.contains(&layer)
            && (pad.geometry.contains(p) || pad.geometry.distance_point(p) <= 1e-4)
    })
}

/// Largest copper half-width that keeps segment `a..b` on `layer` clear of all
/// foreign board copper, holes, edges and keepouts for `net`.
fn max_legal_halfwidth_on_segment(
    board: &Board,
    rules: &RouteRules,
    net: &str,
    layer: usize,
    a: Point2,
    b: Point2,
) -> f64 {
    let mut hw = f64::INFINITY;
    let clr = rules.rule(net).clearance_mm;
    let hole_clear = board.rules.hole_clearance;
    let edge_clear = board.rules.copper_edge_clearance;
    if !board.outline.is_empty() {
        hw = hw.min(segment_to_outline_distance(a, b, &board.outline) - edge_clear);
    }
    for pad in &board.pads {
        if pad.net == net {
            continue;
        }
        let pad_clr = if pad.net.is_empty() {
            clr
        } else {
            rules.clearance_between(net, &pad.net)
        };
        if pad.layers.contains(&layer) {
            let d = segment_to_polygon_distance(a, b, &pad.geometry.polygon());
            hw = hw.min(d - pad_clr);
        }
        if pad.drill_mm > 0.0 {
            let c = Point2::new(pad.x, pad.y);
            let d = point_seg_distance(c, a, b);
            hw = hw.min(d - pad.drill_mm * 0.5 - hole_clear);
        }
    }
    for other in &board.tracks {
        if other.net == net || other.layer != layer {
            continue;
        }
        let clr_eff = rules.clearance_between(net, &other.net);
        for (c, d) in other.segments() {
            hw = hw.min(seg_seg_distance(a, b, c, d) - other.width * 0.5 - clr_eff);
        }
    }
    for via in &board.vias {
        if via.net == net {
            continue;
        }
        let vc = Point2::new(via.x, via.y);
        let d = point_seg_distance(vc, a, b);
        if via.layers.contains(&layer) {
            let clr_eff = rules.clearance_between(net, &via.net);
            hw = hw.min(d - via.diameter * 0.5 - clr_eff);
        }
        hw = hw.min(d - via.drill * 0.5 - hole_clear);
    }
    for zone in &board.zones {
        if !zone.keepout || zone.polygon.len() < 3 {
            continue;
        }
        if !zone.layers.is_empty() && !zone.layers.contains(&layer) {
            continue;
        }
        let d = segment_to_polygon_distance(a, b, &zone.polygon);
        hw = hw.min(d);
    }
    hw
}

/// Split pad-exit/entry track segments that cannot carry the full netclass
/// width at a fine-pitch pad into short `pad_entry` stubs narrowed to the
/// largest width that clears neighbouring board copper (per-pin neck-down).
fn apply_pad_entry_stubs(board: &Board, rules: &RouteRules, tracks: &mut Vec<Track>) -> usize {
    let min_w = board.rules.min_track_width.max(1e-3);
    let mut out: Vec<Track> = Vec::with_capacity(tracks.len() + 4);
    let mut stubs = 0usize;
    for track in tracks.drain(..) {
        if track.pad_entry || track.points.len() < 2 {
            out.push(track);
            continue;
        }
        let n = track.points.len();
        let width = track.width;
        // Head stub: consume leading segments starting inside own pads while
        // the full width violates clearance to foreign board copper.
        let mut h = 0usize;
        let mut head_w = width;
        let mut head = false;
        let mut k = 0usize;
        while k + 1 < n && pad_contains_point(board, &track.net, track.layer, track.points[k]) {
            let legal_w = 2.0
                * max_legal_halfwidth_on_segment(
                    board,
                    rules,
                    &track.net,
                    track.layer,
                    track.points[k],
                    track.points[k + 1],
                );
            if legal_w + 1e-6 >= width {
                break;
            }
            let w = ((legal_w - 1e-6) * 100.0).floor() / 100.0;
            if !w.is_finite() || w + 1e-9 < min_w {
                head = false;
                break;
            }
            head_w = head_w.min(w);
            head = true;
            h = k + 1;
            k += 1;
        }
        if !head {
            h = 0;
        }
        // Tail stub (symmetric).
        let mut t = n - 1;
        let mut tail_w = width;
        let mut tail = false;
        let mut j = n - 1;
        while j >= 1 && pad_contains_point(board, &track.net, track.layer, track.points[j]) {
            let legal_w = 2.0
                * max_legal_halfwidth_on_segment(
                    board,
                    rules,
                    &track.net,
                    track.layer,
                    track.points[j - 1],
                    track.points[j],
                );
            if legal_w + 1e-6 >= width {
                break;
            }
            let w = ((legal_w - 1e-6) * 100.0).floor() / 100.0;
            if !w.is_finite() || w + 1e-9 < min_w {
                tail = false;
                break;
            }
            tail_w = tail_w.min(w);
            tail = true;
            t = j - 1;
            j -= 1;
        }
        if !tail {
            t = n - 1;
        }
        if !head && !tail {
            out.push(track);
            continue;
        }
        let push_stub = |out: &mut Vec<Track>, pts: Vec<Point2>, w: f64, uuid: Option<String>, count: &mut usize| {
            out.push(Track {
                net: track.net.clone(),
                layer: track.layer,
                width: w,
                points: pts,
                uuid,
                pad_entry: true,
            });
            *count += 1;
        };
        if t > h {
            let main_pts: Vec<Point2> = track.points[h..=t].to_vec();
            out.push(Track {
                net: track.net.clone(),
                layer: track.layer,
                width,
                points: main_pts,
                uuid: track.uuid.clone(),
                pad_entry: false,
            });
            if head {
                push_stub(&mut out, track.points[0..=h].to_vec(), head_w, None, &mut stubs);
            }
            if tail {
                push_stub(&mut out, track.points[t..n].to_vec(), tail_w, None, &mut stubs);
            }
        } else if head && tail {
            let w = head_w.min(tail_w).min(width);
            push_stub(&mut out, track.points.clone(), w, track.uuid.clone(), &mut stubs);
        } else if head {
            push_stub(&mut out, track.points.clone(), head_w, track.uuid.clone(), &mut stubs);
        } else {
            push_stub(&mut out, track.points.clone(), tail_w, track.uuid.clone(), &mut stubs);
        }
    }
    *tracks = out;
    stubs
}

fn route_board_attempt(
    board: &Board,
    rules: &RouteRules,
    opts: &RouteOptions,
) -> Result<RoutePlan, RouterError> {
    let attempt_start = Instant::now();
    let mut timings = seda_routing_core::RouteTimings::default();
    if !rules.board_revision.is_empty() && rules.board_revision != board.revision {
        return Err(RouterError::RevisionMismatch);
    }
    let signal_layers: Vec<usize> = board
        .copper_layers
        .iter()
        .map(|l| l.stack_index)
        .filter(|i| !rules.plane_layers.contains(i))
        .collect();
    if signal_layers.is_empty() {
        return Err(RouterError::NoSignalLayers);
    }

    let mut notes: Vec<String> = Vec::new();
    let mut stats = seda_routing_core::RouteStats::default();
    let mut unrouted: Vec<UnroutedNet> = Vec::new();

    // Select nets to route.
    let mut jobs: Vec<NetJob> = Vec::new();
    let zone_set: std::collections::BTreeSet<String> = rules
        .zone_nets
        .iter()
        .cloned()
        .collect::<std::collections::BTreeSet<_>>();
    for net in &board.nets {
        let pad_indices: Vec<usize> = board
            .pads
            .iter()
            .enumerate()
            .filter(|(_, p)| p.net == net.name)
            .map(|(i, _)| i)
            .collect();
        if pad_indices.len() < 2 || net.name.starts_with("unconnected-") {
            continue;
        }
        stats.nets_total += 1;
        // Net selection filters: include_nets (non-empty = allow-list) wins
        // over skip_existing so selected nets are re-routed incrementally
        // while every other existing net stays untouched.
        let explicit_include = !opts.include_nets.is_empty();
        if explicit_include && !glob_match_any(&opts.include_nets, &net.name) {
            stats.nets_skipped_filter += 1;
            continue;
        }
        if glob_match_any(&opts.exclude_nets, &net.name) {
            stats.nets_skipped_filter += 1;
            continue;
        }
        if opts.skip_existing
            && !explicit_include
            && (board.tracks.iter().any(|t| t.net == net.name)
                || board.vias.iter().any(|v| v.net == net.name))
        {
            stats.nets_skipped_existing += 1;
            continue;
        }
        if opts.skip_zone_nets && zone_set.contains(&net.name) {
            stats.nets_skipped_zone += 1;
            continue;
        }
        let base_rule = rules.rule(&net.name);
        let allowed_layers: Option<Vec<u8>> = match &base_rule.layers {
            Some(allowed) => {
                let mut flags = vec![0u8; signal_layers.len()];
                for (slot, board_layer) in signal_layers.iter().enumerate() {
                    if allowed.contains(board_layer) {
                        flags[slot] = 1;
                    }
                }
                if !flags.is_empty() && flags.iter().all(|f| *f != 0) {
                    None
                } else {
                    Some(flags)
                }
            }
            None => None,
        };
        let slot_allowed = |slot: usize| -> bool {
            match &allowed_layers {
                Some(flags) => flags.get(slot).copied().unwrap_or(0) != 0,
                None => true,
            }
        };
        let has_signal_pad = pad_indices.iter().any(|i| {
            board.pads[*i].layers.iter().any(|l| {
                signal_layers
                    .iter()
                    .position(|s| s == l)
                    .map(slot_allowed)
                    .unwrap_or(false)
            })
        });
        if !has_signal_pad {
            let any_signal_pad = pad_indices
                .iter()
                .any(|i| board.pads[*i].layers.iter().any(|l| signal_layers.contains(l)));
            if any_signal_pad {
                unrouted.push(UnroutedNet {
                    net: net.name.clone(),
                    reason: "no pad on an allowed routing layer (impedance target layer restriction)"
                        .into(),
                });
            } else {
                stats.nets_skipped_plane += 1;
                unrouted.push(UnroutedNet {
                    net: net.name.clone(),
                    reason: "no pad on a signal layer (pads only on plane layers)".into(),
                });
            }
            continue;
        }
        let mut rule = base_rule.clone();
        if let Some(cap) = opts.max_width_mm {
            if cap > 0.0 && rule.width_mm > cap && !rules.is_neck_down_protected(&net.name) {
                rule.width_mm = cap;
            }
        }
        jobs.push(NetJob {
            name: net.name.clone(),
            rule,
            pads: pad_indices,
            allowed_layers,
        });
    }
    if jobs.is_empty() {
        let hint = if stats.nets_skipped_filter > 0 {
            "; net filter (include_nets/exclude_nets) matched no multi-pad nets to route"
        } else if stats.nets_skipped_existing > 0 {
            "; board appears already routed - pass no_skip_existing=true to re-route existing copper"
        } else {
            ""
        };
        return Err(RouterError::NoRoutableNets(format!(
            "nets={}, skipped_existing={}, skipped_filter={}, skipped_zone={}, skipped_plane={}, unrouted_plane={}{}",
            stats.nets_total,
            stats.nets_skipped_existing,
            stats.nets_skipped_filter,
            stats.nets_skipped_zone,
            stats.nets_skipped_plane,
            unrouted.len(),
            hint
        )));
    }
    if !opts.include_nets.is_empty() || !opts.exclude_nets.is_empty() {
        notes.push(format!(
            "net filter: include=[{}], exclude=[{}]; {} net(s) selected, {} skipped by filter",
            opts.include_nets.join(","),
            opts.exclude_nets.join(","),
            jobs.len(),
            stats.nets_skipped_filter
        ));
    }
    jobs.sort_by(|a, b| {
        b.rule
            .priority
            .cmp(&a.rule.priority)
            .then_with(|| a.name.cmp(&b.name))
    });

    // Choose grid pitch.
    let grid_mm = match opts.grid_mm {
        Some(g) if g > 0.0 && g.is_finite() => g,
        Some(g) => return Err(RouterError::InvalidGrid(g)),
        None => {
            let finest = jobs
                .iter()
                .map(|j| j.rule.width_mm + j.rule.clearance_mm)
                .fold(f64::INFINITY, f64::min);
            let raw = (finest * 0.5).clamp(0.1, 0.25);
            (raw * 100.0).round() / 100.0
        }
    };

    // Grid bounds from the board outline (or pads/tracks when no outline).
    let bbox: [f64; 4] = if !board.outline.is_empty() {
        polygon_bbox(&board.outline[0])
    } else {
        let mut bb = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
        for p in &board.pads {
            let pb = p.geometry.bbox();
            bb[0] = bb[0].min(pb[0]);
            bb[1] = bb[1].min(pb[1]);
            bb[2] = bb[2].max(pb[2]);
            bb[3] = bb[3].max(pb[3]);
        }
        bb
    };
    if !bbox.iter().all(|v| v.is_finite()) {
        return Err(RouterError::InvalidGrid(grid_mm));
    }
    // Lattice offset in grid-cell fractions; the extra cell on the low side
    // keeps the whole outline covered for any offset.
    let ox = opts.grid_offset_cells[0].rem_euclid(1.0) * grid_mm;
    let oy = opts.grid_offset_cells[1].rem_euclid(1.0) * grid_mm;
    let grid_x0 = bbox[0] - grid_mm + ox;
    let grid_y0 = bbox[1] - grid_mm + oy;
    let cols = ((((bbox[2] - bbox[0]) + grid_mm - ox) / grid_mm).ceil() as usize).max(1);
    let rows = ((((bbox[3] - bbox[1]) + grid_mm - oy) / grid_mm).ceil() as usize).max(1);
    let n = cols
        .checked_mul(rows)
        .filter(|v| *v > 0)
        .ok_or(RouterError::InvalidGrid(grid_mm))?;
    let l_count = signal_layers.len();
    let nodes = n.saturating_mul(l_count);
    if nodes > opts.max_cells {
        return Err(RouterError::GridTooLarge {
            nodes,
            limit: opts.max_cells,
        });
    }
    let grid = Grid {
        x0: grid_x0,
        y0: grid_y0,
        g: grid_mm,
        cols,
        rows,
        n,
    };

    // Precompute board mask and edge distance per cell.
    let mut inside = vec![0u8; n];
    let mut edge_dist = vec![f32::MAX; n];
    let has_outline = !board.outline.is_empty();
    for iy in 0..rows {
        for ix in 0..cols {
            let c = grid.center(ix, iy);
            let cell = iy * cols + ix;
            if point_in_board(c, &board.outline) {
                inside[cell] = 1;
            }
            if has_outline {
                edge_dist[cell] = distance_to_outline(c, &board.outline) as f32;
            }
        }
    }

    // Differential-pair follower map: N net -> (P job index, resolved gap).
    let mut partner: Vec<Option<(usize, f64)>> = vec![None; jobs.len()];
    if !rules.diff_pairs.is_empty() {
        let job_index: HashMap<&str, usize> = jobs
            .iter()
            .enumerate()
            .map(|(i, j)| (j.name.as_str(), i))
            .collect();
        for pair in &rules.diff_pairs {
            if let (Some(&pi), Some(&ni)) = (
                job_index.get(pair.p_net.as_str()),
                job_index.get(pair.n_net.as_str()),
            ) {
                partner[ni] = Some((pi, pair.gap_mm));
            }
        }
    }
    let r_count = jobs.len();
    let replaced_nets: std::collections::BTreeSet<String> =
        jobs.iter().map(|j| j.name.clone()).collect();
    let plane_cover = build_plane_cover_mask(
        board,
        rules,
        &grid,
        &signal_layers,
        opts.avoid_plane_voids,
    );
    let ctx = Ctx {
        board,
        rules,
        grid,
        signal_layers,
        jobs,
        inside: &inside,
        edge_dist: &edge_dist,
        partner: &partner,
        crosstalk: &rules.crosstalk,
        replaced_nets: &replaced_nets,
        plane_cover: &plane_cover,
        avoid_plane_voids: opts.avoid_plane_voids,
        opts,
        pth_transitions: opts.pth_transitions,
        static_obstacles: RefCell::new((0..r_count).map(|_| None).collect()),
        route_masks: RefCell::new(HashMap::new()),
        next_route_id: Cell::new(1),
    };
    notes.push(format!(
        "grid {:.3} mm, {} x {} cells, {} signal layer(s), {} net(s) queued",
        ctx.grid.g, cols, rows, l_count, r_count
    ));

    timings.setup_ms = ms_since(attempt_start);
    let stage_start = Instant::now();

    // Negotiated-congestion passes (PathFinder-style). Every pass reroutes every
    // net against the other nets' current copper, paying a present-congestion
    // penalty when crossing it. Cells where conflicts occur accumulate history
    // cost, and conflicted nets get priority in the next pass's net order.
    let mut done: Vec<Option<NetRoute>> = vec![None; r_count];
    let mut history = vec![0.0f32; l_count * n];
    let mut ws = AStarWorkspace::new(l_count * n);
    let mut last_reason: HashMap<usize, String> = HashMap::new();
    let mut passes = 0usize;
    let mut conflicted = vec![false; r_count];
    // Seeded tie-break within the same priority so different seeds explore
    // different net orders (and the caller can request multiple attempts).
    let tie_key = |name: &str| -> u64 {
        let mut h = opts.seed.wrapping_mul(0x9E3779B97F4A7C15) ^ 0xCBF29CE484222325;
        for b in name.bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001B3);
        }
        // splitmix64 finalizer
        let mut x = h;
        x ^= x >> 30;
        x = x.wrapping_mul(0xBF58476D1CE4E5B9);
        x ^= x >> 27;
        x = x.wrapping_mul(0x94D049BB133111EB);
        x ^ (x >> 31)
    };
    let base_order: Vec<usize> = {
        let mut o: Vec<usize> = (0..r_count).collect();
        let keys: Vec<u64> = ctx.jobs.iter().map(|j| tie_key(&j.name)).collect();
        o.sort_by(|a, b| {
            ctx.jobs[*b]
                .rule
                .priority
                .cmp(&ctx.jobs[*a].rule.priority)
                .then_with(|| keys[*a].cmp(&keys[*b]))
        });
        o
    };
    let mut rank = vec![0usize; r_count];
    for (pos, &ni) in base_order.iter().enumerate() {
        rank[ni] = pos;
    }

    for pass in 0..opts.max_iterations.max(1) {
        passes += 1;
        let mut order: Vec<usize> = base_order.clone();
        if pass > 0 {
            order.sort_by(|a, b| {
                conflicted[*b]
                    .cmp(&conflicted[*a])
                    .then_with(|| rank[*a].cmp(&rank[*b]))
            });
        }
        let mut next_conflicted = vec![false; r_count];
        let mut failed = false;
        let soft_pen = (opts.soft_penalty * (1.0 + opts.present_growth * pass as f64)) as f32;
        for &ni in &order {
            done[ni] = None; // reroute this net from scratch
            let obs = build_obstacles(&ctx, ni, &done);
            match route_net(&ctx, ni, &obs, &history, true, soft_pen, opts, &mut ws) {
                Ok(routed) => {
                    last_reason.remove(&ni);
                    if !routed.conflict_nodes.is_empty() {
                        next_conflicted[ni] = true;
                        for node in &routed.conflict_nodes {
                            let idx = *node as usize;
                            if idx < history.len() {
                                history[idx] += opts.history_increment as f32;
                            }
                        }
                    }
                    done[ni] =
                        Some(ctx.make_route(routed.tracks, routed.vias, routed.used_nodes));
                }
                Err(reason) => {
                    last_reason.insert(ni, reason);
                    next_conflicted[ni] = true;
                    failed = true;
                }
            }
        }
        conflicted = next_conflicted;
        if !failed && !conflicted.iter().any(|c| *c) {
            break;
        }
    }

    timings.congestion_ms = ms_since(stage_start);
    let stage_start = Instant::now();

    // Legalization: keep conflict-free routes greedily by priority; then try a
    // hard reroute of each dropped net against the already-kept set.
    let mut kept: Vec<Option<NetRoute>> = vec![None; r_count];
    let mut dropped: Vec<usize> = Vec::new();
    let mut ripped = 0usize;
    for &ni in &base_order {
        let Some(route) = done[ni].take() else {
            continue;
        };
        let obs = build_obstacles(&ctx, ni, &kept);
        let conflicts_with_kept = route.used_nodes.iter().any(|node| {
            let idx = *node as usize;
            idx < obs.blocked.len() && obs.blocked[idx] != 0 && obs.owner[idx] >= 0
        });
        if conflicts_with_kept {
            ripped += 1;
            dropped.push(ni);
        } else {
            kept[ni] = Some(route);
        }
    }
    for ni in dropped {
        let obs = build_obstacles(&ctx, ni, &kept);
        match route_net(&ctx, ni, &obs, &history, false, 0.0, opts, &mut ws) {
            Ok(routed) => {
                last_reason.remove(&ni);
                kept[ni] =
                    Some(ctx.make_route(routed.tracks, routed.vias, routed.used_nodes));
            }
            Err(reason) => {
                last_reason.insert(ni, format!("congestion cleanup: {reason}"));
            }
        }
    }

    // Partial net retention: a multi-pad net that still cannot be completed keeps the
    // connected subset of copper instead of being discarded entirely; it is still reported
    // as unrouted with the missing pad id.
    let partial_history = vec![0.0f32; l_count * n];
    let mut partial_missing: Vec<Option<String>> = vec![None; r_count];
    let mut partial_nets = 0usize;
    for &ni in &base_order {
        if kept[ni].is_some() {
            continue;
        }
        let obs = build_obstacles(&ctx, ni, &kept);
        if let Ok((routed, missing)) = route_net_partial(
            &ctx,
            ni,
            &obs,
            &partial_history,
            false,
            0.0,
            opts,
            &mut ws,
        ) {
            if let Some(missing) = missing {
                if !routed.tracks.is_empty() {
                    last_reason.insert(
                        ni,
                        format!(
                            "congestion cleanup: partial route kept (connected subset), no path to pad {missing}"
                        ),
                    );
                    kept[ni] =
                        Some(ctx.make_route(routed.tracks, routed.vias, routed.used_nodes));
                    partial_missing[ni] = Some(missing);
                    partial_nets += 1;
                }
            }
        }
    }
    if partial_nets > 0 {
        notes.push(format!(
            "partial net retention: kept connected copper for {partial_nets} unrouted net(s)"
        ));
    }

    timings.legalization_ms = ms_since(stage_start);
    let stage_start = Instant::now();

    // Targeted legal repair with a bounded recursive rip-up chain: a missing
    // net's soft path may displace several kept nets; each displaced net is
    // re-placed recursively (depth-limited, budgeted) and the whole trial is
    // reverted unless every displaced net ends up placed again.
    let repair_pen = (opts.soft_penalty * 2.0) as f32;
    let repair_history = vec![0.0f32; l_count * n];
    let mut repair_opts = opts.clone();
    repair_opts.history_weight = 0.0; // repair_history is all zero
    let mut repairs_accepted = 0usize;
    for _round in 0..3 {
        let mut changed = false;
        let missing: Vec<usize> = base_order
            .iter()
            .copied()
            .filter(|&ni| kept[ni].is_none())
            .collect();
        for ni in missing {
            if kept[ni].is_some() {
                continue;
            }
            let mut budget = 48usize;
            let mut stack: Vec<usize> = Vec::new();
            if place_with_ripups(
                &ctx,
                ni,
                &mut kept,
                &repair_history,
                &repair_opts,
                repair_pen,
                &mut ws,
                4,
                &mut budget,
                &mut stack,
            ) {
                last_reason.remove(&ni);
                repairs_accepted += 1;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    if repairs_accepted > 0 {
        for &ni in &base_order {
            if kept[ni].is_some() {
                last_reason.remove(&ni);
            }
        }
        notes.push(format!(
            "legal repair chain placed {repairs_accepted} net(s) by recursive rip-up"
        ));
    }

    timings.repair_ms = ms_since(stage_start);
    let stage_start = Instant::now();

    // Post-route via/length cleanup (after repair so it cannot disturb the
    // recovery dynamics): re-route nets that still use vias with a much higher
    // via cost against the kept set and keep the new route only when it is
    // legal and has fewer vias (or equal vias and shorter length).
    let route_length = |r: &NetRoute| -> f64 {
        r.tracks
            .iter()
            .flat_map(|t| t.segments())
            .map(|(a, b)| dist(a, b))
            .sum()
    };
    let zero_history = vec![0.0f32; l_count * n];
    let mut cleanup_opts = opts.clone();
    cleanup_opts.via_cost = opts.via_cost * 3.0;
    cleanup_opts.history_weight = 0.0;
    let mut via_targets: Vec<usize> = (0..r_count)
        .filter(|&i| kept[i].as_ref().map(|r| !r.vias.is_empty()).unwrap_or(false))
        .collect();
    via_targets.sort_by(|a, b| {
        let va = kept[*a].as_ref().map(|r| r.vias.len()).unwrap_or(0);
        let vb = kept[*b].as_ref().map(|r| r.vias.len()).unwrap_or(0);
        vb.cmp(&va)
            .then_with(|| ctx.jobs[*a].name.cmp(&ctx.jobs[*b].name))
    });
    let mut vias_saved = 0usize;
    let mut total_cleanup_accepts = 0usize;
    // Two passes: routing one net differently can open space for another.
    for _pass in 0..2 {
        let mut pass_accepts = 0usize;
        for ni in via_targets.iter().copied() {
            if kept[ni].is_none() || partial_missing[ni].is_some() {
                continue;
            }
            let Some(old) = kept[ni].take() else {
                continue;
            };
            let obs = build_obstacles(&ctx, ni, &kept);
            let mut accepted = false;
            if let Ok(r) =
                route_net(&ctx, ni, &obs, &zero_history, false, 0.0, &cleanup_opts, &mut ws)
            {
                let old_v = old.vias.len();
                let new_v = r.vias.len();
                let old_len = route_length(&old);
                let new_len = r
                    .tracks
                    .iter()
                    .flat_map(|t| t.segments())
                    .map(|(a, b)| dist(a, b))
                    .sum::<f64>();
                if new_v < old_v || (new_v == old_v && new_len + 1e-6 < old_len) {
                    vias_saved += old_v.saturating_sub(new_v);
                    kept[ni] = Some(ctx.make_route(r.tracks, r.vias, r.used_nodes));
                    accepted = true;
                    pass_accepts += 1;
                }
            }
            if !accepted {
                kept[ni] = Some(old);
            }
        }
        total_cleanup_accepts += pass_accepts;
        if pass_accepts == 0 {
            break;
        }
    }
    if vias_saved > 0 || total_cleanup_accepts > 0 {
        notes.push(format!(
            "via/length cleanup saved {vias_saved} via(s) in {total_cleanup_accepts} net update(s) without adding unrouted nets"
        ));
    }

    timings.cleanup_ms = ms_since(stage_start);
    let stage_start = Instant::now();

    // Post-route length-group tuning (meanders in free grid cells).
    notes.extend(tune_length_groups(&ctx, rules, &mut kept));

    timings.length_tuning_ms = ms_since(stage_start);
    let stage_start = Instant::now();

    // Collect final routing.
    let mut tracks: Vec<Track> = Vec::new();
    let mut vias: Vec<Via> = Vec::new();
    for (i, route) in kept.iter().enumerate() {
        match route {
            Some(r) => {
                tracks.extend(r.tracks.iter().cloned());
                vias.extend(r.vias.iter().cloned());
                if let Some(missing) = partial_missing.get(i).and_then(|m| m.as_ref()) {
                    let reason = last_reason.get(&i).cloned().unwrap_or_else(|| {
                        format!(
                            "partial route kept (connected subset), no path to pad {missing}"
                        )
                    });
                    unrouted.push(UnroutedNet {
                        net: ctx.jobs[i].name.clone(),
                        reason,
                    });
                } else {
                    stats.nets_routed += 1;
                }
            }
            None => {
                let reason = last_reason.get(&i).cloned().unwrap_or_else(|| {
                    "ripped up by congestion arbitration and not rerouted within the pass limit"
                        .into()
                });
                unrouted.push(UnroutedNet {
                    net: ctx.jobs[i].name.clone(),
                    reason,
                });
            }
        }
    }
    // Guard against identical same-net vias emitted more than once (e.g. a
    // multi-pad tree reusing a layer transition cell). Validation treats
    // overlapping drills as a hole violation even on the same net.
    let mut seen_vias: std::collections::BTreeSet<(String, i64, i64, i64, i64)> =
        std::collections::BTreeSet::new();
    vias.retain(|v| {
        seen_vias.insert((
            v.net.clone(),
            (v.x * 1e6).round() as i64,
            (v.y * 1e6).round() as i64,
            (v.diameter * 1e6).round() as i64,
            (v.drill * 1e6).round() as i64,
        ))
    });
    // Per-pin neck-down: narrow only the short pad-exit/entry stub when the
    // full netclass width cannot clear fine-pitch neighbouring pads/copper.
    let stub_count = apply_pad_entry_stubs(board, rules, &mut tracks);
    if stub_count > 0 {
        notes.push(format!(
            "pad-entry neck-down: {stub_count} narrowed stub track(s) at fine-pitch pads"
        ));
    }
    let stitch_count = if opts.auto_stitch_vias {
        add_stitching_vias(
            board,
            rules,
            &ctx.grid,
            &tracks,
            &mut vias,
            ctx.replaced_nets,
            opts.allow_via_in_pad,
        )
    } else {
        0
    };
    if stitch_count > 0 {
        notes.push(format!(
            "auto stitching: {stitch_count} plane return via(s) added near critical-net vias"
        ));
    }
    stats.nets_unrouted = unrouted.len();
    stats.tracks = tracks.len();
    stats.vias = vias.len();
    stats.routed_length_mm = tracks
        .iter()
        .flat_map(|t| t.segments())
        .map(|(a, b)| dist(a, b))
        .sum();
    for t in &tracks {
        let len: f64 = t.segments().into_iter().map(|(a, b)| dist(a, b)).sum();
        *stats.net_lengths_mm.entry(t.net.clone()).or_insert(0.0) += len;
    }
    for v in &mut stats.net_lengths_mm.values_mut() {
        *v = (*v * 1000.0).round() / 1000.0;
    }
    stats.passes = passes;
    stats.ripped = ripped;
    stats.grid_cells = nodes;
    if !unrouted.is_empty() {
        notes.push(format!(
            "{} net(s) not fully routed; see unrouted[]",
            unrouted.len()
        ));
    }
    timings.finalize_ms = ms_since(stage_start);
    timings.attempt_ms = ((timings.setup_ms
        + timings.congestion_ms
        + timings.legalization_ms
        + timings.repair_ms
        + timings.cleanup_ms
        + timings.length_tuning_ms
        + timings.finalize_ms)
        * 1000.0)
        .round()
        / 1000.0;
    timings.total_ms = ms_since(attempt_start);
    stats.timings = timings;

    Ok(RoutePlan {
        schema: SCHEMA_VERSION.to_string(),
        board_revision: board.revision.clone(),
        seed: opts.seed,
        grid_mm,
        signal_layers: ctx.signal_layers.clone(),
        replaced_nets: ctx.replaced_nets.iter().cloned().collect(),
        tracks,
        vias,
        unrouted,
        stats,
        warnings: notes,
    })
}
