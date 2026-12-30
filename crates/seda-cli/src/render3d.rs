//! 3D PCB preview rendering engines for `seda board image --view 3d` and the Web API.
//!
//! - `native`: pure-Rust software renderer in `seda-export` (now resolves KiCad model
//!   variables and tessellates STEP/STL/OBJ component models).
//! - `kicad`: render through KiCad's `kicad-cli pcb render` (photorealistic STEP models,
//!   solder mask, silkscreen and shadows) using a temporary `.kicad_pcb` mirror.
//! - `auto`: use KiCad when installed and working, otherwise fall back to native.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use seda_core::Project;
use seda_export::{board_png_3d_with_base, board_png_3d_with_base_view};
use seda_kicad::{write_kicad_pcb, write_kicad_pro};
use seda_library::Library;

fn render_native(
    project: &Project,
    library: &Library,
    base_dir: &Path,
    width: u32,
    height: u32,
    view: Option<(f32, f32)>,
) -> Result<Vec<u8>, String> {
    match view {
        Some((yaw, pitch)) => {
            board_png_3d_with_base_view(project, library, Some(base_dir), width, height, yaw, pitch)
        }
        None => board_png_3d_with_base(project, library, Some(base_dir), width, height),
    }
}

fn render_kicad(
    project: &Project,
    library: &Library,
    width: u32,
    height: u32,
) -> Result<Vec<u8>, String> {
    let cli = crate::find_kicad_cli()
        .ok_or_else(|| "kicad-cli not found (install KiCad or use --engine native)".to_string())?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("seda-render3d-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("cannot create render temp dir {}: {e}", dir.display()))?;
    let result = (|| -> Result<Vec<u8>, String> {
        let pcb = dir.join("board.kicad_pcb");
        let pro = dir.join("board.kicad_pro");
        write_kicad_pcb(project, library, &pcb, true)?;
        write_kicad_pro(project, &pro, "board")?;
        // Refill copper zones so pours appear in the render; DRC findings are irrelevant here.
        let drc_json = dir.join("drc.json");
        let _ = Command::new(&cli)
            .args(["pcb", "drc", "--refill-zones", "--save-board", "--format", "json", "--output"])
            .arg(&drc_json)
            .arg(&pcb)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let png = dir.join("board_3d.png");
        let width_s = width.to_string();
        let height_s = height.to_string();
        let out = Command::new(&cli)
            .args([
                "pcb",
                "render",
                "--output",
            ])
            .arg(&png)
            .args([
                "--width",
                &width_s,
                "--height",
                &height_s,
                "--quality",
                "high",
                "--floor",
                "--perspective",
                "--zoom",
                "0.65",
                "--rotate",
                "-45,0,45",
            ])
            .arg(&pcb)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .map_err(|e| format!("failed to run kicad-cli pcb render: {e}"))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(format!(
                "kicad-cli pcb render failed ({}): {}",
                out.status.code().unwrap_or(-1),
                err.trim().chars().take(400).collect::<String>()
            ));
        }
        let bytes = std::fs::read(&png)
            .map_err(|e| format!("kicad-cli render wrote no image ({}): {e}", png.display()))?;
        if bytes.is_empty() {
            return Err("kicad-cli pcb render produced an empty image".into());
        }
        Ok(bytes)
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result
}

/// Render a 3D PCB preview PNG. Returns `(png_bytes, engine_used)` where engine_used is
/// `"native"` or `"kicad"`. `engine` accepts `auto`, `native` or `kicad`.
/// Render a 3D PCB preview PNG with optional native camera angles `(yaw, pitch)`
/// in radians. `auto` uses the native engine when angles are supplied.
pub(crate) fn render_board_image_view(
    project: &Project,
    library: &Library,
    base_dir: &Path,
    width: u32,
    height: u32,
    engine: &str,
    view: Option<(f32, f32)>,
) -> Result<(Vec<u8>, &'static str), String> {
    let width = width.clamp(64, 2048);
    let height = height.clamp(64, 2048);
    let engine = engine.trim().to_ascii_lowercase();
    match engine.as_str() {
        "auto" | "" => {
            if view.is_none() && crate::find_kicad_cli().is_some() {
                if let Ok(bytes) = render_kicad(project, library, width, height) {
                    return Ok((bytes, "kicad"));
                }
            }
            Ok((render_native(project, library, base_dir, width, height, view)?, "native"))
        }
        "kicad" => Ok((render_kicad(project, library, width, height)?, "kicad")),
        "native" => Ok((render_native(project, library, base_dir, width, height, view)?, "native")),
        other => Err(format!("unknown image engine '{other}' (auto, native, kicad)")),
    }
}
