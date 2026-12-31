//! Minimal dependency-free PDF writer and A4 landscape drawing generators:
//! schematic drawing and component placement drawing (plus placement table pages).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Write as _;

use flate2::write::ZlibEncoder;
use flate2::Compression;

use seda_cad::{collect_pads, pad_net_map};
use seda_core::{polygon_bbox, symbol_local_to_sheet, LabelKind, Point2, Project, Side};
use seda_library::Library;

use crate::font::{self, TrueTypeFont};

pub const A4_LANDSCAPE: (f32, f32) = (841.8898, 595.2756);
const MARGIN: f32 = 18.0;
const TITLE_H: f32 = 26.0;

type Rgb = (f32, f32, f32);

fn rgb(r: u8, g: u8, b: u8) -> Rgb {
    (r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0)
}

/// Parse `#rrggbb` into an RGB color.
fn hex_rgb(s: &str) -> Option<Rgb> {
    let h = s.trim().strip_prefix('#')?;
    if h.len() != 6 || !h.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let r = u8::from_str_radix(&h[0..2], 16).ok()?;
    let g = u8::from_str_radix(&h[2..4], 16).ok()?;
    let b = u8::from_str_radix(&h[4..6], 16).ok()?;
    Some(rgb(r, g, b))
}

fn pdf_text_escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            c if (c as u32) < 0x20 || (c as u32) > 0x7e => out.push('?'),
            c => out.push(c),
        }
    }
    out
}

struct Page {
    content: String,
    used_embedded: bool,
    glyphs: BTreeMap<u16, char>,
}

fn pdf_title_string(title: &str) -> String {
    if title.chars().all(|c| (c as u32) >= 0x20 && (c as u32) <= 0x7e) {
        return format!("({})", pdf_text_escape(title));
    }
    let mut units: Vec<u16> = vec![0xFEFF];
    units.extend(title.encode_utf16());
    let mut hex = String::from("<");
    for u in units {
        let _ = write!(hex, "{u:04X}");
    }
    hex.push('>');
    hex
}

fn deflate_bytes(data: &[u8]) -> Option<Vec<u8>> {
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::new(6));
    enc.write_all(data).ok()?;
    enc.finish().ok()
}

fn pdf_utf16_hex(ch: char) -> String {
    let mut buf = [0u16; 2];
    let units = ch.encode_utf16(&mut buf);
    let mut out = String::new();
    for u in units {
        let _ = write!(out, "{u:04X}");
    }
    out
}

/// Build the five embedded Type0/CIDFontType2 objects (ids 6..=10): Type0 font, descendant
/// CIDFont, FontDescriptor, FontFile2 stream (deflated) and ToUnicode CMap.
fn embedded_font_objects(font: &TrueTypeFont, glyphs: &BTreeMap<u16, char>) -> Vec<Vec<u8>> {
    let unit = 1000.0 / font.units_per_em as f32;
    let bbox = [
        (font.bbox[0] as f32 * unit).round() as i32,
        (font.bbox[1] as f32 * unit).round() as i32,
        (font.bbox[2] as f32 * unit).round() as i32,
        (font.bbox[3] as f32 * unit).round() as i32,
    ];
    let ascent = (font.ascent as f32 * unit).round() as i32;
    let descent = (font.descent as f32 * unit).round() as i32;
    let cap_height = (ascent as f32 * 0.7).round() as i32;
    let compressed = deflate_bytes(&font.data);
    let font_file = match &compressed {
        Some(comp) => {
            let mut obj: Vec<u8> = Vec::new();
            obj.extend_from_slice(
                format!(
                    "<< /Length {} /Length1 {} /Filter /FlateDecode >>\nstream\n",
                    comp.len(),
                    font.data.len()
                )
                .as_bytes(),
            );
            obj.extend_from_slice(comp);
            obj.extend_from_slice(b"\nendstream");
            obj
        }
        None => {
            let mut obj: Vec<u8> = Vec::new();
            obj.extend_from_slice(
                format!("<< /Length {} /Length1 {} >>\nstream\n", font.data.len(), font.data.len())
                    .as_bytes(),
            );
            obj.extend_from_slice(&font.data);
            obj.extend_from_slice(b"\nendstream");
            obj
        }
    };
    // Widths array W: default width 1000, per used glyph [gid [width]].
    let mut w = String::from("[");
    let mut first = true;
    for gid in glyphs.keys().copied() {
        if !first {
            w.push(' ');
        }
        first = false;
        let _ = write!(w, "{} [{}]", gid, font.advance_1000(gid).round() as i32);
    }
    w.push(']');
    let descendant = format!(
        "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /SEDAEmbedded /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor 8 0 R /DW 1000 /W {w} /CIDToGIDMap /Identity >>"
    );
    let descriptor = format!(
        "<< /Type /FontDescriptor /FontName /SEDAEmbedded /Flags 32 /FontBBox [{} {} {} {}] /ItalicAngle 0 /Ascent {ascent} /Descent {descent} /CapHeight {cap_height} /StemV 80 /FontFile2 9 0 R >>",
        bbox[0], bbox[1], bbox[2], bbox[3]
    );
    // ToUnicode CMap (bfchar blocks of at most 100 entries).
    let mut cmap = String::new();
    let _ = write!(
        cmap,
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n"
    );
    let entries: Vec<(u16, char)> = glyphs.iter().map(|(g, c)| (*g, *c)).collect();
    for chunk in entries.chunks(100) {
        let _ = writeln!(cmap, "{} beginbfchar", chunk.len());
        for (gid, ch) in chunk {
            let _ = writeln!(cmap, "<{gid:04X}> <{}>", pdf_utf16_hex(*ch));
        }
        cmap.push_str("endbfchar\n");
    }
    cmap.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    let cmap_stream = format!(
        "<< /Length {} >>\nstream\n{}endstream",
        cmap.len(),
        cmap
    );
    let type0 = "<< /Type /Font /Subtype /Type0 /BaseFont /SEDAEmbedded /Encoding /Identity-H /DescendantFonts [7 0 R] /ToUnicode 10 0 R >>".to_string();
    vec![
        type0.into_bytes(),
        descendant.into_bytes(),
        descriptor.into_bytes(),
        font_file,
        cmap_stream.into_bytes(),
    ]
}

