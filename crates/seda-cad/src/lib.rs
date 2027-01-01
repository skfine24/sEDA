//! PCB CAD document operations: schematic-to-board sync, editing commands,
//! sEDA-Routing plan import, native DRC and SVG rendering.

pub mod drc;
pub mod render;
pub mod stats;
pub mod zone_fill;

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use seda_core::{
    default_copper_layers, polygon_bbox, rotate_ccw, BoardFootprint, BoardPad, CopperLayer,
    FootprintDef, PartDef, Point2, Project, SchSymbol, Side, Track, Via, ViaKind,
};
use seda_library::Library;
use seda_schematic::extract_netlist;

pub use drc::{auto_hide_overlapping_silk_refs, run_drc, DrcCheck, DrcReport, DrcWaivedItem};
pub use render::render_board_svg;
pub use stats::board_stats;
pub use zone_fill::zone_fill_runs;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PadCopper {
    pub reference: String,
    pub number: String,
    pub net: String,
    pub smd: bool,
    pub plated: bool,
    pub drill_mm: f64,
    pub layers: Vec<usize>,
    pub center: Point2,
    pub width: f64,
    pub height: f64,
    pub rotation: f64,
    pub polygon: Vec<Point2>,
    pub is_circle: bool,
    pub radius: f64,
}

