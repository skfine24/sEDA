//! Built-in 3D STEP model store embedded into the binary at build time.
//!
//! Source assets live in `library/builtin/3dmodels/` (manifest + gzip STEP blobs);
//! the same files are kept in the repository so users can inspect or copy them.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde_json::Value;

pub const MODEL_MANIFEST: &str = include_str!("../../../library/builtin/3dmodels/manifest.json");

/// `(blob_id, gzip bytes, uncompressed STEP bytes)` for every embedded unique model.
pub const MODEL_BLOBS: &[(&str, &[u8], usize)] = &[
    ("05b22e1e8ef0", include_bytes!("../../../library/builtin/3dmodels/blobs/05b22e1e8ef0.step.gz"), 1607202),
    ("0ca13e031cb1", include_bytes!("../../../library/builtin/3dmodels/blobs/0ca13e031cb1.step.gz"), 1481973),
    ("134d58dd6889", include_bytes!("../../../library/builtin/3dmodels/blobs/134d58dd6889.step.gz"), 1068243),
    ("168670971889", include_bytes!("../../../library/builtin/3dmodels/blobs/168670971889.step.gz"), 2133266),
    ("1bf02e00d03f", include_bytes!("../../../library/builtin/3dmodels/blobs/1bf02e00d03f.step.gz"), 1640149),
    ("1fb73ce82b7f", include_bytes!("../../../library/builtin/3dmodels/blobs/1fb73ce82b7f.step.gz"), 1067558),
    ("251ae329853b", include_bytes!("../../../library/builtin/3dmodels/blobs/251ae329853b.step.gz"), 1244267),
    ("2ceb8db3deae", include_bytes!("../../../library/builtin/3dmodels/blobs/2ceb8db3deae.step.gz"), 1332589),
    ("31c4be186c5c", include_bytes!("../../../library/builtin/3dmodels/blobs/31c4be186c5c.step.gz"), 1346599),
    ("37217a45ff91", include_bytes!("../../../library/builtin/3dmodels/blobs/37217a45ff91.step.gz"), 1387465),
    ("406f074b8ab6", include_bytes!("../../../library/builtin/3dmodels/blobs/406f074b8ab6.step.gz"), 1485257),
    ("46e80157d859", include_bytes!("../../../library/builtin/3dmodels/blobs/46e80157d859.step.gz"), 1285348),
    ("4d7cbeb05d24", include_bytes!("../../../library/builtin/3dmodels/blobs/4d7cbeb05d24.step.gz"), 193043),
    ("4f48489e9608", include_bytes!("../../../library/builtin/3dmodels/blobs/4f48489e9608.step.gz"), 135750),
    ("57127af6050b", include_bytes!("../../../library/builtin/3dmodels/blobs/57127af6050b.step.gz"), 1204915),
    ("59c06db9455b", include_bytes!("../../../library/builtin/3dmodels/blobs/59c06db9455b.step.gz"), 1424634),
    ("5dcb6e5e088c", include_bytes!("../../../library/builtin/3dmodels/blobs/5dcb6e5e088c.step.gz"), 1214930),
    ("6eebf0479b19", include_bytes!("../../../library/builtin/3dmodels/blobs/6eebf0479b19.step.gz"), 2160711),
    ("77ba908a8221", include_bytes!("../../../library/builtin/3dmodels/blobs/77ba908a8221.step.gz"), 2773949),
    ("8a9bdc514543", include_bytes!("../../../library/builtin/3dmodels/blobs/8a9bdc514543.step.gz"), 1136736),
    ("99acc6b12df8", include_bytes!("../../../library/builtin/3dmodels/blobs/99acc6b12df8.step.gz"), 1480675),
    ("9e304c2455ca", include_bytes!("../../../library/builtin/3dmodels/blobs/9e304c2455ca.step.gz"), 223868),
    ("b083e67ce4d0", include_bytes!("../../../library/builtin/3dmodels/blobs/b083e67ce4d0.step.gz"), 3046649),
    ("b56f7b460048", include_bytes!("../../../library/builtin/3dmodels/blobs/b56f7b460048.step.gz"), 1881141),
    ("b7c261c8ab96", include_bytes!("../../../library/builtin/3dmodels/blobs/b7c261c8ab96.step.gz"), 425674),
    ("bc85a29d8208", include_bytes!("../../../library/builtin/3dmodels/blobs/bc85a29d8208.step.gz"), 1760634),
    ("c4731387ea33", include_bytes!("../../../library/builtin/3dmodels/blobs/c4731387ea33.step.gz"), 2123906),
    ("c65151fdd76c", include_bytes!("../../../library/builtin/3dmodels/blobs/c65151fdd76c.step.gz"), 1634478),
    ("d2cb71bd5e59", include_bytes!("../../../library/builtin/3dmodels/blobs/d2cb71bd5e59.step.gz"), 1330994),
    ("d3fe1fdbb489", include_bytes!("../../../library/builtin/3dmodels/blobs/d3fe1fdbb489.step.gz"), 1500115),
    ("d93cff6143cf", include_bytes!("../../../library/builtin/3dmodels/blobs/d93cff6143cf.step.gz"), 1389863),
    ("df3edd8cc3d0", include_bytes!("../../../library/builtin/3dmodels/blobs/df3edd8cc3d0.step.gz"), 1399324),
    ("e0421ebf0ee3", include_bytes!("../../../library/builtin/3dmodels/blobs/e0421ebf0ee3.step.gz"), 1007365),
    ("eef1050232ea", include_bytes!("../../../library/builtin/3dmodels/blobs/eef1050232ea.step.gz"), 2266859),
    ("f24d05dd87ac", include_bytes!("../../../library/builtin/3dmodels/blobs/f24d05dd87ac.step.gz"), 3277159),
    ("f3d04990f56f", include_bytes!("../../../library/builtin/3dmodels/blobs/f3d04990f56f.step.gz"), 134677),
    ("f9918dd3888f", include_bytes!("../../../library/builtin/3dmodels/blobs/f9918dd3888f.step.gz"), 1468144),
    ("fa4df0a3440d", include_bytes!("../../../library/builtin/3dmodels/blobs/fa4df0a3440d.step.gz"), 1279396),
];