struct PdfDoc {
    pages: Vec<Page>,
}

impl PdfDoc {
    fn new() -> Self {
        Self { pages: Vec::new() }
    }
    fn add_page(&mut self, c: Canvas) {
        self.pages.push(Page {
            content: c.s,
            used_embedded: c.used_embedded,
            glyphs: c.glyphs,
        });
    }
    fn finish(self, title: &str) -> Vec<u8> {
        let mut pages = self.pages;
        if pages.is_empty() {
            pages.push(Page {
                content: String::new(),
                used_embedded: false,
                glyphs: BTreeMap::new(),
            });
        }
        let mut glyphs: BTreeMap<u16, char> = BTreeMap::new();
        for pg in &pages {
            if pg.used_embedded {
                for (g, c) in &pg.glyphs {
                    glyphs.entry(*g).or_insert(*c);
                }
            }
        }
        let embedded = !glyphs.is_empty();
        let font = if embedded { font::system_font() } else { None };
        let embedded = embedded && font.is_some();
        let n = pages.len();
        let page_base = if embedded { 11 } else { 6 };
        let page_ids: Vec<usize> = (0..n).map(|i| page_base + i * 2).collect();
        let kids: String = page_ids
            .iter()
            .map(|id| format!("{id} 0 R"))
            .collect::<Vec<_>>()
            .join(" ");
        let mut objects: Vec<Vec<u8>> = Vec::new();
        objects.push("<< /Type /Catalog /Pages 2 0 R >>".as_bytes().to_vec());
        objects.push(format!("<< /Type /Pages /Kids [{kids}] /Count {n} >>").into_bytes());
        objects.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_vec());
        objects.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>".to_vec());
        objects.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Courier /Encoding /WinAnsiEncoding >>".to_vec());
        if embedded {
            if let Some(f) = font {
                objects.extend(embedded_font_objects(&f, &glyphs));
            }
        }
        let font_res = if embedded {
            "<< /Font << /F1 3 0 R /F2 4 0 R /F3 5 0 R /F4 6 0 R >> >>"
        } else {
            "<< /Font << /F1 3 0 R /F2 4 0 R /F3 5 0 R >> >>"
        };
        for (i, page) in pages.iter().enumerate() {
            let content_id = page_ids[i] + 1;
            let page_obj = format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {:.4} {:.4}] /Resources {} /Contents {content_id} 0 R >>",
                A4_LANDSCAPE.0, A4_LANDSCAPE.1, font_res
            );
            objects.push(page_obj.into_bytes());
            let mut stream = Vec::new();
            stream.extend_from_slice(format!("<< /Length {} >>\nstream\n", page.content.len() + 1).as_bytes());
            stream.extend_from_slice(page.content.as_bytes());
            stream.push(b'\n');
            stream.extend_from_slice(b"endstream");
            objects.push(stream);
        }
        let mut out: Vec<u8> = Vec::new();
        out.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");
        let mut offsets: Vec<usize> = Vec::new();
        for (i, obj) in objects.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend_from_slice(obj);
            out.extend_from_slice(b"\nendobj\n");
        }
        let xref_offset = out.len();
        let mut xref = String::new();
        let _ = writeln!(xref, "xref\n0 {}", objects.len() + 1);
        xref.push_str("0000000000 65535 f \n");
        for off in &offsets {
            let _ = writeln!(xref, "{:010} 00000 n ", off);
        }
        let _ = writeln!(
            xref,
            "trailer\n<< /Size {} /Root 1 0 R /Info << /Title {} /Producer (sEDA) >> >>",
            objects.len() + 1,
            pdf_title_string(title)
        );
        let _ = writeln!(xref, "startxref\n{xref_offset}\n%%EOF");
        out.extend_from_slice(xref.as_bytes());
        out
    }
}