impl PadCopper {
    pub fn layer_mask(&self) -> BTreeSet<usize> {
        self.layers.iter().copied().collect()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BoardSyncReport {
    pub added: Vec<String>,
    pub updated: Vec<String>,
    pub removed: Vec<String>,
    #[serde(default)]
    pub warnings: Vec<String>,
    pub footprints: usize,
    #[serde(default)]
    pub nets: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PlanImportReport {
    pub applied_placement: usize,
    pub applied_tracks: usize,
    pub applied_vias: usize,
    pub unrouted: Vec<String>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

fn resolve_footprint<'a>(sym: &SchSymbol, part: &'a PartDef) -> Option<&'a FootprintDef> {
    part.footprint(&sym.footprint_id)
}

fn pad_layers_for(def: &seda_core::FootprintPadDef, fp_side: Side, copper_count: usize) -> Vec<usize> {
    if !def.smd {
        if def.plated {
            (0..copper_count).collect()
        } else {
            Vec::new()
        }
    } else {
        let effective = match (fp_side, def.layer) {
            (Side::Top, seda_core::FootprintPadSide::Top) => seda_core::FootprintPadSide::Top,
            (Side::Top, seda_core::FootprintPadSide::Bottom) => seda_core::FootprintPadSide::Bottom,
            (Side::Bottom, seda_core::FootprintPadSide::Top) => seda_core::FootprintPadSide::Bottom,
            (Side::Bottom, seda_core::FootprintPadSide::Bottom) => seda_core::FootprintPadSide::Top,
        };
        vec![match effective {
            seda_core::FootprintPadSide::Top => 0,
            seda_core::FootprintPadSide::Bottom => copper_count.saturating_sub(1),
        }]
    }
}

pub fn instantiate_footprint(
    sym: &SchSymbol,
    part: &PartDef,
    def: &FootprintDef,
    copper_count: usize,
    side: Side,
    x: f64,
    y: f64,
) -> BoardFootprint {
    let pads = def
        .pads
        .iter()
        .map(|p| BoardPad {
            number: p.number.clone(),
            name: p.name.clone(),
            x: p.x,
            y: p.y,
            width: p.width,
            height: p.height,
            shape: p.shape,
            smd: p.smd,
            drill_mm: p.drill_mm,
            plated: p.plated,
            layers: pad_layers_for(p, side, copper_count),
            rotation: p.rotation,
            net: None,
            roundrect_ratio: None,
        })
        .collect();
    BoardFootprint {
        id: seda_core::stable_id(&format!("fp:{}:{}", sym.reference, part.id)),
        reference: sym.reference.clone(),
        value: sym.value.clone(),
        part_id: part.id.clone(),
        footprint_id: def.id.clone(),
        package: def.package.clone(),
        mpn: part.mpn.clone(),
        x,
        y,
        rotation: sym.rotation,
        side,
        locked: false,
        pads,
        courtyard: def.courtyard_or_bbox(),
        pin_map: def.pin_map.clone(),
        height_mm: def.height_mm,
        model: def.model.clone(),
        model_scale: def.model_scale,
        model_scale_xyz: def.model_scale_xyz,
        model_offset: def.model_offset,
        model_rotation: def.model_rotation,
        silk_ref: true,
        board_only: false,
    }
}

/// Add a board-only footprint from the library (no schematic symbol required),
/// e.g. an NPTH mounting hole. The reference is auto-assigned from the part's
/// reference prefix when omitted.
#[allow(clippy::too_many_arguments)]
pub fn add_board_footprint(
    project: &mut Project,
    library: &Library,
    part_id: &str,
    reference: Option<&str>,
    x: f64,
    y: f64,
    rotation: f64,
    side: Option<Side>,
    locked: bool,
) -> Result<String, String> {
    let part = library
        .get(part_id)
        .ok_or_else(|| format!("unknown library part '{part_id}'"))?;
    if !part.on_board {
        return Err(format!("part '{part_id}' is not a board part (on_board=false)"));
    }
    let def = part
        .default_footprint()
        .ok_or_else(|| format!("part '{part_id}' has no footprint"))?;
    if !(x.is_finite() && y.is_finite() && rotation.is_finite()) {
        return Err("position/rotation must be finite".into());
    }
    let reference = match reference {
        Some(r) if !r.trim().is_empty() => r.trim().to_string(),
        _ => {
            let prefix = if part.ref_prefix.trim().is_empty() { "H" } else { part.ref_prefix.as_str() };
            let mut max_n = 0u64;
            for fp in &project.board.footprints {
                if let Some(rest) = fp.reference.strip_prefix(prefix) {
                    if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
                        if let Ok(n) = rest.parse::<u64>() {
                            max_n = max_n.max(n);
                        }
                    }
                }
            }
            format!("{prefix}{}", max_n + 1)
        }
    };
    if project.board.footprints.iter().any(|f| f.reference == reference) {
        return Err(format!("footprint reference '{reference}' already exists on the board"));
    }
    let sym = SchSymbol {
        id: format!("board-only:{reference}"),
        part_id: part.id.clone(),
        reference: reference.clone(),
        value: part.name.clone(),
        footprint_id: def.id.clone(),
        x,
        y,
        rotation,
        unit: 1,
        dnp: false,
        locked,
    };
    let side = side.unwrap_or(Side::Top);
    let mut fp = instantiate_footprint(&sym, part, def, project.board.copper_count(), side, x, y);
    fp.board_only = true;
    fp.id = seda_core::stable_id(&format!("bp:{}:{}:{}", project.name, reference, project.board.footprints.len()));
    fp.locked = locked;
    project.board.footprints.push(fp);
    Ok(reference)
}

/// Rebuild board footprint snapshots from the schematic, preserving existing
/// placement/lock state. New footprints are packed inside the board outline.
pub fn sync_board(project: &mut Project, library: &Library) -> BoardSyncReport {
    let mut report = BoardSyncReport::default();
    let old_refs: Vec<String> = project
        .board
        .footprints
        .iter()
        .map(|f| f.reference.clone())
        .collect();
    let copper_count = project.board.copper_count();
    let outline_bb = project.board.outline_bbox().unwrap_or([0.0, 0.0, 60.0, 40.0]);
    let mut cursor_x = outline_bb[0] + 5.0;
    let mut cursor_y = outline_bb[1] + 5.0;
    let mut row_h = 0.0f64;
    let max_x = outline_bb[2] - 5.0;
    let max_y = outline_bb[3] - 5.0;

    let mut wanted: BTreeSet<String> = BTreeSet::new();
    let netlist = extract_netlist(project, library);
    report.nets = netlist.nets.len();

    for sym in &project.schematic.symbols {
        let Some(part) = library.get(&sym.part_id) else {
            report.warnings.push(format!("{}: unknown part '{}'", sym.reference, sym.part_id));
            continue;
        };
        if !part.on_board {
            continue;
        }
        let Some(def) = resolve_footprint(sym, part) else {
            report
                .warnings
                .push(format!("{}: no footprint assigned (part {})", sym.reference, part.id));
            continue;
        };
        if !wanted.insert(sym.reference.clone()) {
            report
                .warnings
                .push(format!("{}: duplicate reference; only the first symbol is synced", sym.reference));
            continue;
        }
        if project
            .board
            .footprints
            .iter()
            .any(|f| f.reference == sym.reference && f.board_only)
        {
            report.warnings.push(format!(
                "{}: reference collides with a board-only footprint; schematic symbol not synced",
                sym.reference
            ));
            continue;
        }
        if let Some(existing) = project
            .board
            .footprints
            .iter_mut()
            .find(|f| f.reference == sym.reference && !f.board_only)
        {
            let side = existing.side;
            let pads = def
                .pads
                .iter()
                .map(|p| BoardPad {
                    number: p.number.clone(),
                    name: p.name.clone(),
                    x: p.x,
                    y: p.y,
                    width: p.width,
                    height: p.height,
                    shape: p.shape,
                    smd: p.smd,
                    drill_mm: p.drill_mm,
                    plated: p.plated,
                    layers: pad_layers_for(p, side, copper_count),
                    rotation: p.rotation,
                    net: None,
                    roundrect_ratio: None,
                })
                .collect();
            existing.value = sym.value.clone();
            existing.part_id = part.id.clone();
            existing.footprint_id = def.id.clone();
            existing.package = def.package.clone();
            existing.mpn = part.mpn.clone();
            if !def.placeholder {
                // Placeholder footprints from schematic import carry pin-only dummy pads;
                // keep the real board geometry (from KiCad PCB import / previous sync).
                existing.pads = pads;
                existing.courtyard = def.courtyard_or_bbox();
                existing.pin_map = def.pin_map.clone();
                existing.height_mm = def.height_mm;
                // Preserve an existing footprint model/transform when the library footprint
                // does not define a model (project-library overrides often omit it while board
                // footprints carry fetched/embedded models). When the library defines a model,
                // sync the full transform so offset/rotation/non-uniform scale stay in step.
                if def
                    .model
                    .as_deref()
                    .map(str::trim)
                    .filter(|m| !m.is_empty())
                    .is_some()
                {
                    existing.model = def.model.clone();
                    existing.model_scale = def.model_scale;
                    existing.model_scale_xyz = def.model_scale_xyz;
                    existing.model_offset = def.model_offset;
                    existing.model_rotation = def.model_rotation;
                }
            }
            report.updated.push(sym.reference.clone());
            continue;
        }
        // Compute footprint courtyard extent for packing.
        let cy = def.courtyard_or_bbox();
        let bb = polygon_bbox(&cy).unwrap_or([-2.0, -2.0, 2.0, 2.0]);
        let w = bb[2] - bb[0];
        let h = bb[3] - bb[1];
        if cursor_x + w > max_x && cursor_x > outline_bb[0] + 5.0 {
            cursor_x = outline_bb[0] + 5.0;
            cursor_y += row_h + 2.0;
            row_h = 0.0;
        }
        if cursor_y + h > max_y {
            report.warnings.push(format!(
                "board outline is too small to auto-place {}; placed at ({:.2},{:.2})",
                sym.reference, cursor_x, cursor_y
            ));
        }
        // Position so the courtyard's min corner sits at the cursor (rounded to 1 um).
        let x = ((cursor_x - bb[0]) * 1000.0).round() / 1000.0;
        let y = ((cursor_y - bb[1]) * 1000.0).round() / 1000.0;
        let mut fp = instantiate_footprint(sym, part, def, copper_count, Side::Top, x, y);
        fp.locked = false;
        project.board.footprints.push(fp);
        report.added.push(sym.reference.clone());
        cursor_x += w + 2.0;
        row_h = row_h.max(h);
    }

    project
        .board
        .footprints
        .retain(|fp| wanted.contains(&fp.reference) || fp.board_only);
    for old in old_refs {
        let kept_board_only = project
            .board
            .footprints
            .iter()
            .any(|f| f.reference == old && f.board_only);
        if !wanted.contains(&old) && !kept_board_only {
            report.removed.push(old);
        }
    }
    report.footprints = project.board.footprints.len();
    report
}

/// Reference -> part (via schematic). Convenience for callers.
pub fn part_by_ref<'a>(project: &Project, library: &'a Library, reference: &str) -> Option<&'a PartDef> {
    let sym = project.schematic.symbols.iter().find(|s| s.reference == reference)?;
    library.get(&sym.part_id)
}

