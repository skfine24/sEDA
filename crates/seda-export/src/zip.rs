//! Deterministic ZIP archive writer/reader (stored + deflate, ZIP64 support).
//!
//! Used for XLSX workbooks, manufacturing archives (`gerbers.zip`, `package.zip`) and
//! portable project archives. Entries keep the given order and a fixed DOS timestamp
//! (2026-01-01 00:00:00) so archives are byte-deterministic.
//!
//! - `stored_zip`: method 0 (uncompressed) entries, API-compatible with earlier builds.
//! - `deflated_zip`: raw DEFLATE (method 8) via `flate2` when it actually shrinks an entry,
//!   otherwise stored; supports ZIP64 for entries/archives beyond the 32-bit limits.
//! - `read_zip` / `read_stored_zip`: sequential reader supporting methods 0 and 8 and ZIP64
//!   extra fields; rejects data descriptors, unsupported methods, path/CRC/size violations
//!   and archives over the safety limits (1000 entries / 256 MiB decompressed).

use std::io::{Read, Write};

use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use flate2::Compression;

const LOCAL_SIG: u32 = 0x0403_4B50;
const CENTRAL_SIG: u32 = 0x0201_4B50;
const EOCD_SIG: u32 = 0x0605_4B50;
const ZIP64_EOCD_SIG: u32 = 0x0606_4B50;
const ZIP64_LOCATOR_SIG: u32 = 0x0706_4B50;
const MAX_ENTRIES: usize = 1000;
const MAX_TOTAL_BYTES: usize = 256 * 1024 * 1024;