struct Canvas {
    s: String,
    used_embedded: bool,
    glyphs: BTreeMap<u16, char>,
}

impl Canvas {
    fn new() -> Self {
        Self {
            s: String::new(),
            used_embedded: false,
            glyphs: BTreeMap::new(),
        }
    }
    fn fill(&mut self, c: Rgb) {
        let _ = writeln!(self.s, "{:.4} {:.4} {:.4} rg", c.0, c.1, c.2);
    }
    fn stroke(&mut self, c: Rgb) {
        let _ = writeln!(self.s, "{:.4} {:.4} {:.4} RG", c.0, c.1, c.2);
    }
    fn line_width(&mut self, w: f32) {
        let _ = writeln!(self.s, "{w:.3} w");
    }
    fn dash(&mut self, on: f32, off: f32) {
        let _ = writeln!(self.s, "[{on:.2} {off:.2}] 0 d");
    }
    fn solid(&mut self) {
        let _ = writeln!(self.s, "[] 0 d");
    }
    fn poly_path(&mut self, pts: &[(f32, f32)], close: bool) {
        if pts.is_empty() {
            return;
        }
        let _ = writeln!(self.s, "{:.3} {:.3} m", pts[0].0, pts[0].1);
        for p in &pts[1..] {
            let _ = writeln!(self.s, "{:.3} {:.3} l", p.0, p.1);
        }
        if close {
            let _ = writeln!(self.s, "h");
        }
    }
    fn fill_poly(&mut self, pts: &[(f32, f32)], c: Rgb) {
        self.fill(c);
        self.poly_path(pts, true);
        let _ = writeln!(self.s, "f");
    }
    fn fill_stroke_poly(&mut self, pts: &[(f32, f32)], fill: Rgb, stroke: Rgb, width: f32) {
        self.fill(fill);
        self.stroke(stroke);
        self.line_width(width);
        self.poly_path(pts, true);
        let _ = writeln!(self.s, "B");
    }
    fn stroke_poly(&mut self, pts: &[(f32, f32)], c: Rgb, width: f32, close: bool) {
        self.stroke(c);
        self.line_width(width);
        self.poly_path(pts, close);
        let _ = writeln!(self.s, "S");
    }
    fn line(&mut self, a: (f32, f32), b: (f32, f32), c: Rgb, width: f32) {
        self.stroke(c);
        self.line_width(width);
        let _ = writeln!(self.s, "{:.3} {:.3} m {:.3} {:.3} l S", a.0, a.1, b.0, b.1);
    }
    fn fill_circle(&mut self, c0: (f32, f32), r: f32, c: Rgb) {
        let mut pts = Vec::with_capacity(16);
        for i in 0..16 {
            let a = i as f32 * std::f32::consts::TAU / 16.0;
            pts.push((c0.0 + r * a.cos(), c0.1 + r * a.sin()));
        }
        self.fill_poly(&pts, c);
    }
    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, stroke: Rgb, width: f32) {
        self.stroke(stroke);
        self.line_width(width);
        let _ = writeln!(self.s, "{x:.3} {y:.3} {w:.3} {h:.3} re S");
    }
    fn rect_fill(&mut self, x: f32, y: f32, w: f32, h: f32, fill: Rgb) {
        self.fill(fill);
        let _ = writeln!(self.s, "{x:.3} {y:.3} {w:.3} {h:.3} re f");
    }
    fn text(&mut self, x: f32, y: f32, size: f32, font: &str, align: &str, text: &str, c: Rgb) {
        if text.is_empty() {
            return;
        }
        let ascii = text.chars().all(|ch| (ch as u32) >= 0x20 && (ch as u32) <= 0x7e);
        if !ascii {
            if let Some(ttf) = font::system_font() {
                if let Some(gids) = ttf.encode(text) {
                    let width: f32 = gids
                        .iter()
                        .map(|(gid, _)| ttf.advance_1000(*gid))
                        .sum::<f32>()
                        * size
                        / 1000.0;
                    let tx = match align {
                        "center" => x - width / 2.0,
                        "right" => x - width,
                        _ => x,
                    };
                    for (gid, ch) in &gids {
                        self.glyphs.entry(*gid).or_insert(*ch);
                    }
                    self.used_embedded = true;
                    self.fill(c);
                    let mut hex = String::with_capacity(gids.len() * 4);
                    for (gid, _) in &gids {
                        let _ = write!(hex, "{gid:04X}");
                    }
                    let _ = writeln!(
                        self.s,
                        "BT /F4 {:.2} Tf {:.3} {:.3} Td <{}> Tj ET",
                        size, tx, y, hex
                    );
                    return;
                }
            }
        }
        let est_w = text.chars().count() as f32 * size * if font == "F3" { 0.60 } else { 0.52 };
        let tx = match align {
            "center" => x - est_w / 2.0,
            "right" => x - est_w,
            _ => x,
        };
        self.fill(c);
        let _ = writeln!(
            self.s,
            "BT /{} {:.2} Tf {:.3} {:.3} Td ({}) Tj ET",
            font,
            size,
            tx,
            y,
            pdf_text_escape(text)
        );
    }
}

