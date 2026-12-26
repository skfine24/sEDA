//! Dependency-free PNG image export: 2D board drawing and an isometric 3D
//! software-rendered PCB preview (z-buffer rasterizer, flat-shaded boxes).

use seda_cad::collect_pads;
use seda_core::{polygon_bbox, Point2, Project, Side};
use seda_library::Library;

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
    png_chunk(&mut out, b"IDAT", &zlib_stored(&raw));
    png_chunk(&mut out, b"IEND", &[]);
    out
}

// ---------------------------------------------------------------------------
// Shared 5x7 font for bitmap text
// ---------------------------------------------------------------------------

fn glyph(ch: char) -> Option<[u8; 7]> {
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
        r.draw_text(&t.text, p.0, p.1, (t.size_mm as f32 / 7.0) * scale, [230, 237, 243], false);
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
struct Vec3 {
    x: f32,
    y: f32,
    z: f32,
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
    color: [u8; 3],
}

struct Scene {
    tris: Vec<Tri>,
    center_x: f32,
    center_y: f32,
    yaw: f32,
    pitch: f32,
}

impl Scene {
    fn add_quad(&mut self, p: [Vec3; 4], base: [u8; 3]) {
        // Face normal for flat shading.
        let n = normalize(cross(sub(p[1], p[0]), sub(p[2], p[0])));
        let light = normalize(Vec3 { x: 0.35, y: -0.45, z: 0.82 });
        let b = 0.55 + 0.45 * dot(n, light).abs();
        let shade = |c: u8| ((c as f32 * b).clamp(0.0, 255.0)) as u8;
        let color = [shade(base[0]), shade(base[1]), shade(base[2])];
        self.tris.push(Tri { p: [p[0], p[1], p[2]], color });
        self.tris.push(Tri { p: [p[0], p[2], p[3]], color });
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
            // use tiny thickness for visibility in z-buffer? flat at z is fine
            let n = normalize(cross(sub(b, a), sub(c, a)));
            let light = normalize(Vec3 { x: 0.35, y: -0.45, z: 0.82 });
            let br = 0.6 + 0.4 * dot(n, light).abs();
            let col = [
                (color[0] as f32 * br).min(255.0) as u8,
                (color[1] as f32 * br).min(255.0) as u8,
                (color[2] as f32 * br).min(255.0) as u8,
            ];
            self.tris.push(Tri { p: [a, b, c], color: col });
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

fn circle_pts(cx: f64, cy: f64, r: f64, n: usize) -> Vec<Point2> {
    (0..n)
        .map(|i| {
            let a = i as f64 * std::f64::consts::TAU / n as f64;
            Point2::new(cx + r * a.cos(), cy + r * a.sin())
        })
        .collect()
}

fn build_scene(project: &Project, library: &Library) -> Scene {
    let board = &project.board;
    let bb = board.bbox().unwrap_or([0.0, 0.0, 60.0, 40.0]);
    let (x0, y0, x1, y1) = (bb[0] as f32, bb[1] as f32, bb[2] as f32, bb[3] as f32);
    let mut scene = Scene {
        tris: Vec::new(),
        center_x: (x0 + x1) / 2.0,
        center_y: (y0 + y1) / 2.0,
        yaw: 0.62,
        pitch: 0.92,
    };
    let thickness = board.thickness_mm as f32;
    scene.add_box(x0, y0, x1, y1, -thickness, 0.0, [24, 92, 63], [15, 61, 42]);

    // Top copper pads
    for p in collect_pads(project, library) {
        let on_top = p.layers.contains(&0);
        if !on_top {
            continue;
        }
        let color = if p.smd { [201, 79, 61] } else { [212, 160, 23] };
        if p.is_circle {
            let pts = circle_pts(p.center.x, p.center.y, p.radius, 16);
            scene.add_poly_extruded_flat(&pts, 0.03, color);
        } else {
            scene.add_poly_extruded_flat(&p.polygon, 0.03, color);
        }
        if !p.smd && p.drill_mm > 0.0 {
            let hole = circle_pts(p.center.x, p.center.y, p.drill_mm / 2.0, 12);
            scene.add_poly_extruded_flat(&hole, 0.05, [10, 14, 18]);
        }
    }
    // Top tracks
    for t in &board.tracks {
        if t.layer != 0 {
            continue;
        }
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
            scene.add_poly_extruded_flat(&pts, 0.025, [201, 79, 61]);
            let c1 = circle_pts(a.x, a.y, hw as f64, 8);
            scene.add_poly_extruded_flat(&c1, 0.025, [201, 79, 61]);
            let c2 = circle_pts(b.x, b.y, hw as f64, 8);
            scene.add_poly_extruded_flat(&c2, 0.025, [201, 79, 61]);
        }
    }
    // Vias
    for v in &board.vias {
        let pts = circle_pts(v.x, v.y, v.diameter / 2.0, 16);
        scene.add_poly_extruded_flat(&pts, 0.04, [192, 198, 208]);
        let hole = circle_pts(v.x, v.y, v.drill / 2.0, 12);
        scene.add_poly_extruded_flat(&hole, 0.06, [10, 14, 18]);
    }
    // Component bodies (courtyard boxes)
    let mut boxes: Vec<(f32, f32, f32, f32, f32, [u8; 3], [u8; 3])> = Vec::new();
    for fp in &board.footprints {
        if fp.board_only {
            continue;
        }
        // Component body ≈ pad footprint extent (slightly expanded), not the
        // full courtyard, so copper around the part stays visible in 3D.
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
            let Some(cbb) = polygon_bbox(&cy) else {
                continue;
            };
            (cbb[0] as f32, cbb[1] as f32, cbb[2] as f32, cbb[3] as f32)
        };
        let h = if fp.height_mm > 0.15 { fp.height_mm as f32 } else { 1.2 };
        let top = if fp.side == Side::Top { [92, 98, 110] } else { [62, 68, 80] };
        boxes.push((bx0, by0, bx1, by1, h, top, [46, 51, 61]));
    }
    for (bx0, by0, bx1, by1, h, top, side) in boxes {
        scene.add_box(bx0, by0, bx1, by1, 0.0, h, top, side);
    }
    scene
}

fn render_scene(scene: &Scene, width: u32, height: u32) -> Vec<u8> {
    let (sx_min, sx_max, sy_min, sy_max) = scene
        .tris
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
    let mut color = vec![[15u8, 20u8, 26u8]; bw * bh];
    let mut depth = vec![f32::NEG_INFINITY; bw * bh];

    for tri in &scene.tris {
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
                        color[idx] = tri.color;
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
/// vias and extruded component bodies (courtyard boxes with footprint heights).
pub fn board_png_3d(
    project: &Project,
    library: &Library,
    width: u32,
    height: u32,
) -> Result<Vec<u8>, String> {
    let width = width.clamp(64, 2048);
    let height = height.clamp(64, 2048);
    if (width as u64) * (height as u64) > 3_000_000 {
        return Err("image too large for 3D preview (max ~3 megapixels)".into());
    }
    let scene = build_scene(project, library);
    let rgb = render_scene(&scene, width, height);
    Ok(encode_png(width, height, &rgb))
}