/// Resolve `(reference, pad_number) -> net name` from schematic netlist and
/// each board footprint's pin_map.
/// Approximate single-ended microstrip characteristic impedance (ohm), IPC-2141 style:
/// `Z0 = 87 / sqrt(Er + 1.41) * ln(5.98 h / (0.8 w + t))`.
/// `w` = trace width, `t` = copper thickness, `h` = dielectric height to reference plane (mm).
pub fn microstrip_z0(w: f64, t: f64, h: f64, er: f64) -> Option<f64> {
    if !(w > 0.0 && h > 0.0 && t >= 0.0 && er > 0.0) {
        return None;
    }
    let arg = 5.98 * h / (0.8 * w + t);
    if arg <= 0.0 {
        return None;
    }
    let z = 87.0 / (er + 1.41).sqrt() * arg.ln();
    if z.is_finite() && z > 0.0 {
        Some(z)
    } else {
        None
    }
}

/// Approximate single-ended stripline characteristic impedance (ohm), IPC-2141 style:
/// `Z0 = 60 / sqrt(Er) * ln(4 b / (0.67 pi w (0.8 + t / w)))`.
/// `b` = total dielectric spacing between the two reference planes (mm).
pub fn stripline_z0(w: f64, t: f64, b: f64, er: f64) -> Option<f64> {
    if !(w > 0.0 && b > 0.0 && t >= 0.0 && er > 0.0) {
        return None;
    }
    let arg = 4.0 * b / (0.67 * std::f64::consts::PI * w * (0.8 + t / w));
    if arg <= 0.0 {
        return None;
    }
    let z = 60.0 / er.sqrt() * arg.ln();
    if z.is_finite() && z > 0.0 {
        Some(z)
    } else {
        None
    }
}

pub fn pad_net_map(project: &Project, library: &Library) -> BTreeMap<(String, String), String> {
    let netlist = extract_netlist(project, library);
    let mut out: BTreeMap<(String, String), String> = BTreeMap::new();
    for fp in &project.board.footprints {
        let pad_numbers: BTreeSet<&str> = fp.pads.iter().map(|p| p.number.as_str()).collect();
        for net in &netlist.nets {
            for pin in &net.pins {
                if pin.reference != fp.reference {
                    continue;
                }
                let mapped = fp
                    .pin_map
                    .get(&pin.pin)
                    .cloned()
                    .unwrap_or_else(|| vec![pin.pin.clone()]);
                for pad in mapped {
                    if pad_numbers.contains(pad.as_str()) {
                        out.entry((fp.reference.clone(), pad)).or_insert_with(|| net.name.clone());
                    }
                }
            }
        }
        // Imported board-only projects carry pad nets directly (no schematic netlist).
        for pad in &fp.pads {
            if let Some(net) = pad.net.as_ref().filter(|n| !n.is_empty()) {
                out.entry((fp.reference.clone(), pad.number.clone()))
                    .or_insert_with(|| net.clone());
            }
        }
    }
    out
}

