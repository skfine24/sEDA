//! KiCad-compatible file writers: `.kicad_pcb`, `.kicad_sch`, `.kicad_pro`, plus a
//! `.kicad_pcb`/`.kicad_pro` importer.
//!
//! These are interchange mirrors of the sEDA-native project; the native schema
//! (`seda/1`) stays the source of truth.

pub mod import;
pub mod import_sch;
pub use import::{
    apply_kicad_pro, import_kicad_pcb, parse_kicad_pcb, sibling_pro_path, KicadImport,
    KicadImportReport,
};
pub use import_sch::{import_kicad_sch, parse_kicad_sch, KicadSchImport, KicadSchImportReport};

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

use seda_cad::{collect_pads, pad_net_map};
use seda_core::{write_text_atomic, LabelKind, PartDef, Project, Side, ViaKind};
use seda_library::Library;
use seda_schematic::extract_netlist;

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct KicadExport {
    pub files: Vec<String>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

fn fmt_num(x: f64) -> String {
    if (x - x.round()).abs() < 1e-9 {
        format!("{:.0}", x)
    } else {
        let s = format!("{:.6}", x);
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

fn escape_sexpr(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn uuid_for(seed: &str) -> String {
    seda_core::stable_id(seed)
}

fn sanitize_lib_name(part_id: &str) -> String {
    part_id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
        .collect()
}

fn kicad_layer_id(stack_index: usize, count: usize) -> usize {
    if stack_index == 0 {
        0
    } else if stack_index + 1 == count {
        2
    } else {
        4 + 2 * (stack_index - 1)
    }
}

fn pad_layers_kicad(layers: &[usize], count: usize, smd: bool) -> Vec<String> {
    if !smd {
        return vec!["*.Cu".into(), "*.Mask".into()];
    }
    let mut out = Vec::new();
    for &l in layers {
        if l == 0 {
            out.push("F.Cu".into());
            out.push("F.Paste".into());
            out.push("F.Mask".into());
        } else if l + 1 == count {
            out.push("B.Cu".into());
            out.push("B.Paste".into());
            out.push("B.Mask".into());
        } else {
            out.push(format!("In{l}.Cu"));
        }
    }
    if out.is_empty() {
        out.push("F.Cu".into());
    }
    out
}

/// Write a KiCad-compatible `.kicad_pcb`.
///
/// `include_tracks` should be false when exporting a clean work board for
/// sPCB routing (so the router plans every net from scratch).
pub fn write_kicad_pcb(
    project: &Project,
    library: &Library,
    path: &Path,
    include_tracks: bool,
) -> Result<Vec<String>, String> {
    let board = &project.board;
    let count = board.copper_count();
    let mut warnings = Vec::new();
    let pad_nets = pad_net_map(project, library);
    let netlist = extract_netlist(project, library);

    // Net table: all schematic net names plus any pad/track/via nets.
    let mut net_names: BTreeSet<String> = BTreeSet::new();
    for n in &netlist.nets {
        net_names.insert(n.name.clone());
    }
    for n in pad_nets.values() {
        if !n.is_empty() {
            net_names.insert(n.clone());
        }
    }
    for t in &board.tracks {
        if !t.net.is_empty() {
            net_names.insert(t.net.clone());
        }
    }
    for v in &board.vias {
        if !v.net.is_empty() {
            net_names.insert(v.net.clone());
        }
    }
    for z in &board.zones {
        if !z.net.is_empty() {
            net_names.insert(z.net.clone());
        }
    }
    let mut net_ids: BTreeMap<String, usize> = BTreeMap::new();
    for (i, n) in net_names.iter().enumerate() {
        net_ids.insert(n.clone(), i + 1);
    }

    let mut s = String::new();
    let _ = writeln!(s, "(kicad_pcb");
    let _ = writeln!(s, "\t(version 20241229)");
    let _ = writeln!(s, "\t(generator \"pcbnew\")");
    let _ = writeln!(s, "\t(generator_version \"9.0\")");
    let _ = writeln!(s, "\t(general");
    let _ = writeln!(s, "\t\t(thickness {})", fmt_num(board.thickness_mm));
    let _ = writeln!(s, "\t\t(legacy_teardrops no)");
    let _ = writeln!(s, "\t)");
    let _ = writeln!(s, "\t(paper \"A4\")");
    let _ = writeln!(s, "\t(layers");
    for (i, layer) in board.copper_layers.iter().enumerate() {
        let id = kicad_layer_id(i, count);
        let _ = writeln!(s, "\t\t({} \"{}\" signal)", id, escape_sexpr(&layer.name));
    }
    for (id, name) in [
        (13, "F.Paste"),
        (15, "B.Paste"),
        (5, "F.SilkS"),
        (7, "B.SilkS"),
        (1, "F.Mask"),
        (3, "B.Mask"),
        (17, "Dwgs.User"),
        (19, "Cmts.User"),
        (21, "Eco1.User"),
        (23, "Eco2.User"),
        (25, "Edge.Cuts"),
        (27, "Margin"),
        (31, "F.CrtYd"),
        (29, "B.CrtYd"),
        (35, "F.Fab"),
        (33, "B.Fab"),
    ] {
        let _ = writeln!(s, "\t\t({} \"{}\" user)", id, name);
    }
    let _ = writeln!(s, "\t)");
    let _ = writeln!(s, "\t(setup");
    if !board.dielectrics.is_empty() && board.copper_layers.len() >= 2 {
        let _ = writeln!(s, "\t\t(stackup");
        for (i, layer) in board.copper_layers.iter().enumerate() {
            if i > 0 {
                let gap = board
                    .dielectrics
                    .iter()
                    .find(|d| d.after_layer + 1 == i);
                let (th, er, material) = match gap {
                    Some(d) => (d.thickness_mm, d.epsilon_r, d.material.as_str()),
                    None => (0.2, 4.5, "FR4"),
                };
                let kind = if i % 2 == 0 { "core" } else { "prepreg" };
                let _ = writeln!(
                    s,
                    "\t\t\t(layer \"dielectric {i}\" (type \"{kind}\") (thickness {}) (material \"{}\") (epsilon_r {}) (loss_tangent 0.02))",
                    fmt_num(th),
                    escape_sexpr(if material.is_empty() { "FR4" } else { material }),
                    fmt_num(er)
                );
            }
            let _ = writeln!(
                s,
                "\t\t\t(layer \"{}\" (type \"copper\") (thickness {}))",
                escape_sexpr(&layer.name),
                fmt_num(layer.thickness_mm)
            );
        }
        let _ = writeln!(s, "\t\t)");
    }
    let _ = writeln!(s, "\t\t(pad_to_mask_clearance 0)");
    let _ = writeln!(s, "\t\t(allow_soldermask_bridges_in_footprints no)");
    let _ = writeln!(s, "\t\t(tenting front back)");
    let _ = writeln!(s, "\t)");
    let _ = writeln!(s, "\t(net 0 \"\")");
    for (name, id) in &net_ids {
        let _ = writeln!(s, "\t(net {} \"{}\")", id, escape_sexpr(name));
    }

    // Outline
    if board.outline.len() >= 3 {
        for i in 0..board.outline.len() {
            let a = board.outline[i];
            let b = board.outline[(i + 1) % board.outline.len()];
            let _ = writeln!(
                s,
                "\t(gr_line\n\t\t(start {} {})\n\t\t(end {} {})\n\t\t(stroke\n\t\t\t(width 0.1)\n\t\t\t(type solid)\n\t\t)\n\t\t(layer \"Edge.Cuts\")\n\t\t(uuid \"{}\")\n\t)",
                fmt_num(a.x),
                fmt_num(a.y),
                fmt_num(b.x),
                fmt_num(b.y),
                uuid_for(&format!("edge:{}:{i}", project.name))
            );
        }
    }
    for (ci, cut) in board.cutouts.iter().enumerate() {
        if cut.len() >= 3 {
            for i in 0..cut.len() {
                let a = cut[i];
                let b = cut[(i + 1) % cut.len()];
                let _ = writeln!(
                    s,
                    "\t(gr_line\n\t\t(start {} {})\n\t\t(end {} {})\n\t\t(stroke\n\t\t\t(width 0.1)\n\t\t\t(type solid)\n\t\t)\n\t\t(layer \"Edge.Cuts\")\n\t\t(uuid \"{}\")\n\t)",
                    fmt_num(a.x),
                    fmt_num(a.y),
                    fmt_num(b.x),
                    fmt_num(b.y),
                    uuid_for(&format!("cutout:{}:{ci}:{i}", project.name))
                );
            }
        }
    }

    // Footprints
    for fp in &board.footprints {
        let lib_id = if fp.footprint_id.is_empty() {
            fp.part_id.clone()
        } else {
            fp.footprint_id.clone()
        };
        let fp_layer = match fp.side {
            Side::Top => "F.Cu",
            Side::Bottom => "B.Cu",
        };
        // sEDA library footprints live in the `seda` namespace; imported KiCad footprints
        // keep their original `Lib:Footprint` identifier.
        let kicad_fp_id = if fp.part_id.is_empty() {
            lib_id.clone()
        } else {
            format!("seda:{lib_id}")
        };
        let _ = writeln!(s, "\t(footprint \"{}\"", escape_sexpr(&kicad_fp_id));
        let _ = writeln!(s, "\t\t(layer \"{}\")", fp_layer);
        let _ = writeln!(s, "\t\t(uuid \"{}\")", uuid_for(&format!("fp:{}:{}", project.name, fp.reference)));
        let _ = writeln!(
            s,
            "\t\t(at {} {} {})",
            fmt_num(fp.x),
            fmt_num(fp.y),
            fmt_num(fp.rotation)
        );
        if fp.locked {
            let _ = writeln!(s, "\t\t(locked yes)");
        }
        let cy_bb = seda_core::polygon_bbox(&fp.courtyard).unwrap_or_else(|| {
            let mut bb: Option<[f64; 4]> = None;
            for p in &fp.pads {
                let x0 = p.x - p.width / 2.0;
                let x1 = p.x + p.width / 2.0;
                let y0 = p.y - p.height / 2.0;
                let y1 = p.y + p.height / 2.0;
                match &mut bb {
                    Some(r) => {
                        r[0] = r[0].min(x0);
                        r[1] = r[1].min(y0);
                        r[2] = r[2].max(x1);
                        r[3] = r[3].max(y1);
                    }
                    None => bb = Some([x0, y0, x1, y1]),
                }
            }
            bb.unwrap_or([-2.0, -2.0, 2.0, 2.0])
        });
        let ref_y = cy_bb[1] - 0.8;
        let ref_layer = if !fp.silk_ref {
            "F.Fab"
        } else if fp.side == Side::Top {
            "F.SilkS"
        } else {
            "B.SilkS"
        };
        let ref_hide = if fp.silk_ref { "" } else { "\n\t\t\t(hide yes)" };
        let _ = writeln!(
            s,
            "\t\t(property \"Reference\" \"{}\"\n\t\t\t(at 0 {} 0)\n\t\t\t(layer \"{}\" ){}\n\t\t\t(uuid \"{}\")\n\t\t\t(effects\n\t\t\t\t(font\n\t\t\t\t\t(size 0.9 0.9)\n\t\t\t\t\t(thickness 0.15)\n\t\t\t\t)\n\t\t\t)\n\t\t)",
            escape_sexpr(&fp.reference),
            fmt_num(ref_y),
            ref_layer,
            ref_hide,
            uuid_for(&format!("refprop:{}:{}", project.name, fp.reference))
        );
        let _ = writeln!(
            s,
            "\t\t(property \"Value\" \"{}\"\n\t\t\t(at 0 {} 0)\n\t\t\t(layer \"F.Fab\")\n\t\t\t(hide yes)\n\t\t\t(uuid \"{}\")\n\t\t\t(effects\n\t\t\t\t(font\n\t\t\t\t\t(size 1 1)\n\t\t\t\t\t(thickness 0.15)\n\t\t\t\t)\n\t\t\t)\n\t\t)",
            escape_sexpr(&fp.value),
            fmt_num(cy_bb[3] + 0.8),
            uuid_for(&format!("valprop:{}:{}", project.name, fp.reference))
        );
        let _ = writeln!(
            s,
            "\t\t(property \"Footprint\" \"{}\"\n\t\t\t(at 0 0 0)\n\t\t\t(layer \"F.Fab\")\n\t\t\t(hide yes)\n\t\t\t(uuid \"{}\")\n\t\t\t(effects (font (size 1 1) (thickness 0.15)))\n\t\t)",
            escape_sexpr(&kicad_fp_id),
            uuid_for(&format!("fpprop:{}:{}", project.name, fp.reference))
        );
        let _ = writeln!(
            s,
            "\t\t(property \"Datasheet\" \"\"\n\t\t\t(at 0 0 0)\n\t\t\t(layer \"F.Fab\")\n\t\t\t(hide yes)\n\t\t\t(uuid \"{}\")\n\t\t\t(effects (font (size 1 1) (thickness 0.15)))\n\t\t)",
            uuid_for(&format!("dsprop:{}:{}", project.name, fp.reference))
        );
        let _ = writeln!(
            s,
            "\t\t(property \"Description\" \"{}\"\n\t\t\t(at 0 0 0)\n\t\t\t(layer \"F.Fab\")\n\t\t\t(hide yes)\n\t\t\t(uuid \"{}\")\n\t\t\t(effects (font (size 1 1) (thickness 0.15)))\n\t\t)",
            escape_sexpr(&fp.package),
            uuid_for(&format!("descprop:{}:{}", project.name, fp.reference))
        );
        let is_smd = fp.pads.iter().all(|p| p.smd) && !fp.pads.is_empty();
        let _ = writeln!(s, "\t\t(attr {})", if is_smd { "smd" } else { "through_hole" });
        let crt_layer = if fp.side == Side::Top { "F.CrtYd" } else { "B.CrtYd" };
        if fp.courtyard.len() >= 3 {
            let _ = writeln!(
                s,
                "\t\t(fp_rect\n\t\t\t(start {} {})\n\t\t\t(end {} {})\n\t\t\t(stroke\n\t\t\t\t(width 0.05)\n\t\t\t\t(type solid)\n\t\t\t)\n\t\t\t(fill none)\n\t\t\t(layer \"{}\")\n\t\t\t(uuid \"{}\")\n\t\t)",
                fmt_num(cy_bb[0]),
                fmt_num(cy_bb[1]),
                fmt_num(cy_bb[2]),
                fmt_num(cy_bb[3]),
                crt_layer,
                uuid_for(&format!("cy:{}:{}", project.name, fp.reference))
            );
        }
        for (pad_index, pad) in fp.pads.iter().enumerate() {
            let net = pad_nets
                .get(&(fp.reference.clone(), pad.number.clone()))
                .cloned()
                .unwrap_or_default();
            let net_id = net_ids.get(&net).copied().unwrap_or(0);
            let pad_kind = if pad.smd {
                "smd"
            } else if pad.plated {
                "thru_hole"
            } else {
                "np_thru_hole"
            };
            let shape = match pad.shape {
                seda_core::PadShape::Circle => "circle",
                seda_core::PadShape::Rect => "rect",
                seda_core::PadShape::Oval => "oval",
                seda_core::PadShape::RoundRect => "roundrect",
            };
            let layers = pad_layers_kicad(&pad.layers, count, pad.smd);
            let layers_str = layers
                .iter()
                .map(|l| format!("\"{}\"", l))
                .collect::<Vec<_>>()
                .join(" ");
            let _ = writeln!(s, "\t\t(pad \"{}\" {} {}", escape_sexpr(&pad.number), pad_kind, shape);
            // KiCad stores the absolute pad angle in the board file.
            let abs_pad_rot = (fp.rotation + pad.rotation) % 360.0;
            let _ = writeln!(
                s,
                "\t\t\t(at {} {} {})",
                fmt_num(pad.x),
                fmt_num(pad.y),
                fmt_num(abs_pad_rot)
            );
            let _ = writeln!(s, "\t\t\t(size {} {})", fmt_num(pad.width), fmt_num(pad.height));
            if !pad.smd && pad.drill_mm > 0.0 {
                let _ = writeln!(s, "\t\t\t(drill {})", fmt_num(pad.drill_mm));
            }
            let _ = writeln!(s, "\t\t\t(layers {})", layers_str);
            if pad.shape == seda_core::PadShape::RoundRect {
                let ratio = pad.roundrect_ratio.unwrap_or(0.25).clamp(0.0, 0.5);
                let _ = writeln!(s, "\t\t\t(roundrect_rratio {})", fmt_num(ratio));
            }
            if net_id != 0 {
                let _ = writeln!(s, "\t\t\t(net {} \"{}\")", net_id, escape_sexpr(&net));
            }
            if pad_kind != "np_thru_hole" {
                let _ = writeln!(s, "\t\t\t(pintype \"passive\")");
            }
            let _ = writeln!(
                s,
                "\t\t\t(uuid \"{}\")",
                uuid_for(&format!("pad:{}:{}:{}:{}", project.name, fp.reference, pad.number, pad_index))
            );
            let _ = writeln!(s, "\t\t)");
        }
        let _ = writeln!(s, "\t)");
    }

    // Tracks
    if include_tracks {
        for (ti, t) in board.tracks.iter().enumerate() {
            let Some(&net_id) = net_ids.get(&t.net) else {
                warnings.push(format!("track {} references undeclared net '{}'", t.id, t.net));
                continue;
            };
            let Some(layer_name) = board.layer_name(t.layer).map(|s| s.to_string()) else {
                warnings.push(format!("track {} references invalid layer index {}", t.id, t.layer));
                continue;
            };
            for (si, (a, b)) in t.segments().into_iter().enumerate() {
                let _ = writeln!(
                    s,
                    "\t(segment\n\t\t(start {} {})\n\t\t(end {} {})\n\t\t(width {})\n\t\t(layer \"{}\")\n\t\t(net {})\n\t\t(uuid \"{}\")\n\t)",
                    fmt_num(a.x),
                    fmt_num(a.y),
                    fmt_num(b.x),
                    fmt_num(b.y),
                    fmt_num(t.width),
                    layer_name,
                    net_id,
                    uuid_for(&format!("seg:{}:{ti}:{si}", t.id))
                );
            }
        }
        for v in &board.vias {
            let Some(&net_id) = net_ids.get(&v.net) else {
                warnings.push(format!("via {} references undeclared net '{}'", v.id, v.net));
                continue;
            };
            let span = v.layer_span(count);
            let top_idx = span.first().copied().unwrap_or(0).min(count.saturating_sub(1));
            let bottom_idx = span
                .last()
                .copied()
                .unwrap_or(count.saturating_sub(1))
                .min(count.saturating_sub(1));
            let top = board
                .copper_layers
                .get(top_idx)
                .map(|l| l.name.clone())
                .or_else(|| board.copper_layers.first().map(|l| l.name.clone()))
                .unwrap_or_else(|| "F.Cu".into());
            let bottom = board
                .copper_layers
                .get(bottom_idx)
                .map(|l| l.name.clone())
                .or_else(|| board.copper_layers.last().map(|l| l.name.clone()))
                .unwrap_or_else(|| "B.Cu".into());
            let partial_span = !(top_idx == 0 && bottom_idx + 1 == count);
            // KiCad only distinguishes through, blind/buried (`blind`) and microvia (`micro`).
            let kind_token = match v.kind {
                ViaKind::Micro => " micro",
                ViaKind::Blind | ViaKind::Buried => " blind",
                ViaKind::Through if partial_span => " blind",
                ViaKind::Through => "",
            };
            let _ = writeln!(
                s,
                "\t(via{}\n\t\t(at {} {})\n\t\t(size {})\n\t\t(drill {})\n\t\t(layers \"{}\" \"{}\")\n\t\t(net {})\n\t\t(uuid \"{}\")\n\t)",
                kind_token,
                fmt_num(v.x),
                fmt_num(v.y),
                fmt_num(v.diameter),
                fmt_num(v.drill),
                top,
                bottom,
                net_id,
                uuid_for(&format!("via:{}:{}", project.name, v.id))
            );
        }
    }
    // Zones: exported as unfilled KiCad zone outlines/keepouts (KiCad must refill
    // copper zones before manufacturing; native Gerber export does not fill them).
    if !board.zones.is_empty() {
        for z in &board.zones {
            let layers: Vec<usize> = if z.layers.is_empty() {
                (0..count).collect()
            } else {
                z.layers.clone()
            };
            for layer_idx in layers {
                let Some(layer_name) = board.layer_name(layer_idx).map(|s| s.to_string()) else {
                    continue;
                };
                let net_id = net_ids.get(&z.net).copied().unwrap_or(0);
                let _ = writeln!(s, "\t(zone");
                let _ = writeln!(s, "\t\t(net {})", if z.keepout { 0 } else { net_id });
                let _ = writeln!(
                    s,
                    "\t\t(net_name \"{}\")",
                    if z.keepout { String::new() } else { escape_sexpr(&z.net) }
                );
                let _ = writeln!(s, "\t\t(layer \"{}\")", layer_name);
                let _ = writeln!(
                    s,
                    "\t\t(uuid \"{}\")",
                    uuid_for(&format!("zone:{}:{}:{}:{}", project.name, z.id, layer_idx, layer_name))
                );
                let _ = writeln!(s, "\t\t(hatch edge 0.5)");
                if z.keepout {
                    let _ = writeln!(s, "\t\t(connect_pads\n\t\t\t(clearance 0)\n\t\t)");
                    let _ = writeln!(s, "\t\t(min_thickness 0.25)");
                    let _ = writeln!(
                        s,
                        "\t\t(keepout\n\t\t\t(tracks not_allowed)\n\t\t\t(vias not_allowed)\n\t\t\t(pads not_allowed)\n\t\t\t(copperpour not_allowed)\n\t\t\t(footprints allowed)\n\t\t)"
                    );
                    let _ = writeln!(s, "\t\t(fill\n\t\t\t(thermal_gap 0.5)\n\t\t\t(thermal_bridge_width 0.5)\n\t\t\t(island_removal_mode 0)\n\t\t)");
                } else {
                    let _ = writeln!(
                        s,
                        "\t\t(connect_pads yes\n\t\t\t(clearance {})\n\t\t)",
                        fmt_num(z.clearance_mm)
                    );
                    let _ = writeln!(s, "\t\t(min_thickness 0.25)");
                    let _ = writeln!(
                        s,
                        "\t\t(fill yes\n\t\t\t(thermal_gap 0.5)\n\t\t\t(thermal_bridge_width 0.5)\n\t\t\t(island_removal_mode 0)\n\t\t)"
                    );
                }
                let _ = writeln!(s, "\t\t(polygon");
                let pts: String = z
                    .polygon
                    .iter()
                    .map(|p| format!("(xy {} {})", fmt_num(p.x), fmt_num(p.y)))
                    .collect::<Vec<_>>()
                    .join(" ");
                let _ = writeln!(s, "\t\t\t(pts\n\t\t\t\t{}\n\t\t\t)", pts);
                let _ = writeln!(s, "\t\t)");
                let _ = writeln!(s, "\t)");
            }
        }
        warnings.push(format!(
            "{} zone(s) exported to .kicad_pcb as unfilled outlines/keepouts; refill zones in KiCad before manufacturing (native Gerber export does not fill zones)",
            board.zones.len()
        ));
    }
    for t in &board.texts {
        let layer = if t.layer == "F.Fab" || t.layer == "B.Fab" {
            t.layer.clone()
        } else {
            "F.SilkS".into()
        };
        let _ = writeln!(
            s,
            "\t(gr_text \"{}\"\n\t\t(at {} {} {})\n\t\t(layer \"{}\")\n\t\t(uuid \"{}\")\n\t\t(effects\n\t\t\t(font\n\t\t\t\t(size {} {})\n\t\t\t\t(thickness {})\n\t\t\t)\n\t\t)\n\t)",
            escape_sexpr(&t.text),
            fmt_num(t.x),
            fmt_num(t.y),
            fmt_num(t.rotation),
            layer,
            uuid_for(&format!("grtext:{}:{}", project.name, t.id)),
            fmt_num(t.size_mm),
            fmt_num(t.size_mm),
            fmt_num(t.thickness_mm)
        );
    }
    let _ = writeln!(s, ")");
    write_text_atomic(path, &s)?;
    Ok(warnings)
}

/// Write a KiCad-compatible `.kicad_pro` (netclasses and design rules).
pub fn write_kicad_pro(project: &Project, path: &Path, stem: &str) -> Result<(), String> {
    let classes: Vec<serde_json::Value> = project
        .netclasses
        .iter()
        .map(|c| {
            serde_json::json!({
                "name": c.name,
                "clearance": c.clearance,
                "track_width": c.width,
                "via_diameter": c.via_diameter,
                "via_drill": c.via_drill,
                "priority": -1,
            })
        })
        .collect();
    let mut assignments = serde_json::Map::new();
    for c in &project.netclasses {
        for n in &c.nets {
            assignments.insert(n.clone(), serde_json::Value::String(c.name.clone()));
        }
    }
    let mut patterns: Vec<serde_json::Value> = Vec::new();
    for c in &project.netclasses {
        for p in &c.patterns {
            patterns.push(serde_json::json!({"netclass": c.name, "pattern": p}));
        }
    }
    let value = serde_json::json!({
        "board": {
            "design_settings": {
                "rules": {
                    "min_track_width": project.design_rules.min_track_width,
                    "min_clearance": project.design_rules.min_clearance,
                    "min_via_diameter": project.design_rules.min_via_diameter,
                    "min_through_hole_diameter": project.design_rules.min_via_drill,
                    "min_hole_clearance": project.design_rules.hole_clearance,
                    "min_hole_to_hole": project.design_rules.hole_clearance,
                    "min_copper_edge_clearance": project.design_rules.copper_edge_clearance,
                    "min_via_annular_width": project.design_rules.min_annular_ring,
                    "min_text_height": project.design_rules.min_text_height,
                    "min_text_thickness": project.design_rules.min_text_thickness,
                    "solder_mask_min_width": project.design_rules.solder_mask_web_mm,
                    "min_silk_clearance": 0.0,
                    "min_resolved_spokes": 2
                }
            }
        },
        "meta": {
            "filename": format!("{stem}.kicad_pro"),
            "version": 1
        },
        "net_settings": {
            "classes": classes,
            "meta": {"version": 5},
            "netclass_assignments": assignments,
            "netclass_patterns": patterns
        }
    });
    let mut text = serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?;
    text.push('\n');
    write_text_atomic(path, &text)
}

fn emit_lib_symbol(s: &mut String, lib_name: &str, part: &PartDef) {
    let br = part.symbol.body_rect;
    let _ = writeln!(s, "\t\t(symbol \"seda:{}\"", escape_sexpr(lib_name));
    let _ = writeln!(s, "\t\t\t(exclude_from_sim no)");
    let _ = writeln!(s, "\t\t\t(in_bom {})", if part.in_bom { "yes" } else { "no" });
    let _ = writeln!(s, "\t\t\t(on_board {})", if part.on_board { "yes" } else { "no" });
    let _ = writeln!(
        s,
        "\t\t\t(property \"Reference\" \"{}\"\n\t\t\t\t(at 0 {} 0)\n\t\t\t\t(effects (font (size 1.27 1.27)))\n\t\t\t)",
        escape_sexpr(if part.ref_prefix.is_empty() { "U" } else { part.ref_prefix.as_str() }),
        fmt_num(br[3] + 1.27)
    );
    let _ = writeln!(
        s,
        "\t\t\t(property \"Value\" \"{}\"\n\t\t\t\t(at 0 {} 0)\n\t\t\t\t(effects (font (size 1.27 1.27)))\n\t\t\t)",
        escape_sexpr(&part.name),
        fmt_num(br[1] - 1.27)
    );
    let _ = writeln!(s, "\t\t\t(property \"Footprint\" \"\"\n\t\t\t\t(at 0 0 0)\n\t\t\t\t(effects (font (size 1.27 1.27)) (hide yes))\n\t\t\t)");
    let _ = writeln!(s, "\t\t\t(property \"Datasheet\" \"{}\"\n\t\t\t\t(at 0 0 0)\n\t\t\t\t(effects (font (size 1.27 1.27)) (hide yes))\n\t\t\t)", escape_sexpr(&part.datasheet));
    let _ = writeln!(
        s,
        "\t\t\t(property \"Description\" \"{}\"\n\t\t\t\t(at 0 0 0)\n\t\t\t\t(effects (font (size 1.27 1.27)) (hide yes))\n\t\t\t)",
        escape_sexpr(&part.description)
    );
    // Body graphics unit 0_1
    let _ = writeln!(s, "\t\t\t(symbol \"{}_0_1\"", escape_sexpr(lib_name));
    let _ = writeln!(
        s,
        "\t\t\t\t(rectangle\n\t\t\t\t\t(start {} {})\n\t\t\t\t\t(end {} {})\n\t\t\t\t\t(stroke (width 0.254) (type default))\n\t\t\t\t\t(fill (type background))\n\t\t\t\t)",
        fmt_num(br[0]),
        fmt_num(br[1]),
        fmt_num(br[2]),
        fmt_num(br[3])
    );
    let _ = writeln!(s, "\t\t\t)");
    // Pins unit 1_1
    let _ = writeln!(s, "\t\t\t(symbol \"{}_1_1\"", escape_sexpr(lib_name));
    for pin in &part.symbol.pins {
        let etype = pin.electrical_type.kicad_name();
        let pname = if pin.name.is_empty() { "~".to_string() } else { pin.name.clone() };
        let _ = writeln!(
            s,
            "\t\t\t\t(pin {} line\n\t\t\t\t\t(at {} {} {})\n\t\t\t\t\t(length {})\n\t\t\t\t\t(name \"{}\" (effects (font (size 1 1))))\n\t\t\t\t\t(number \"{}\" (effects (font (size 1 1))))\n\t\t\t\t)",
            etype,
            fmt_num(pin.x),
            fmt_num(pin.y),
            fmt_num(pin.orientation),
            fmt_num(if pin.length > 0.0 { pin.length } else { 1.27 }),
            escape_sexpr(&pname),
            escape_sexpr(&pin.number)
        );
    }
    let _ = writeln!(s, "\t\t\t)");
    let _ = writeln!(s, "\t\t)");
}

fn parse_hex_rgb(s: &str) -> Option<(u8, u8, u8)> {
    let t = s.trim().strip_prefix('#')?;
    if t.len() != 6 || !t.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let r = u8::from_str_radix(&t[0..2], 16).ok()?;
    let g = u8::from_str_radix(&t[2..4], 16).ok()?;
    let b = u8::from_str_radix(&t[4..6], 16).ok()?;
    Some((r, g, b))
}

/// Emit schematic functional block frames as KiCad dashed rectangles with bold title text
/// (KiCad 7+/9 `rectangle` and `text` sheet items), so the `.kicad_sch` mirror shows the
/// same organization as the sEDA editor, SVG and PDF.
fn emit_sch_blocks(s: &mut String, project: &Project) {
    for (i, b) in project.schematic.blocks.iter().enumerate() {
        if b.w <= 0.0 || b.h <= 0.0 {
            continue;
        }
        let fallback = seda_schematic::blocks::palette_color(i);
        let (r, g, bl) = b
            .color
            .as_deref()
            .and_then(parse_hex_rgb)
            .or_else(|| parse_hex_rgb(fallback))
            .unwrap_or((47, 129, 247));
        let _ = writeln!(
            s,
            "\t(rectangle\n\t\t(start {} {})\n\t\t(end {} {})\n\t\t(stroke\n\t\t\t(width 0.254)\n\t\t\t(type dash)\n\t\t\t(color {} {} {} 1)\n\t\t)\n\t\t(fill\n\t\t\t(type none)\n\t\t)\n\t\t(uuid \"{}\")\n\t)",
            fmt_num(b.x),
            fmt_num(b.y),
            fmt_num(b.x + b.w),
            fmt_num(b.y + b.h),
            r,
            g,
            bl,
            uuid_for(&format!("schblock:{}:{}:{i}", project.name, b.id))
        );
        if !b.name.trim().is_empty() {
            let _ = writeln!(
                s,
                "\t(text \"{}\"\n\t\t(exclude_from_sim no)\n\t\t(at {} {} 0)\n\t\t(effects (font (size 2 2) (thickness 0.4) (bold yes)) (justify left bottom))\n\t\t(uuid \"{}\")\n\t)",
                escape_sexpr(&b.name),
                fmt_num(b.x + 1.0),
                fmt_num(b.y - 0.8),
                uuid_for(&format!("schblocktext:{}:{}:{i}", project.name, b.id))
            );
        }
    }
}

/// Write a KiCad-compatible `.kicad_sch`.
pub fn write_kicad_sch(project: &Project, library: &Library, path: &Path) -> Result<Vec<String>, String> {
    let mut warnings = Vec::new();
    let root_uuid = uuid_for(&format!("schroot:{}", project.name));
    let mut s = String::new();
    let _ = writeln!(s, "(kicad_sch");
    let _ = writeln!(s, "\t(version 20250114)");
    let _ = writeln!(s, "\t(generator \"eeschema\")");
    let _ = writeln!(s, "\t(generator_version \"9.0\")");
    let _ = writeln!(s, "\t(uuid \"{}\")", root_uuid);
    let _ = writeln!(s, "\t(paper \"A4\")");
    let _ = writeln!(s, "\t(title_block");
    let _ = writeln!(s, "\t\t(title \"{}\")", escape_sexpr(&project.name));
    let _ = writeln!(s, "\t\t(rev \"{}\")", escape_sexpr(&project.revision));
    let _ = writeln!(s, "\t)");

    // Distinct parts used -> lib_symbols
    let mut used: BTreeMap<String, String> = BTreeMap::new();
    for sym in &project.schematic.symbols {
        let Some(part) = library.get(&sym.part_id) else {
            warnings.push(format!("{}: unknown part '{}' skipped in .kicad_sch", sym.reference, sym.part_id));
            continue;
        };
        used.entry(part.id.clone()).or_insert_with(|| sanitize_lib_name(&part.id));
    }
    let _ = writeln!(s, "\t(lib_symbols");
    for (part_id, lib_name) in &used {
        if let Some(part) = library.get(part_id) {
            emit_lib_symbol(&mut s, lib_name, part);
        }
    }
    let _ = writeln!(s, "\t)");

    // Functional block frames (dashed rectangles + bold titles)
    emit_sch_blocks(&mut s, project);

    // Junctions
    for (i, j) in project.schematic.junctions.iter().enumerate() {
        let _ = writeln!(
            s,
            "\t(junction\n\t\t(at {} {})\n\t\t(diameter 0)\n\t\t(color 0 0 0 0)\n\t\t(uuid \"{}\")\n\t)",
            fmt_num(j.x),
            fmt_num(j.y),
            uuid_for(&format!("schjunc:{}:{i}", project.name))
        );
    }
    // No-connects
    for (i, nc) in project.schematic.no_connects.iter().enumerate() {
        let _ = writeln!(
            s,
            "\t(no_connect\n\t\t(at {} {})\n\t\t(uuid \"{}\")\n\t)",
            fmt_num(nc.x),
            fmt_num(nc.y),
            uuid_for(&format!("schnc:{}:{i}", project.name))
        );
    }
    // Wires (split polylines into 2-point KiCad wires)
    let mut wire_i = 0usize;
    for w in &project.schematic.wires {
        for seg in w.points.windows(2) {
            let a = seg[0];
            let b = seg[1];
            let _ = writeln!(
                s,
                "\t(wire\n\t\t(pts\n\t\t\t(xy {} {}) (xy {} {})\n\t\t)\n\t\t(stroke\n\t\t\t(width 0)\n\t\t\t(type default)\n\t\t)\n\t\t(uuid \"{}\")\n\t)",
                fmt_num(a.x),
                fmt_num(a.y),
                fmt_num(b.x),
                fmt_num(b.y),
                uuid_for(&format!("schwire:{}:{wire_i}", project.name))
            );
            wire_i += 1;
        }
    }
    // Labels: local labels stay `label`; global/power labels are exported as KiCad
    // `global_label` so KiCad netlist names match sEDA net names (no "/" sheet prefix).
    for (i, l) in project.schematic.labels.iter().enumerate() {
        let kind = match l.kind {
            LabelKind::Local => "label",
            LabelKind::Global | LabelKind::Power => "global_label",
        };
        let shape = if kind == "global_label" { "\t\t(shape passive)\n" } else { "" };
        let _ = writeln!(
            s,
            "\t({} \"{}\"\n{}\t\t(at {} {} {})\n\t\t(effects (font (size 1.27 1.27)) (justify left bottom))\n\t\t(uuid \"{}\")\n\t)",
            kind,
            escape_sexpr(&l.name),
            shape,
            fmt_num(l.x),
            fmt_num(l.y),
            fmt_num(l.rotation),
            uuid_for(&format!("schlabel:{}:{i}", project.name))
        );
    }
    // Texts
    for (i, t) in project.schematic.texts.iter().enumerate() {
        let _ = writeln!(
            s,
            "\t(text \"{}\"\n\t\t(exclude_from_sim no)\n\t\t(at {} {} {})\n\t\t(effects (font (size 1.27 1.27)))\n\t\t(uuid \"{}\")\n\t)",
            escape_sexpr(&t.text),
            fmt_num(t.x),
            fmt_num(t.y),
            fmt_num(t.rotation),
            uuid_for(&format!("schtext:{}:{i}", project.name))
        );
    }
    // Symbol instances
    for (si, sym) in project.schematic.symbols.iter().enumerate() {
        let Some(part) = library.get(&sym.part_id) else {
            continue;
        };
        let Some(lib_name) = used.get(&part.id) else {
            continue;
        };
        let sym_uuid = if sym.id.is_empty() {
            uuid_for(&format!("schsym:{}:{si}", project.name))
        } else {
            uuid_for(&format!("schsym:{}:{}", project.name, sym.id))
        };
        let _ = writeln!(s, "\t(symbol");
        let _ = writeln!(s, "\t\t(lib_id \"seda:{}\")", escape_sexpr(lib_name));
        let _ = writeln!(
            s,
            "\t\t(at {} {} {})",
            fmt_num(sym.x),
            fmt_num(sym.y),
            fmt_num(sym.rotation)
        );
        let _ = writeln!(s, "\t\t(unit {})", sym.unit.max(1));
        let _ = writeln!(s, "\t\t(exclude_from_sim no)");
        let _ = writeln!(s, "\t\t(in_bom {})", if part.in_bom { "yes" } else { "no" });
        let _ = writeln!(s, "\t\t(on_board {})", if part.on_board { "yes" } else { "no" });
        let _ = writeln!(s, "\t\t(dnp {})", if sym.dnp { "yes" } else { "no" });
        let _ = writeln!(s, "\t\t(uuid \"{}\")", sym_uuid);
        let br = part.symbol.body_rect;
        let _ = writeln!(
            s,
            "\t\t(property \"Reference\" \"{}\"\n\t\t\t(at {} {} 0)\n\t\t\t(effects (font (size 1.27 1.27)))\n\t\t)",
            escape_sexpr(&sym.reference),
            fmt_num(sym.x),
            fmt_num(sym.y - br[3] - 1.27)
        );
        let _ = writeln!(
            s,
            "\t\t(property \"Value\" \"{}\"\n\t\t\t(at {} {} 0)\n\t\t\t(effects (font (size 1.27 1.27)))\n\t\t)",
            escape_sexpr(&sym.value),
            fmt_num(sym.x),
            fmt_num(sym.y - br[1] + 1.27)
        );
        let fp = part.footprint(&sym.footprint_id);
        let fp_name = fp.map(|f| format!("seda:{}", f.id)).unwrap_or_default();
        let _ = writeln!(
            s,
            "\t\t(property \"Footprint\" \"{}\"\n\t\t\t(at {} {} 0)\n\t\t\t(effects (font (size 0.8 0.8)) (hide yes))\n\t\t)",
            escape_sexpr(&fp_name),
            fmt_num(sym.x),
            fmt_num(sym.y)
        );
        let _ = writeln!(
            s,
            "\t\t(property \"Datasheet\" \"\"\n\t\t\t(at {} {} 0)\n\t\t\t(effects (font (size 1 1)) (hide yes))\n\t\t)",
            fmt_num(sym.x),
            fmt_num(sym.y)
        );
        let _ = writeln!(
            s,
            "\t\t(property \"Description\" \"{}\"\n\t\t\t(at {} {} 0)\n\t\t\t(effects (font (size 1.27 1.27)) (hide yes))\n\t\t)",
            escape_sexpr(&part.description),
            fmt_num(sym.x),
            fmt_num(sym.y)
        );
        for pin in &part.symbol.pins {
            let _ = writeln!(
                s,
                "\t\t(pin \"{}\"\n\t\t\t(uuid \"{}\")\n\t\t)",
                escape_sexpr(&pin.number),
                uuid_for(&format!("schpin:{}:{}:{}", project.name, sym_uuid, pin.number))
            );
        }
        let _ = writeln!(s, "\t\t(instances");
        let _ = writeln!(s, "\t\t\t(project \"{}\"", escape_sexpr(&project.name));
        let _ = writeln!(s, "\t\t\t\t(path \"/{}\"", root_uuid);
        let _ = writeln!(s, "\t\t\t\t\t(reference \"{}\")", escape_sexpr(&sym.reference));
        let _ = writeln!(s, "\t\t\t\t\t(unit {})", sym.unit.max(1));
        let _ = writeln!(s, "\t\t\t\t)");
        let _ = writeln!(s, "\t\t\t)");
        let _ = writeln!(s, "\t\t)");
        let _ = writeln!(s, "\t)");
    }
    let _ = writeln!(s, "\t(sheet_instances");
    let _ = writeln!(s, "\t\t(path \"/\"");
    let _ = writeln!(s, "\t\t\t(page \"1\")");
    let _ = writeln!(s, "\t\t)");
    let _ = writeln!(s, "\t)");
    let _ = writeln!(s, "\t(embedded_fonts no)");
    let _ = writeln!(s, ")");
    write_text_atomic(path, &s)?;
    Ok(warnings)
}

/// Write all three KiCad-compatible mirror files into `dir` with base name `stem`.
pub fn export_kicad(
    project: &Project,
    library: &Library,
    dir: &Path,
    stem: &str,
    include_tracks: bool,
) -> Result<KicadExport, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let pcb = dir.join(format!("{stem}.kicad_pcb"));
    let sch = dir.join(format!("{stem}.kicad_sch"));
    let pro = dir.join(format!("{stem}.kicad_pro"));
    let mut out = KicadExport::default();
    out.warnings.extend(write_kicad_pcb(project, library, &pcb, include_tracks)?);
    out.warnings.extend(write_kicad_sch(project, library, &sch)?);
    write_kicad_pro(project, &pro, stem)?;
    out.files.push(pcb.to_string_lossy().to_string());
    out.files.push(sch.to_string_lossy().to_string());
    out.files.push(pro.to_string_lossy().to_string());
    Ok(out)
}

/// Expose pad geometry helper for callers needing pad nets without importing cad.
pub fn board_pad_nets(project: &Project, library: &Library) -> BTreeMap<(String, String), String> {
    let _ = collect_pads;
    pad_net_map(project, library)
}