#[derive(Clone, Copy)]
struct View {
    scale: f32,
    min_x: f32,
    min_y: f32,
    ox: f32,
    oy: f32, // page y at world min_y
}

impl View {
    fn pt(&self, p: Point2) -> (f32, f32) {
        (
            self.ox + (p.x as f32 - self.min_x) * self.scale,
            self.oy - (p.y as f32 - self.min_y) * self.scale,
        )
    }
}

fn fit_view(bbox: [f32; 4], area: [f32; 4], pad: f32, max_scale: f32) -> View {
    // area = [x, y_bottom, width, height] in PDF points
    let w = (bbox[2] - bbox[0]).max(0.1);
    let h = (bbox[3] - bbox[1]).max(0.1);
    let scale = ((area[2] - 2.0 * pad) / w)
        .min((area[3] - 2.0 * pad) / h)
        .min(max_scale)
        .max(0.05);
    let used_w = w * scale;
    let used_h = h * scale;
    let ox = area[0] + (area[2] - used_w) / 2.0;
    let area_top = area[1] + area[3];
    let oy = area_top - (area[3] - used_h) / 2.0;
    View {
        scale,
        min_x: bbox[0],
        min_y: bbox[1],
        ox,
        oy,
    }
}

fn draw_frame(c: &mut Canvas, title: &str, subtitle: &str, left_lines: &[String], right_lines: &[String]) {
    let (pw, ph) = A4_LANDSCAPE;
    let ink = rgb(30, 36, 44);
    let gray = rgb(90, 100, 112);
    c.rect(MARGIN, MARGIN, pw - 2.0 * MARGIN, ph - 2.0 * MARGIN, ink, 1.2);
    let ty = MARGIN + TITLE_H;
    c.rect(MARGIN, MARGIN, pw - 2.0 * MARGIN, TITLE_H, ink, 0.8);
    // vertical divider for title block
    let midx = MARGIN + 300.0;
    c.line((midx, MARGIN), (midx, ty), gray, 0.6);
    c.text(MARGIN + 8.0, MARGIN + 15.5, 13.0, "F2", "left", title, ink);
    c.text(MARGIN + 8.0, MARGIN + 6.0, 7.5, "F1", "left", subtitle, gray);
    for (i, line) in left_lines.iter().enumerate().take(2) {
        c.text(midx + 8.0, ty - 8.0 - i as f32 * 9.0, 7.5, "F1", "left", line, ink);
    }
    for (i, line) in right_lines.iter().enumerate().take(2) {
        c.text(pw - MARGIN - 8.0, ty - 8.0 - i as f32 * 9.0, 7.5, "F1", "right", line, gray);
    }
}

fn drawing_area() -> [f32; 4] {
    let (pw, ph) = A4_LANDSCAPE;
    let bottom = MARGIN + TITLE_H + 4.0;
    let top = ph - MARGIN - 4.0;
    [MARGIN + 4.0, bottom, pw - 2.0 * MARGIN - 8.0, top - bottom]
}

fn schematic_bbox(project: &Project, library: &Library) -> Option<[f32; 4]> {
    let mut minx = f32::INFINITY;
    let mut miny = f32::INFINITY;
    let mut maxx = f32::NEG_INFINITY;
    let mut maxy = f32::NEG_INFINITY;
    let mut grow = |x: f32, y: f32| {
        minx = minx.min(x);
        miny = miny.min(y);
        maxx = maxx.max(x);
        maxy = maxy.max(y);
    };
    for w in &project.schematic.wires {
        for p in &w.points {
            grow(p.x as f32, p.y as f32);
        }
    }
    for l in &project.schematic.labels {
        grow(l.x as f32, l.y as f32);
    }
    for b in &project.schematic.blocks {
        grow(b.x as f32 - 2.0, b.y as f32 - 8.0);
        grow(b.x as f32 + b.w as f32 + 2.0, b.y as f32 + b.h as f32 + 2.0);
    }
    for sym in &project.schematic.symbols {
        if let Some(part) = library.get(&sym.part_id) {
            let br = part.symbol.body_rect;
            for (x, y) in [
                (br[0], br[1]),
                (br[2], br[1]),
                (br[2], br[3]),
                (br[0], br[3]),
            ] {
                let p = symbol_local_to_sheet(x, y, sym.rotation);
                grow(sym.x as f32 + p.x as f32, sym.y as f32 + p.y as f32);
            }
            for pin in part.symbol.pin_world(sym) {
                grow(pin.x as f32, pin.y as f32);
            }
        }
    }
    if !minx.is_finite() {
        return None;
    }
    Some([minx, miny, maxx, maxy])
}