pub fn collect_pads(project: &Project, library: &Library) -> Vec<PadCopper> {
    let nets = pad_net_map(project, library);
    let mut out = Vec::new();
    for fp in &project.board.footprints {
        for pad in &fp.pads {
            let center = fp.pad_world_center(pad);
            let rot = fp.rotation + pad.rotation;
            let is_circle = pad.shape == seda_core::PadShape::Circle;
            let radius = if is_circle {
                pad.width.min(pad.height) / 2.0
            } else {
                0.0
            };
            let polygon = if is_circle {
                Vec::new()
            } else {
                seda_core::pad_shape_polygon(
                    center,
                    pad.width,
                    pad.height,
                    rot,
                    pad.shape,
                    pad.roundrect_ratio.unwrap_or(0.25),
                )
            };
            let net = nets
                .get(&(fp.reference.clone(), pad.number.clone()))
                .cloned()
                .unwrap_or_default();
            out.push(PadCopper {
                reference: fp.reference.clone(),
                number: pad.number.clone(),
                net,
                smd: pad.smd,
                plated: pad.plated,
                drill_mm: pad.drill_mm,
                layers: pad.layers.clone(),
                center,
                width: pad.width,
                height: pad.height,
                rotation: rot,
                polygon,
                is_circle,
                radius,
            });
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Editing commands
// ---------------------------------------------------------------------------

pub fn set_outline_rect(project: &mut Project, x0: f64, y0: f64, x1: f64, y1: f64) -> Result<(), String> {
    let (minx, maxx) = (x0.min(x1), x0.max(x1));
    let (miny, maxy) = (y0.min(y1), y0.max(y1));
    if !(minx.is_finite() && miny.is_finite() && maxx.is_finite() && maxy.is_finite()) {
        return Err("outline coordinates must be finite".into());
    }
    if maxx - minx < 1.0 || maxy - miny < 1.0 {
        return Err("outline must be at least 1 mm x 1 mm".into());
    }
    project.board.outline = vec![
        Point2::new(minx, miny),
        Point2::new(maxx, miny),
        Point2::new(maxx, maxy),
        Point2::new(minx, maxy),
    ];
    Ok(())
}

pub fn set_copper_layers(project: &mut Project, count: usize) -> Result<(), String> {
    project.board.set_copper_count(count)?;
    // Re-instantiate footprints so pad layers match the new stack.
    let lib = Library::builtin();
    let _ = lib; // library needed for footprint pads only if resync; layers remap already done
    Ok(())
}

fn remap_smd_layers(fp: &mut BoardFootprint, old_side: Side, new_side: Side, copper_count: usize) {
    if old_side == new_side {
        return;
    }
    for pad in &mut fp.pads {
        if pad.smd {
            pad.layers = vec![match new_side {
                Side::Top => 0,
                Side::Bottom => copper_count.saturating_sub(1),
            }];
        }
    }
}

pub fn move_footprint(
    project: &mut Project,
    reference: &str,
    x: Option<f64>,
    y: Option<f64>,
    rotation: Option<f64>,
    side: Option<Side>,
    locked: Option<bool>,
) -> Result<(), String> {
    let copper_count = project.board.copper_count();
    let fp = project
        .board
        .footprints
        .iter_mut()
        .find(|f| f.reference == reference)
        .ok_or_else(|| format!("footprint '{reference}' not found on board (run board sync?)"))?;
    if let Some(x) = x {
        if !x.is_finite() {
            return Err("x must be finite".into());
        }
        fp.x = x;
    }
    if let Some(y) = y {
        if !y.is_finite() {
            return Err("y must be finite".into());
        }
        fp.y = y;
    }
    if let Some(r) = rotation {
        if !r.is_finite() {
            return Err("rotation must be finite".into());
        }
        fp.rotation = r;
    }
    if let Some(s) = side {
        let old = fp.side;
        fp.side = s;
        remap_smd_layers(fp, old, s, copper_count);
    }
    if let Some(l) = locked {
        fp.locked = l;
    }
    Ok(())
}

/// Update descriptive fields of a board footprint. A new `value` is also written to the
/// matching schematic symbol (when the footprint is not board-only) so BOM/ERC and the
/// schematic mirror stay consistent. `mpn` may be cleared with an empty string.
pub fn set_footprint_fields(
    project: &mut Project,
    reference: &str,
    value: Option<&str>,
    mpn: Option<&str>,
) -> Result<(), String> {
    let new_value = match value {
        Some(v) => {
            let v = v.trim();
            if v.is_empty() {
                return Err("value must not be empty".into());
            }
            if v.chars().count() > 120 {
                return Err("value is too long (max 120 characters)".into());
            }
            Some(v.to_string())
        }
        None => None,
    };
    let new_mpn = mpn.map(|m| m.trim().to_string());
    let fp = project
        .board
        .footprints
        .iter_mut()
        .find(|f| f.reference == reference)
        .ok_or_else(|| format!("footprint '{reference}' not found on board"))?;
    if let Some(v) = &new_value {
        fp.value = v.clone();
    }
    if let Some(m) = &new_mpn {
        fp.mpn = m.clone();
    }
    let board_only = fp.board_only;
    if let Some(v) = &new_value {
        if !board_only {
            if let Some(sym) = project
                .schematic
                .symbols
                .iter_mut()
                .find(|s| s.reference == reference)
            {
                sym.value = v.clone();
            }
        }
    }
    Ok(())
}

/// Set or clear a board footprint's external 3D model path and transform.
/// `scale` must be positive finite; offset/rotation must be finite. Passing
/// `clear = true` clears the model path, scale and offset/rotation transforms.
pub fn set_footprint_model(
    project: &mut Project,
    reference: &str,
    model: Option<&str>,
    offset: Option<[f64; 3]>,
    rotation: Option<[f64; 3]>,
    scale: Option<[f64; 3]>,
    clear: bool,
) -> Result<(), String> {
    let fp = project
        .board
        .footprints
        .iter_mut()
        .find(|f| f.reference == reference)
        .ok_or_else(|| format!("footprint '{reference}' not found on board"))?;
    if clear {
        fp.model = None;
        fp.model_scale = None;
        fp.model_scale_xyz = None;
        fp.model_offset = [0.0; 3];
        fp.model_rotation = [0.0; 3];
        return Ok(());
    }
    if let Some(m) = model {
        let m = m.trim();
        if m.is_empty() {
            return Err("model path must not be empty (use clear)".into());
        }
        fp.model = Some(m.to_string());
    }
    if let Some(off) = offset {
        if off.iter().any(|v| !v.is_finite()) {
            return Err("model offset must contain finite numbers".into());
        }
        fp.model_offset = off;
    }
    if let Some(rot) = rotation {
        if rot.iter().any(|v| !v.is_finite()) {
            return Err("model rotation must contain finite numbers".into());
        }
        fp.model_rotation = rot;
    }
    if let Some(sc) = scale {
        if sc.iter().any(|v| !v.is_finite() || *v <= 0.0) {
            return Err("model scale must contain positive finite numbers".into());
        }
        if (sc[0] - sc[1]).abs() <= 1e-9 && (sc[0] - sc[2]).abs() <= 1e-9 {
            fp.model_scale = Some(sc[0]);
            fp.model_scale_xyz = None;
        } else {
            fp.model_scale = None;
            fp.model_scale_xyz = Some(sc);
        }
    }
    Ok(())
}

/// Remove a footprint from the board by reference. Locked footprints must be unlocked first.
/// For schematic-synced footprints the symbol remains; `board sync` can add it back.
pub fn remove_footprint(project: &mut Project, reference: &str) -> Result<(), String> {
    let Some(fp) = project.board.footprints.iter().find(|f| f.reference == reference) else {
        return Err(format!("footprint '{reference}' not found on board"));
    };
    if fp.locked {
        return Err(format!("footprint '{reference}' is locked; unlock it first"));
    }
    project.board.footprints.retain(|f| f.reference != reference);
    Ok(())
}

pub fn add_track(
    project: &mut Project,
    net: &str,
    layer: &str,
    width: Option<f64>,
    points: Vec<Point2>,
) -> Result<String, String> {
    if points.len() < 2 {
        return Err("track needs at least 2 points".into());
    }
    if points.iter().any(|p| !p.x.is_finite() || !p.y.is_finite()) {
        return Err("track coordinates must be finite".into());
    }
    let layer_idx = project
        .board
        .layer_index(layer)
        .ok_or_else(|| format!("unknown copper layer '{layer}'"))?;
    let net = if net.trim().is_empty() {
        return Err("track net must not be empty".into());
    } else {
        net.trim().to_string()
    };
    let width = width.unwrap_or_else(|| project.netclass_for(&net).width);
    if !(width.is_finite() && width > 0.0) {
        return Err("track width must be > 0".into());
    }
    let id = seda_core::stable_id(&format!(
        "track:{}:{}:{}:{}:{}",
        project.name,
        net,
        layer_idx,
        project.board.tracks.len(),
        seda_core::sha256_hex_str(&format!("{:?}", points))
    ));
    project.board.tracks.push(Track {
        id: id.clone(),
        net,
        layer: layer_idx,
        width,
        points,
        locked: false,
    });
    Ok(id)
}

pub fn add_via(
    project: &mut Project,
    net: &str,
    x: f64,
    y: f64,
    diameter: Option<f64>,
    drill: Option<f64>,
) -> Result<String, String> {
    if !(x.is_finite() && y.is_finite()) {
        return Err("via coordinates must be finite".into());
    }
    if net.trim().is_empty() {
        return Err("via net must not be empty".into());
    }
    let nc = project.netclass_for(net);
    let diameter = diameter.unwrap_or(nc.via_diameter);
    let drill = drill.unwrap_or(nc.via_drill);
    if !(diameter.is_finite() && diameter > 0.0 && drill.is_finite() && drill > 0.0) {
        return Err("via diameter and drill must be > 0".into());
    }
    if drill >= diameter {
        return Err("via drill must be smaller than via diameter".into());
    }
    let id = seda_core::stable_id(&format!(
        "via:{}:{}:{}:{}:{}",
        project.name,
        net,
        project.board.vias.len(),
        x,
        y
    ));
    project.board.vias.push(Via {
        id: id.clone(),
        net: net.to_string(),
        x,
        y,
        diameter,
        drill,
        layers: Vec::new(),
        locked: false,
        kind: seda_core::ViaKind::Through,
    });
    Ok(id)
}

pub fn add_zone(
    project: &mut Project,
    net: &str,
    layers: Vec<String>,
    keepout: bool,
    clearance_mm: Option<f64>,
    polygon: Vec<Point2>,
) -> Result<String, String> {
    if polygon.len() < 3 {
        return Err("zone polygon needs at least 3 points".into());
    }
    let mut idxs = Vec::new();
    for l in &layers {
        idxs.push(
            project
                .board
                .layer_index(l)
                .ok_or_else(|| format!("unknown copper layer '{l}'"))?,
        );
    }
    let id = seda_core::stable_id(&format!(
        "zone:{}:{}:{}:{}",
        project.name,
        net,
        project.board.zones.len(),
        seda_core::sha256_hex_str(&format!("{:?}", polygon))
    ));
    project.board.zones.push(seda_core::Zone {
        id: id.clone(),
        net: net.to_string(),
        layers: idxs,
        keepout,
        clearance_mm: clearance_mm.unwrap_or(0.5),
        polygon,
    });
    Ok(id)
}

pub fn add_board_text(
    project: &mut Project,
    text: &str,
    x: f64,
    y: f64,
    layer: Option<&str>,
    size_mm: Option<f64>,
) -> Result<String, String> {
    let id = seda_core::stable_id(&format!(
        "text:{}:{}:{}:{}",
        project.name,
        project.board.texts.len(),
        x,
        y
    ));
    project.board.texts.push(seda_core::BoardText {
        id: id.clone(),
        text: text.to_string(),
        x,
        y,
        rotation: 0.0,
        size_mm: size_mm.unwrap_or(1.0),
        thickness_mm: 0.15,
        layer: layer.unwrap_or("F.SilkS").to_string(),
    });
    Ok(id)
}

pub fn remove_track(project: &mut Project, id: &str) -> bool {
    let before = project.board.tracks.len();
    project.board.tracks.retain(|t| t.id != id);
    project.board.tracks.len() != before
}

pub fn remove_via(project: &mut Project, id: &str) -> bool {
    let before = project.board.vias.len();
    project.board.vias.retain(|v| v.id != id);
    project.board.vias.len() != before
}

// ---------------------------------------------------------------------------
// sEDA-Routing plan import
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct RoutingPlacementPlan {
    #[serde(default)]
    moves: Vec<RoutingMove>,
    #[serde(default)]
    fixed: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct RoutingMove {
    reference: String,
    x: f64,
    y: f64,
    #[serde(default)]
    rotation: Option<f64>,
    #[serde(default)]
    side: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RoutingPlan {
    #[serde(default)]
    tracks: Vec<RoutingTrack>,
    #[serde(default)]
    vias: Vec<RoutingVia>,
    #[serde(default)]
    unrouted: Vec<serde_json::Value>,
    /// Authoritative nets replaced by this plan; empty for older plans.
    #[serde(default)]
    replaced_nets: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct RoutingTrack {
    net: String,
    layer: usize,
    width: f64,
    points: Vec<Point2>,
    #[serde(default)]
    uuid: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RoutingVia {
    net: String,
    x: f64,
    y: f64,
    diameter: f64,
    drill: f64,
    #[serde(default)]
    layers: Vec<usize>,
    #[serde(default)]
    uuid: Option<String>,
    #[serde(default)]
    kind: Option<String>,
}

fn routing_via_kind(kind: Option<&str>, layers: &[usize], copper_count: usize) -> ViaKind {
    if let Some(k) = kind.and_then(ViaKind::from_token) {
        return k;
    }
    let full = layers.len() == copper_count
        && layers.first() == Some(&0)
        && layers.last() == Some(&copper_count.saturating_sub(1));
    if layers.len() >= 2 && !full {
        if layers.first().copied().unwrap_or(0) > 0
            && layers.last().copied().unwrap_or(0) + 1 < copper_count
        {
            ViaKind::Buried
        } else {
            ViaKind::Blind
        }
    } else {
        ViaKind::Through
    }
}

fn unique_routing_id(base: &str, used: &mut BTreeSet<String>) -> String {
    if used.insert(base.to_string()) {
        return base.to_string();
    }
    let mut n = 0usize;
    loop {
        let cand = format!("{base}-{n}");
        if used.insert(cand.clone()) {
            return cand;
        }
        n += 1;
    }
}

pub fn import_routing_plans(
    project: &mut Project,
    placement_path: Option<&std::path::Path>,
    route_path: Option<&std::path::Path>,
) -> Result<PlanImportReport, String> {
    let mut report = PlanImportReport::default();
    let copper_count = project.board.copper_count();
    if let Some(p) = placement_path {
        let text = seda_core::read_text_bom(p)?;
        let plan: RoutingPlacementPlan = serde_json::from_str(&text)
            .map_err(|e| format!("invalid sEDA-Routing placement plan {}: {e}", p.display()))?;
        for mv in &plan.moves {
            if let Some(fp) = project
                .board
                .footprints
                .iter_mut()
                .find(|f| f.reference == mv.reference)
            {
                fp.x = mv.x;
                fp.y = mv.y;
                if let Some(r) = mv.rotation {
                    fp.rotation = r;
                }
                if let Some(s) = &mv.side {
                    let new_side = if s.eq_ignore_ascii_case("bottom") {
                        Side::Bottom
                    } else {
                        Side::Top
                    };
                    let old = fp.side;
                    fp.side = new_side;
                    remap_smd_layers(fp, old, new_side, copper_count);
                }
                report.applied_placement += 1;
            } else {
                report
                    .warnings
                    .push(format!("placement plan references unknown footprint '{}'", mv.reference));
            }
        }
        for r in &plan.fixed {
            if let Some(fp) = project.board.footprints.iter_mut().find(|f| &f.reference == r) {
                fp.locked = true;
            }
        }
    }
    if let Some(p) = route_path {
        let text = seda_core::read_text_bom(p)?;
        let plan: RoutingPlan = serde_json::from_str(&text)
            .map_err(|e| format!("invalid sEDA-Routing route plan {}: {e}", p.display()))?;
        let replacing = !plan.replaced_nets.is_empty();
        let replaced: BTreeSet<&str> = plan.replaced_nets.iter().map(|s| s.as_str()).collect();
        let mut existing_ids: BTreeSet<String> = BTreeSet::new();
        if replacing {
            // Authoritative replacement scope: preserve copper of nets the plan did not
            // select (for example zone nets left to the pour) and replace only listed nets.
            project.board.tracks.retain(|t| !replaced.contains(t.net.as_str()));
            project.board.vias.retain(|v| !replaced.contains(v.net.as_str()));
            existing_ids.extend(project.board.tracks.iter().map(|t| t.id.clone()));
            existing_ids.extend(project.board.vias.iter().map(|v| v.id.clone()));
        }
        let mut tracks = Vec::new();
        for (i, t) in plan.tracks.into_iter().enumerate() {
            if t.layer >= copper_count {
                report
                    .warnings
                    .push(format!("route plan track #{i} uses layer {} outside board stack; skipped", t.layer));
                continue;
            }
            let base = t.uuid.unwrap_or_else(|| format!("routing-track-{i}"));
            let id = if replacing {
                unique_routing_id(&base, &mut existing_ids)
            } else {
                base
            };
            let track = Track {
                id,
                net: t.net,
                layer: t.layer,
                width: t.width,
                points: t.points,
                locked: false,
            };
            if replacing {
                project.board.tracks.push(track);
            } else {
                tracks.push(track);
            }
        }
        let mut vias = Vec::new();
        for (i, v) in plan.vias.into_iter().enumerate() {
            let mut layers = v.layers;
            layers.retain(|l| *l < copper_count);
            if layers.is_empty() {
                layers = (0..copper_count).collect();
            }
            let kind = routing_via_kind(v.kind.as_deref(), &layers, copper_count);
            let base = v.uuid.unwrap_or_else(|| format!("routing-via-{i}"));
            let id = if replacing {
                unique_routing_id(&base, &mut existing_ids)
            } else {
                base
            };
            let via = Via {
                id,
                net: v.net,
                x: v.x,
                y: v.y,
                diameter: v.diameter,
                drill: v.drill,
                layers,
                locked: false,
                kind,
            };
            if replacing {
                project.board.vias.push(via);
            } else {
                vias.push(via);
            }
        }
        report.applied_tracks = if replacing { 0 } else { tracks.len() };
        report.applied_vias = if replacing { 0 } else { vias.len() };
        if !replacing {
            project.board.tracks = tracks;
            project.board.vias = vias;
        } else {
            report.applied_tracks = project
                .board
                .tracks
                .iter()
                .filter(|t| replaced.contains(t.net.as_str()))
                .count();
            report.applied_vias = project
                .board
                .vias
                .iter()
                .filter(|v| replaced.contains(v.net.as_str()))
                .count();
        }
        for u in plan.unrouted {
            let name = u
                .get("net")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| u.to_string());
            report.unrouted.push(name);
        }
    }
    if selection_is_empty(&report) {
        report.warnings.push("no placement or route plan was applied".into());
    }
    Ok(report)
}

/// Merge an sEDA-Routing incremental route plan (`seda-routing optimize --include-nets ...`): existing
/// tracks and vias of the `replaced_nets` are removed, the plan's tracks/vias are appended,
/// and all other copper is preserved.
pub fn import_routing_incremental(
    project: &mut Project,
    route_path: &std::path::Path,
    replaced_nets: &[String],
) -> Result<PlanImportReport, String> {
    let mut report = PlanImportReport::default();
    let copper_count = project.board.copper_count();
    let text = seda_core::read_text_bom(route_path)?;
    let plan: RoutingPlan = serde_json::from_str(&text)
        .map_err(|e| format!("invalid sEDA-Routing route plan {}: {e}", route_path.display()))?;
    let replaced: std::collections::BTreeSet<&str> =
        replaced_nets.iter().map(|s| s.as_str()).collect();
    let before_tracks = project.board.tracks.len();
    let before_vias = project.board.vias.len();
    project.board.tracks.retain(|t| !replaced.contains(t.net.as_str()));
    project.board.vias.retain(|v| !replaced.contains(v.net.as_str()));
    let removed_tracks = before_tracks - project.board.tracks.len();
    let removed_vias = before_vias - project.board.vias.len();
    let mut existing_ids: std::collections::BTreeSet<String> = project
        .board
        .tracks
        .iter()
        .map(|t| t.id.clone())
        .chain(project.board.vias.iter().map(|v| v.id.clone()))
        .collect();
    let mut added_tracks = 0usize;
    for (i, t) in plan.tracks.into_iter().enumerate() {
        if t.layer >= copper_count {
            report.warnings.push(format!(
                "incremental route track #{i} uses layer {} outside board stack; skipped",
                t.layer
            ));
            continue;
        }
        let mut id = t.uuid.unwrap_or_else(|| format!("routing-inc-trk-{i}"));
        if !existing_ids.insert(id.clone()) {
            let mut n = 0usize;
            loop {
                let cand = format!("routing-inc-trk-{i}-{n}");
                if existing_ids.insert(cand.clone()) {
                    id = cand;
                    break;
                }
                n += 1;
            }
        }
        project.board.tracks.push(Track {
            id,
            net: t.net,
            layer: t.layer,
            width: t.width,
            points: t.points,
            locked: false,
        });
        added_tracks += 1;
    }
    let mut added_vias = 0usize;
    for (i, v) in plan.vias.into_iter().enumerate() {
        let mut layers = v.layers;
        layers.retain(|l| *l < copper_count);
        if layers.is_empty() {
            layers = (0..copper_count).collect();
        }
        let mut id = v.uuid.unwrap_or_else(|| format!("routing-inc-via-{i}"));
        if !existing_ids.insert(id.clone()) {
            let mut n = 0usize;
            loop {
                let cand = format!("routing-inc-via-{i}-{n}");
                if existing_ids.insert(cand.clone()) {
                    id = cand;
                    break;
                }
                n += 1;
            }
        }
        let kind = routing_via_kind(v.kind.as_deref(), &layers, copper_count);
        project.board.vias.push(Via {
            id,
            net: v.net,
            x: v.x,
            y: v.y,
            diameter: v.diameter,
            drill: v.drill,
            layers,
            locked: false,
            kind,
        });
        added_vias += 1;
    }
    report.applied_tracks = added_tracks;
    report.applied_vias = added_vias;
    report.warnings.push(format!(
        "incremental route: removed {} track(s)/{} via(s), added {} track(s)/{} via(s) for net(s) {}",
        removed_tracks,
        removed_vias,
        added_tracks,
        added_vias,
        replaced_nets.join(",")
    ));
    for u in plan.unrouted {
        let name = u
            .get("net")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| u.to_string());
        report.unrouted.push(name);
    }
    Ok(report)
}

fn selection_is_empty(r: &PlanImportReport) -> bool {
    r.applied_placement == 0 && r.applied_tracks == 0 && r.applied_vias == 0 && r.unrouted.is_empty()
}

/// Compute a board-coordinate net summary (useful for reports/gates).
pub fn board_summary(project: &Project) -> serde_json::Value {
    let b = &project.board;
    serde_json::json!({
        "name": project.name,
        "revision": project.revision,
        "layers": b.copper_count(),
        "layer_names": b.copper_names(),
        "thickness_mm": b.thickness_mm,
        "outline_points": b.outline.len(),
        "footprints": b.footprints.len(),
        "locked_footprints": b.footprints.iter().filter(|f| f.locked).count(),
        "tracks": b.tracks.len(),
        "vias": b.vias.len(),
        "zones": b.zones.len(),
        "texts": b.texts.len(),
        "bbox": b.bbox(),
        "outline": b.outline,
    })
}

/// Utility for callers: rotate helper re-export check.
pub fn world_pad_center(fp: &BoardFootprint, pad: &BoardPad) -> Point2 {
    rotate_ccw(Point2::new(pad.x, pad.y), fp.rotation).add(Point2::new(fp.x, fp.y))
}

pub fn default_layers_for(count: usize) -> Vec<CopperLayer> {
    default_copper_layers(count)
}