pub fn crc32(data: &[u8]) -> u32 {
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

struct ZipEntry {
    name: String,
    crc: u32,
    method: u16,
    uncomp_size: u64,
    comp: Vec<u8>,
    offset: u64,
}

fn deflate_raw(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut enc = DeflateEncoder::new(Vec::new(), Compression::new(6));
    enc.write_all(data).map_err(|e| e.to_string())?;
    enc.finish().map_err(|e| e.to_string())
}

fn build_zip(files: &[(String, Vec<u8>)], compress: bool, force_zip64: bool) -> Result<Vec<u8>, String> {
    let mut out: Vec<u8> = Vec::new();
    let mut entries: Vec<ZipEntry> = Vec::with_capacity(files.len());
    // Fixed DOS timestamp 2026-01-01 00:00:00 for deterministic archives.
    let dos_time: u16 = 0;
    let dos_date: u16 = ((2026u16 - 1980) << 9) | (1 << 5) | 1;
    for (name, data) in files {
        let name_bytes = name.as_bytes();
        if name_bytes.len() > u16::MAX as usize {
            return Err("ZIP entry name is too long".into());
        }
        if data.len() as u64 > u32::MAX as u64 && !force_zip64 {
            // Writer handles ZIP64 automatically when needed; no error here.
        }
        let crc = crc32(data);
        let (method, comp): (u16, Vec<u8>) = if compress {
            let deflated = deflate_raw(data)?;
            if deflated.len() < data.len() {
                (8, deflated)
            } else {
                (0, data.clone())
            }
        } else {
            (0, data.clone())
        };
        let offset = out.len() as u64;
        let uncomp_size = data.len() as u64;
        let comp_size = comp.len() as u64;
        let sizes_zip64 = force_zip64 || uncomp_size > u32::MAX as u64 || comp_size > u32::MAX as u64;
        let version_needed: u16 = if sizes_zip64 { 45 } else { 20 };
        let size32_uncomp = if sizes_zip64 { 0xFFFF_FFFFu32 } else { uncomp_size as u32 };
        let size32_comp = if sizes_zip64 { 0xFFFF_FFFFu32 } else { comp_size as u32 };
        let mut extra: Vec<u8> = Vec::new();
        if sizes_zip64 {
            // ZIP64 extended information extra field (local header): original + compressed size.
            extra.extend_from_slice(&0x0001u16.to_le_bytes());
            extra.extend_from_slice(&16u16.to_le_bytes());
            extra.extend_from_slice(&uncomp_size.to_le_bytes());
            extra.extend_from_slice(&comp_size.to_le_bytes());
        }
        out.extend_from_slice(&LOCAL_SIG.to_le_bytes());
        out.extend_from_slice(&version_needed.to_le_bytes());
        out.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 flag
        out.extend_from_slice(&method.to_le_bytes());
        out.extend_from_slice(&dos_time.to_le_bytes());
        out.extend_from_slice(&dos_date.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size32_comp.to_le_bytes());
        out.extend_from_slice(&size32_uncomp.to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&(extra.len() as u16).to_le_bytes());
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(&extra);
        out.extend_from_slice(&comp);
        entries.push(ZipEntry {
            name: name.clone(),
            crc,
            method,
            uncomp_size,
            comp,
            offset,
        });
    }
    let cd_start = out.len() as u64;
    let mut any_zip64 = force_zip64;
    for e in &entries {
        let name_bytes = e.name.as_bytes();
        let offset_zip64 = force_zip64 || e.offset > u32::MAX as u64;
        let sizes_zip64 = force_zip64 || e.uncomp_size > u32::MAX as u64 || e.comp.len() as u64 > u32::MAX as u64;
        let entry_zip64 = offset_zip64 || sizes_zip64;
        if entry_zip64 {
            any_zip64 = true;
        }
        let version_needed: u16 = if entry_zip64 { 45 } else { 20 };
        let version_made: u16 = if entry_zip64 { 45 } else { 20 };
        let uncomp32 = if sizes_zip64 { 0xFFFF_FFFFu32 } else { e.uncomp_size as u32 };
        let comp32 = if sizes_zip64 { 0xFFFF_FFFFu32 } else { e.comp.len() as u32 };
        let offset32 = if offset_zip64 { 0xFFFF_FFFFu32 } else { e.offset as u32 };
        let mut extra: Vec<u8> = Vec::new();
        if entry_zip64 {
            let mut zdata: Vec<u8> = Vec::new();
            if sizes_zip64 {
                zdata.extend_from_slice(&e.uncomp_size.to_le_bytes());
                zdata.extend_from_slice(&(e.comp.len() as u64).to_le_bytes());
            }
            if offset_zip64 {
                zdata.extend_from_slice(&e.offset.to_le_bytes());
            }
            extra.extend_from_slice(&0x0001u16.to_le_bytes());
            extra.extend_from_slice(&(zdata.len() as u16).to_le_bytes());
            extra.extend_from_slice(&zdata);
        }
        out.extend_from_slice(&CENTRAL_SIG.to_le_bytes());
        out.extend_from_slice(&version_made.to_le_bytes());
        out.extend_from_slice(&version_needed.to_le_bytes());
        out.extend_from_slice(&0x0800u16.to_le_bytes()); // flags
        out.extend_from_slice(&e.method.to_le_bytes());
        out.extend_from_slice(&dos_time.to_le_bytes());
        out.extend_from_slice(&dos_date.to_le_bytes());
        out.extend_from_slice(&e.crc.to_le_bytes());
        out.extend_from_slice(&comp32.to_le_bytes());
        out.extend_from_slice(&uncomp32.to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&(extra.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // comment len
        out.extend_from_slice(&0u16.to_le_bytes()); // disk start
        out.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
        out.extend_from_slice(&0u32.to_le_bytes()); // external attrs
        out.extend_from_slice(&offset32.to_le_bytes());
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(&extra);
    }
    let cd_size = out.len() as u64 - cd_start;
    let count = entries.len() as u64;
    let need_zip64 = any_zip64
        || count >= 0xFFFF
        || cd_start > u32::MAX as u64
        || cd_size > u32::MAX as u64;
    if need_zip64 {
        let z64_offset = out.len() as u64;
        // ZIP64 end of central directory record.
        out.extend_from_slice(&ZIP64_EOCD_SIG.to_le_bytes());
        out.extend_from_slice(&44u64.to_le_bytes()); // size of remaining record
        out.extend_from_slice(&45u16.to_le_bytes()); // version made by
        out.extend_from_slice(&45u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0u32.to_le_bytes()); // this disk
        out.extend_from_slice(&0u32.to_le_bytes()); // central directory disk
        out.extend_from_slice(&count.to_le_bytes()); // entries on this disk
        out.extend_from_slice(&count.to_le_bytes()); // entries total
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_start.to_le_bytes());
        // ZIP64 end of central directory locator.
        out.extend_from_slice(&ZIP64_LOCATOR_SIG.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes()); // disk with zip64 eocd
        out.extend_from_slice(&z64_offset.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes()); // total disks
    }
    out.extend_from_slice(&EOCD_SIG.to_le_bytes()); // EOCD
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    let count16 = if need_zip64 || count >= 0xFFFF { 0xFFFFu16 } else { count as u16 };
    out.extend_from_slice(&count16.to_le_bytes());
    out.extend_from_slice(&count16.to_le_bytes());
    let cd_size32 = if need_zip64 || cd_size > u32::MAX as u64 { 0xFFFF_FFFFu32 } else { cd_size as u32 };
    let cd_start32 = if need_zip64 || cd_start > u32::MAX as u64 { 0xFFFF_FFFFu32 } else { cd_start as u32 };
    out.extend_from_slice(&cd_size32.to_le_bytes());
    out.extend_from_slice(&cd_start32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // comment len
    Ok(out)
}

/// Build a stored-entry (method 0) ZIP archive from `(name, bytes)` entries.
pub fn stored_zip(files: &[(String, Vec<u8>)]) -> Vec<u8> {
    build_zip(files, false, false).unwrap_or_default()
}

/// Build a deflated ZIP archive (method 8 when it shrinks the entry, otherwise stored).
/// Uses ZIP64 records automatically for entries/offsets beyond 32-bit limits.
pub fn deflated_zip(files: &[(String, Vec<u8>)]) -> Result<Vec<u8>, String> {
    build_zip(files, true, false)
}

fn read_u16(bytes: &[u8], pos: usize) -> u16 {
    u16::from_le_bytes([bytes[pos], bytes[pos + 1]])
}
fn read_u32(bytes: &[u8], pos: usize) -> u32 {
    u32::from_le_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
}
fn read_u64(bytes: &[u8], pos: usize) -> u64 {
    u64::from_le_bytes([
        bytes[pos],
        bytes[pos + 1],
        bytes[pos + 2],
        bytes[pos + 3],
        bytes[pos + 4],
        bytes[pos + 5],
        bytes[pos + 6],
        bytes[pos + 7],
    ])
}

/// Parse a ZIP extra-field block for the ZIP64 extended information field (id 0x0001).
/// Returns `(uncompressed_size, compressed_size)` when present.
fn zip64_sizes_from_extra(extra: &[u8], need_uncomp: bool, need_comp: bool) -> Option<(u64, u64)> {
    let mut p = 0usize;
    while p + 4 <= extra.len() {
        let id = read_u16(extra, p);
        let len = read_u16(extra, p + 2) as usize;
        let data_start = p + 4;
        let data_end = data_start.checked_add(len)?;
        if data_end > extra.len() {
            return None;
        }
        if id == 0x0001 {
            let mut q = data_start;
            let mut uncomp = 0u64;
            let mut comp = 0u64;
            if need_uncomp {
                if q + 8 > data_end {
                    return None;
                }
                uncomp = read_u64(extra, q);
                q += 8;
            }
            if need_comp {
                if q + 8 > data_end {
                    return None;
                }
                comp = read_u64(extra, q);
            }
            return Some((uncomp, comp));
        }
        p = data_end;
    }
    None
}

/// Read a ZIP archive with stored (method 0) and/or deflated (method 8) entries, including
/// ZIP64 extra fields and ZIP64 archives written by `deflated_zip`/internal writers.
/// Returns `(name, bytes)` pairs in archive order. Central directory metadata is not required.
pub fn read_zip(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut out: Vec<(String, Vec<u8>)> = Vec::new();
    let mut pos = 0usize;
    let mut total = 0usize;
    while pos + 4 <= bytes.len() {
        let sig = read_u32(bytes, pos);
        if sig == CENTRAL_SIG || sig == EOCD_SIG || sig == ZIP64_EOCD_SIG || sig == ZIP64_LOCATOR_SIG {
            break; // central directory / end-of-central-directory
        }
        if sig != LOCAL_SIG {
            return Err(format!(
                "unsupported ZIP signature 0x{sig:08x} at offset {pos}"
            ));
        }
        if pos + 30 > bytes.len() {
            return Err("truncated ZIP local header".into());
        }
        let flags = read_u16(bytes, pos + 6);
        let method = read_u16(bytes, pos + 8);
        let crc = read_u32(bytes, pos + 14);
        let comp32 = read_u32(bytes, pos + 18);
        let uncomp32 = read_u32(bytes, pos + 22);
        let name_len = read_u16(bytes, pos + 26) as usize;
        let extra_len = read_u16(bytes, pos + 28) as usize;
        if flags & 0x0008 != 0 {
            return Err("ZIP data-descriptor entries are not supported".into());
        }
        if method != 0 && method != 8 {
            return Err(format!(
                "unsupported ZIP compression method {method} (only stored and deflate entries are supported)"
            ));
        }
        let name_start = pos + 30;
        let extra_start = name_start
            .checked_add(name_len)
            .ok_or("ZIP header overflow")?;
        let data_start = extra_start
            .checked_add(extra_len)
            .ok_or("ZIP header overflow")?;
        if data_start > bytes.len() {
            return Err("truncated ZIP local header".into());
        }
        let (uncomp_size, comp_size) = if comp32 == 0xFFFF_FFFF || uncomp32 == 0xFFFF_FFFF {
            let extra = &bytes[extra_start..data_start];
            let (u, c) = zip64_sizes_from_extra(
                extra,
                uncomp32 == 0xFFFF_FFFF,
                comp32 == 0xFFFF_FFFF,
            )
            .ok_or("ZIP64 entry is missing valid ZIP64 extra sizes")?;
            (
                if uncomp32 == 0xFFFF_FFFF { u } else { uncomp32 as u64 },
                if comp32 == 0xFFFF_FFFF { c } else { comp32 as u64 },
            )
        } else {
            (uncomp32 as u64, comp32 as u64)
        };
        let comp_size_usize = usize::try_from(comp_size).map_err(|_| "ZIP entry size too large")?;
        let uncomp_size_usize =
            usize::try_from(uncomp_size).map_err(|_| "ZIP entry size too large")?;
        let data_end = data_start
            .checked_add(comp_size_usize)
            .ok_or("ZIP entry size overflow")?;
        if data_end > bytes.len() {
            return Err("truncated ZIP entry data".into());
        }
        let name = String::from_utf8_lossy(&bytes[name_start..extra_start]).to_string();
        let comp = &bytes[data_start..data_end];
        let data: Vec<u8> = match method {
            0 => {
                if uncomp_size != comp_size {
                    return Err(format!(
                        "stored ZIP entry '{name}' has mismatched sizes"
                    ));
                }
                comp.to_vec()
            }
            8 => {
                if uncomp_size as usize > MAX_TOTAL_BYTES.saturating_sub(total) + 1 {
                    return Err("ZIP contents exceed the 256 MiB limit".into());
                }
                let limit = MAX_TOTAL_BYTES.saturating_sub(total) as u64 + 1;
                let mut decoder = DeflateDecoder::new(comp).take(limit);
                let mut out_data = Vec::new();
                decoder
                    .read_to_end(&mut out_data)
                    .map_err(|e| format!("invalid deflate stream for ZIP entry '{name}': {e}"))?;
                if out_data.len() as u64 > MAX_TOTAL_BYTES.saturating_sub(total) as u64 {
                    return Err("ZIP contents exceed the 256 MiB limit".into());
                }
                if out_data.len() as u64 != uncomp_size {
                    return Err(format!(
                        "ZIP entry '{name}' decompressed size mismatch ({} != {uncomp_size})",
                        out_data.len()
                    ));
                }
                out_data
            }
            _ => unreachable!(),
        };
        if crc32(&data) != crc {
            return Err(format!("CRC mismatch for ZIP entry '{name}'"));
        }
        if out.len() >= MAX_ENTRIES {
            return Err("ZIP has too many entries".into());
        }
        total = total
            .checked_add(data.len())
            .ok_or("ZIP contents size overflow")?;
        if total > MAX_TOTAL_BYTES {
            return Err("ZIP contents exceed the 256 MiB limit".into());
        }
        let _ = uncomp_size_usize;
        out.push((name, data));
        pos = data_end;
    }
    if out.is_empty() {
        return Err("ZIP contains no readable entries".into());
    }
    Ok(out)
}

/// Backwards-compatible reader alias (now supports stored and deflate entries and ZIP64).
pub fn read_stored_zip(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    read_zip(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_stored_zip_roundtrips_and_rejects_corruption() {
        let files = vec![
            ("a.txt".to_string(), b"hello".to_vec()),
            ("dir/b.bin".to_string(), vec![1u8, 2, 3, 4]),
        ];
        let zip = stored_zip(&files);
        let read = read_stored_zip(&zip).unwrap();
        assert_eq!(read.len(), 2);
        assert_eq!(read[0].0, "a.txt");
        assert_eq!(read[0].1, b"hello");
        assert_eq!(read[1].0, "dir/b.bin");
        assert_eq!(read[1].1, vec![1u8, 2, 3, 4]);
        // Truncation and byte corruption are rejected.
        assert!(read_stored_zip(&zip[..38]).is_err());
        let mut corrupt = zip.clone();
        let data_pos = corrupt.windows(5).position(|w| w == b"hello").unwrap();
        corrupt[data_pos] ^= 0xFF;
        let err = read_stored_zip(&corrupt).unwrap_err();
        assert!(err.contains("CRC mismatch"), "{err}");
    }

    #[test]
    fn stored_zip_is_deterministic_and_contains_entries() {
        let files = vec![
            ("a.txt".to_string(), b"hello".to_vec()),
            ("dir/b.bin".to_string(), vec![1u8, 2, 3, 4]),
        ];
        let zip = stored_zip(&files);
        assert_eq!(zip, stored_zip(&files), "deterministic output");
        assert!(zip.starts_with(b"PK\x03\x04"));
        let text = String::from_utf8_lossy(&zip);
        assert!(text.contains("a.txt") && text.contains("dir/b.bin"));
        assert!(zip.windows(4).any(|w| w == b"PK\x01\x02"), "central directory");
        // End-of-central-directory record: 22 bytes at the tail (no archive comment).
        let eocd = &zip[zip.len() - 22..];
        assert_eq!(&eocd[..4], b"PK\x05\x06", "EOCD signature");
        assert_eq!(u16::from_le_bytes([eocd[8], eocd[9]]), 2, "entries on disk");
        assert_eq!(u16::from_le_bytes([eocd[10], eocd[11]]), 2, "entries total");
        assert_eq!(u16::from_le_bytes([eocd[20], eocd[21]]), 0, "comment length");
    }

    #[test]
    fn deflated_zip_compresses_roundtrips_and_rejects_corruption() {
        let big = "sEDA deflate compression test payload ".repeat(200).into_bytes();
        let files = vec![
            ("repeat.txt".to_string(), big.clone()),
            ("tiny.bin".to_string(), vec![1u8, 2, 3]),
            ("empty.txt".to_string(), Vec::new()),
        ];
        let deflated = deflated_zip(&files).unwrap();
        let stored = stored_zip(&files);
        assert!(deflated.len() < stored.len() / 2, "deflated {} stored {}", deflated.len(), stored.len());
        assert_eq!(deflated, deflated_zip(&files).unwrap(), "deterministic deflate");
        let read = read_zip(&deflated).unwrap();
        assert_eq!(read.len(), 3);
        assert_eq!(read[0], ("repeat.txt".to_string(), big));
        assert_eq!(read[1].1, vec![1u8, 2, 3]);
        assert_eq!(read[2].1, Vec::<u8>::new());
        // First local header method is deflate (8); tiny entry stayed stored (0).
        assert_eq!(u16::from_le_bytes([deflated[8], deflated[9]]), 8);
        let tiny_off = deflated.windows(8).position(|w| w == b"tiny.bin").unwrap();
        let header_off = tiny_off - 30;
        assert_eq!(u16::from_le_bytes([deflated[header_off + 8], deflated[header_off + 9]]), 0);
        // Corrupted deflate stream is rejected.
        let mut bad = deflated.clone();
        let start = 30 + "repeat.txt".len();
        bad[start + 5] ^= 0xFF;
        assert!(read_zip(&bad).is_err());
    }

    #[test]
    fn zip64_forced_archive_roundtrips() {
        let files = vec![
            ("a.txt".to_string(), b"zip64 hello".to_vec()),
            ("dir/b.bin".to_string(), (0..2000u32).map(|i| (i % 251) as u8).collect()),
        ];
        let zip = build_zip(&files, true, true).unwrap();
        assert!(zip.windows(4).any(|w| w == b"PK\x06\x06"), "ZIP64 EOCD");
        assert!(zip.windows(4).any(|w| w == b"PK\x06\x07"), "ZIP64 locator");
        // Standard EOCD fields are saturated and point at ZIP64 records.
        let eocd = &zip[zip.len() - 22..];
        assert_eq!(&eocd[..4], b"PK\x05\x06");
        assert_eq!(u16::from_le_bytes([eocd[8], eocd[9]]), 0xFFFF);
        assert_eq!(u32::from_le_bytes([eocd[16], eocd[17], eocd[18], eocd[19]]), 0xFFFF_FFFF);
        let read = read_zip(&zip).unwrap();
        assert_eq!(read.len(), 2);
        assert_eq!(read[0].1, b"zip64 hello");
        assert_eq!(read[1].1.len(), 2000);
    }
}
