//! Dependency-free PNG image export: 2D board drawing and an isometric 3D
//! software-rendered PCB preview (z-buffer rasterizer, flat-shaded boxes).

use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use seda_cad::collect_pads;
use seda_core::{
    polygon_bbox, rotate_ccw, Body3dDef, BodyKind3d, Point2, Project, Side,
};
use seda_library::{builtin_models, Library};

type Rgb8 = [u8; 3];

fn crc32(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = if crc & 1 != 0 { 0xEDB8_8320 } else { 0 };
            crc = (crc >> 1) ^ mask;
        }
    }
    !crc
}

fn adler32(data: &[u8]) -> u32 {
    const MOD: u32 = 65521;
    let mut a: u32 = 1;
    let mut b: u32 = 0;
    for &v in data {
        a = (a + v as u32) % MOD;
        b = (b + a) % MOD;
    }
    (b << 16) | a
}

fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + data.len() / 65535 * 5 + 16);
    out.extend_from_slice(&[0x78, 0x01]);
    let mut idx = 0usize;
    if data.is_empty() {
        out.push(0x01);
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    }
    while idx < data.len() {
        let chunk = (data.len() - idx).min(65535);
        let last = idx + chunk == data.len();
        out.push(if last { 0x01 } else { 0x00 });
        let len = chunk as u16;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(&data[idx..idx + chunk]);
        idx += chunk;
    }
    out.extend_from_slice(&adler32(data).to_be_bytes());
    out
}

fn png_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let mut crc_input = Vec::with_capacity(4 + data.len());
    crc_input.extend_from_slice(kind);
    crc_input.extend_from_slice(data);
    out.extend_from_slice(&crc_input);
    out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
}

fn zlib_deflate(data: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(6));
    if encoder.write_all(data).is_err() {
        return zlib_stored(data);
    }
    encoder.finish().unwrap_or_else(|_| zlib_stored(data))
}

fn encode_png(width: u32, height: u32, rgb: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]);
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]); // 8-bit RGB
    png_chunk(&mut out, b"IHDR", &ihdr);
    let mut raw = Vec::with_capacity((width * 3 + 1) as usize * height as usize);
    for y in 0..height as usize {
        raw.push(0); // filter none
        let start = y * width as usize * 3;
        raw.extend_from_slice(&rgb[start..start + width as usize * 3]);
    }
    png_chunk(&mut out, b"IDAT", &zlib_deflate(&raw));
    png_chunk(&mut out, b"IEND", &[]);
    out
}

// ---------------------------------------------------------------------------
// Shared 5x7 font for bitmap text
// ---------------------------------------------------------------------------

pub(crate) fn glyph(ch: char) -> Option<[u8; 7]> {
    let c = ch.to_ascii_uppercase();
    let rows: [u8; 7] = match c {
        'A' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        'C' => [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110],
        'D' => [0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11110],
        'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        'G' => [0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01111],
        'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        'J' => [0b00111, 0b00010, 0b00010, 0b00010, 0b00010, 0b10010, 0b01100],
        'K' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001],
        'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
        'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        'N' => [0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001],
        'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'P' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
        'Q' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101],
        'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001],
        'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
        'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'V' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100],
        'W' => [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001],
        'X' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
        'Y' => [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100],
        'Z' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111],
        '0' => [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
        '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        '2' => [0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111],
        '3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
        '4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        '6' => [0b01110, 0b10000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110],
        '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
        '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        '9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00001, 0b01110],
        '-' => [0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000],
        '_' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b11111],
        '.' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b01100, 0b01100],
        '+' => [0b00000, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0b00000],
        '/' => [0b00001, 0b00010, 0b00010, 0b00100, 0b01000, 0b01000, 0b10000],
        ':' => [0b00000, 0b01100, 0b01100, 0b00000, 0b01100, 0b01100, 0b00000],
        ' ' => [0; 7],
        _ => return None,
    };
    Some(rows)
}

// ---------------------------------------------------------------------------
// 2D raster canvas
// ---------------------------------------------------------------------------

struct Raster {
    w: u32,
    h: u32,
    px: Vec<u8>,
}

impl Raster {
    fn new(w: u32, h: u32, bg: Rgb8) -> Self {
        let mut px = vec![0u8; (w * h * 3) as usize];
        for i in (0..px.len()).step_by(3) {
            px[i] = bg[0];
            px[i + 1] = bg[1];
            px[i + 2] = bg[2];
        }
        Self { w, h, px }
    }
    fn set(&mut self, x: i32, y: i32, c: Rgb8) {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
            return;
        }
        let i = ((y as u32 * self.w + x as u32) * 3) as usize;
        self.px[i] = c[0];
        self.px[i + 1] = c[1];
        self.px[i + 2] = c[2];
    }
    fn blend(&mut self, x: i32, y: i32, c: Rgb8, alpha: f32) {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
            return;
        }
        let i = ((y as u32 * self.w + x as u32) * 3) as usize;
        for k in 0..3 {
            let old = self.px[i + k] as f32;
            let new = old * (1.0 - alpha) + c[k] as f32 * alpha;
            self.px[i + k] = new.clamp(0.0, 255.0) as u8;
        }
    }
    fn fill_rect_px(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, c: Rgb8) {
        let x0 = x0.floor() as i32;
        let y0 = y0.floor() as i32;
        let x1 = x1.ceil() as i32;
        let y1 = y1.ceil() as i32;
        for y in y0..y1 {
            for x in x0..x1 {
                self.set(x, y, c);
            }
        }
    }
    fn fill_poly(&mut self, pts: &[(f32, f32)], c: Rgb8, alpha: f32) {
        if pts.len() < 3 {
            return;
        }
        let minx = pts.iter().map(|p| p.0).fold(f32::INFINITY, f32::min).floor() as i32;
        let maxx = pts.iter().map(|p| p.0).fold(f32::NEG_INFINITY, f32::max).ceil() as i32;
        let miny = pts.iter().map(|p| p.1).fold(f32::INFINITY, f32::min).floor() as i32;
        let maxy = pts.iter().map(|p| p.1).fold(f32::NEG_INFINITY, f32::max).ceil() as i32;
        let poly: Vec<Point2> = pts.iter().map(|p| Point2::new(p.0 as f64, p.1 as f64)).collect();
        for y in miny.max(0)..=maxy.min(self.h as i32 - 1) {
            for x in minx.max(0)..=maxx.min(self.w as i32 - 1) {
                let p = Point2::new(x as f64 + 0.5, y as f64 + 0.5);
                if seda_core::point_in_polygon(p, &poly) {
                    if alpha >= 0.999 {
                        self.set(x, y, c);
                    } else {
                        self.blend(x, y, c, alpha);
                    }
                }
            }
        }
    }
    fn fill_circle(&mut self, cx: f32, cy: f32, r: f32, c: Rgb8) {
        let minx = (cx - r).floor() as i32;
        let maxx = (cx + r).ceil() as i32;
        let miny = (cy - r).floor() as i32;
        let maxy = (cy + r).ceil() as i32;
        let r2 = r * r;
        for y in miny.max(0)..=maxy.min(self.h as i32 - 1) {
            for x in minx.max(0)..=maxx.min(self.w as i32 - 1) {
                let dx = x as f32 + 0.5 - cx;
                let dy = y as f32 + 0.5 - cy;
                if dx * dx + dy * dy <= r2 {
                    self.set(x, y, c);
                }
            }
        }
    }
    fn stroke_line(&mut self, a: (f32, f32), b: (f32, f32), width: f32, c: Rgb8) {
        let r = (width / 2.0).max(0.5);
        let minx = (a.0.min(b.0) - r).floor() as i32;
        let maxx = (a.0.max(b.0) + r).ceil() as i32;
        let miny = (a.1.min(b.1) - r).floor() as i32;
        let maxy = (a.1.max(b.1) + r).ceil() as i32;
        let pa = Point2::new(a.0 as f64, a.1 as f64);
        let pb = Point2::new(b.0 as f64, b.1 as f64);
        for y in miny.max(0)..=maxy.min(self.h as i32 - 1) {
            for x in minx.max(0)..=maxx.min(self.w as i32 - 1) {
                let p = Point2::new(x as f64 + 0.5, y as f64 + 0.5);
                if seda_core::point_seg_distance(p, pa, pb) <= r as f64 {
                    self.set(x, y, c);
                }
            }
        }
    }
    fn draw_text(&mut self, text: &str, x: f32, y: f32, cell: f32, color: Rgb8, align_center: bool) {
        let cell = cell.max(0.8);
        let text_w = text.chars().count() as f32 * 6.0 * cell;
        let mut cx = if align_center { x - text_w / 2.0 } else { x };
        for ch in text.chars() {
            if let Some(rows) = glyph(ch) {
                for (ry, row) in rows.iter().enumerate() {
                    for col in 0..5u8 {
                        if row & (1 << (4 - col)) != 0 {
                            let px = cx + col as f32 * cell;
                            let py = y + ry as f32 * cell;
                            self.fill_rect_px(px, py, px + cell, py + cell, color);
                        }
                    }
                }
            }
            cx += 6.0 * cell;
        }
    }
    fn to_png(&self) -> Vec<u8> {
        encode_png(self.w, self.h, &self.px)
    }
}

fn layer_color(layer: usize, count: usize) -> Rgb8 {
    if layer == 0 {
        [201, 79, 61]
    } else if layer + 1 == count {
        [77, 139, 255]
    } else {
        match layer {
            1 => [76, 175, 80],
            2 => [255, 152, 0],
            3 => [171, 71, 188],
            _ => [38, 198, 218],
        }
    }
}

