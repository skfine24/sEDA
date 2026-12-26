//! Hashing, deterministic IDs and small platform helpers.

use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}

pub fn sha256_hex_str(text: &str) -> String {
    sha256_hex(text.as_bytes())
}

/// Deterministic UUID-shaped identifier derived from a seed string.
/// The same seed always yields the same identifier on every platform.
pub fn stable_id(seed: &str) -> String {
    let hex = sha256_hex(seed.as_bytes());
    let mut chars: Vec<char> = hex.chars().take(32).collect();
    // Set UUID version nibble (4) and variant bits for readability only.
    chars[12] = '4';
    chars[16] = match chars[16] {
        '0' | '1' | '2' | '3' => '8',
        '4' | '5' | '6' | '7' => '9',
        '8' | '9' | 'a' | 'b' => 'a',
        _ => 'b',
    };
    let s: String = chars.into_iter().collect();
    format!("{}-{}-{}-{}-{}", &s[0..8], &s[8..12], &s[12..16], &s[16..20], &s[20..32])
}

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Read a UTF-8 file, tolerating a leading BOM.
pub fn read_text_bom(path: &std::path::Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let text = String::from_utf8_lossy(&bytes);
    Ok(text.trim_start_matches('\u{feff}').to_string())
}

/// Write text atomically: write a sibling temp file then rename over the target.
pub fn write_text_atomic(path: &std::path::Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    let parent = path.parent().unwrap_or_else(|| std::path::Path::new("."));
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let tmp = parent.join(format!(".{name}.tmp-{}", std::process::id()));
    std::fs::write(&tmp, text).map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
    match std::fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(_) => {
            // Windows can refuse replacing an existing file while another process holds it;
            // try a copy fallback and remove the temp file.
            let res = std::fs::copy(&tmp, path)
                .map(|_| ())
                .map_err(|e| format!("cannot replace {}: {e}", path.display()));
            let _ = std::fs::remove_file(&tmp);
            res
        }
    }
}

pub fn write_json_atomic<T: serde::Serialize>(path: &std::path::Path, value: &T) -> Result<(), String> {
    let mut text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    text.push('\n');
    write_text_atomic(path, &text)
}