/// A4 landscape schematic PDF (fits the drawing to the page with a title block).
pub fn schematic_pdf(project: &Project, library: &Library) -> Result<Vec<u8>, String> {
    let mut c = Canvas::new();
    let left = vec![
        format!("Project: {}", project.name),
        format!("Revision: {}", project.revision),
    ];
    let right = vec![
        "A4 Landscape".to_string(),
        format!("Symbols: {} | Nets: {}", project.schematic.symbols.len(), seda_schematic::extract_netlist(project, library).nets.len()),
    ];
    draw_frame(
        &mut c,
        "Schematic",
        "sEDA schematic drawing - A4 landscape",
        &left,
        &right,
    );
    let area = drawing_area();
    let bbox = schematic_bbox(project, library).unwrap_or([0.0, 0.0, 160.0, 100.0]);
    let view = fit_view(bbox, area, 10.0, 9.0);
    let wire_c = rgb(10, 125, 50);
    let body_stroke = rgb(138, 43, 24);
    let body_fill = rgb(255, 246, 232);
    let ink = rgb(24, 28, 34);
    let muted = rgb(95, 104, 115);
    // functional block frames (behind wires and symbols)
    for (bi, b) in project.schematic.blocks.iter().enumerate() {
        let color = b
            .color
            .as_deref()
            .and_then(hex_rgb)
            .or_else(|| hex_rgb(seda_schematic::blocks::palette_color(bi)))
            .unwrap_or_else(|| rgb(47, 129, 247));
        let tint: Rgb = (
            color.0 * 0.08 + 0.92,
            color.1 * 0.08 + 0.92,
            color.2 * 0.08 + 0.92,
        );
        let p0 = view.pt(Point2::new(b.x, b.y));
        let p1 = view.pt(Point2::new(b.x + b.w.max(1.0), b.y + b.h.max(1.0)));
        let (bx, by) = (p0.0.min(p1.0), p0.1.min(p1.1));
        let bw = (p1.0 - p0.0).abs().max(2.0);
        let bh = (p1.1 - p0.1).abs().max(2.0);
        c.rect_fill(bx, by, bw, bh, tint);
        c.dash(3.0, 2.0);
        c.rect(bx, by, bw, bh, color, 1.1);
        c.solid();
        let label = if b.name.trim().is_empty() { "Block" } else { b.name.trim() };
        let tab_w = ((label.chars().count() as f32) * 5.2 + 12.0).clamp(30.0, (bw - 2.0).max(30.0));
        c.rect_fill(bx, by - 12.0, tab_w, 11.0, color);
        c.text(bx + 4.5, by - 4.0, 7.5, "F2", "left", label, rgb(255, 255, 255));
    }
    // wires
    for w in &project.schematic.wires {
        if w.points.len() < 2 {
            continue;
        }
        let pts: Vec<(f32, f32)> = w.points.iter().map(|p| view.pt(*p)).collect();
        c.stroke_poly(&pts, wire_c, 1.45, false);
    }
    for j in &project.schematic.junctions {
        c.fill_circle(view.pt(*j), 2.7, wire_c);
    }
    for nc in &project.schematic.no_connects {
        let p = view.pt(*nc);
        let r = 3.0;
        c.line((p.0 - r, p.1 - r), (p.0 + r, p.1 + r), rgb(31, 75, 216), 1.1);
        c.line((p.0 - r, p.1 + r), (p.0 + r, p.1 - r), rgb(31, 75, 216), 1.1);
    }
    // symbols
    for sym in &project.schematic.symbols {
        let Some(part) = library.get(&sym.part_id) else {
            continue;
        };
        let br = part.symbol.body_rect;
        let corners = [
            (br[0], br[1]),
            (br[2], br[1]),
            (br[2], br[3]),
            (br[0], br[3]),
        ];
        let wp: Vec<(f32, f32)> = corners
            .iter()
            .map(|(x, y)| {
                let p = symbol_local_to_sheet(*x, *y, sym.rotation);
                view.pt(Point2::new(sym.x + p.x, sym.y + p.y))
            })
            .collect();
        let fill = if sym.dnp { rgb(243, 232, 232) } else { body_fill };
        c.fill_stroke_poly(&wp, fill, body_stroke, 1.2);
        let pin_size = (1.05 * view.scale).clamp(4.5, 8.5);
        let pin_name_c = rgb(66, 74, 84);
        for pin in &part.symbol.pins {
            let local = symbol_local_to_sheet(pin.x, pin.y, sym.rotation);
            let end_w = Point2::new(sym.x + local.x, sym.y + local.y);
            let delta = pin.toward_body_world_delta(sym.rotation);
            let toward_w = Point2::new(end_w.x + delta.x, end_w.y + delta.y);
            let end = view.pt(end_w);
            let toward = view.pt(toward_w);
            let dxw = toward_w.x - end_w.x;
            let dyw = toward_w.y - end_w.y;
            let stub_len = (dxw * dxw + dyw * dyw).sqrt();
            let (ux, uy) = if stub_len > 1e-9 {
                (dxw / stub_len, dyw / stub_len)
            } else {
                (1.0, 0.0)
            };
            let mid = view.pt(Point2::new(
                (end_w.x + toward_w.x) / 2.0,
                (end_w.y + toward_w.y) / 2.0,
            ));
            let inside = view.pt(Point2::new(
                toward_w.x + ux * 0.55,
                toward_w.y + uy * 0.55,
            ));
            c.line(end, toward, body_stroke, 1.0);
            c.fill_circle(end, 1.65, body_stroke);
            if !pin.number.is_empty() {
                if ux.abs() >= uy.abs() {
                    c.text(mid.0, mid.1 - 1.4, pin_size, "F2", "center", &pin.number, ink);
                } else {
                    c.text(mid.0 + 2.2, mid.1 + pin_size * 0.3, pin_size, "F2", "left", &pin.number, ink);
                }
            }
            if !pin.name.is_empty() && pin.name != "~" && pin.name != pin.number {
                if ux.abs() >= uy.abs() {
                    if ux >= 0.0 {
                        c.text(inside.0 + 1.0, inside.1 + pin_size * 0.32, pin_size * 0.95, "F1", "left", &pin.name, pin_name_c);
                    } else {
                        c.text(inside.0 - 1.0, inside.1 + pin_size * 0.32, pin_size * 0.95, "F1", "right", &pin.name, pin_name_c);
                    }
                } else {
                    let yy = if uy >= 0.0 {
                        inside.1 + pin_size * 0.95
                    } else {
                        inside.1 - 0.6
                    };
                    c.text(inside.0, yy, pin_size * 0.95, "F1", "center", &pin.name, pin_name_c);
                }
            }
        }
        let xmin = wp.iter().map(|p| p.0).fold(f32::INFINITY, f32::min);
        let xmax = wp.iter().map(|p| p.0).fold(f32::NEG_INFINITY, f32::max);
        let ymin = wp.iter().map(|p| p.1).fold(f32::INFINITY, f32::min);
        let ymax = wp.iter().map(|p| p.1).fold(f32::NEG_INFINITY, f32::max);
        let ref_size = (1.55 * view.scale).clamp(6.0, 12.0);
        let val_size = (1.25 * view.scale).clamp(5.0, 9.5);
        let cx = (xmin + xmax) / 2.0;
        let ref_y = ymax + 3.0 + ref_size * 0.2;
        let ref_w = sym.reference.chars().count() as f32 * ref_size * 0.62 + 3.0;
        c.rect_fill(cx - ref_w / 2.0, ref_y - ref_size * 0.95, ref_w, ref_size * 1.25, rgb(255, 255, 255));
        c.text(cx, ref_y, ref_size, "F2", "center", &sym.reference, ink);
        c.text(cx, (ymin + ymax) / 2.0 + val_size * 0.3, val_size, "F1", "center", &sym.value, ink);
    }
    // labels
    let label_size = (1.3 * view.scale).clamp(5.0, 9.5);
    for l in &project.schematic.labels {
        let p = view.pt(Point2::new(l.x, l.y));
        let (color, marker) = match l.kind {
            LabelKind::Power => (rgb(176, 0, 32), "P"),
            LabelKind::Global => (rgb(122, 61, 184), "G"),
            LabelKind::Local => (rgb(31, 75, 216), "L"),
        };
        let text = format!("[{}] {}", marker, l.name);
        let w = text.chars().count() as f32 * label_size * 0.62 + 5.0;
        let h = label_size + 3.0;
        c.rect_fill(p.0 + 3.0, p.1 - h + 1.0, w, h, rgb(255, 255, 255));
        c.rect(p.0 + 3.0, p.1 - h + 1.0, w, h, color, 0.6);
        c.fill_circle(p, 2.4, color);
        c.text(p.0 + 5.0, p.1 - 1.2, label_size, "F1", "left", &text, color);
    }
    for t in &project.schematic.texts {
        let p = view.pt(Point2::new(t.x, t.y));
        c.text(p.0, p.1, 7.5, "F1", "left", &t.text, ink);
    }
    if project.schematic.symbols.is_empty() && project.schematic.wires.is_empty() {
        c.text(A4_LANDSCAPE.0 / 2.0, A4_LANDSCAPE.1 / 2.0, 12.0, "F1", "center", "Empty schematic", muted);
    }
    let mut doc = PdfDoc::new();
    doc.add_page(c);
    Ok(doc.finish(&format!("{} schematic", project.name)))
}