/// Top-down 2D PCB image (PNG): outline, copper tracks/pads/vias, courtyards and references.
pub fn board_png_2d(
    project: &Project,
    library: &Library,
    width: u32,
    height: u32,
) -> Result<Vec<u8>, String> {
    let width = width.clamp(64, 4096);
    let height = height.clamp(64, 4096);
    let board = &project.board;
    let bb = board.bbox().unwrap_or([0.0, 0.0, 60.0, 40.0]);
    let span_x = ((bb[2] - bb[0]) as f32).max(1.0);
    let span_y = ((bb[3] - bb[1]) as f32).max(1.0);
    let margin_px = 28.0f32;
    let scale = ((width as f32 - 2.0 * margin_px) / span_x)
        .min((height as f32 - 2.0 * margin_px) / span_y)
        .max(0.2);
    let used_w = span_x * scale;
    let used_h = span_y * scale;
    let ox = (width as f32 - used_w) / 2.0;
    let oy = (height as f32 - used_h) / 2.0;
    let pt = |p: Point2| -> (f32, f32) {
        (
            ox + (p.x as f32 - bb[0] as f32) * scale,
            oy + (p.y as f32 - bb[1] as f32) * scale,
        )
    };
    let mut r = Raster::new(width, height, [13, 17, 23]);
    // board outline fill
    if board.outline.len() >= 3 {
        let pts: Vec<(f32, f32)> = board.outline.iter().map(|p| pt(*p)).collect();
        r.fill_poly(&pts, [15, 42, 34], 1.0);
        for i in 0..pts.len() {
            r.stroke_line(pts[i], pts[(i + 1) % pts.len()], 2.0, [244, 197, 66]);
        }
        for cut in &board.cutouts {
            if cut.len() >= 3 {
                let cpts: Vec<(f32, f32)> = cut.iter().map(|p| pt(*p)).collect();
                r.fill_poly(&cpts, [13, 17, 23], 1.0);
                for i in 0..cpts.len() {
                    r.stroke_line(cpts[i], cpts[(i + 1) % cpts.len()], 1.5, [244, 197, 66]);
                }
            }
        }
    }
    // courtyards
    for fp in &board.footprints {
        let cy = fp.courtyard_world();
        if cy.len() >= 3 {
            let pts: Vec<(f32, f32)> = cy.iter().map(|p| pt(*p)).collect();
            for i in 0..pts.len() {
                r.stroke_line(pts[i], pts[(i + 1) % pts.len()], 1.0, [110, 118, 129]);
            }
        }
    }
    // tracks
    for t in &board.tracks {
        let color = layer_color(t.layer, board.copper_count());
        let width_px = ((t.width as f32) * scale).max(1.2);
        for (a, b) in t.segments() {
            // bottom layers slightly dimmer (still shown through the board)
            let c = if t.layer == 0 { color } else { [color[0] / 2 + 30, color[1] / 2 + 30, color[2] / 2 + 30] };
            r.stroke_line(pt(a), pt(b), width_px, c);
        }
    }
    // pads
    for p in collect_pads(project, library) {
        let color = if p.smd {
            match p.layers.first() {
                Some(&l) => layer_color(l, board.copper_count()),
                None => [150, 150, 150],
            }
        } else {
            [212, 160, 23]
        };
        if p.is_circle {
            let c = pt(p.center);
            r.fill_circle(c.0, c.1, (p.radius as f32 * scale).max(0.8), color);
        } else if p.polygon.len() >= 3 {
            let pts: Vec<(f32, f32)> = p.polygon.iter().map(|q| pt(*q)).collect();
            r.fill_poly(&pts, color, 1.0);
        }
        if !p.smd && p.drill_mm > 0.0 {
            let c = pt(p.center);
            r.fill_circle(c.0, c.1, (p.drill_mm as f32 / 2.0 * scale).max(0.6), [11, 15, 20]);
        }
    }
    // vias
    for v in &board.vias {
        let c = pt(Point2::new(v.x, v.y));
        r.fill_circle(c.0, c.1, (v.diameter as f32 / 2.0 * scale).max(1.2), [192, 198, 208]);
        r.fill_circle(c.0, c.1, (v.drill as f32 / 2.0 * scale).max(0.6), [11, 15, 20]);
    }
    // references
    let cell = (0.95 / 7.0) * scale;
    for fp in &board.footprints {
        let cy = fp.courtyard_world();
        let bb_fp = polygon_bbox(&cy).unwrap_or([fp.x - 1.0, fp.y - 1.0, fp.x + 1.0, fp.y + 1.0]);
        let top = pt(Point2::new(fb_center_x(&bb_fp), bb_fp[1]));
        r.draw_text(
            &fp.reference,
            top.0,
            top.1 - 7.0 * cell.max(0.8) - 2.0,
            cell,
            [230, 237, 243],
            true,
        );
    }
    for t in &board.texts {
        let p = pt(Point2::new(t.x, t.y));
        let cell = ((t.size_mm as f32 / 7.0) * scale).max(0.8);
        let text_w = (t.text.chars().count().max(1) as f32 * 6.0 - 1.0) * cell;
        // KiCad gr_text defaults to horizontal center / vertical bottom anchor.
        r.draw_text(
            &t.text,
            p.0 - text_w / 2.0,
            p.1 - 7.0 * cell,
            cell,
            [230, 237, 243],
            false,
        );
    }
    Ok(r.to_png())
}

fn fb_center_x(b: &[f64; 4]) -> f64 {
    (b[0] + b[2]) / 2.0
}

// ---------------------------------------------------------------------------
// 3D software renderer
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
pub(crate) struct Vec3 {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) z: f32,
}

fn sub(a: Vec3, b: Vec3) -> Vec3 {
    Vec3 { x: a.x - b.x, y: a.y - b.y, z: a.z - b.z }
}
fn cross(a: Vec3, b: Vec3) -> Vec3 {
    Vec3 {
        x: a.y * b.z - a.z * b.y,
        y: a.z * b.x - a.x * b.z,
        z: a.x * b.y - a.y * b.x,
    }
}
fn dot(a: Vec3, b: Vec3) -> f32 {
    a.x * b.x + a.y * b.y + a.z * b.z
}
fn normalize(v: Vec3) -> Vec3 {
    let l = (v.x * v.x + v.y * v.y + v.z * v.z).sqrt();
    if l < 1e-9 {
        Vec3 { x: 0.0, y: 0.0, z: 1.0 }
    } else {
        Vec3 { x: v.x / l, y: v.y / l, z: v.z / l }
    }
}

#[derive(Clone, Copy)]
struct Tri {
    p: [Vec3; 3],
    colors: [[u8; 3]; 3],
}

struct Scene {
    tris: Vec<Tri>,
    center_x: f32,
    center_y: f32,
    yaw: f32,
    pitch: f32,
    thickness: f32,
}

/// Two-light + specular colour shading used for flat faces and smooth model vertices.
fn shade_surface(base: [u8; 3], n: Vec3) -> [u8; 3] {
    let key = normalize(Vec3 { x: 0.35, y: -0.45, z: 0.82 });
    let fill = normalize(Vec3 { x: -0.55, y: 0.35, z: 0.55 });
    let view = normalize(Vec3 { x: 0.35, y: -0.55, z: 0.76 });
    let diff = 0.42 + 0.52 * dot(n, key).abs() + 0.16 * dot(n, fill).abs();
    let h = normalize(Vec3 { x: key.x + view.x, y: key.y + view.y, z: key.z + view.z });
    let spec = dot(n, h).abs().powf(26.0) * 0.16;
    let shade = |c: u8| ((c as f32 * diff + 255.0 * spec).clamp(0.0, 255.0)) as u8;
    [shade(base[0]), shade(base[1]), shade(base[2])]
}

/// Transform a 3D model point (footprint-local model coordinates, mm) through the
/// footprint's model offset/rotation/scale, footprint placement and board side.
pub(crate) fn transform_model_point(
    p: Vec3,
    fp: &seda_core::BoardFootprint,
    thickness: f32,
) -> Vec3 {
    let sc = fp.model_scale_xyz.unwrap_or_else(|| {
        let s = fp.model_scale.unwrap_or(1.0);
        [s, s, s]
    });
    let mut x = p.x as f64 * sc[0];
    let mut y = p.y as f64 * sc[1];
    let mut z = p.z as f64 * sc[2];
    let rot = fp.model_rotation;
    if rot[0] != 0.0 {
        let a = rot[0].to_radians();
        let (s, c) = a.sin_cos();
        let (y2, z2) = (y * c - z * s, y * s + z * c);
        y = y2;
        z = z2;
    }
    if rot[1] != 0.0 {
        let a = rot[1].to_radians();
        let (s, c) = a.sin_cos();
        let (x2, z2) = (x * c + z * s, -x * s + z * c);
        x = x2;
        z = z2;
    }
    if rot[2] != 0.0 {
        let a = rot[2].to_radians();
        let (s, c) = a.sin_cos();
        let (x2, y2) = (x * c - y * s, x * s + y * c);
        x = x2;
        y = y2;
    }
    x += fp.model_offset[0];
    y += fp.model_offset[1];
    z += fp.model_offset[2];
    let r = rotate_ccw(Point2::new(x, y), fp.rotation);
    let wx = fp.x + r.x;
    let wy = fp.y + r.y;
    let wz = if fp.side == Side::Bottom {
        -(thickness as f64) - z
    } else {
        z
    };
    Vec3 { x: wx as f32, y: wy as f32, z: wz as f32 }
}

fn parse_hex_color(s: &str, default: [u8; 3]) -> [u8; 3] {
    let t = s.trim().trim_start_matches('#');
    if t.len() == 6 {
        if let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&t[0..2], 16),
            u8::from_str_radix(&t[2..4], 16),
            u8::from_str_radix(&t[4..6], 16),
        ) {
            return [r, g, b];
        }
    }
    default
}

