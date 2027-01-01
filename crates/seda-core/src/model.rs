//! Serializable data model for sEDA projects, libraries, schematics and PCB CAD.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::geom::{polygon_bbox, rotate_ccw, Point2};
use crate::{PART_SCHEMA, SCHEMA_VERSION};

fn schema_default() -> String {
    SCHEMA_VERSION.to_string()
}
fn part_schema_default() -> String {
    PART_SCHEMA.to_string()
}
fn default_true() -> bool {
    true
}
fn default_one() -> u32 {
    1
}
pub fn default_pad_shape() -> PadShape {
    PadShape::Rect
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    #[default]
    Top,
    Bottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PadShape {
    Circle,
    #[default]
    Rect,
    Oval,
    RoundRect,
}

/// Copper polygon for a pad of the given shape/rotation (screen coordinates, Y down).
/// Circle returns a 12-gon; Oval is a stadium (semicircular ends); RoundRect has rounded
/// corners with radius = `ratio.clamp(0, 0.5) * min(width, height)`.
pub fn pad_shape_polygon(
    center: Point2,
    width: f64,
    height: f64,
    rotation_deg: f64,
    shape: PadShape,
    roundrect_ratio: f64,
) -> Vec<Point2> {
    let xf = |local: Point2| rotate_ccw(local, rotation_deg).add(center);
    let w = width.max(0.0);
    let h = height.max(0.0);
    match shape {
        PadShape::Circle => {
            let r = w.min(h) / 2.0;
            (0..12)
                .map(|i| {
                    let a = i as f64 * std::f64::consts::TAU / 12.0;
                    xf(Point2::new(r * a.cos(), r * a.sin()))
                })
                .collect()
        }
        PadShape::Rect => crate::geom::rect_polygon(center.x, center.y, w, h, rotation_deg),
        PadShape::Oval => {
            let mut pts: Vec<Point2> = Vec::with_capacity(20);
            let steps = 6usize;
            if w >= h {
                let r = h / 2.0;
                let half = (w - h) / 2.0;
                // right semicircle from -90deg to +90deg
                for i in 0..=steps {
                    let a = -std::f64::consts::FRAC_PI_2 + std::f64::consts::PI * i as f64 / steps as f64;
                    pts.push(xf(Point2::new(half + r * a.cos(), r * a.sin())));
                }
                // left semicircle from +90deg to +270deg
                for i in 0..=steps {
                    let a = std::f64::consts::FRAC_PI_2 + std::f64::consts::PI * i as f64 / steps as f64;
                    pts.push(xf(Point2::new(-half + r * a.cos(), r * a.sin())));
                }
            } else {
                let r = w / 2.0;
                let half = (h - w) / 2.0;
                // bottom semicircle from 0deg to 180deg
                for i in 0..=steps {
                    let a = std::f64::consts::PI * i as f64 / steps as f64;
                    pts.push(xf(Point2::new(r * a.cos(), half + r * a.sin())));
                }
                // top semicircle from 180deg to 360deg
                for i in 0..=steps {
                    let a = std::f64::consts::PI + std::f64::consts::PI * i as f64 / steps as f64;
                    pts.push(xf(Point2::new(r * a.cos(), -half + r * a.sin())));
                }
            }
            pts
        }
        PadShape::RoundRect => {
            let r = roundrect_ratio.clamp(0.0, 0.5) * w.min(h);
            if r <= 1e-6 || w <= 2.0 * r + 1e-9 || h <= 2.0 * r + 1e-9 {
                // Degenerate roundrect behaves like a rect; tiny radius fall back to rect too.
                if r * 2.0 >= w.min(h) {
                    let rr = w.min(h) / 2.0;
                    // stadium when the ratio is 0.5 (capsule)
                    let hh = h / 2.0;
                    let mut pts = Vec::new();
                    let steps = 6usize;
                    if w >= h {
                        let half = (w - h) / 2.0;
                        for i in 0..=steps {
                            let a = -std::f64::consts::FRAC_PI_2 + std::f64::consts::PI * i as f64 / steps as f64;
                            pts.push(xf(Point2::new(half + rr * a.cos(), rr * a.sin())));
                        }
                        for i in 0..=steps {
                            let a = std::f64::consts::FRAC_PI_2 + std::f64::consts::PI * i as f64 / steps as f64;
                            pts.push(xf(Point2::new(-half + rr * a.cos(), rr * a.sin())));
                        }
                    } else {
                        for i in 0..=steps {
                            let a = std::f64::consts::PI * i as f64 / steps as f64;
                            pts.push(xf(Point2::new(rr * a.cos(), hh - rr + rr * a.sin())));
                        }
                        for i in 0..=steps {
                            let a = std::f64::consts::PI + std::f64::consts::PI * i as f64 / steps as f64;
                            pts.push(xf(Point2::new(rr * a.cos(), -(hh - rr) + rr * a.sin())));
                        }
                    }
                    return pts;
                }
                return crate::geom::rect_polygon(center.x, center.y, w, h, rotation_deg);
            }
            let hw = w / 2.0;
            let hh = h / 2.0;
            let corners = [
                (hw - r, -hh + r, -std::f64::consts::FRAC_PI_2), // top-right
                (hw - r, hh - r, 0.0),                           // bottom-right
                (-hw + r, hh - r, std::f64::consts::FRAC_PI_2),  // bottom-left
                (-hw + r, -hh + r, std::f64::consts::PI),        // top-left
            ];
            let steps = 5usize;
            let mut pts = Vec::with_capacity(4 * (steps + 1));
            for (cx, cy, start) in corners {
                for i in 0..=steps {
                    let a = start + std::f64::consts::FRAC_PI_2 * i as f64 / steps as f64;
                    pts.push(xf(Point2::new(cx + r * a.cos(), cy + r * a.sin())));
                }
            }
            pts
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PinType {
    Input,
    Output,
    Bidirectional,
    TriState,
    #[default]
    Passive,
    Free,
    Unspecified,
    PowerIn,
    PowerOut,
    OpenCollector,
    OpenEmitter,
    NoConnect,
}

impl PinType {
    pub fn kicad_name(self) -> &'static str {
        match self {
            PinType::Input => "input",
            PinType::Output => "output",
            PinType::Bidirectional => "bidirectional",
            PinType::TriState => "tri_state",
            PinType::Passive => "passive",
            PinType::Free => "free",
            PinType::Unspecified => "unspecified",
            PinType::PowerIn => "power_in",
            PinType::PowerOut => "power_out",
            PinType::OpenCollector => "open_collector",
            PinType::OpenEmitter => "open_emitter",
            PinType::NoConnect => "no_connect",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LabelKind {
    #[default]
    Local,
    Global,
    Power,
}

// ---------------------------------------------------------------------------
// Library types
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PinDef {
    pub number: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub electrical_type: PinType,
    /// Connection endpoint in symbol-local coordinates (mm).
    pub x: f64,
    pub y: f64,
    /// Visible pin length toward the body (mm).
    #[serde(default)]
    pub length: f64,
    /// Direction the pin points from its endpoint toward the body:
    /// 0 = right, 90 = down, 180 = left, 270 = up.
    #[serde(default)]
    pub orientation: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SymbolDef {
    /// Body rectangle `[min_x, min_y, max_x, max_y]` in symbol-local coordinates.
    pub body_rect: [f64; 4],
    pub pins: Vec<PinDef>,
    #[serde(default = "default_one")]
    pub units: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PinWorld {
    pub number: String,
    pub name: String,
    pub electrical_type: PinType,
    pub x: f64,
    pub y: f64,
}

/// Convert a symbol-local coordinate (KiCad library convention, Y up) into a
/// sheet displacement (Y down) rotated by `rotation` degrees CCW on screen.
pub fn symbol_local_to_sheet(x: f64, y: f64, rotation: f64) -> Point2 {
    rotate_ccw(Point2::new(x, -y), rotation)
}

impl SymbolDef {
    pub fn pin_world(&self, sym: &SchSymbol) -> Vec<PinWorld> {
        self.pins
            .iter()
            .map(|pin| {
                let r = symbol_local_to_sheet(pin.x, pin.y, sym.rotation);
                PinWorld {
                    number: pin.number.clone(),
                    name: pin.name.clone(),
                    electrical_type: pin.electrical_type,
                    x: sym.x + r.x,
                    y: sym.y + r.y,
                }
            })
            .collect()
    }
}

impl PinDef {
    /// Sheet-space displacement from the pin connection endpoint toward the body.
    pub fn toward_body_world_delta(&self, rotation: f64) -> Point2 {
        let rad = self.orientation.to_radians();
        // Library convention is Y up; rotate into sheet (Y down) then apply symbol rotation.
        let lib_delta = Point2::new(rad.cos() * self.length, rad.sin() * self.length);
        rotate_ccw(Point2::new(lib_delta.x, -lib_delta.y), rotation)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FootprintPadSide {
    #[default]
    Top,
    Bottom,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FootprintPadDef {
    pub number: String,
    #[serde(default)]
    pub name: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    #[serde(default = "default_pad_shape")]
    pub shape: PadShape,
    #[serde(default)]
    pub smd: bool,
    #[serde(default)]
    pub drill_mm: f64,
    #[serde(default = "default_true")]
    pub plated: bool,
    /// SMD copper side for a top-side footprint definition (THT pads ignore this).
    #[serde(default)]
    pub layer: FootprintPadSide,
    #[serde(default)]
    pub rotation: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BodyKind3d {
    #[default]
    Box,
    Chip,
    Led,
    Ic,
    Header,
    Usbc,
    Cylinder,
}

/// Procedural 3D body description for a footprint. Used by the 3D preview
/// renderer when no external STL/OBJ mesh is supplied via `FootprintDef.model`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Body3dDef {
    #[serde(default)]
    pub kind: BodyKind3d,
    /// Body dimensions in footprint-local coordinates `[x, y, z]` in mm.
    pub size_mm: [f64; 3],
    /// Body centre offset from the footprint origin `[x, y]` in mm.
    #[serde(default)]
    pub offset_mm: [f64; 2],
    /// Optional body colour `#rrggbb`.
    #[serde(default)]
    pub color: Option<String>,
    /// Pin count hint (used by the header body kind for the plastic base length).
    #[serde(default)]
    pub pins: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FootprintDef {
    pub id: String,
    pub package: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub default: bool,
    pub pads: Vec<FootprintPadDef>,
    /// Convex courtyard polygon in footprint-local coordinates; empty = computed
    /// from the pad bounding box plus a small margin.
    #[serde(default)]
    pub courtyard: Vec<Point2>,
    /// Pin number -> pad numbers. Empty map means pin number == pad number.
    #[serde(default)]
    pub pin_map: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub height_mm: f64,
    /// Optional procedural 3D body model (`body` JSON block).
    #[serde(default)]
    pub body: Option<Body3dDef>,
    /// Optional external 3D mesh path (ASCII/binary STL or OBJ, units mm,
    /// origin at footprint origin, z=0 at board top). Relative paths are
    /// resolved against the project directory, then the library file directory.
    #[serde(default)]
    pub model: Option<String>,
    /// Scale factor applied to the external 3D mesh (default 1.0).
    #[serde(default)]
    pub model_scale: Option<f64>,
    /// Non-uniform 3D model scale `[x, y, z]` (overrides `model_scale` when present).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_scale_xyz: Option<[f64; 3]>,
    /// 3D model local offset `[x, y, z]` in mm.
    #[serde(default)]
    pub model_offset: [f64; 3],
    /// 3D model local rotation `[x, y, z]` in degrees.
    #[serde(default)]
    pub model_rotation: [f64; 3],
    /// True for schematic-import placeholder footprints (pads mirror symbol pins only);
    /// `board sync` preserves the existing board pads instead of applying these placeholders.
    #[serde(default)]
    pub placeholder: bool,
}

impl FootprintDef {
    pub fn courtyard_or_bbox(&self) -> Vec<Point2> {
        if self.courtyard.len() >= 3 {
            return self.courtyard.clone();
        }
        let mut minx = f64::INFINITY;
        let mut miny = f64::INFINITY;
        let mut maxx = f64::NEG_INFINITY;
        let mut maxy = f64::NEG_INFINITY;
        for p in &self.pads {
            minx = minx.min(p.x - p.width / 2.0);
            maxx = maxx.max(p.x + p.width / 2.0);
            miny = miny.min(p.y - p.height / 2.0);
            maxy = maxy.max(p.y + p.height / 2.0);
        }
        if !minx.is_finite() {
            minx = -2.0;
            miny = -2.0;
            maxx = 2.0;
            maxy = 2.0;
        }
        let m = 0.25;
        vec![
            Point2::new(minx - m, miny - m),
            Point2::new(maxx + m, miny - m),
            Point2::new(maxx + m, maxy + m),
            Point2::new(minx - m, maxy + m),
        ]
    }

    pub fn pads_for_pin(&self, pin: &str) -> Vec<String> {
        if let Some(v) = self.pin_map.get(pin) {
            return v.clone();
        }
        if self.pads.iter().any(|p| p.number == pin) {
            vec![pin.to_string()]
        } else {
            Vec::new()
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SourcingInfo {
    #[serde(default)]
    pub distributor: String,
    #[serde(default)]
    pub sku: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub stock: Option<u64>,
    #[serde(default)]
    pub unit_price: Option<f64>,
    #[serde(default)]
    pub currency: String,
    #[serde(default)]
    pub verified: bool,
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ElectricalInfo {
    #[serde(default)]
    pub voltage_max_v: Option<f64>,
    #[serde(default)]
    pub current_max_a: Option<f64>,
    #[serde(default)]
    pub power_w: Option<f64>,
    #[serde(default)]
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PartDef {
    #[serde(default = "part_schema_default")]
    pub schema: String,
    /// Stable library part identifier, e.g. `R_0603`.
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub mpn: String,
    #[serde(default)]
    pub manufacturer: String,
    #[serde(default)]
    pub datasheet: String,
    #[serde(default)]
    pub lifecycle: String,
    #[serde(default)]
    pub ref_prefix: String,
    #[serde(default = "default_true")]
    pub in_bom: bool,
    #[serde(default = "default_true")]
    pub on_board: bool,
    #[serde(default)]
    pub tags: Vec<String>,
    pub symbol: SymbolDef,
    #[serde(default)]
    pub footprints: Vec<FootprintDef>,
    #[serde(default)]
    pub default_footprint: Option<String>,
    #[serde(default)]
    pub electrical: ElectricalInfo,
    #[serde(default)]
    pub sourcing: Vec<SourcingInfo>,
    #[serde(default)]
    pub alternates: Vec<String>,
    #[serde(default)]
    pub notes: Vec<String>,
}

impl PartDef {
    pub fn default_footprint(&self) -> Option<&FootprintDef> {
        if let Some(id) = &self.default_footprint {
            if let Some(f) = self.footprints.iter().find(|f| &f.id == id) {
                return Some(f);
            }
        }
        self.footprints
            .iter()
            .find(|f| f.default)
            .or_else(|| self.footprints.first())
    }

    pub fn footprint(&self, id: &str) -> Option<&FootprintDef> {
        if id.is_empty() {
            self.default_footprint()
        } else {
            self.footprints.iter().find(|f| f.id == id)
        }
    }

    pub fn sourcing_verified(&self) -> bool {
        self.sourcing.iter().any(|s| s.verified)
    }

    pub fn package_summary(&self) -> String {
        self.footprints
            .iter()
            .map(|f| f.package.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    }
}

// ---------------------------------------------------------------------------
// Schematic types
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SchSymbol {
    pub id: String,
    pub part_id: String,
    pub reference: String,
    #[serde(default)]
    pub value: String,
    /// Footprint variant id; empty = library default.
    #[serde(default)]
    pub footprint_id: String,
    pub x: f64,
    pub y: f64,
    #[serde(default)]
    pub rotation: f64,
    #[serde(default = "default_one")]
    pub unit: u32,
    #[serde(default)]
    pub dnp: bool,
    #[serde(default)]
    pub locked: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SchWire {
    pub id: String,
    pub points: Vec<Point2>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetLabel {
    pub id: String,
    pub name: String,
    pub x: f64,
    pub y: f64,
    #[serde(default)]
    pub rotation: f64,
    #[serde(default)]
    pub kind: LabelKind,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SchText {
    pub id: String,
    pub text: String,
    pub x: f64,
    pub y: f64,
    #[serde(default)]
    pub rotation: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Schematic {
    #[serde(default)]
    pub symbols: Vec<SchSymbol>,
    #[serde(default)]
    pub wires: Vec<SchWire>,
    #[serde(default)]
    pub junctions: Vec<Point2>,
    #[serde(default)]
    pub labels: Vec<NetLabel>,
    #[serde(default)]
    pub no_connects: Vec<Point2>,
    #[serde(default)]
    pub texts: Vec<SchText>,
    /// Functional block frames (Power, Controller, Indicators, ...) drawn on the sheet.
    #[serde(default)]
    pub blocks: Vec<SchBlock>,
}

/// A functional block region on the schematic sheet (build 63+).
///
/// The rectangle `(x, y, w, h)` is in schematic sheet coordinates (mm, Y down); renderers
/// draw a titled frame at that rectangle. `symbols` lists the reference designators that
/// belong to the block (used for organization, highlighting and block bounding boxes).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SchBlock {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
    #[serde(default)]
    pub w: f64,
    #[serde(default)]
    pub h: f64,
    /// Optional `#rrggbb` accent color (palette color is used when absent).
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub symbols: Vec<String>,
    /// True for user-defined blocks (`sch block add`); `sch block auto` preserves them
    /// unless `--reset` / `reset: true` is passed.
    #[serde(default)]
    pub custom: bool,
}

// ---------------------------------------------------------------------------
// PCB CAD types
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CopperLayer {
    pub name: String,
    pub stack_index: usize,
    #[serde(default = "default_copper_thickness")]
    pub thickness_mm: f64,
}

fn default_copper_thickness() -> f64 {
    0.035
}

pub fn default_copper_layers(count: usize) -> Vec<CopperLayer> {
    let count = count.clamp(2, 16);
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let name = if i == 0 {
            "F.Cu".to_string()
        } else if i == count - 1 {
            "B.Cu".to_string()
        } else {
            format!("In{i}.Cu")
        };
        out.push(CopperLayer {
            name,
            stack_index: i,
            thickness_mm: default_copper_thickness(),
        });
    }
    out
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoardPad {
    pub number: String,
    #[serde(default)]
    pub name: String,
    /// Local coordinates relative to the footprint origin.
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    #[serde(default = "default_pad_shape")]
    pub shape: PadShape,
    #[serde(default)]
    pub smd: bool,
    #[serde(default)]
    pub drill_mm: f64,
    #[serde(default = "default_true")]
    pub plated: bool,
    /// Absolute copper stack indices this pad exists on.
    #[serde(default)]
    pub layers: Vec<usize>,
    /// Local pad rotation in degrees.
    #[serde(default)]
    pub rotation: f64,
    /// Explicit net name for imported board-only projects (schema fallback only;
    /// schematic-derived nets from `pad_net_map` take precedence when present).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub net: Option<String>,
    /// Corner radius ratio for `RoundRect` pads (fraction of the shorter side, 0..0.5).
    /// `None` uses the KiCad default 0.25.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roundrect_ratio: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoardFootprint {
    pub id: String,
    pub reference: String,
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub part_id: String,
    #[serde(default)]
    pub footprint_id: String,
    #[serde(default)]
    pub package: String,
    #[serde(default)]
    pub mpn: String,
    pub x: f64,
    pub y: f64,
    #[serde(default)]
    pub rotation: f64,
    #[serde(default)]
    pub side: Side,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub pads: Vec<BoardPad>,
    #[serde(default)]
    pub courtyard: Vec<Point2>,
    #[serde(default)]
    pub pin_map: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub height_mm: f64,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub model_scale: Option<f64>,
    /// Non-uniform 3D model scale `[x, y, z]` (overrides `model_scale` when present).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_scale_xyz: Option<[f64; 3]>,
    /// 3D model local offset `[x, y, z]` in mm.
    #[serde(default)]
    pub model_offset: [f64; 3],
    /// 3D model local rotation `[x, y, z]` in degrees.
    #[serde(default)]
    pub model_rotation: [f64; 3],
    #[serde(default = "default_true")]
    pub silk_ref: bool,
    /// True for mechanical board-only footprints (e.g. mounting holes) that are
    /// added directly on the PCB and have no schematic symbol.
    #[serde(default)]
    pub board_only: bool,
}

impl BoardFootprint {
    pub fn world_point(&self, local: Point2) -> Point2 {
        rotate_ccw(local, self.rotation).add(Point2::new(self.x, self.y))
    }

    pub fn pad_world_center(&self, pad: &BoardPad) -> Point2 {
        rotate_ccw(Point2::new(pad.x, pad.y), self.rotation)
            .add(Point2::new(self.x, self.y))
    }

    pub fn pad_world_polygon(&self, pad: &BoardPad) -> Vec<Point2> {
        let c = self.pad_world_center(pad);
        let deg = self.rotation + pad.rotation;
        pad_shape_polygon(
            c,
            pad.width,
            pad.height,
            deg,
            pad.shape,
            pad.roundrect_ratio.unwrap_or(0.25),
        )
    }

    pub fn courtyard_world(&self) -> Vec<Point2> {
        self.courtyard
            .iter()
            .map(|p| self.world_point(*p))
            .collect()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Track {
    pub id: String,
    pub net: String,
    /// Copper stack index.
    pub layer: usize,
    pub width: f64,
    pub points: Vec<Point2>,
    #[serde(default)]
    pub locked: bool,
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

impl ViaKind {
    /// Parse an sEDA-Routing/KiCad via kind token; `None` for unknown tokens.
    pub fn from_token(token: &str) -> Option<Self> {
        match token.trim().to_ascii_lowercase().as_str() {
            "through" => Some(ViaKind::Through),
            "blind" => Some(ViaKind::Blind),
            "buried" => Some(ViaKind::Buried),
            "micro" | "microvia" => Some(ViaKind::Micro),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Via {
    pub id: String,
    pub net: String,
    pub x: f64,
    pub y: f64,
    pub diameter: f64,
    pub drill: f64,
    /// Copper stack indices; empty means all copper layers.
    #[serde(default)]
    pub layers: Vec<usize>,
    #[serde(default)]
    pub locked: bool,
    /// Through (default, omitted from JSON), blind, buried or microvia.
    #[serde(default, skip_serializing_if = "via_kind_is_through")]
    pub kind: ViaKind,
}

impl Via {
    pub fn layer_span(&self, copper_count: usize) -> Vec<usize> {
        if self.layers.is_empty() {
            (0..copper_count).collect()
        } else {
            self.layers.clone()
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Zone {
    pub id: String,
    pub net: String,
    #[serde(default)]
    pub layers: Vec<usize>,
    #[serde(default)]
    pub keepout: bool,
    #[serde(default = "default_zone_clearance")]
    pub clearance_mm: f64,
    pub polygon: Vec<Point2>,
}

fn default_zone_clearance() -> f64 {
    0.5
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoardText {
    pub id: String,
    pub text: String,
    pub x: f64,
    pub y: f64,
    #[serde(default)]
    pub rotation: f64,
    #[serde(default = "default_text_size")]
    pub size_mm: f64,
    #[serde(default = "default_text_width")]
    pub thickness_mm: f64,
    /// `F.SilkS`, `B.SilkS`, `F.Fab`, ... (silk layers are exported to Gerber).
    #[serde(default = "default_silk_layer")]
    pub layer: String,
}

fn default_text_size() -> f64 {
    1.0
}
fn default_text_width() -> f64 {
    0.15
}
fn default_silk_layer() -> String {
    "F.SilkS".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Dimension {
    pub id: String,
    pub a: Point2,
    pub b: Point2,
    pub offset_mm: f64,
    #[serde(default)]
    pub layer: String,
}

fn default_thickness() -> f64 {
    1.6
}

/// Dielectric layer between copper stack index `after_layer` and `after_layer + 1`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DielectricLayer {
    /// Upper copper stack index of the gap filled by this dielectric.
    pub after_layer: usize,
    #[serde(default = "default_dielectric_thickness")]
    pub thickness_mm: f64,
    #[serde(default = "default_epsilon_r")]
    pub epsilon_r: f64,
    #[serde(default)]
    pub material: String,
}

fn default_dielectric_thickness() -> f64 {
    0.2
}
fn default_epsilon_r() -> f64 {
    4.5
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoardDoc {
    #[serde(default = "default_thickness")]
    pub thickness_mm: f64,
    /// Dielectric gaps between copper layers (used by the impedance DRC check).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dielectrics: Vec<DielectricLayer>,
    #[serde(default = "default_two_layers")]
    pub copper_layers: Vec<CopperLayer>,
    /// Board outline polygon (closed implicitly).
    #[serde(default)]
    pub outline: Vec<Point2>,
    #[serde(default)]
    pub cutouts: Vec<Vec<Point2>>,
    #[serde(default)]
    pub footprints: Vec<BoardFootprint>,
    #[serde(default)]
    pub tracks: Vec<Track>,
    #[serde(default)]
    pub vias: Vec<Via>,
    #[serde(default)]
    pub zones: Vec<Zone>,
    #[serde(default)]
    pub texts: Vec<BoardText>,
    #[serde(default)]
    pub dimensions: Vec<Dimension>,
}

fn default_two_layers() -> Vec<CopperLayer> {
    default_copper_layers(2)
}

impl Default for BoardDoc {
    fn default() -> Self {
        Self {
            thickness_mm: default_thickness(),
            dielectrics: Vec::new(),
            copper_layers: default_copper_layers(2),
            outline: Vec::new(),
            cutouts: Vec::new(),
            footprints: Vec::new(),
            tracks: Vec::new(),
            vias: Vec::new(),
            zones: Vec::new(),
            texts: Vec::new(),
            dimensions: Vec::new(),
        }
    }
}

impl BoardDoc {
    pub fn copper_count(&self) -> usize {
        self.copper_layers.len()
    }
    pub fn copper_names(&self) -> Vec<String> {
        self.copper_layers.iter().map(|l| l.name.clone()).collect()
    }
    pub fn layer_index(&self, name: &str) -> Option<usize> {
        let n = self.copper_count();
        let canonical = match name {
            "F.Cu" => "F.Cu".to_string(),
            "B.Cu" => "B.Cu".to_string(),
            _ => name.to_string(),
        };
        if let Some(l) = self.copper_layers.iter().find(|l| l.name == canonical) {
            return Some(l.stack_index);
        }
        // tolerate "In1.Cu" even if layers were renamed
        if let Some(rest) = name.strip_prefix("In").and_then(|s| s.strip_suffix(".Cu")) {
            if let Ok(k) = rest.parse::<usize>() {
                if k >= 1 && k + 1 < n {
                    return Some(k);
                }
            }
        }
        None
    }
    pub fn layer_name(&self, stack_index: usize) -> Option<&str> {
        self.copper_layers
            .iter()
            .find(|l| l.stack_index == stack_index)
            .map(|l| l.name.as_str())
    }
    pub fn set_copper_count(&mut self, count: usize) -> Result<(), String> {
        if !matches!(count, 2 | 4 | 6 | 8) {
            return Err(format!("copper layer count must be 2, 4, 6 or 8 (got {count})"));
        }
        self.copper_layers = default_copper_layers(count);
        // Resolve existing pad layers: SMD pads on old outer layers map to new outer.
        for fp in &mut self.footprints {
            for pad in &mut fp.pads {
                if pad.smd {
                    pad.layers = pad
                        .layers
                        .iter()
                        .map(|&l| if l == 0 { 0 } else { count - 1 })
                        .collect();
                    pad.layers.sort_unstable();
                    pad.layers.dedup();
                } else {
                    pad.layers = (0..count).collect();
                }
            }
        }
        for t in &mut self.tracks {
            if t.layer >= count {
                t.layer = count - 1;
            }
        }
        for v in &mut self.vias {
            v.layers.clear();
        }
        Ok(())
    }
    pub fn bbox(&self) -> Option<[f64; 4]> {
        let mut b: Option<[f64; 4]> = None;
        let mut add = |x: f64, y: f64| {
            match &mut b {
                Some(bb) => {
                    bb[0] = bb[0].min(x);
                    bb[1] = bb[1].min(y);
                    bb[2] = bb[2].max(x);
                    bb[3] = bb[3].max(y);
                }
                None => b = Some([x, y, x, y]),
            }
        };
        for p in &self.outline {
            add(p.x, p.y);
        }
        for fp in &self.footprints {
            for p in fp.courtyard_world() {
                add(p.x, p.y);
            }
            for pad in &fp.pads {
                let c = fp.pad_world_center(pad);
                let r = pad.width.max(pad.height) / 2.0;
                add(c.x - r, c.y - r);
                add(c.x + r, c.y + r);
            }
        }
        for t in &self.tracks {
            for p in &t.points {
                add(p.x - t.width / 2.0, p.y - t.width / 2.0);
                add(p.x + t.width / 2.0, p.y + t.width / 2.0);
            }
        }
        for v in &self.vias {
            let r = v.diameter / 2.0;
            add(v.x - r, v.y - r);
            add(v.x + r, v.y + r);
        }
        b
    }
    pub fn outline_bbox(&self) -> Option<[f64; 4]> {
        polygon_bbox(&self.outline)
    }
}

// ---------------------------------------------------------------------------
// Rules, project and skills
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetClass {
    pub name: String,
    pub width: f64,
    pub clearance: f64,
    pub via_diameter: f64,
    pub via_drill: f64,
    #[serde(default)]
    pub nets: Vec<String>,
    /// Wildcard net-name patterns (`*`, `?`, `[a-z]`), KiCad `netclass_patterns` style.
    /// Patterns are evaluated in class order after explicit `nets` assignments.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub patterns: Vec<String>,
    /// Optional maximum total track length for nets in this class (mm); enforced by DRC.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_length_mm: Option<f64>,
    /// Optional maximum routed length skew between `_P`/`_N` (or `+`/`-`) pair nets (mm).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_skew_mm: Option<f64>,
    /// Optional target single-ended characteristic impedance (ohm) for impedance DRC.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub impedance_ohm: Option<f64>,
    /// Optional allowed impedance tolerance in percent (default 10 when `impedance_ohm` is set).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub impedance_tolerance_pct: Option<f64>,
    /// Optional maximum continuous track current (A) for nets in this class; DRC checks
    /// IPC-2221 capacity at 10 C rise using the copper layer thickness from the stackup.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_current_a: Option<f64>,
}

impl Default for NetClass {
    fn default() -> Self {
        Self {
            name: "Default".into(),
            width: 0.25,
            clearance: 0.2,
            via_diameter: 0.8,
            via_drill: 0.4,
            nets: Vec::new(),
            patterns: Vec::new(),
            max_length_mm: None,
            max_skew_mm: None,
            impedance_ohm: None,
            impedance_tolerance_pct: None,
            max_current_a: None,
        }
    }
}

fn default_hole_to_board_edge() -> f64 {
    0.3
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
    /// Minimum distance from any drill hole edge (PTH/NPTH pad holes, via holes) to the board
    /// outline or cutout edges. Older project files without this field load with 0.3 mm.
    #[serde(default = "default_hole_to_board_edge")]
    pub hole_to_board_edge: f64,
    /// Minimum silkscreen text height (mm), mirrored to KiCad `min_text_height`.
    #[serde(default = "default_min_text_height")]
    pub min_text_height: f64,
    /// Minimum silkscreen text stroke thickness (mm), mirrored to `min_text_thickness`.
    #[serde(default = "default_min_text_thickness")]
    pub min_text_thickness: f64,
    /// Minimum solder-mask web between different-net pads on the same outer side (mm).
    /// 0 disables the check (solder mask web DRC).
    #[serde(default)]
    pub solder_mask_web_mm: f64,
    /// Minimum copper edge-to-edge clearance between a via and an SMD pad on a shared
    /// outer layer (mm). 0 disables the check (via-to-SMD-pad solder-wicking risk DRC).
    #[serde(default)]
    pub via_smd_clearance_mm: f64,
    /// Minimum clearance between silkscreen text ink and exposed pad copper on the same
    /// outer side (mm). 0 disables the check (silkscreen-to-pad DRC).
    #[serde(default)]
    pub silk_pad_clearance_mm: f64,
    /// Accept via drill holes inside SMD pads for filled/capped via processes: the native
    /// `via_in_pad` DRC check passes and sEDA-Routing receives `--allow-via-in-pad`.
    #[serde(default)]
    pub allow_via_in_pad: bool,
    /// Minimum clearance between a THT lead hole edge and the courtyard of any
    /// footprint on the opposite board side (mm). 0 disables the check.
    #[serde(default)]
    pub tht_opposite_side_clearance_mm: f64,
}

fn default_min_text_height() -> f64 {
    0.8
}
fn default_min_text_thickness() -> f64 {
    0.06
}

impl Default for DesignRules {
    fn default() -> Self {
        Self {
            min_track_width: 0.15,
            min_clearance: 0.15,
            min_via_diameter: 0.5,
            min_via_drill: 0.3,
            hole_clearance: 0.25,
            copper_edge_clearance: 0.3,
            min_annular_ring: 0.13,
            hole_to_board_edge: default_hole_to_board_edge(),
            min_text_height: default_min_text_height(),
            min_text_thickness: default_min_text_thickness(),
            solder_mask_web_mm: 0.0,
            via_smd_clearance_mm: 0.0,
            silk_pad_clearance_mm: 0.0,
            allow_via_in_pad: false,
            tht_opposite_side_clearance_mm: 0.0,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PlacementOptions {
    #[serde(default)]
    pub displacement_weight: Option<f64>,
    #[serde(default)]
    pub margin_mm: Option<f64>,
    #[serde(default)]
    pub net_weights: BTreeMap<String, f64>,
}

/// Project-level sEDA-Routing routing defaults (used by CLI `route`, MCP `seda_route`, the Web
/// routing dialog and incremental auto-route on footprint moves). CLI flags win over these
/// values; boolean options are OR-combined with CLI flags.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RoutingOptions {
    #[serde(default)]
    pub grid_mm: Option<f64>,
    #[serde(default)]
    pub route_passes: Option<usize>,
    #[serde(default)]
    pub attempts: Option<usize>,
    #[serde(default)]
    pub via_cost: Option<f64>,
    #[serde(default)]
    pub soft_penalty: Option<f64>,
    /// Default routing mode for the Web routing dialog: route | optimize | place | joint.
    #[serde(default)]
    pub strategy: Option<String>,
    #[serde(default)]
    pub seed: Option<u64>,
    /// `seda-routing optimize --objective`: completion | width | vias.
    #[serde(default)]
    pub objective: Option<String>,
    #[serde(default)]
    pub auto_neck_down: bool,
    #[serde(default)]
    pub auto_neck_down_all: bool,
    #[serde(default)]
    pub fine_retry: bool,
    #[serde(default)]
    pub microvias: bool,
    #[serde(default)]
    pub microvia_diameter: Option<f64>,
    #[serde(default)]
    pub microvia_drill: Option<f64>,
    #[serde(default)]
    pub via_pairs: Option<String>,
    #[serde(default)]
    pub soft_pad_escape: bool,
    #[serde(default)]
    pub no_stitch_vias: bool,
    #[serde(default)]
    pub no_avoid_plane_voids: bool,
    #[serde(default)]
    pub skip_zone_nets: bool,
}

/// Firmware / behavior logic designed together with the board (build 61+).
///
/// Signals map logical names to MCU pins/nets of `target`; behaviors are small reactive
/// rules (`when` condition -> list of assignments) that are validated against the
/// schematic, simulated step-by-step and used to generate firmware skeletons.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FirmwareDoc {
    /// Schematic symbol reference of the main controller (e.g. `"U2"`).
    #[serde(default)]
    pub target: Option<String>,
    /// `arduino` | `c` | `micropython` (default `arduino`).
    #[serde(default)]
    pub language: Option<String>,
    /// Output file stem (default `firmware`).
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub signals: Vec<FirmwareSignal>,
    #[serde(default)]
    pub behaviors: Vec<FirmwareBehavior>,
    /// Verbatim code appended to the generated firmware file.
    #[serde(default)]
    pub custom_code: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FirmwareSignal {
    /// Logical signal name (C identifier), e.g. `LED` or `BTN`.
    #[serde(default)]
    pub name: String,
    /// MCU pin number (`"5"`) or pin name (`"PB0"`), matched against the target part.
    #[serde(default)]
    pub pin: String,
    /// Schematic net connected to that pin (checked against the netlist when set).
    #[serde(default)]
    pub net: Option<String>,
    /// `output` | `input` | `input_pullup` (default `output`).
    #[serde(default)]
    pub direction: Option<String>,
    /// Active-low wiring (logical 1 drives the pin low); used by generated code.
    #[serde(default)]
    pub active_low: bool,
    /// Initial logical output level (default false/low).
    #[serde(default)]
    pub initial: Option<bool>,
    #[serde(default)]
    pub comment: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FirmwareBehavior {
    /// Optional behavior name (used in reports and code comments).
    #[serde(default)]
    pub name: Option<String>,
    /// Condition: empty/`always` = every tick, `start` = once in setup, or a test such
    /// as `BTN == 1`, `!BTN`, `rise(BTN)`, `fall(BTN)`, `BTN && !MUTE`.
    #[serde(default)]
    pub when: Option<String>,
    /// Actions: `LED = toggle`, `LED = 1`, `LED = 0` (assigned in order).
    #[serde(default)]
    pub actions: Vec<String>,
    #[serde(default)]
    pub comment: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppliedSkill {
    pub id: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub source: String,
}

/// Audited exception for one native DRC item. `check` is a check name or `*`;
/// `contains` is a substring of the violation item text (empty matches any item).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DrcWaiver {
    #[serde(default)]
    pub id: String,
    pub check: String,
    #[serde(default)]
    pub contains: String,
    #[serde(default)]
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Project {
    #[serde(default = "schema_default")]
    pub schema: String,
    pub name: String,
    #[serde(default)]
    pub revision: String,
    #[serde(default)]
    pub created_unix: u64,
    #[serde(default)]
    pub updated_unix: u64,
    #[serde(default)]
    pub schematic: Schematic,
    #[serde(default)]
    pub board: BoardDoc,
    #[serde(default = "default_netclasses")]
    pub netclasses: Vec<NetClass>,
    #[serde(default)]
    pub design_rules: DesignRules,
    /// Audited DRC waivers applied by `run_drc` (waived items are listed in the report).
    #[serde(default)]
    pub drc_waivers: Vec<DrcWaiver>,
    #[serde(default)]
    pub placement: PlacementOptions,
    #[serde(default)]
    pub routing: RoutingOptions,
    #[serde(default)]
    pub firmware: FirmwareDoc,
    #[serde(default)]
    pub applied_skills: Vec<AppliedSkill>,
    /// Extra library directories (relative to project root or absolute).
    #[serde(default)]
    pub library_paths: Vec<String>,
    #[serde(default)]
    pub notes: Vec<String>,
}

fn default_netclasses() -> Vec<NetClass> {
    vec![NetClass::default()]
}

impl Project {
    pub fn new(name: &str) -> Self {
        let now = crate::now_unix();
        let mut board = BoardDoc::default();
        board.outline = vec![
            Point2::new(0.0, 0.0),
            Point2::new(60.0, 0.0),
            Point2::new(60.0, 40.0),
            Point2::new(0.0, 40.0),
        ];
        Self {
            schema: SCHEMA_VERSION.to_string(),
            name: name.to_string(),
            revision: "0".into(),
            created_unix: now,
            updated_unix: now,
            schematic: Schematic::default(),
            board,
            netclasses: default_netclasses(),
            design_rules: DesignRules::default(),
            drc_waivers: Vec::new(),
            placement: PlacementOptions::default(),
            routing: RoutingOptions::default(),
            firmware: FirmwareDoc::default(),
            applied_skills: Vec::new(),
            library_paths: Vec::new(),
            notes: Vec::new(),
        }
    }

    pub fn netclass_for(&self, net: &str) -> &NetClass {
        if let Some(c) = self
            .netclasses
            .iter()
            .find(|c| c.nets.iter().any(|n| n == net))
        {
            return c;
        }
        // Wildcard patterns: first class (declaration order) with a matching pattern wins.
        if let Some(c) = self
            .netclasses
            .iter()
            .find(|c| c.patterns.iter().any(|p| crate::util::wildcard_match(p, net)))
        {
            return c;
        }
        self.netclasses
            .iter()
            .find(|c| c.name == "Default")
            .or_else(|| self.netclasses.first())
            .unwrap_or_else(|| {
                static DEFAULT: std::sync::OnceLock<NetClass> = std::sync::OnceLock::new();
                DEFAULT.get_or_init(NetClass::default)
            })
    }

    pub fn netclass_named(&self, name: &str) -> Option<&NetClass> {
        self.netclasses.iter().find(|c| c.name == name)
    }
}

#[cfg(test)]
mod routing_options_tests {
    use super::RoutingOptions;

    #[test]
    fn routing_options_old_json_loads_with_defaults() {
        let old = r#"{"grid_mm":0.25,"route_passes":12,"attempts":3,"via_cost":12.0,"soft_penalty":40.0}"#;
        let r: RoutingOptions = serde_json::from_str(old).expect("old routing JSON");
        assert_eq!(r.grid_mm, Some(0.25));
        assert_eq!(r.route_passes, Some(12));
        assert_eq!(r.attempts, Some(3));
        assert_eq!(r.via_cost, Some(12.0));
        assert_eq!(r.soft_penalty, Some(40.0));
        assert_eq!(r.strategy, None);
        assert_eq!(r.seed, None);
        assert_eq!(r.objective, None);
        assert!(!r.auto_neck_down && !r.auto_neck_down_all && !r.fine_retry);
        assert!(!r.microvias && !r.soft_pad_escape && !r.no_stitch_vias && !r.no_avoid_plane_voids && !r.skip_zone_nets);
        assert_eq!(r.microvia_diameter, None);
        assert_eq!(r.microvia_drill, None);
        assert_eq!(r.via_pairs, None);
    }

    #[test]
    fn routing_options_extended_roundtrip() {
        let r = RoutingOptions {
            grid_mm: Some(0.2),
            route_passes: Some(16),
            attempts: Some(4),
            via_cost: Some(10.0),
            soft_penalty: Some(35.0),
            strategy: Some("optimize".into()),
            seed: Some(7),
            objective: Some("vias".into()),
            auto_neck_down: true,
            auto_neck_down_all: true,
            fine_retry: true,
            microvias: true,
            microvia_diameter: Some(0.3),
            microvia_drill: Some(0.15),
            via_pairs: Some("F.Cu:In1.Cu".into()),
            soft_pad_escape: true,
            no_stitch_vias: true,
            no_avoid_plane_voids: true,
            skip_zone_nets: true,
        };
        let text = serde_json::to_string(&r).unwrap();
        let back: RoutingOptions = serde_json::from_str(&text).unwrap();
        let again = serde_json::to_string(&back).unwrap();
        assert_eq!(text, again);
        assert_eq!(back.strategy.as_deref(), Some("optimize"));
        assert_eq!(back.seed, Some(7));
        assert_eq!(back.objective.as_deref(), Some("vias"));
        assert!(back.microvias && back.skip_zone_nets && back.fine_retry);
        assert_eq!(back.via_pairs.as_deref(), Some("F.Cu:In1.Cu"));
    }

    #[test]
    fn routing_options_empty_json_defaults() {
        let r: RoutingOptions = serde_json::from_str("{}").unwrap();
        assert!(r.grid_mm.is_none() && r.strategy.is_none() && !r.microvias);
    }

    #[test]
    fn firmware_doc_defaults_and_roundtrip() {
        use super::{FirmwareBehavior, FirmwareDoc, FirmwareSignal};
        // Old project JSON without a `firmware` key loads the default document.
        let doc: FirmwareDoc = serde_json::from_str("{}").unwrap();
        assert!(doc.target.is_none() && doc.signals.is_empty() && doc.behaviors.is_empty());
        let full = FirmwareDoc {
            target: Some("U2".into()),
            language: Some("micropython".into()),
            name: Some("blinky_fw".into()),
            signals: vec![FirmwareSignal {
                name: "LED".into(),
                pin: "5".into(),
                net: Some("LED".into()),
                direction: Some("output".into()),
                active_low: true,
                initial: Some(true),
                comment: Some("status led".into()),
            }],
            behaviors: vec![FirmwareBehavior {
                name: Some("toggle".into()),
                when: Some("rise(BTN)".into()),
                actions: vec!["LED = toggle".into()],
                comment: None,
            }],
            custom_code: Some("// custom".into()),
        };
        let text = serde_json::to_string(&full).unwrap();
        let back: FirmwareDoc = serde_json::from_str(&text).unwrap();
        assert_eq!(serde_json::to_string(&back).unwrap(), text);
        assert_eq!(back.signals[0].net.as_deref(), Some("LED"));
        assert!(back.signals[0].active_low && back.signals[0].initial.unwrap());
        assert_eq!(back.behaviors[0].actions, vec!["LED = toggle"]);
        // Minimal signal JSON works (all optional fields defaulted).
        let sig: FirmwareSignal = serde_json::from_str(r#"{"name":"BTN","pin":"6"}"#).unwrap();
        assert!(!sig.active_low && sig.net.is_none() && sig.direction.is_none());
    }
}
