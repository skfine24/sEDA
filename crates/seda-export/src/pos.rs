//! Pick-and-place (CPL/POS) CSV export from the PCB CAD document.

use seda_core::{Project, Side};
use seda_library::Library;

fn escape(s: &str) -> String {
    if s.contains(',') || s.contains('"') || s.contains('\n') || s.contains('\r') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

fn ref_key(r: &str) -> (String, u64, String) {
    let idx = r.find(|c: char| c.is_ascii_digit()).unwrap_or(r.len());
    let (prefix, digits) = r.split_at(idx);
    let n = digits
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .parse::<u64>()
        .unwrap_or(0);
    (prefix.to_string(), n, digits.to_string())
}

/// Pick-and-place CSV.
/// - `jlc = false`: detailed CSV (Designator, Mid X, Mid Y, Layer, Rotation, Value,
///   Package, Footprint, MPN, LCSC, DNP).
/// - `jlc = true`: JLCPCB CPL columns (Designator, Mid X, Mid Y, Layer, Rotation);
///   DNP footprints are omitted and board-only footprints are always omitted.
/// - `smd_only = true`: only footprints with at least one SMD pad.
pub fn pos_to_csv(project: &Project, library: &Library, jlc: bool, smd_only: bool) -> String {
    let dnp_of = |reference: &str| -> bool {
        project
            .schematic
            .symbols
            .iter()
            .find(|s| s.reference == reference)
            .map(|s| s.dnp)
            .unwrap_or(false)
    };
    let mut fps: Vec<&seda_core::BoardFootprint> = project
        .board
        .footprints
        .iter()
        .filter(|f| !f.board_only)
        .filter(|f| !(smd_only && !f.pads.iter().any(|p| p.smd)))
        .filter(|f| !(jlc && dnp_of(&f.reference)))
        .collect();
    fps.sort_by_key(|f| ref_key(&f.reference));
    let mut out = String::new();
    if jlc {
        out.push_str("Designator,Mid X,Mid Y,Layer,Rotation\n");
    } else {
        out.push_str("Designator,Mid X,Mid Y,Layer,Rotation,Value,Package,Footprint,MPN,LCSC,DNP\n");
    }
    for fp in fps {
        let layer = if fp.side == Side::Top { "Top" } else { "Bottom" };
        let rot = ((fp.rotation % 360.0) + 360.0) % 360.0;
        let x = format!("{:.3}", fp.x);
        let y = format!("{:.3}", fp.y);
        let rot_s = format!("{:.1}", rot);
        if jlc {
            let cols = [fp.reference.clone(), x, y, layer.to_string(), rot_s];
            out.push_str(&cols.iter().map(|c| escape(c)).collect::<Vec<_>>().join(","));
        } else {
            let part = library.get(&fp.part_id);
            let mpn = if fp.mpn.is_empty() {
                part.map(|p| p.mpn.clone()).unwrap_or_default()
            } else {
                fp.mpn.clone()
            };
            let lcsc = part
                .and_then(|p| p.sourcing.iter().find(|s| s.distributor.eq_ignore_ascii_case("LCSC")))
                .map(|s| s.sku.clone())
                .unwrap_or_default();
            let dnp = if dnp_of(&fp.reference) { "yes" } else { "no" };
            let cols = [
                fp.reference.clone(),
                x,
                y,
                layer.to_string(),
                rot_s,
                fp.value.clone(),
                fp.package.clone(),
                fp.footprint_id.clone(),
                mpn,
                lcsc,
                dnp.to_string(),
            ];
            out.push_str(&cols.iter().map(|c| escape(c)).collect::<Vec<_>>().join(","));
        }
        out.push('\n');
    }
    out
}