/// Load an ASCII/binary STL or OBJ mesh (units mm, footprint-local coordinates).
pub(crate) fn load_mesh_triangles(path: &Path) -> Result<Vec<[Vec3; 3]>, String> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if ext == "step" || ext == "stp" {
        let mesh = crate::step::load_step_mesh(path)?;
        return Ok(mesh
            .triangles
            .iter()
            .map(|t| {
                let v = |p: [f32; 3]| Vec3 { x: p[0], y: p[1], z: p[2] };
                [v(t[0]), v(t[1]), v(t[2])]
            })
            .collect());
    }
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read model {}: {e}", path.display()))?;
    let is_stl_binary = if bytes.len() >= 84 {
        let count = u32::from_le_bytes(bytes[80..84].try_into().unwrap()) as usize;
        bytes.len() == 84 + count * 50
    } else {
        false
    };
    if is_stl_binary {
        let count = u32::from_le_bytes(bytes[80..84].try_into().unwrap()) as usize;
        let mut tris = Vec::with_capacity(count);
        for i in 0..count {
            let off = 84 + i * 50 + 12; // skip normal
            let f = |j: usize| -> f32 {
                let k = off + j * 4;
                f32::from_le_bytes(bytes[k..k + 4].try_into().unwrap())
            };
            let v = |j: usize| Vec3 { x: f(j * 3), y: f(j * 3 + 1), z: f(j * 3 + 2) };
            tris.push([v(0), v(1), v(2)]);
        }
        return Ok(tris);
    }
    let text = String::from_utf8_lossy(&bytes);
    let lower_ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if lower_ext == "obj" || text.lines().any(|l| l.trim_start().starts_with("v ")) {
        let mut verts: Vec<Vec3> = Vec::new();
        let mut tris: Vec<[Vec3; 3]> = Vec::new();
        for line in text.lines() {
            let l = line.trim();
            if let Some(rest) = l.strip_prefix("v ") {
                let nums: Vec<f32> = rest
                    .split_whitespace()
                    .filter_map(|t| t.parse::<f32>().ok())
                    .collect();
                if nums.len() >= 3 {
                    verts.push(Vec3 { x: nums[0], y: nums[1], z: nums[2] });
                }
            } else if let Some(rest) = l.strip_prefix("f ") {
                let mut idxs: Vec<usize> = Vec::new();
                for tok in rest.split_whitespace() {
                    let first = tok.split('/').next().unwrap_or("");
                    if let Ok(i) = first.parse::<isize>() {
                        let idx = if i > 0 { (i - 1) as usize } else { (verts.len() as isize + i) as usize };
                        if idx < verts.len() {
                            idxs.push(idx);
                        }
                    }
                }
                for k in 1..idxs.len().saturating_sub(1) {
                    tris.push([verts[idxs[0]], verts[idxs[k]], verts[idxs[k + 1]]]);
                }
            }
        }
        if tris.is_empty() {
            return Err(format!("OBJ model {} has no faces", path.display()));
        }
        return Ok(tris);
    }
    // ASCII STL
    let mut verts: Vec<Vec3> = Vec::new();
    let mut tris: Vec<[Vec3; 3]> = Vec::new();
    for line in text.lines() {
        let l = line.trim();
        if let Some(rest) = l.strip_prefix("vertex ") {
            let nums: Vec<f32> = rest
                .split_whitespace()
                .filter_map(|t| t.parse::<f32>().ok())
                .collect();
            if nums.len() >= 3 {
                verts.push(Vec3 { x: nums[0], y: nums[1], z: nums[2] });
            }
        }
        if l.starts_with("endfacet") && verts.len() >= 3 {
            tris.push([verts[verts.len() - 3], verts[verts.len() - 2], verts[verts.len() - 1]]);
        }
    }
    // The simple ASCII parser above pushes one triangle per facet's 3 vertices;
    // reset verts per facet properly if facets contain more vertices.
    if tris.is_empty() && text.to_ascii_lowercase().contains("facet") {
        // fallback parser: collect every 3 vertices as a triangle
        let mut all: Vec<Vec3> = Vec::new();
        for line in text.lines() {
            let l = line.trim();
            if let Some(rest) = l.strip_prefix("vertex ") {
                let nums: Vec<f32> = rest
                    .split_whitespace()
                    .filter_map(|t| t.parse::<f32>().ok())
                    .collect();
                if nums.len() >= 3 {
                    all.push(Vec3 { x: nums[0], y: nums[1], z: nums[2] });
                }
            }
        }
        for chunk in all.chunks_exact(3) {
            tris.push([chunk[0], chunk[1], chunk[2]]);
        }
    }
    if tris.is_empty() {
        return Err(format!("unsupported or empty 3D model {}", path.display()));
    }
    Ok(tris)
}

/// Color-carrying triangle sink shared by the 3D preview renderer (`Scene`, which
/// flat-shades triangles) and the STEP exporter (which keeps unshaded solid colors).
pub(crate) trait MeshSink {
    fn tri(&mut self, p: [[f32; 3]; 3], color: [u8; 3]);
    fn quad(&mut self, p: [[f32; 3]; 4], color: [u8; 3]) {
        self.tri([p[0], p[1], p[2]], color);
        self.tri([p[0], p[2], p[3]], color);
    }
    /// Vertical cylinder (axis +Z). The default tessellates into triangles; the
    /// STEP exporter overrides this to emit an analytic cylindrical B-rep solid.
    #[allow(clippy::too_many_arguments)]
    fn cylinder(&mut self, cx: f32, cy: f32, radius: f32, z0: f32, z1: f32, color: [u8; 3], segments: usize) {
        mesh_cylinder(self, cx, cy, radius, z0, z1, color, segments);
    }
}

impl MeshSink for Scene {
    fn tri(&mut self, p: [[f32; 3]; 3], base: [u8; 3]) {
        let pv = p.map(|q| Vec3 { x: q[0], y: q[1], z: q[2] });
        let n = normalize(cross(sub(pv[1], pv[0]), sub(pv[2], pv[0])));
        let c = shade_surface(base, n);
        self.tris.push(Tri { p: pv, colors: [c, c, c] });
    }
}

/// Wrapper sink used for bottom-side procedural bodies: mirrors their local z (0..h)
/// below the board (z = -thickness - z) so bottom-side parts sit under the substrate.
struct BottomSink<'a> {
    inner: &'a mut Scene,
    thickness: f32,
}

impl MeshSink for BottomSink<'_> {
    fn tri(&mut self, p: [[f32; 3]; 3], color: [u8; 3]) {
        let q = p.map(|v| [v[0], v[1], -self.thickness - v[2]]);
        self.inner.tri(q, color);
    }
}