fn ref_sort_key(r: &str) -> (String, u64, String) {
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

/// A4 landscape component placement drawing PDF: page 1 = board drawing with
/// courtyard outlines + reference/value labels, following pages = coordinate table.
pub fn placement_pdf(project: &Project, library: &Library) -> Result<Vec<u8>, String> {
    let mut doc = PdfDoc::new();
    let board = &project.board;
    let bb = board.bbox().unwrap_or([0.0, 0.0, 60.0, 40.0]);
    let mut c = Canvas::new();
    let outline_bb = board.outline_bbox().unwrap_or(bb);
    let left = vec![
        format!("Project: {}", project.name),
        format!("Revision: {}", project.revision),
    ];
    let right = vec![
        format!(
            "Board: {:.1} x {:.1} mm | {} layer(s) | {} footprints",
            outline_bb[2] - outline_bb[0],
            outline_bb[3] - outline_bb[1],
            board.copper_count(),
            board.footprints.len()
        ),
        "A4 Landscape".to_string(),
    ];
    draw_frame(&mut c, "Component Placement Drawing", "sEDA placement/assembly drawing", &left, &right);

    // Legend in top-right of drawing area
    let area = drawing_area();
    let legend_y = area[1] + area[3] - 10.0;
    c.rect_fill(area[0] + 6.0, legend_y - 1.0, 10.0, 6.0, rgb(253, 231, 226));
    c.rect(area[0] + 6.0, legend_y - 1.0, 10.0, 6.0, rgb(178, 58, 43), 1.0);
    c.text(area[0] + 20.0, legend_y, 7.5, "F1", "left", "Top side", rgb(40, 44, 52));
    c.rect_fill(area[0] + 78.0, legend_y - 1.0, 10.0, 6.0, rgb(227, 237, 253));
    c.dash(3.0, 2.0);
    c.rect(area[0] + 78.0, legend_y - 1.0, 10.0, 6.0, rgb(43, 95, 178), 1.0);
    c.solid();
    c.text(area[0] + 92.0, legend_y, 7.5, "F1", "left", "Bottom side", rgb(40, 44, 52));

    let bbox_for_fit = [
        bb[0].min(outline_bb[0]) as f32 - 2.0,
        bb[1].min(outline_bb[1]) as f32 - 2.0,
        bb[2].max(outline_bb[2]) as f32 + 2.0,
        bb[3].max(outline_bb[3]) as f32 + 2.0,
    ];
    let draw_area = [area[0], area[1], area[2], area[3] - 16.0];
    let view = fit_view(bbox_for_fit, draw_area, 12.0, 10.0);
    let ink = rgb(24, 28, 34);
    let muted = rgb(95, 104, 115);

    // Board outline + cutouts
    if board.outline.len() >= 3 {
        let pts: Vec<(f32, f32)> = board.outline.iter().map(|p| view.pt(*p)).collect();
        c.fill_stroke_poly(&pts, rgb(238, 246, 239), rgb(27, 67, 50), 1.6);
    } else {
        let r = [
            (bb[0] as f32, bb[1] as f32),
            (bb[2] as f32, bb[1] as f32),
            (bb[2] as f32, bb[3] as f32),
            (bb[0] as f32, bb[3] as f32),
        ];
        let pts: Vec<(f32, f32)> = r.iter().map(|(x, y)| view.pt(Point2::new(*x as f64, *y as f64))).collect();
        c.fill_stroke_poly(&pts, rgb(238, 246, 239), rgb(27, 67, 50), 1.6);
    }
    for cut in &board.cutouts {
        if cut.len() >= 3 {
            let pts: Vec<(f32, f32)> = cut.iter().map(|p| view.pt(*p)).collect();
            c.fill_stroke_poly(&pts, rgb(255, 255, 255), rgb(27, 67, 50), 1.0);
        }
    }

    // Footprint courtyards and labels
    let pad_nets = pad_net_map(project, library);
    let _ = pad_nets;
    let pads = collect_pads(project, library);
    let mut top_i = 0;
    let mut bot_i = 0;
    for fp in &board.footprints {
        let cy = fp.courtyard_world();
        let pts: Vec<(f32, f32)> = cy.iter().map(|p| view.pt(*p)).collect();
        let color = if fp.side == Side::Top {
            top_i += 1;
            rgb(178, 58, 43)
        } else {
            bot_i += 1;
            rgb(43, 95, 178)
        };
        if pts.len() >= 3 {
            let fill = if fp.side == Side::Top { rgb(253, 233, 229) } else { rgb(228, 238, 253) };
            c.fill_stroke_poly(&pts, fill, color, 1.0);
        }
        // Pin-1 marker: first pad of this footprint (or courtyard corner)
        if let Some(pad) = pads.iter().find(|p| p.reference == fp.reference) {
            let pc = view.pt(pad.center);
            c.fill_circle(pc, (0.35 * view.scale).clamp(1.2, 3.0), rgb(40, 44, 52));
        }
        // Labels at courtyard bbox
        let cbb = polygon_bbox(&cy).map(|b| [b[0] as f32, b[1] as f32, b[2] as f32, b[3] as f32]);
        let (cx, top, bottom, width_pt) = match cbb {
            Some(b) => {
                let p_tl = view.pt(Point2::new(b[0] as f64, b[1] as f64));
                let p_br = view.pt(Point2::new(b[2] as f64, b[3] as f64));
                ((p_tl.0 + p_br.0) / 2.0, p_tl.1, p_br.1, (p_br.0 - p_tl.0).abs())
            }
            None => {
                let p = view.pt(Point2::new(fp.x, fp.y));
                (p.0, p.1 - 4.0, p.1 + 4.0, 20.0)
            }
        };
        let ref_size = (1.25 * view.scale).clamp(4.8, 10.0);
        let small_size = (0.85 * view.scale).clamp(3.6, 7.0);
        c.text(cx, top + ref_size + 1.5, ref_size, "F2", "center", &fp.reference, ink);
        if width_pt > 18.0 {
            let detail = if fp.value.is_empty() {
                fp.package.clone()
            } else {
                format!("{} / {}", fp.value, fp.package)
            };
            c.text(cx, bottom - 2.0, small_size, "F1", "center", &detail, muted);
        }
    }
    // Board size dimension text
    let dim = format!(
        "{:.1} x {:.1} mm",
        outline_bb[2] - outline_bb[0],
        outline_bb[3] - outline_bb[1]
    );
    let btop = view.pt(Point2::new(outline_bb[0], outline_bb[1]));
    c.text(btop.0, btop.1 - 7.0, 7.5, "F1", "left", &dim, muted);
    let foot = format!(
        "{} top / {} bottom | units: mm | coordinates = footprint origin from board origin (0,0)",
        top_i, bot_i
    );
    c.text(area[0] + 6.0, area[1] + 4.0, 7.0, "F1", "left", &foot, muted);
    doc.add_page(c);

    // Placement coordinate table pages
    let mut rows: Vec<&seda_core::BoardFootprint> = board.footprints.iter().collect();
    rows.sort_by_key(|f| ref_sort_key(&f.reference));
    let headers = [
        "Reference", "Value", "Package", "Side", "X (mm)", "Y (mm)", "Rotation", "Locked", "MPN", "Kind",
    ];
    let widths = [54.0, 90.0, 84.0, 42.0, 52.0, 52.0, 48.0, 42.0, 110.0, 70.0];
    let total_w: f32 = widths.iter().sum();
    let per_page = 28usize;
    let pages = rows.len().div_ceil(per_page).max(1);
    for page in 0..pages {
        let mut c = Canvas::new();
        draw_frame(
            &mut c,
            &format!("Placement coordinates ({}/{})", page + 1, pages),
            "sEDA component placement table",
            &left,
            &right,
        );
        let x0 = (A4_LANDSCAPE.0 - total_w) / 2.0;
        let top = A4_LANDSCAPE.1 - MARGIN - TITLE_H - 28.0;
        let row_h = 15.5;
        let start = page * per_page;
        let slice = &rows[start..(start + per_page).min(rows.len())];
        // header
        let mut x = x0;
        c.rect_fill(x0, top - row_h, total_w, row_h, rgb(236, 240, 244));
        for (i, h) in headers.iter().enumerate() {
            c.text(x + 3.0, top - row_h + 4.5, 7.2, "F2", "left", h, ink);
            c.rect(x, top - row_h, widths[i], row_h, rgb(160, 168, 178), 0.5);
            x += widths[i];
        }
        for (ri, fp) in slice.iter().enumerate() {
            let y = top - row_h * (ri as f32 + 2.0);
            let vals = [
                fp.reference.clone(),
                fp.value.clone(),
                fp.package.clone(),
                if fp.side == Side::Top { "Top".into() } else { "Bottom".into() },
                format!("{:.2}", fp.x),
                format!("{:.2}", fp.y),
                format!("{:.1}", fp.rotation),
                if fp.locked { "yes".into() } else { "no".into() },
                fp.mpn.clone(),
                if fp.board_only { "board-only".into() } else { "schematic".into() },
            ];
            let mut x = x0;
            for (ci, v) in vals.iter().enumerate() {
                c.text(x + 3.0, y + 4.5, 6.8, "F1", "left", v, ink);
                c.rect(x, y, widths[ci], row_h, rgb(196, 202, 210), 0.4);
                x += widths[ci];
            }
        }
        doc.add_page(c);
    }
    Ok(doc.finish(&format!("{} placement", project.name)))
}