#[derive(Debug, Clone, Copy)]
pub struct BuiltinModel {
    /// Model file name (basename, e.g. `lcsc_c165948.step`).
    pub file: &'static str,
    /// Blob identifier inside [`MODEL_BLOBS`].
    pub blob_id: &'static str,
    /// Gzip-compressed STEP bytes.
    pub gzip: &'static [u8],
    /// Uncompressed STEP size in bytes.
    pub raw_bytes: usize,
}

fn manifest_files() -> &'static BTreeMap<String, String> {
    static FILES: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    FILES.get_or_init(|| {
        let mut out = BTreeMap::new();
        if let Ok(root) = serde_json::from_str::<Value>(MODEL_MANIFEST) {
            if let Some(files) = root.get("files").and_then(Value::as_object) {
                for (name, id) in files {
                    if let Some(id) = id.as_str() {
                        out.insert(name.clone(), id.to_string());
                    }
                }
            }
        }
        out
    })
}

fn blob_entry(blob_id: &str) -> Option<(&'static [u8], usize)> {
    MODEL_BLOBS
        .iter()
        .find(|(id, _, _)| *id == blob_id)
        .map(|(_, gz, raw)| (*gz, *raw))
}

/// Normalize a model path or file name to its basename.
fn basename(model: &str) -> Option<&'static str> {
    let trimmed = model.trim();
    let name = trimmed.rsplit(|c| c == '/' || c == '\\').next()?;
    // Return a &'static str only for names present in the manifest.
    manifest_files().get_key_value(name).map(|(k, _)| k.as_str())
}

/// Look up an embedded model by file name or model path basename.
pub fn find(model: &str) -> Option<BuiltinModel> {
    let file = basename(model)?;
    let files = manifest_files();
    let blob_id = files.get(file)?;
    let (gzip, raw_bytes) = blob_entry(blob_id)?;
    Some(BuiltinModel { file, blob_id: blob_id.as_str(), gzip, raw_bytes })
}

/// True when `model` (path or basename) is available as an embedded model.
pub fn contains(model: &str) -> bool {
    find(model).is_some()
}

/// Number of embedded model file aliases and unique content blobs.
pub fn stats() -> (usize, usize) {
    (manifest_files().len(), MODEL_BLOBS.len())
}