/// Oriented box in footprint-local coordinates: centre `(cx, cy)` and
/// rotation `rot_deg` (same convention as footprint rotation).
#[allow(clippy::too_many_arguments)]
pub(crate) fn mesh_oriented_box<S: MeshSink + ?Sized>(
    sink: &mut S,
    cx: f32,
    cy: f32,
    w: f32,
    l: f32,
    rot_deg: f32,
    z0: f32,
    z1: f32,
    top: [u8; 3],
    side: [u8; 3],
) {
    let hw = w / 2.0;
    let hl = l / 2.0;
    let corner = |lx: f32, ly: f32, z: f32| -> [f32; 3] {
        let r = rotate_ccw(Point2::new(lx as f64, ly as f64), rot_deg as f64);
        [cx + r.x as f32, cy + r.y as f32, z]
    };
    let p000 = corner(-hw, -hl, z0);
    let p100 = corner(hw, -hl, z0);
    let p110 = corner(hw, hl, z0);
    let p010 = corner(-hw, hl, z0);
    let p001 = corner(-hw, -hl, z1);
    let p101 = corner(hw, -hl, z1);
    let p111 = corner(hw, hl, z1);
    let p011 = corner(-hw, hl, z1);
    sink.quad([p001, p101, p111, p011], top);
    sink.quad([p000, p010, p110, p100], side);
    sink.quad([p000, p100, p101, p001], side);
    sink.quad([p100, p110, p111, p101], side);
    sink.quad([p110, p010, p011, p111], side);
    sink.quad([p010, p000, p001, p011], side);
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn mesh_cylinder<S: MeshSink + ?Sized>(
    sink: &mut S,
    cx: f32,
    cy: f32,
    radius: f32,
    z0: f32,
    z1: f32,
    color: [u8; 3],
    segments: usize,
) {
    let n = segments.max(8);
    let ring = |z: f32| -> Vec<[f32; 3]> {
        (0..n)
            .map(|i| {
                let a = i as f32 * std::f32::consts::TAU / n as f32;
                [cx + radius * a.cos(), cy + radius * a.sin(), z]
            })
            .collect()
    };
    let ring_top = ring(z1);
    let ring_bot = ring(z0);
    let top_center = [cx, cy, z1];
    let bot_center = [cx, cy, z0];
    for i in 0..n {
        let j = (i + 1) % n;
        sink.quad([ring_bot[i], ring_bot[j], ring_top[j], ring_top[i]], color);
        sink.tri([top_center, ring_top[i], ring_top[j]], color);
        sink.tri([bot_center, ring_bot[j], ring_bot[i]], color);
    }
}

impl Scene {
    fn add_quad(&mut self, p: [Vec3; 4], base: [u8; 3]) {
        let n = normalize(cross(sub(p[1], p[0]), sub(p[2], p[0])));
        let c = shade_surface(base, n);
        self.tris.push(Tri { p: [p[0], p[1], p[2]], colors: [c, c, c] });
        self.tris.push(Tri { p: [p[0], p[2], p[3]], colors: [c, c, c] });
    }
    fn add_box(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, z0: f32, z1: f32, top: [u8; 3], side: [u8; 3]) {
        let p000 = Vec3 { x: x0, y: y0, z: z0 };
        let p100 = Vec3 { x: x1, y: y0, z: z0 };
        let p110 = Vec3 { x: x1, y: y1, z: z0 };
        let p010 = Vec3 { x: x0, y: y1, z: z0 };
        let p001 = Vec3 { x: x0, y: y0, z: z1 };
        let p101 = Vec3 { x: x1, y: y0, z: z1 };
        let p111 = Vec3 { x: x1, y: y1, z: z1 };
        let p011 = Vec3 { x: x0, y: y1, z: z1 };
        // top, bottom, four sides
        self.add_quad([p001, p101, p111, p011], top);
        self.add_quad([p000, p010, p110, p100], side);
        self.add_quad([p000, p100, p101, p001], side);
        self.add_quad([p100, p110, p111, p101], side);
        self.add_quad([p110, p010, p011, p111], side);
        self.add_quad([p010, p000, p001, p011], side);
    }
    fn add_poly_extruded_flat(&mut self, pts: &[Point2], z: f32, color: [u8; 3]) {
        if pts.len() < 3 {
            return;
        }
        for i in 1..pts.len() - 1 {
            let a = Vec3 { x: pts[0].x as f32, y: pts[0].y as f32, z };
            let b = Vec3 { x: pts[i].x as f32, y: pts[i].y as f32, z };
            let c = Vec3 { x: pts[i + 1].x as f32, y: pts[i + 1].y as f32, z };
            let n = normalize(cross(sub(b, a), sub(c, a)));
            let col = shade_surface(color, n);
            self.tris.push(Tri { p: [a, b, c], colors: [col, col, col] });
        }
    }
    fn add_shaded_triangle(&mut self, p: [Vec3; 3], base: [u8; 3]) {
        let n = normalize(cross(sub(p[1], p[0]), sub(p[2], p[0])));
        let c = shade_surface(base, n);
        self.tris.push(Tri { p, colors: [c, c, c] });
    }

    fn add_board_outline(&mut self, outline: &[Point2], thickness: f32, top: [u8; 3], side: [u8; 3]) {
        let tris = triangulate_polygon(outline);
        if tris.is_empty() {
            let bb = polygon_bbox(outline).unwrap_or([0.0, 0.0, 1.0, 1.0]);
            self.add_box(
                bb[0] as f32,
                bb[1] as f32,
                bb[2] as f32,
                bb[3] as f32,
                -thickness,
                0.0,
                top,
                side,
            );
            return;
        }
        let bottom_color = [(top[0] as f32 * 0.55) as u8, (top[1] as f32 * 0.55) as u8, (top[2] as f32 * 0.55) as u8];
        for t in &tris {
            let a = outline[t[0]];
            let b = outline[t[1]];
            let c = outline[t[2]];
            let top_tri = [
                Vec3 { x: a.x as f32, y: a.y as f32, z: 0.0 },
                Vec3 { x: b.x as f32, y: b.y as f32, z: 0.0 },
                Vec3 { x: c.x as f32, y: c.y as f32, z: 0.0 },
            ];
            let bot_tri = [
                Vec3 { x: a.x as f32, y: a.y as f32, z: -thickness },
                Vec3 { x: b.x as f32, y: b.y as f32, z: -thickness },
                Vec3 { x: c.x as f32, y: c.y as f32, z: -thickness },
            ];
            self.add_shaded_triangle(top_tri, top);
            self.add_shaded_triangle(bot_tri, bottom_color);
        }
        let n = outline.len();
        for i in 0..n {
            let a = outline[i];
            let b = outline[(i + 1) % n];
            let a0 = Vec3 { x: a.x as f32, y: a.y as f32, z: -thickness };
            let b0 = Vec3 { x: b.x as f32, y: b.y as f32, z: -thickness };
            let b1 = Vec3 { x: b.x as f32, y: b.y as f32, z: 0.0 };
            let a1 = Vec3 { x: a.x as f32, y: a.y as f32, z: 0.0 };
            self.add_quad([a0, b0, b1, a1], side);
        }
    }

    /// Add an external model mesh with model offset/rotation/scale transform, footprint
    /// placement, board-side mirroring and smooth per-vertex normals (shared vertices are
    /// merged by quantized model-space position).
    fn add_model_mesh(
        &mut self,
        tris: &[[Vec3; 3]],
        fp: &seda_core::BoardFootprint,
        base: [u8; 3],
    ) {
        let thickness = self.thickness;
        let mut accumulated: HashMap<(i64, i64, i64), Vec3> = HashMap::new();
        let mut positions: Vec<[Vec3; 3]> = Vec::with_capacity(tris.len());
        let key = |v: Vec3| -> (i64, i64, i64) {
            (
                (v.x as f64 * 1000.0).round() as i64,
                (v.y as f64 * 1000.0).round() as i64,
                (v.z as f64 * 1000.0).round() as i64,
            )
        };
        for t in tris {
            let q = [
                transform_model_point(t[0], fp, thickness),
                transform_model_point(t[1], fp, thickness),
                transform_model_point(t[2], fp, thickness),
            ];
            let n = cross(sub(q[1], q[0]), sub(q[2], q[0]));
            for v in &q {
                let a = accumulated.entry(key(*v)).or_insert(Vec3 { x: 0.0, y: 0.0, z: 0.0 });
                a.x += n.x;
                a.y += n.y;
                a.z += n.z;
            }
            positions.push(q);
        }
        for q in positions {
            let cols = q.map(|v| {
                let n = normalize(accumulated.get(&key(v)).copied().unwrap_or(Vec3 { x: 0.0, y: 0.0, z: 1.0 }));
                shade_surface(base, n)
            });
            self.tris.push(Tri { p: q, colors: cols });
        }
    }

    fn project(&self, p: Vec3) -> (f32, f32, f32) {
        let x = p.x - self.center_x;
        let y = p.y - self.center_y;
        let cy = self.yaw.cos();
        let sy = self.yaw.sin();
        let x1 = x * cy - y * sy;
        let y1 = x * sy + y * cy;
        let cp = self.pitch.cos();
        let sp = self.pitch.sin();
        let sx = x1;
        let sy_screen = y1 * sp - p.z * cp;
        let depth = y1 * cp + p.z * sp; // larger = closer
        (sx, sy_screen, depth)
    }
}

fn signed_area(poly: &[Point2]) -> f64 {
    let mut sum = 0.0;
    for i in 0..poly.len() {
        let a = poly[i];
        let b = poly[(i + 1) % poly.len()];
        sum += a.x * b.y - b.x * a.y;
    }
    sum / 2.0
}

fn point_in_triangle(p: Point2, a: Point2, b: Point2, c: Point2) -> bool {
    let cross = |u: Point2, v: Point2| u.x * v.y - u.y * v.x;
    let d1 = cross(Point2::new(b.x - a.x, b.y - a.y), Point2::new(p.x - a.x, p.y - a.y));
    let d2 = cross(Point2::new(c.x - b.x, c.y - b.y), Point2::new(p.x - b.x, p.y - b.y));
    let d3 = cross(Point2::new(a.x - c.x, a.y - c.y), Point2::new(p.x - c.x, p.y - c.y));
    let neg = d1 < -1e-9 || d2 < -1e-9 || d3 < -1e-9;
    let pos = d1 > 1e-9 || d2 > 1e-9 || d3 > 1e-9;
    !(neg && pos)
}

/// Ear-clipping triangulation for a simple polygon (convex or concave).
fn triangulate_polygon(poly: &[Point2]) -> Vec<[usize; 3]> {
    let n = poly.len();
    if n < 3 {
        return Vec::new();
    }
    let area = signed_area(poly);
    if area.abs() < 1e-12 {
        return Vec::new();
    }
    let orient = if area > 0.0 { 1.0 } else { -1.0 };
    let mut idx: Vec<usize> = (0..n).collect();
    let mut tris: Vec<[usize; 3]> = Vec::new();
    let mut guard = 0usize;
    while idx.len() > 3 && guard < n * n + 8 {
        guard += 1;
        let mut clipped = false;
        for i in 0..idx.len() {
            let prev = idx[(i + idx.len() - 1) % idx.len()];
            let curr = idx[i];
            let next = idx[(i + 1) % idx.len()];
            let a = poly[prev];
            let b = poly[curr];
            let c = poly[next];
            let cross = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
            if cross * orient <= 1e-10 {
                continue;
            }
            let mut inside = false;
            for &j in &idx {
                if j == prev || j == curr || j == next {
                    continue;
                }
                if point_in_triangle(poly[j], a, b, c) {
                    inside = true;
                    break;
                }
            }
            if inside {
                continue;
            }
            tris.push([prev, curr, next]);
            idx.remove(i);
            clipped = true;
            break;
        }
        if !clipped {
            break;
        }
    }
    if idx.len() == 3 {
        tris.push([idx[0], idx[1], idx[2]]);
    } else if idx.len() > 3 {
        // Degenerate fallback: fan triangulation of the remaining vertices.
        for k in 1..idx.len() - 1 {
            tris.push([idx[0], idx[k], idx[k + 1]]);
        }
    }
    tris
}

fn circle_pts(cx: f64, cy: f64, r: f64, n: usize) -> Vec<Point2> {
    (0..n)
        .map(|i| {
            let a = i as f64 * std::f64::consts::TAU / n as f64;
            Point2::new(cx + r * a.cos(), cy + r * a.sin())
        })
        .collect()
}

/// Standard KiCad 3D model directories discovered from the local installation.
fn kicad_3dmodels_dirs() -> &'static Vec<PathBuf> {
    static DIRS: OnceLock<Vec<PathBuf>> = OnceLock::new();
    DIRS.get_or_init(|| {
        let mut out: Vec<PathBuf> = Vec::new();
        if let Ok(pf) = std::env::var("ProgramFiles") {
            let root = Path::new(&pf).join("KiCad");
            if let Ok(entries) = std::fs::read_dir(&root) {
                let mut vers: Vec<PathBuf> = entries
                    .filter_map(|e| e.ok().map(|e| e.path()))
                    .filter(|p| p.is_dir())
                    .collect();
                let version_key = |p: &Path| -> (u64, u64) {
                    let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                    let mut it = name.split(|c: char| !c.is_ascii_digit());
                    let a = it.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                    let b = it.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                    (a, b)
                };
                vers.sort_by(|a, b| version_key(b).cmp(&version_key(a)));
                for v in vers {
                    let d = v.join("share").join("kicad").join("3dmodels");
                    if d.is_dir() {
                        out.push(d);
                    }
                }
            }
        }
        for p in [
            "/usr/share/kicad/3dmodels",
            "/usr/local/share/kicad/3dmodels",
            "/Applications/KiCad/KiCad.app/Contents/SharedSupport/3dmodels",
        ] {
            let d = PathBuf::from(p);
            if d.is_dir() && !out.contains(&d) {
                out.push(d);
            }
        }
        out
    })
}

/// Expand `${VAR}` tokens in a KiCad 3D model path (`KIPRJMOD` = project dir,
/// `KICAD*_3DMODEL_DIR` = environment value or local KiCad 3D model directory).
fn expand_model_candidates(model: &str, base_dir: Option<&Path>) -> Vec<String> {
    let mut candidates = vec![model.trim().to_string()];
    for _ in 0..6 {
        let mut changed = false;
        let mut next: Vec<String> = Vec::new();
        for cur in candidates.drain(..) {
            if let Some(pos) = cur.find("${") {
                if let Some(rel_end) = cur[pos + 2..].find('}') {
                    let end = pos + 2 + rel_end;
                    let name = &cur[pos + 2..end];
                    let mut vals: Vec<String> = Vec::new();
                    if name == "KIPRJMOD" {
                        if let Some(d) = base_dir {
                            vals.push(d.to_string_lossy().to_string());
                        }
                    } else {
                        if let Ok(v) = std::env::var(name) {
                            if !v.trim().is_empty() {
                                vals.push(v);
                            }
                        }
                        if vals.is_empty() && name.to_ascii_uppercase().contains("3DMODEL_DIR") {
                            for d in kicad_3dmodels_dirs() {
                                vals.push(d.to_string_lossy().to_string());
                            }
                        }
                    }
                    for v in vals {
                        let v = v.trim_end_matches(['/', '\\']);
                        next.push(format!("{}{}{}", &cur[..pos], v, &cur[end + 1..]));
                        changed = true;
                    }
                    if !changed {
                        next.push(cur);
                    }
                } else {
                    next.push(cur);
                }
            } else {
                next.push(cur);
            }
        }
        candidates = next;
        if !changed || candidates.iter().all(|c| !c.contains("${")) {
            break;
        }
    }
    candidates
}

/// Resolved 3D model location: an on-disk STEP/STL/OBJ file or a model embedded in the
/// sEDA built-in model store.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum ModelSource {
    File(PathBuf),
    Builtin(String),
}

