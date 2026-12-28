//! Minimal TrueType (.ttf) parser + system-font discovery for Unicode PDF export.
//!
//! Supports sfnt outline fonts (not CFF/OTTO, not TTC collections) with `head`, `hhea`,
//! `maxp`, `hmtx` and Unicode `cmap` formats 4 and 12. Used to embed a system Unicode font
//! (Malgun Gothic on Windows, etc.) into PDF Type0/CIDFontType2 fonts so non-ASCII board and
//! schematic text (Korean, etc.) renders and extracts correctly.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

#[derive(Debug, Clone)]
enum Cmap {
    Format4 {
        end_codes: Vec<u16>,
        start_codes: Vec<u16>,
        id_deltas: Vec<i16>,
        id_range_offsets: Vec<u16>,
        glyph_id_array: Vec<u16>,
    },
    Format12 {
        groups: Vec<(u32, u32, u32)>,
    },
}

#[derive(Debug, Clone)]
pub struct TrueTypeFont {
    pub data: Vec<u8>,
    pub units_per_em: u16,
    pub bbox: [i16; 4],
    pub ascent: i16,
    pub descent: i16,
    advances: Vec<u16>,
    cmap: Cmap,
}

fn u16_at(d: &[u8], off: usize) -> Option<u16> {
    let b = d.get(off..off + 2)?;
    Some(u16::from_be_bytes([b[0], b[1]]))
}
fn i16_at(d: &[u8], off: usize) -> Option<i16> {
    u16_at(d, off).map(|v| v as i16)
}
fn u32_at(d: &[u8], off: usize) -> Option<u32> {
    let b = d.get(off..off + 4)?;
    Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

fn find_table(data: &[u8], tag: &[u8; 4]) -> Option<(usize, usize)> {
    let num_tables = u16_at(data, 4)? as usize;
    let mut off = 12usize;
    for _ in 0..num_tables {
        let rec = data.get(off..off + 16)?;
        if &rec[0..4] == tag {
            let table_off = u32_at(rec, 8)? as usize;
            let len = u32_at(rec, 12)? as usize;
            if table_off.checked_add(len)? <= data.len() {
                return Some((table_off, len));
            }
            return None;
        }
        off += 16;
    }
    None
}

fn parse_cmap(data: &[u8], table_off: usize, table_len: usize) -> Option<Cmap> {
    let end = table_off + table_len;
    let num = u16_at(data, table_off + 2)? as usize;
    let mut best12: Option<usize> = None;
    let mut best4: Option<usize> = None;
    for i in 0..num {
        let rec = table_off + 4 + i * 8;
        if rec + 8 > end {
            break;
        }
        let platform = u16_at(data, rec)?;
        let encoding = u16_at(data, rec + 2)?;
        let sub_off = table_off + u32_at(data, rec + 4)? as usize;
        if sub_off + 2 > end {
            continue;
        }
        let format = u16_at(data, sub_off)?;
        let full_unicode = platform == 0 || (platform == 3 && (encoding == 10 || encoding == 1));
        match format {
            12 if full_unicode || best12.is_none() => {
                let score = if platform == 3 && encoding == 10 { 3 } else if platform == 0 { 2 } else { 1 };
                if best12.is_none() || score == 3 {
                    best12 = Some(sub_off);
                }
            }
            4 if full_unicode || best4.is_none() => {
                let score = if platform == 3 && encoding == 1 { 3 } else if platform == 0 { 2 } else { 1 };
                if best4.is_none() || score == 3 {
                    best4 = Some(sub_off);
                }
            }
            _ => {}
        }
    }
    // Prefer format 12 (full Unicode incl. non-BMP), otherwise format 4.
    if let Some(sub) = best12 {
        let n_groups = u32_at(data, sub + 12)? as usize;
        let arr = sub + 16;
        if arr + n_groups * 12 > end {
            return None;
        }
        let mut groups = Vec::with_capacity(n_groups);
        for i in 0..n_groups {
            let g = arr + i * 12;
            groups.push((u32_at(data, g)?, u32_at(data, g + 4)?, u32_at(data, g + 8)?));
        }
        return Some(Cmap::Format12 { groups });
    }
    let sub = best4?;
    let seg_count = (u16_at(data, sub + 6)? / 2) as usize;
    if seg_count == 0 {
        return None;
    }
    let end_off = sub + 14;
    let start_off = end_off + seg_count * 2 + 2;
    let delta_off = start_off + seg_count * 2;
    let range_off = delta_off + seg_count * 2;
    if range_off + seg_count * 2 > end {
        return None;
    }
    let mut end_codes = Vec::with_capacity(seg_count);
    let mut start_codes = Vec::with_capacity(seg_count);
    let mut id_deltas = Vec::with_capacity(seg_count);
    let mut id_range_offsets = Vec::with_capacity(seg_count);
    for i in 0..seg_count {
        end_codes.push(u16_at(data, end_off + i * 2)?);
        start_codes.push(u16_at(data, start_off + i * 2)?);
        id_deltas.push(i16_at(data, delta_off + i * 2)?);
        id_range_offsets.push(u16_at(data, range_off + i * 2)?);
    }
    let glyph_start = range_off + seg_count * 2;
    let mut glyph_id_array = Vec::new();
    let mut p = glyph_start;
    while p + 2 <= end {
        glyph_id_array.push(u16_at(data, p)?);
        p += 2;
    }
    Some(Cmap::Format4 {
        end_codes,
        start_codes,
        id_deltas,
        id_range_offsets,
        glyph_id_array,
    })
}

impl TrueTypeFont {
    pub fn parse(data: Vec<u8>) -> Result<Self, String> {
        if data.len() < 12 {
            return Err("font file too small".into());
        }
        let version = u32_at(&data, 0).ok_or("truncated font header")?;
        if version != 0x0001_0000 && version != 0x7472_7565 {
            return Err("unsupported TrueType sfnt version (only .ttf outlines are supported)".into());
        }
        let (head_off, _) = find_table(&data, b"head").ok_or("font missing head table")?;
        let (hhea_off, _) = find_table(&data, b"hhea").ok_or("font missing hhea table")?;
        let (maxp_off, _) = find_table(&data, b"maxp").ok_or("font missing maxp table")?;
        let (hmtx_off, _) = find_table(&data, b"hmtx").ok_or("font missing hmtx table")?;
        let (cmap_off, cmap_len) = find_table(&data, b"cmap").ok_or("font missing cmap table")?;
        let units_per_em = u16_at(&data, head_off + 18).ok_or("bad head")?;
        if units_per_em == 0 {
            return Err("font unitsPerEm is zero".into());
        }
        let bbox = [
            i16_at(&data, head_off + 36).ok_or("bad head bbox")?,
            i16_at(&data, head_off + 38).ok_or("bad head bbox")?,
            i16_at(&data, head_off + 40).ok_or("bad head bbox")?,
            i16_at(&data, head_off + 42).ok_or("bad head bbox")?,
        ];
        let ascent = i16_at(&data, hhea_off + 4).ok_or("bad hhea")?;
        let descent = i16_at(&data, hhea_off + 6).ok_or("bad hhea")?;
        let num_h_metrics = u16_at(&data, hhea_off + 34).ok_or("bad hhea metrics")? as usize;
        let num_glyphs = u16_at(&data, maxp_off + 4).ok_or("bad maxp")? as usize;
        if num_h_metrics == 0 || num_glyphs == 0 {
            return Err("font has no glyph metrics".into());
        }
        let mut advances = Vec::with_capacity(num_glyphs);
        for i in 0..num_glyphs {
            let idx = i.min(num_h_metrics.saturating_sub(1));
            let adv = u16_at(&data, hmtx_off + idx * 4).ok_or("truncated hmtx")?;
            advances.push(adv);
        }
        let cmap = parse_cmap(&data, cmap_off, cmap_len).ok_or("unsupported cmap table")?;
        Ok(Self {
            data,
            units_per_em,
            bbox,
            ascent,
            descent,
            advances,
            cmap,
        })
    }

    pub fn glyph_id(&self, ch: char) -> Option<u16> {
        let cp = ch as u32;
        let gid: u32 = match &self.cmap {
            Cmap::Format12 { groups } => {
                // Binary search groups by start code.
                let mut lo = 0usize;
                let mut hi = groups.len();
                while lo < hi {
                    let mid = (lo + hi) / 2;
                    let (start, end, start_gid) = groups[mid];
                    if cp < start {
                        hi = mid;
                    } else if cp > end {
                        lo = mid + 1;
                    } else {
                        return Some((start_gid + (cp - start)) as u16);
                    }
                }
                0
            }
            Cmap::Format4 {
                end_codes,
                start_codes,
                id_deltas,
                id_range_offsets,
                glyph_id_array,
            } => {
                if cp > 0xFFFF {
                    0
                } else {
                    let c = cp as u16;
                    let seg_count = end_codes.len();
                    let mut found = None;
                    for i in 0..seg_count {
                        if c <= end_codes[i] {
                            found = Some(i);
                            break;
                        }
                    }
                    match found {
                        Some(i) if c >= start_codes[i] => {
                            let ro = id_range_offsets[i];
                            if ro == 0 {
                                ((c as i32 + id_deltas[i] as i32) & 0xFFFF) as u32
                            } else {
                                let idx = ro as isize / 2
                                    + (c - start_codes[i]) as isize
                                    + i as isize
                                    - seg_count as isize;
                                let g = if idx >= 0 && (idx as usize) < glyph_id_array.len() {
                                    glyph_id_array[idx as usize]
                                } else {
                                    0
                                };
                                if g == 0 {
                                    0
                                } else {
                                    ((g as i32 + id_deltas[i] as i32) & 0xFFFF) as u32
                                }
                            }
                        }
                        _ => 0,
                    }
                }
            }
        };
        if gid == 0 && ch != '\0' {
            None
        } else {
            Some(gid as u16)
        }
    }

    pub fn advance_1000(&self, gid: u16) -> f32 {
        let adv = self
            .advances
            .get(gid as usize)
            .copied()
            .or_else(|| self.advances.last().copied())
            .unwrap_or(0);
        adv as f32 * 1000.0 / self.units_per_em as f32
    }

    pub fn encode(&self, text: &str) -> Option<Vec<(u16, char)>> {
        let mut out = Vec::with_capacity(text.chars().count());
        for ch in text.chars() {
            let gid = self.glyph_id(ch)?;
            out.push((gid, ch));
        }
        Some(out)
    }
}

fn font_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(p) = std::env::var("SEDA_PDF_FONT") {
        let p = p.trim();
        if !p.is_empty() {
            out.push(PathBuf::from(p));
        }
    }
    #[cfg(windows)]
    {
        if let Ok(windir) = std::env::var("WINDIR") {
            let fonts = PathBuf::from(windir).join("Fonts");
            for name in ["malgun.ttf", "malgunbd.ttf", "NotoSansKR-VF.ttf", "arial.ttf"] {
                out.push(fonts.join(name));
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        for p in [
            "/Library/Fonts/Arial Unicode.ttf",
            "/System/Library/Fonts/Supplemental/AppleGothic.ttf",
            "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
        ] {
            out.push(PathBuf::from(p));
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        for p in [
            "/usr/share/fonts/truetype/nanum/NanumGothic.ttf",
            "/usr/share/fonts/truetype/unfonts-core/UnDotum.ttf",
            "/usr/share/fonts/truetype/noto/NotoSansKR-Regular.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        ] {
            out.push(PathBuf::from(p));
        }
    }
    out
}

/// Lazily discover and parse a system Unicode TrueType font (env `SEDA_PDF_FONT` overrides).
pub fn system_font() -> Option<Arc<TrueTypeFont>> {
    static FONT: OnceLock<Option<Arc<TrueTypeFont>>> = OnceLock::new();
    FONT.get_or_init(|| {
        for path in font_candidates() {
            if !path.is_file() {
                continue;
            }
            let Ok(data) = std::fs::read(&path) else { continue };
            let Ok(font) = TrueTypeFont::parse(data) else { continue };
            // Must map basic Latin + a Korean syllable to be useful.
            if font.glyph_id('A').is_some() && font.glyph_id('한').is_some() {
                return Some(Arc::new(font));
            }
        }
        None
    })
    .clone()
}

/// True when an embedded Unicode font is available for non-ASCII PDF text.
pub fn unicode_font_available() -> bool {
    system_font().is_some()
}

/// Human-readable description of the selected font path (for diagnostics/tests).
pub fn font_source_path() -> Option<String> {
    for path in font_candidates() {
        if path.is_file() {
            if let Ok(data) = std::fs::read(&path) {
                if let Ok(font) = TrueTypeFont::parse(data) {
                    if font.glyph_id('A').is_some() && font.glyph_id('한').is_some() {
                        return Some(path.to_string_lossy().to_string());
                    }
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_font_parses_and_encodes_when_available() {
        let Some(font) = system_font() else {
            return; // No Unicode TTF in this environment: ASCII fallback remains.
        };
        assert!(font.units_per_em >= 16);
        let ascii = font.encode("sEDA 123").expect("ASCII glyphs");
        assert_eq!(ascii.len(), 8);
        assert!(font.advance_1000(ascii[0].0) > 100.0);
        let ko = font.encode("전원부").expect("Korean glyphs");
        assert_eq!(ko.len(), 3);
        assert!(ko.iter().all(|(gid, _)| *gid != 0));
        assert!(font.advance_1000(ko[0].0) > 500.0);
        // Unmapped control/private-use characters return None.
        assert!(font.glyph_id('\u{10FFFF}').is_none());
    }
}
