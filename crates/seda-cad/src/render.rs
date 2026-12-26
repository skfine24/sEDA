//! Dependency-free SVG rendering for PCB CAD documents.

use std::fmt::Write as _;

use seda_core::{Point2, Project};
use seda_library::Library;

use crate::collect_pads;

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn layer_color(layer: usize, copper_count: usize) -> &'static str {
    if layer == 0 {
        "#c62828"
    } else if layer == copper_count.saturating_sub(1) {
        "#1565c0"
    } else {
        match layer {
            1 => "#2e7d32",
            2 => "#ef6c00",
            3 => "#6a1b9a",
            _ => "#00838f",
        }
    }
}

fn poly_points(poly: &[Point2]) -> String {
    poly.iter()
        .map(|p| format!("{:.3},{:.3}", p.x, p.y))
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn render_board_svg(project: &Project, library: &Library) -> String {
    let board = &project.board;
    let bb = board.bbox().unwrap_or([0.0, 0.0, 60.0, 40.0]);
    let margin = 4.0;
    let (vx, vy, vw, vh) = (
        bb[0] - margin,
        bb[1] - margin,
        (bb[2] - bb[0]) + margin * 2.0,
        (bb[3] - bb[1]) + margin * 2.0,
    );
    let px = 12.0;
    let mut s = String::new();
    let _ = writeln!(
        s,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{:.0}\" height=\"{:.0}\" viewBox=\"{} {} {} {}\" style=\"background:#11161c\">",
        (vw * px).max(400.0),
        (vh * px).max(300.0),
        vx,
        vy,
        vw,
        vh
    );
    let _ = writeln!(s, "<title>{}</title>", xml_escape(&project.name));

    // Board substrate
    if board.outline.len() >= 3 {
        let _ = writeln!(
            s,
            "<polygon points=\"{}\" fill=\"#0f2a22\" stroke=\"#f4c542\" stroke-width=\"0.2\"/>",
            poly_points(&board.outline)
        );
        for cut in &board.cutouts {
            if cut.len() >= 3 {
                let _ = writeln!(
                    s,
                    "<polygon points=\"{}\" fill=\"#11161c\" stroke=\"#f4c542\" stroke-width=\"0.15\"/>",
                    poly_points(cut)
                );
            }
        }
    }

    // Footprint courtyards and reference labels
    for fp in &board.footprints {
        let cy = fp.courtyard_world();
        if cy.len() >= 3 {
            let _ = writeln!(
                s,
                "<polygon points=\"{}\" fill=\"none\" stroke=\"#8a94a6\" stroke-width=\"0.08\" stroke-dasharray=\"0.5 0.3\"/>",
                poly_points(&cy)
            );
        }
        let _ = writeln!(
            s,
            "<text x=\"{:.3}\" y=\"{:.3}\" font-family=\"monospace\" font-size=\"1.1\" fill=\"#e6edf3\" text-anchor=\"middle\">{}</text>",
            fp.x,
            fp.y - 0.3,
            xml_escape(&fp.reference)
        );
    }

    // Pads (copper)
    for pad in collect_pads(project, library) {
        let color = if pad.smd {
            match pad.layers.first() {
                Some(&l) => layer_color(l, board.copper_count()),
                None => "#9e9e9e",
            }
        } else {
            "#d4a017"
        };
        if pad.is_circle {
            let _ = writeln!(
                s,
                "<circle cx=\"{:.3}\" cy=\"{:.3}\" r=\"{:.3}\" fill=\"{}\" fill-opacity=\"0.85\" stroke=\"#ffffff\" stroke-width=\"0.04\"/>",
                pad.center.x, pad.center.y, pad.radius, color
            );
        } else if pad.polygon.len() >= 3 {
            let _ = writeln!(
                s,
                "<polygon points=\"{}\" fill=\"{}\" fill-opacity=\"0.85\" stroke=\"#ffffff\" stroke-width=\"0.04\"/>",
                poly_points(&pad.polygon),
                color
            );
        }
        if !pad.smd && pad.drill_mm > 0.0 {
            let _ = writeln!(
                s,
                "<circle cx=\"{:.3}\" cy=\"{:.3}\" r=\"{:.3}\" fill=\"#11161c\"/>",
                pad.center.x,
                pad.center.y,
                pad.drill_mm / 2.0
            );
        }
    }

    // Tracks
    for t in &board.tracks {
        if t.points.len() < 2 {
            continue;
        }
        let color = layer_color(t.layer, board.copper_count());
        let pts: Vec<String> = t
            .points
            .iter()
            .map(|p| format!("{:.3},{:.3}", p.x, p.y))
            .collect();
        let _ = writeln!(
            s,
            "<polyline points=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{:.3}\" stroke-linecap=\"round\" stroke-linejoin=\"round\" stroke-opacity=\"0.9\"/>",
            pts.join(" "),
            color,
            t.width
        );
    }

    // Vias
    for v in &board.vias {
        let _ = writeln!(
            s,
            "<circle cx=\"{:.3}\" cy=\"{:.3}\" r=\"{:.3}\" fill=\"#c0c6d0\" stroke=\"#11161c\" stroke-width=\"0.06\"/>",
            v.x,
            v.y,
            v.diameter / 2.0
        );
        let _ = writeln!(
            s,
            "<circle cx=\"{:.3}\" cy=\"{:.3}\" r=\"{:.3}\" fill=\"#11161c\"/>",
            v.x,
            v.y,
            v.drill / 2.0
        );
    }

    // Board texts
    for t in &board.texts {
        let _ = writeln!(
            s,
            "<text x=\"{:.3}\" y=\"{:.3}\" font-family=\"monospace\" font-size=\"{:.2}\" fill=\"#e6edf3\">{}</text>",
            t.x,
            t.y,
            t.size_mm.max(0.5),
            xml_escape(&t.text)
        );
    }

    // Zones (outlines only; sEDA native DRC/Gerber do not fill zones)
    for z in &board.zones {
        if z.polygon.len() >= 3 {
            let _ = writeln!(
                s,
                "<polygon points=\"{}\" fill=\"#f4c542\" fill-opacity=\"0.08\" stroke=\"#f4c542\" stroke-width=\"0.1\" stroke-dasharray=\"0.8 0.4\"/>",
                poly_points(&z.polygon)
            );
        }
    }

    // Legend
    let _ = writeln!(
        s,
        "<text x=\"{:.3}\" y=\"{:.3}\" font-family=\"monospace\" font-size=\"1.0\" fill=\"#8a94a6\">{} | {} layers | {} fps | {} tracks | {} vias</text>",
        vx + 1.0,
        vy + vh - 1.0,
        xml_escape(&project.name),
        board.copper_count(),
        board.footprints.len(),
        board.tracks.len(),
        board.vias.len()
    );
    s.push_str("</svg>\n");
    s
}