impl ModelSource {
    pub(crate) fn label(&self) -> String {
        match self {
            ModelSource::File(p) => p.to_string_lossy().to_string(),
            ModelSource::Builtin(name) => format!("builtin:3dmodels/{name}"),
        }
    }
}

fn model_basename(model: &str) -> Option<&str> {
    let trimmed = model.trim();
    let name = trimmed.rsplit(|c| c == '/' || c == '\\').next()?;
    if name.is_empty() {
        None
    } else {
        Some(name)
    }
}

pub(crate) fn resolve_model(
    model: &str,
    base_dir: Option<&Path>,
    library: &Library,
    part_id: &str,
) -> Option<ModelSource> {
    let trimmed = model.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Explicit built-in reference: `builtin:3dmodels/<file>` or `builtin:<file>`.
    if let Some(rest) = trimmed.strip_prefix("builtin:") {
        let name = model_basename(rest)?;
        if builtin_models::find(name).is_some() {
            return Some(ModelSource::Builtin(name.to_string()));
        }
        return None;
    }
    let origin_dir: Option<PathBuf> = library.origin.get(part_id).and_then(|origin| {
        origin
            .strip_prefix("library:")
            .and_then(|file| Path::new(file).parent().map(|d| d.to_path_buf()))
    });
    for expanded in expand_model_candidates(model, base_dir) {
        if expanded.contains("${") || expanded.trim().is_empty() {
            continue;
        }
        let p = Path::new(expanded.trim());
        if p.is_absolute() {
            if p.is_file() {
                return Some(ModelSource::File(p.to_path_buf()));
            }
            continue;
        }
        if let Some(d) = base_dir {
            let cand = d.join(p);
            if cand.is_file() {
                return Some(ModelSource::File(cand));
            }
        }
        if let Some(dir) = &origin_dir {
            let cand = dir.join(p);
            if cand.is_file() {
                return Some(ModelSource::File(cand));
            }
        }
    }
    // Project-local override: `libs/3dmodels/<basename>` or `3dmodels/<basename>` also
    // supplies models whose original KiCad-library path is missing.
    if let Some(base) = base_dir {
        if let Some(name) = model_basename(trimmed) {
            for sub in ["libs/3dmodels", "3dmodels"] {
                let cand = base.join(sub).join(name);
                if cand.is_file() {
                    return Some(ModelSource::File(cand));
                }
            }
        }
    }
    // Built-in model store fallback (models shipped inside the sEDA binary).
    if let Some(name) = model_basename(trimmed) {
        if builtin_models::find(name).is_some() {
            return Some(ModelSource::Builtin(name.to_string()));
        }
    }
    None
}

/// Load and tessellate a resolved model (file or embedded built-in gzip STEP).
/// Load the resolved 3D model mesh of a board footprint (local file, library file, or
/// embedded built-in model) as triangle vertex triplets `[x, y, z]` in model-local mm.
/// Used by CLI tools such as `board set-model --auto-align`.
pub fn load_footprint_model_triangles(
    project: &Project,
    library: &Library,
    base_dir: Option<&Path>,
    reference: &str,
) -> Result<Vec<[[f32; 3]; 3]>, String> {
    let fp = project
        .board
        .footprints
        .iter()
        .find(|f| f.reference == reference)
        .ok_or_else(|| format!("footprint '{reference}' not found on board"))?;
    let model = fp
        .model
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .ok_or_else(|| format!("footprint '{reference}' has no 3D model assigned"))?;
    let source = resolve_model(model, base_dir, library, &fp.part_id)
        .ok_or_else(|| format!("3D model '{model}' could not be resolved for footprint '{reference}'"))?;
    let tris = load_model_mesh(&source)?;
    Ok(tris
        .iter()
        .map(|t| {
            let mut out = [[0.0f32; 3]; 3];
            for (i, v) in t.iter().enumerate() {
                out[i] = [v.x, v.y, v.z];
            }
            out
        })
        .collect())
}

pub(crate) fn load_model_mesh(source: &ModelSource) -> Result<Vec<[Vec3; 3]>, String> {
    match source {
        ModelSource::File(path) => load_mesh_triangles(path),
        ModelSource::Builtin(name) => {
            let model = builtin_models::find(name)
                .ok_or_else(|| format!("built-in 3D model not found: {name}"))?;
            let mut decoder = flate2::read::GzDecoder::new(model.gzip);
            let mut bytes = Vec::with_capacity(model.raw_bytes);
            decoder
                .read_to_end(&mut bytes)
                .map_err(|e| format!("cannot decompress built-in model {}: {e}", model.file))?;
            let text = String::from_utf8_lossy(&bytes);
            let mesh = crate::step::parse_step_mesh(&text)
                .map_err(|e| format!("cannot parse built-in model {}: {e}", model.file))?;
            let v = |p: [f32; 3]| Vec3 { x: p[0], y: p[1], z: p[2] };
            Ok(mesh
                .triangles
                .iter()
                .map(|t| [v(t[0]), v(t[1]), v(t[2])])
                .collect())
        }
    }
}

/// Heuristic body color for a 3D model mesh (footprint body color metadata first, then
/// package/refdes category) so STEP/STL models look like real components instead of grey clay.
pub(crate) fn component_model_color(fp: &seda_core::BoardFootprint, library: &Library) -> [u8; 3] {
    if let Some(part) = library.get(&fp.part_id) {
        if let Some(fpd) = part.footprint(&fp.footprint_id) {
            if let Some(body) = fpd.body.as_ref() {
                if let Some(c) = body.color.as_deref() {
                    return parse_hex_color(c, [140, 150, 164]);
                }
            }
        }
    }
    let r = fp.reference.to_ascii_uppercase();
    let pkg = fp.package.to_ascii_lowercase();
    let prefix: String = r.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
    if pkg.contains("usb") {
        return [150, 156, 166];
    }
    match prefix.as_str() {
        "R" => [34, 36, 40],
        "C" => {
            if pkg.contains("1210") || pkg.contains("1206") || pkg.contains("0805") {
                [150, 104, 68]
            } else {
                [164, 134, 94]
            }
        }
        "L" => [55, 60, 68],
        "LED" => [226, 220, 188],
        "D" => [36, 38, 42],
        "Y" => [170, 175, 180],
        "U" => [30, 32, 36],
        "SW" => [48, 50, 56],
        "J" => [205, 205, 200],
        "JP" | "F" => [70, 75, 82],
        _ => [120, 130, 142],
    }
}

pub(crate) fn render_component_body<S: MeshSink + ?Sized>(
    sink: &mut S,
    fp: &seda_core::BoardFootprint,
    body: &Body3dDef,
) {
    let w = body.size_mm[0].max(0.2) as f32;
    let l = body.size_mm[1].max(0.2) as f32;
    let h = body.size_mm[2].max(0.1) as f32;
    let rot = fp.rotation as f32;
    let off = rotate_ccw(Point2::new(body.offset_mm[0], body.offset_mm[1]), fp.rotation);
    let cx = fp.x as f32 + off.x as f32;
    let cy = fp.y as f32 + off.y as f32;
    let silver = [190u8, 196, 204];
    let gold = [212u8, 170, 60];
    match body.kind {
        BodyKind3d::Chip | BodyKind3d::Led => {
            let default_color = if body.kind == BodyKind3d::Led { [240, 232, 170] } else { [48, 53, 63] };
            let color = body.color.as_deref().map(|c| parse_hex_color(c, default_color)).unwrap_or(default_color);
            let side = [(color[0] as f32 * 0.7) as u8, (color[1] as f32 * 0.7) as u8, (color[2] as f32 * 0.7) as u8];
            mesh_oriented_box(sink, cx, cy, w, l, rot, 0.0, h, color, side);
            // SMD end terminals (metallic caps), slightly proud of the body.
            let cap_w = (w * 0.16).clamp(0.14, 0.45);
            for sign in [-1.0f32, 1.0] {
                let lx = body.offset_mm[0] as f32 + sign * (w / 2.0 - cap_w / 2.0);
                let ly = body.offset_mm[1] as f32;
                let wc = rotate_ccw(Point2::new(lx as f64, ly as f64), fp.rotation);
                let tx = fp.x as f32 + wc.x as f32;
                let ty = fp.y as f32 + wc.y as f32;
                mesh_oriented_box(sink, tx, ty, cap_w + 0.05, l * 1.04, rot, 0.0, h * 0.94, silver, [140, 146, 154]);
            }
            if body.kind == BodyKind3d::Led {
                // Raised lens dome approximation: a smaller bright top plate.
                let lens = [(color[0] as f32 * 1.05).min(255.0) as u8, (color[1] as f32 * 1.05).min(255.0) as u8, (color[2] as f32 * 1.05).min(255.0) as u8];
                mesh_oriented_box(sink, cx, cy, w * 0.62, l * 0.62, rot, h, h + 0.08, lens, lens);
            }
        }
        BodyKind3d::Ic => {
            let color = body.color.as_deref().map(|c| parse_hex_color(c, [35, 39, 45])).unwrap_or([35, 39, 45]);
            let side = [24u8, 27, 32];
            mesh_oriented_box(sink, cx, cy, w, l, rot, 0.0, h, color, side);
            // Gull-wing / lead pads raised slightly as solder/lead metal.
            for pad in &fp.pads {
                if !pad.smd || !pad.layers.contains(&0) {
                    continue;
                }
                let pc = fp.pad_world_center(pad);
                mesh_oriented_box(sink, 
                    pc.x as f32,
                    pc.y as f32,
                    (pad.width + 0.04) as f32,
                    (pad.height + 0.04) as f32,
                    fp.rotation as f32 + pad.rotation as f32,
                    0.04,
                    0.30,
                    silver,
                    [140, 146, 154],
                );
            }
            // Pin-1 dimple on top.
            let p1 = fp.pads.first();
            if let Some(pad) = p1 {
                let pc = fp.pad_world_center(pad);
                let dx = (pc.x as f32 - cx) * 0.72;
                let dy = (pc.y as f32 - cy) * 0.72;
                sink.cylinder(cx + dx, cy + dy, (w.min(l) * 0.055).max(0.08), h, h + 0.015, [22, 24, 28], 10);
            }
        }
        BodyKind3d::Header => {
            let color = body.color.as_deref().map(|c| parse_hex_color(c, [32, 35, 42])).unwrap_or([32, 35, 42]);
            let side = [20u8, 22, 27];
            mesh_oriented_box(sink, cx, cy, w, l, rot, 0.0, h, color, side);
            for pad in &fp.pads {
                if pad.smd {
                    continue;
                }
                let pc = fp.pad_world_center(pad);
                mesh_oriented_box(sink, 
                    pc.x as f32,
                    pc.y as f32,
                    0.64,
                    0.64,
                    fp.rotation as f32,
                    0.0,
                    h + 1.6,
                    gold,
                    [160, 126, 45],
                );
            }
        }
        BodyKind3d::Usbc => {
            let color = body.color.as_deref().map(|c| parse_hex_color(c, [184, 188, 196])).unwrap_or([184, 188, 196]);
            let side = [130u8, 134, 142];
            mesh_oriented_box(sink, cx, cy, w, l, rot, 0.0, h, color, side);
            // Dark connector opening slot on the top face.
            let slot_y = body.offset_mm[1] as f32 + l * 0.08;
            let sc = rotate_ccw(Point2::new(body.offset_mm[0] as f64, slot_y as f64), fp.rotation);
            mesh_oriented_box(sink, 
                fp.x as f32 + sc.x as f32,
                fp.y as f32 + sc.y as f32,
                w * 0.82,
                l * 0.16,
                rot,
                h,
                h + 0.06,
                [22, 25, 30],
                [16, 18, 22],
            );
        }
        BodyKind3d::Cylinder => {
            let color = body.color.as_deref().map(|c| parse_hex_color(c, [70, 78, 90])).unwrap_or([70, 78, 90]);
            sink.cylinder(cx, cy, w / 2.0, 0.0, h, color, 18);
            mesh_oriented_box(sink, cx, cy, w * 0.35, l * 0.28, rot, h, h + 0.05, [200, 204, 210], [150, 154, 160]);
        }
        BodyKind3d::Box => {
            let color = body.color.as_deref().map(|c| parse_hex_color(c, [92, 98, 110])).unwrap_or([92, 98, 110]);
            let side = [(color[0] as f32 * 0.58) as u8, (color[1] as f32 * 0.58) as u8, (color[2] as f32 * 0.58) as u8];
            mesh_oriented_box(sink, cx, cy, w, l, rot, 0.0, h, color, side);
        }
    }
}

