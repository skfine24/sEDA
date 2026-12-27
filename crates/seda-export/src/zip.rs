//! Minimal stored-entry ZIP writer (no compression, deterministic timestamp).
//!
//! Used for XLSX workbooks and manufacturing archives (`gerbers.zip`, `package.zip`).
//! Supports standard 32-bit ZIP entries with UTF-8 names; no ZIP64.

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

struct ZipFile {
    name: String,
    data: Vec<u8>,
    crc: u32,
    offset: u32,
}

/// Build a stored-entry ZIP archive from `(name, bytes)` entries. Entries keep the given
/// order; a fixed DOS timestamp (2026-01-01 00:00:00) keeps archives byte-deterministic.
pub fn stored_zip(files: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    let mut entries: Vec<ZipFile> = Vec::new();
    // Fixed DOS timestamp 2026-01-01 00:00:00 for deterministic archives.
    let dos_time: u16 = 0;
    let dos_date: u16 = ((2026u16 - 1980) << 9) | (1 << 5) | 1;
    for (name, data) in files {
        let offset = out.len() as u32;
        let crc = crc32(data);
        let name_bytes = name.as_bytes();
        let size = data.len() as u32;
        out.extend_from_slice(&0x0403_4B50u32.to_le_bytes()); // local header signature
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 flag
        out.extend_from_slice(&0u16.to_le_bytes()); // stored
        out.extend_from_slice(&dos_time.to_le_bytes());
        out.extend_from_slice(&dos_date.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);
        entries.push(ZipFile {
            name: name.clone(),
            data: data.clone(),
            crc,
            offset,
        });
    }
    let cd_start = out.len() as u32;
    for e in &entries {
        let name_bytes = e.name.as_bytes();
        out.extend_from_slice(&0x0201_4B50u32.to_le_bytes()); // central directory signature
        out.extend_from_slice(&20u16.to_le_bytes()); // version made by
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0x0800u16.to_le_bytes()); // flags
        out.extend_from_slice(&0u16.to_le_bytes()); // stored
        out.extend_from_slice(&dos_time.to_le_bytes());
        out.extend_from_slice(&dos_date.to_le_bytes());
        out.extend_from_slice(&e.crc.to_le_bytes());
        out.extend_from_slice(&(e.data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(e.data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra
        out.extend_from_slice(&0u16.to_le_bytes()); // comment
        out.extend_from_slice(&0u16.to_le_bytes()); // disk start
        out.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
        out.extend_from_slice(&0u32.to_le_bytes()); // external attrs
        out.extend_from_slice(&e.offset.to_le_bytes());
        out.extend_from_slice(name_bytes);
    }
    let cd_size = out.len() as u32 - cd_start;
    out.extend_from_slice(&0x0605_4B50u32.to_le_bytes()); // EOCD
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_start.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // comment len
    out
}

/// Read a ZIP archive consisting of stored (uncompressed, method 0) entries. Supports the
/// files written by `stored_zip` (and other stored ZIPs without data descriptors). Returns
/// `(name, bytes)` pairs in archive order. Central directory metadata is not required.
pub fn read_stored_zip(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    const MAX_ENTRIES: usize = 1000;
    const MAX_TOTAL_BYTES: usize = 256 * 1024 * 1024;
    let mut out: Vec<(String, Vec<u8>)> = Vec::new();
    let mut pos = 0usize;
    let mut total = 0usize;
    while pos + 4 <= bytes.len() {
        let sig = u32::from_le_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]]);
        if sig == 0x0201_4B50 || sig == 0x0605_4B50 {
            break; // central directory / end-of-central-directory
        }
        if sig != 0x0403_4B50 {
            return Err(format!(
                "unsupported ZIP signature 0x{sig:08x} at offset {pos}"
            ));
        }
        if pos + 30 > bytes.len() {
            return Err("truncated ZIP local header".into());
        }
        let flags = u16::from_le_bytes([bytes[pos + 6], bytes[pos + 7]]);
        let method = u16::from_le_bytes([bytes[pos + 8], bytes[pos + 9]]);
        let crc = u32::from_le_bytes([
            bytes[pos + 14],
            bytes[pos + 15],
            bytes[pos + 16],
            bytes[pos + 17],
        ]);
        let comp_size = u32::from_le_bytes([
            bytes[pos + 18],
            bytes[pos + 19],
            bytes[pos + 20],
            bytes[pos + 21],
        ]) as usize;
        let name_len =
            u16::from_le_bytes([bytes[pos + 26], bytes[pos + 27]]) as usize;
        let extra_len =
            u16::from_le_bytes([bytes[pos + 28], bytes[pos + 29]]) as usize;
        if flags & 0x0008 != 0 {
            return Err("ZIP data-descriptor entries are not supported".into());
        }
        if method != 0 {
            return Err(format!(
                "unsupported ZIP compression method {method} (only stored entries are supported)"
            ));
        }
        let name_start = pos + 30;
        let data_start = name_start + name_len + extra_len;
        let data_end = data_start
            .checked_add(comp_size)
            .ok_or("ZIP entry size overflow")?;
        if data_end > bytes.len() {
            return Err("truncated ZIP entry data".into());
        }
        let name = String::from_utf8_lossy(&bytes[name_start..name_start + name_len]).to_string();
        let data = bytes[data_start..data_end].to_vec();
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
        out.push((name, data));
        pos = data_end;
    }
    if out.is_empty() {
        return Err("ZIP contains no readable stored entries".into());
    }
    Ok(out)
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
        assert_eq!(read[1].1, vec![1, 2, 3, 4]);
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
}