/// World-space anchor and rotation for a footprint reference label, matching the
/// KiCad mirror export: property Reference at local `(0, cy_bb.min_y - 0.8)`,
/// rotated with the footprint.
pub(crate) fn footprint_reference_pose(fp: &seda_core::BoardFootprint) -> (Point2, f64) {
    let cy_bb = polygon_bbox(&fp.courtyard).unwrap_or_else(|| {
        let mut bb: Option<[f64; 4]> = None;
        for p in &fp.pads {
            let x0 = p.x - p.width / 2.0;
            let x1 = p.x + p.width / 2.0;
            let y0 = p.y - p.height / 2.0;
            let y1 = p.y + p.height / 2.0;
            bb = Some(match bb {
                Some([a, b, c, d]) => [a.min(x0), b.min(y0), c.max(x1), d.max(y1)],
                None => [x0, y0, x1, y1],
            });
        }
        bb.unwrap_or([-2.0, -2.0, 2.0, 2.0])
    });
    let ref_y = cy_bb[1] - 0.8;
    let anchor = rotate_ccw(Point2::new(0.0, ref_y), fp.rotation)
        .add(Point2::new(fp.x, fp.y));
    (anchor, fp.rotation)
}

/// Pad-extent fallback body box for footprints without a 3D body or external
/// model: returns `(x0, y0, x1, y1, height_mm)` in board coordinates.
pub(crate) fn fallback_body_box(fp: &seda_core::BoardFootprint) -> Option<(f32, f32, f32, f32, f32)> {
    let mut bminx = f64::INFINITY;
    let mut bminy = f64::INFINITY;
    let mut bmaxx = f64::NEG_INFINITY;
    let mut bmaxy = f64::NEG_INFINITY;
    for pad in &fp.pads {
        if pad.layers.is_empty() {
            continue;
        }
        for p in fp.pad_world_polygon(pad) {
            bminx = bminx.min(p.x);
            bminy = bminy.min(p.y);
            bmaxx = bmaxx.max(p.x);
            bmaxy = bmaxy.max(p.y);
        }
    }
    let (bx0, by0, bx1, by1) = if bminx.is_finite() {
        let ex = 0.12;
        (
            (bminx - ex) as f32,
            (bminy - ex) as f32,
            (bmaxx + ex) as f32,
            (bmaxy + ex) as f32,
        )
    } else {
        let cy = fp.courtyard_world();
        let cbb = polygon_bbox(&cy)?;
        (cbb[0] as f32, cbb[1] as f32, cbb[2] as f32, cbb[3] as f32)
    };
    let h = if fp.height_mm > 0.15 {
        fp.height_mm as f32
    } else {
        infer_fallback_height(fp)
    };
    Some((bx0, by0, bx1, by1, h))
}

/// Synthesised procedural body for footprints without an external model or library
/// `body` metadata: uses footprint-local pad extents (correctly rotated with the
/// footprint) and package/reference heuristics to pick a shape kind and colour.
pub(crate) fn fallback_body_def(fp: &seda_core::BoardFootprint) -> Option<Body3dDef> {
    let mut bbox: Option<[f64; 4]> = None;
    let mut expand = |x: f64, y: f64| {
        bbox = Some(match bbox {
            Some([x0, y0, x1, y1]) => [x0.min(x), y0.min(y), x1.max(x), y1.max(y)],
            None => [x, y, x, y],
        });
    };
    for pad in &fp.pads {
        if pad.layers.is_empty() {
            continue;
        }
        let rad = pad.rotation.to_radians();
        let (s, c) = rad.sin_cos();
        for (dx, dy) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            let lx = dx * pad.width / 2.0;
            let ly = dy * pad.height / 2.0;
            let x = pad.x + lx * c + ly * s;
            let y = pad.y - lx * s + ly * c;
            expand(x, y);
        }
    }
    if bbox.is_none() && fp.courtyard.len() >= 3 {
        bbox = polygon_bbox(&fp.courtyard);
    }
    let [bx0, by0, bx1, by1] = bbox?;
    let w = ((bx1 - bx0) as f32).max(0.25);
    let l = ((by1 - by0) as f32).max(0.25);
    let cx = (bx0 + bx1) / 2.0;
    let cy = (by0 + by1) / 2.0;
    let h = if fp.height_mm > 0.15 {
        fp.height_mm
    } else {
        infer_fallback_height(fp) as f64
    };
    let pkg = fp.package.to_ascii_lowercase();
    let r = fp.reference.to_ascii_uppercase();
    let prefix: String = r.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
    let all_smd = !fp.pads.is_empty() && fp.pads.iter().all(|p| p.smd);
    let (kind, color) = if pkg.contains("usb") {
        (BodyKind3d::Usbc, None)
    } else if pkg.contains("jst")
        || pkg.contains("bt2")
        || pkg.contains("connector")
        || pkg.contains("header")
        || prefix == "J"
    {
        if all_smd {
            (BodyKind3d::Box, None)
        } else {
            (BodyKind3d::Header, None)
        }
    } else if pkg.contains("fuse") || pkg.contains("2410") || pkg.contains("6125") {
        (BodyKind3d::Chip, Some("#d7cfb9".to_string()))
    } else if pkg.contains("jumper") || prefix == "JP" {
        (BodyKind3d::Chip, Some("#c8a24e".to_string()))
    } else if pkg.contains("qfn")
        || pkg.contains("dfn")
        || pkg.contains("lga")
        || pkg.contains("sot")
        || pkg.contains("tps63802")
    {
        (BodyKind3d::Ic, None)
    } else if pkg.contains("slide") || pkg.contains("msk12") || prefix == "SW" {
        (BodyKind3d::Box, Some("#343946".to_string()))
    } else if pkg.contains("led") || prefix == "LED" {
        (BodyKind3d::Led, None)
    } else if prefix == "U" {
        (BodyKind3d::Ic, None)
    } else if prefix == "C" || prefix == "R" || prefix == "L" || prefix == "D" {
        (BodyKind3d::Chip, None)
    } else {
        (BodyKind3d::Box, None)
    };
    Some(Body3dDef {
        kind,
        size_mm: [w as f64, l as f64, h],
        offset_mm: [cx, cy],
        color,
        pins: Some(fp.pads.len() as u32),
    })
}

/// Standalone-mode procedural height estimate for footprints without 3D body metadata
/// or an external model (package/refdes heuristics).
fn infer_fallback_height(fp: &seda_core::BoardFootprint) -> f32 {
    let pkg = fp.package.to_ascii_lowercase();
    let r = fp.reference.to_ascii_uppercase();
    let prefix: String = r.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
    if pkg.contains("usb") {
        return 3.2;
    }
    if pkg.contains("jst") || pkg.contains("bt2") || pkg.contains("connector") || prefix == "J" {
        return if pkg.contains("ph") || pkg.contains("jst") { 6.0 } else { 4.5 };
    }
    if pkg.contains("fuse") || pkg.contains("2410") || pkg.contains("6125") {
        return 2.4;
    }
    if pkg.contains("jumper") || prefix == "JP" {
        return 0.6;
    }
    if pkg.contains("slide") || pkg.contains("msk12") || prefix == "SW" {
        return 1.6;
    }
    if pkg.contains("qfn") || pkg.contains("dfn") || pkg.contains("lga") || pkg.contains("bga") || pkg.contains("tps63802") {
        return 0.85;
    }
    if pkg.contains("sot") || pkg.contains("sod") {
        return 1.1;
    }
    if pkg.contains("crystal") || prefix == "Y" {
        return 0.8;
    }
    if pkg.contains("led") || prefix == "LED" {
        return 0.5;
    }
    if pkg.contains("inductor") || pkg.starts_with("l_") || prefix == "L" {
        return 0.55;
    }
    if pkg.contains("1210") {
        return 1.3;
    }
    if pkg.contains("0805") || pkg.contains("0603") {
        return 0.8;
    }
    if pkg.contains("0402") {
        return 0.5;
    }
    if prefix == "U" {
        return 1.0;
    }
    if prefix == "C" || prefix == "R" || prefix == "D" {
        return 0.55;
    }
    1.2
}

fn build_scene(project: &Project, library: &Library, base_dir: Option<&Path>) -> Scene {
    build_scene_view(project, library, base_dir, 0.62, 0.92)
}

fn build_scene_view(
    project: &Project,
    library: &Library,
    base_dir: Option<&Path>,
    yaw: f32,
    pitch: f32,
) -> Scene {
    let board = &project.board;
    let bb = board.bbox().unwrap_or([0.0, 0.0, 60.0, 40.0]);
    let (x0, y0, x1, y1) = (bb[0] as f32, bb[1] as f32, bb[2] as f32, bb[3] as f32);
    let thickness = board.thickness_mm as f32;
    let yaw = if yaw.is_finite() { yaw } else { 0.62 };
    let pitch = if pitch.is_finite() {
        // Full orbit: +90 deg = top-down, 0 = side, -90 deg = bottom-up.
        pitch.clamp(-std::f32::consts::FRAC_PI_2, std::f32::consts::FRAC_PI_2)
    } else {
        0.92
    };
    let mut scene = Scene {
        tris: Vec::new(),
        center_x: (x0 + x1) / 2.0,
        center_y: (y0 + y1) / 2.0,
        yaw,
        pitch,
        thickness,
    };
    if board.outline.len() >= 3 {
        scene.add_board_outline(&board.outline, thickness, [24, 96, 65], [15, 61, 42]);
    } else {
        scene.add_box(x0, y0, x1, y1, -thickness, 0.0, [24, 96, 65], [15, 61, 42]);
    }
    // Cutouts shown as dark flat overlays on the board top.
    for cut in &board.cutouts {
        if cut.len() >= 3 {
            scene.add_poly_extruded_flat(cut, 0.012, [9, 13, 17]);
        }
    }

    // Copper pads on both board surfaces (top at z=+0.03, bottom at -thickness-0.03).
    let bottom_layer = board.copper_count().saturating_sub(1);
    let has_bottom = bottom_layer > 0;
    for p in collect_pads(project, library) {
        // Non-plated drilled holes (NPTH mounting holes, tooling holes) carry no copper
        // layers, so draw their openings as dark flat overlays on both board surfaces.
        if !p.smd && !p.plated && p.drill_mm > 0.0 {
            let r = (p.drill_mm / 2.0).max(0.05);
            for hole_z in [0.05f32, -thickness - 0.05] {
                let hole = circle_pts(p.center.x, p.center.y, r, 20);
                scene.add_poly_extruded_flat(&hole, hole_z, [10, 14, 18]);
            }
            continue;
        }
        let on_top = p.layers.contains(&0);
        let on_bottom = has_bottom && p.layers.contains(&bottom_layer);
        if !on_top && !on_bottom {
            continue;
        }
        for (z, color, hole_z) in [
            (0.03f32, if p.smd { [204, 170, 76] } else { [212, 176, 78] }, 0.05f32),
            (
                -thickness - 0.03,
                if p.smd { [190, 158, 70] } else { [198, 166, 74] },
                -thickness - 0.05,
            ),
        ] {
            let on_side = if z > 0.0 { on_top } else { on_bottom };
            if !on_side {
                continue;
            }
            if p.is_circle {
                let pts = circle_pts(p.center.x, p.center.y, p.radius, 16);
                scene.add_poly_extruded_flat(&pts, z, color);
            } else {
                scene.add_poly_extruded_flat(&p.polygon, z, color);
            }
            if !p.smd && p.drill_mm > 0.0 {
                let hole = circle_pts(p.center.x, p.center.y, p.drill_mm / 2.0, 12);
                scene.add_poly_extruded_flat(&hole, hole_z, [10, 14, 18]);
            }
        }
    }
    // Copper tracks on top and bottom layers.
    for t in &board.tracks {
        let on_top = t.layer == 0;
        let on_bottom = has_bottom && t.layer == bottom_layer;
        if !on_top && !on_bottom {
            continue;
        }
        let (z, color) = if on_top {
            (0.018f32, [39u8, 107, 77])
        } else {
            (-thickness - 0.018, [33u8, 92, 66])
        };
        let hw = (t.width as f32 / 2.0).max(0.12);
        for (a, b) in t.segments() {
            let dx = (b.x - a.x) as f32;
            let dy = (b.y - a.y) as f32;
            let len = (dx * dx + dy * dy).sqrt();
            if len < 1e-6 {
                continue;
            }
            let nx = -dy / len * hw;
            let ny = dx / len * hw;
            let pts = vec![
                Point2::new(a.x - nx as f64, a.y - ny as f64),
                Point2::new(b.x - nx as f64, b.y - ny as f64),
                Point2::new(b.x + nx as f64, b.y + ny as f64),
                Point2::new(a.x + nx as f64, a.y + ny as f64),
            ];
            scene.add_poly_extruded_flat(&pts, z, color);
            let c1 = circle_pts(a.x, a.y, hw as f64, 8);
            scene.add_poly_extruded_flat(&c1, z, color);
            let c2 = circle_pts(b.x, b.y, hw as f64, 8);
            scene.add_poly_extruded_flat(&c2, z, color);
        }
    }
    // Vias on both surfaces.
    for v in &board.vias {
        let pts = circle_pts(v.x, v.y, v.diameter / 2.0, 16);
        scene.add_poly_extruded_flat(&pts, 0.04, [186, 164, 92]);
        let hole = circle_pts(v.x, v.y, v.drill / 2.0, 12);
        scene.add_poly_extruded_flat(&hole, 0.06, [10, 14, 18]);
        if has_bottom {
            scene.add_poly_extruded_flat(&pts, -thickness - 0.04, [166, 146, 82]);
            scene.add_poly_extruded_flat(&hole, -thickness - 0.06, [10, 14, 18]);
        }
    }
    // Top and bottom silkscreen texts and visible footprint references as flat
    // 5x7 bitmap glyph pixels on the board surfaces.
    scene.add_silkscreen_texts(&board.texts);
    scene.add_footprint_silkscreen_refs(&board.footprints);
    // Component bodies: external STL/OBJ/STEP mesh if available (mesh parsed once per
    // unique model file), else procedural body metadata from the library footprint,
    // else pad-extent box fallback.
    let mut mesh_cache: BTreeMap<ModelSource, Option<Vec<[Vec3; 3]>>> = BTreeMap::new();
    for fp in &board.footprints {
        if fp.board_only {
            continue;
        }
        if let Some(model) = &fp.model {
            if let Some(source) = resolve_model(model, base_dir, library, &fp.part_id) {
                let loaded = mesh_cache
                    .entry(source.clone())
                    .or_insert_with(|| load_model_mesh(&source).ok())
                    .clone();
                if let Some(tris) = loaded {
                    let color = component_model_color(fp, library);
                    scene.add_model_mesh(&tris, fp, color);
                    continue;
                }
            }
        }
        let part_def = library.get(&fp.part_id);
        let fp_def = part_def.and_then(|p| p.footprint(&fp.footprint_id));
        if let Some(body) = fp_def.and_then(|f| f.body.as_ref()) {
            if fp.side == Side::Bottom {
                let mut sink = BottomSink { inner: &mut scene, thickness };
                render_component_body(&mut sink, fp, body);
            } else {
                render_component_body(&mut scene, fp, body);
            }
            continue;
        }
        // Fallback: synthesised procedural body from local pad extents and
        // package/refdes heuristics (oriented with the footprint, placed on its side).
        let Some(body) = fallback_body_def(fp) else {
            continue;
        };
        if fp.side == Side::Bottom {
            let mut sink = BottomSink { inner: &mut scene, thickness };
            render_component_body(&mut sink, fp, &body);
        } else {
            render_component_body(&mut scene, fp, &body);
        }
    }
    scene
}

impl Scene {
    fn add_silkscreen_text(
        &mut self,
        text: &str,
        x: f64,
        y: f64,
        size_mm: f64,
        rotation: f64,
        bottom: bool,
    ) {
        if text.trim().is_empty() {
            return;
        }
        let z = if bottom {
            -self.thickness - 0.052
        } else {
            0.052
        };
        let cell = (size_mm as f32 / 7.0).clamp(0.05, 0.45);
        let size = 7.0 * cell;
        let n = text.chars().count().max(1) as f32;
        let text_w = (n * 6.0 - 1.0) * cell;
        // KiCad gr_text default justification: centered horizontally, baseline at
        // the anchor (glyphs extend upward) and rotated about the text box center.
        // Bottom silk is mirrored in board space so it reads upright from below.
        let center = Point2::new(x, y - (size as f64) / 2.0);
        let mut x0 = -text_w / 2.0;
        for ch in text.chars() {
            if let Some(rows) = glyph(ch) {
                for (ry, row) in rows.iter().enumerate() {
                    for col in 0..5u8 {
                        if row & (1 << (4 - col)) == 0 {
                            continue;
                        }
                        let px0 = x0 + col as f32 * cell;
                        let px1 = px0 + cell * 0.92;
                        let py0 = -size / 2.0 + ry as f32 * cell;
                        let py1 = py0 + cell * 0.92;
                        let (sx0, sx1) = if bottom { (-px1, -px0) } else { (px0, px1) };
                        let corners = [
                            Point2::new(sx0 as f64, py0 as f64),
                            Point2::new(sx1 as f64, py0 as f64),
                            Point2::new(sx1 as f64, py1 as f64),
                            Point2::new(sx0 as f64, py1 as f64),
                        ];
                        let pts: Vec<Point2> = corners
                            .iter()
                            .map(|p| rotate_ccw(*p, rotation).add(center))
                            .collect();
                        self.add_poly_extruded_flat(&pts, z, [232, 236, 230]);
                    }
                }
            }
            x0 += 6.0 * cell;
        }
    }
    fn add_silkscreen_texts(&mut self, texts: &[seda_core::BoardText]) {
        for t in texts {
            let bottom = match t.layer.as_str() {
                "F.SilkS" => false,
                "B.SilkS" => true,
                _ => continue,
            };
            self.add_silkscreen_text(&t.text, t.x, t.y, t.size_mm, t.rotation, bottom);
        }
    }
    fn add_footprint_silkscreen_refs(&mut self, footprints: &[seda_core::BoardFootprint]) {
        for fp in footprints {
            if fp.board_only || !fp.silk_ref || fp.reference.trim().is_empty() {
                continue;
            }
            let (anchor, rotation) = footprint_reference_pose(fp);
            self.add_silkscreen_text(
                &fp.reference,
                anchor.x,
                anchor.y,
                0.9,
                rotation,
                fp.side == Side::Bottom,
            );
        }
    }
}

fn render_scene(scene: &Scene, width: u32, height: u32) -> Vec<u8> {
    // No floor shadow plane: the projected floor triangles used to occlude the board
    // underside whenever the camera pitched below the board (pitch < 0) and were always
    // visible as a light-grey backdrop. Render only real scene geometry so any orbit
    // angle (top, side, underside) shows the board unobstructed.
    let draw_tris: Vec<Tri> = scene.tris.clone();
    let (sx_min, sx_max, sy_min, sy_max) = draw_tris
        .iter()
        .flat_map(|t| t.p.iter())
        .map(|p| {
            let (x, y, _) = scene.project(*p);
            (x, y)
        })
        .fold(
            (f32::INFINITY, f32::NEG_INFINITY, f32::INFINITY, f32::NEG_INFINITY),
            |(x0, x1, y0, y1), (x, y)| (x0.min(x), x1.max(x), y0.min(y), y1.max(y)),
        );
    let span_x = (sx_max - sx_min).max(0.1);
    let span_y = (sy_max - sy_min).max(0.1);
    let margin = 24.0f32;
    let scale = ((width as f32 - 2.0 * margin) / span_x)
        .min((height as f32 - 2.0 * margin) / span_y)
        .max(0.1);
    let ox = (width as f32 - span_x * scale) / 2.0 - sx_min * scale;
    let oy = (height as f32 - span_y * scale) / 2.0 - sy_min * scale;

    // 2x supersampling for smoother edges.
    let sw = width * 2;
    let sh = height * 2;
    let bw = sw as usize;
    let bh = sh as usize;
    let mut color = vec![[244u8, 247u8, 250u8]; bw * bh];
    let mut depth = vec![f32::NEG_INFINITY; bw * bh];

    for tri in &draw_tris {
        let pts: [((f32, f32), f32); 3] = [
            proj_screen(scene, tri.p[0], scale * 2.0, ox * 2.0, oy * 2.0),
            proj_screen(scene, tri.p[1], scale * 2.0, ox * 2.0, oy * 2.0),
            proj_screen(scene, tri.p[2], scale * 2.0, ox * 2.0, oy * 2.0),
        ];
        let (x0, y0) = pts[0].0;
        let (x1, y1) = pts[1].0;
        let (x2, y2) = pts[2].0;
        let area = (x1 - x0) * (y2 - y0) - (x2 - x0) * (y1 - y0);
        if area.abs() < 1e-6 {
            continue;
        }
        let minx = x0.min(x1).min(x2).floor() as i32;
        let maxx = x0.max(x1).max(x2).ceil() as i32;
        let miny = y0.min(y1).min(y2).floor() as i32;
        let maxy = y0.max(y1).max(y2).ceil() as i32;
        for py in miny.max(0)..=maxy.min(bh as i32 - 1) {
            for px in minx.max(0)..=maxx.min(bw as i32 - 1) {
                let fx = px as f32 + 0.5;
                let fy = py as f32 + 0.5;
                let w0 = ((x1 - fx) * (y2 - fy) - (x2 - fx) * (y1 - fy)) / area;
                let w1 = ((x2 - fx) * (y0 - fy) - (x0 - fx) * (y2 - fy)) / area;
                let w2 = 1.0 - w0 - w1;
                if w0 >= -1e-4 && w1 >= -1e-4 && w2 >= -1e-4 {
                    let d = w0 * pts[0].1 + w1 * pts[1].1 + w2 * pts[2].1;
                    let idx = py as usize * bw + px as usize;
                    if d > depth[idx] {
                        depth[idx] = d;
                        let c0 = tri.colors[0];
                        let c1 = tri.colors[1];
                        let c2 = tri.colors[2];
                        color[idx] = [
                            (w0 * c0[0] as f32 + w1 * c1[0] as f32 + w2 * c2[0] as f32).clamp(0.0, 255.0) as u8,
                            (w0 * c0[1] as f32 + w1 * c1[1] as f32 + w2 * c2[1] as f32).clamp(0.0, 255.0) as u8,
                            (w0 * c0[2] as f32 + w1 * c1[2] as f32 + w2 * c2[2] as f32).clamp(0.0, 255.0) as u8,
                        ];
                    }
                }
            }
        }
    }
    // Downsample 2x2
    let mut out = vec![0u8; (width * height * 3) as usize];
    for y in 0..height as usize {
        for x in 0..width as usize {
            let mut acc = [0u32; 3];
            for dy in 0..2 {
                for dx in 0..2 {
                    let c = color[(y * 2 + dy) * bw + (x * 2 + dx)];
                    acc[0] += c[0] as u32;
                    acc[1] += c[1] as u32;
                    acc[2] += c[2] as u32;
                }
            }
            let i = (y * width as usize + x) * 3;
            out[i] = (acc[0] / 4) as u8;
            out[i + 1] = (acc[1] / 4) as u8;
            out[i + 2] = (acc[2] / 4) as u8;
        }
    }
    out
}

fn proj_screen(scene: &Scene, p: Vec3, scale: f32, ox: f32, oy: f32) -> ((f32, f32), f32) {
    let (sx, sy, depth) = scene.project(p);
    ((sx * scale + ox, sy * scale + oy), depth)
}

/// Isometric 3D PCB preview image (PNG): board substrate, top copper, pads,
/// vias and component bodies. Component bodies use an external STL/OBJ mesh
/// when the footprint's `model` file resolves, else procedural 3D body models
/// (`body` metadata: chip/led/ic/header/usb-c/cylinder/box) or a pad-extent box.
pub fn board_png_3d_with_base(
    project: &Project,
    library: &Library,
    base_dir: Option<&Path>,
    width: u32,
    height: u32,
) -> Result<Vec<u8>, String> {
    board_png_3d_with_base_view(project, library, base_dir, width, height, 0.62, 0.92)
}

/// Native 3D PNG render with explicit camera angles in radians (yaw around the
/// board normal plane, pitch elevation clamped to [-pi/2, pi/2] rad: +pi/2 is
/// top-down, 0 is edge-on, -pi/2 is bottom-up).
pub fn board_png_3d_with_base_view(
    project: &Project,
    library: &Library,
    base_dir: Option<&Path>,
    width: u32,
    height: u32,
    yaw: f32,
    pitch: f32,
) -> Result<Vec<u8>, String> {
    let width = width.clamp(64, 2048);
    let height = height.clamp(64, 2048);
    if (width as u64) * (height as u64) > 3_000_000 {
        return Err("image too large for 3D preview (max ~3 megapixels)".into());
    }
    let scene = build_scene_view(project, library, base_dir, yaw, pitch);
    let rgb = render_scene(&scene, width, height);
    Ok(encode_png(width, height, &rgb))
}

/// Same as `board_png_3d_with_base` without a project base directory (absolute
/// or library-relative external 3D model paths only).
pub fn board_png_3d(
    project: &Project,
    library: &Library,
    width: u32,
    height: u32,
) -> Result<Vec<u8>, String> {
    board_png_3d_with_base(project, library, None, width, height)
}

/// Binary triangle mesh for the WebGL interactive 3D viewer: header `SEDA3D01` +
/// little-endian u32 triangle count, then per vertex `f32 x,y,z` + `u8 r,g,b,a`
/// (16 bytes per vertex, 48 bytes per triangle). Colors are the renderer's shaded
/// vertex colors so the browser viewer only needs an MVP transform.
pub fn board_mesh3d_binary(
    project: &Project,
    library: &Library,
    base_dir: Option<&Path>,
) -> Vec<u8> {
    let scene = build_scene(project, library, base_dir);
    let mut out = Vec::with_capacity(12 + scene.tris.len() * 48);
    out.extend_from_slice(b"SEDA3D01");
    out.extend_from_slice(&(scene.tris.len() as u32).to_le_bytes());
    for tri in &scene.tris {
        for i in 0..3 {
            let p = tri.p[i];
            out.extend_from_slice(&p.x.to_le_bytes());
            // Negate board Y (which points down in sEDA) so the WebGL viewer works in a
            // right-handed Y-up world and silkscreen text reads upright.
            out.extend_from_slice(&(-p.y).to_le_bytes());
            out.extend_from_slice(&p.z.to_le_bytes());
            let c = tri.colors[i];
            out.extend_from_slice(&[c[0], c[1], c[2], 255]);
        }
    }
    out
}

/// Per-footprint 3D model resolution entry for `seda board model-check`.
#[derive(Debug, Clone)]
pub struct ModelStatus {
    pub reference: String,
    pub package: String,
    pub model: Option<String>,
    pub resolved: Option<String>,
    /// `resolved`, `missing_file`, `no_model` or `board_only`.
    pub status: &'static str,
}

/// Inventory footprint 3D model coverage (board-only mechanical parts without a model
/// are reported separately as `board_only`).
pub fn model_inventory(project: &Project, library: &Library, base_dir: Option<&Path>) -> Vec<ModelStatus> {
    let mut out = Vec::new();
    for fp in &project.board.footprints {
        let model = fp.model.as_deref().map(str::trim).filter(|m| !m.is_empty()).map(str::to_string);
        let resolved = model
            .as_deref()
            .and_then(|m| resolve_model(m, base_dir, library, &fp.part_id))
            .map(|source| source.label());
        // PCB-only footprints (board-only mechanical parts and non-BOM solder pads / test
        // points / connectors) have no physical component to model, so they are reported
        // as `board_only` instead of `no_model`.
        let pcb_only_part = !fp.board_only
            && library
                .get(&fp.part_id)
                .map(|p| !p.in_bom)
                .unwrap_or(false);
        let status = if resolved.is_some() {
            "resolved"
        } else if model.is_some() {
            "missing_file"
        } else if fp.board_only || pcb_only_part {
            "board_only"
        } else {
            "no_model"
        };
        out.push(ModelStatus {
            reference: fp.reference.clone(),
            package: fp.package.clone(),
            model,
            resolved,
            status,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_model_resolves_and_parses_without_project_files() {
        let lib = Library::builtin();
        let source = resolve_model(
            "libs/3dmodels/lcsc_c165948.step",
            None,
            &lib,
            "PRJ_TYPE-C-31-M-12",
        )
        .expect("builtin USB-C model");
        assert_eq!(source, ModelSource::Builtin("lcsc_c165948.step".into()));
        let tris = load_model_mesh(&source).expect("parse builtin STEP");
        assert!(tris.len() > 1000, "unexpected triangle count {}", tris.len());

        let explicit = resolve_model(
            "builtin:3dmodels/lcsc_c22438129.step",
            None,
            &lib,
            "PRJ_B2B_2x5_P1.27mm_THT",
        )
        .expect("explicit builtin model");
        assert!(matches!(explicit, ModelSource::Builtin(_)));

        let part = lib.get("DES_BMI270").expect("builtin catalog part");
        let model = part.footprints[0]
            .model
            .clone()
            .expect("catalog footprint model");
        assert!(
            matches!(
                resolve_model(&model, None, &lib, "DES_BMI270"),
                Some(ModelSource::Builtin(_))
            ),
            "expected builtin fallback for {model}"
        );
    }
}
