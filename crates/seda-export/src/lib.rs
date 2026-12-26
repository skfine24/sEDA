//! Output generators that do not need KiCad or external tools:
//! A4 landscape PDF drawings (schematic, component placement), XLSX BOM,
//! and 2D/3D PCB PNG images. Pure Rust, deterministic, dependency-free at runtime.

pub mod image;
pub mod pdf;
pub mod xlsx;

pub use image::{board_png_2d, board_png_3d, board_png_3d_with_base};
pub use pdf::{placement_pdf, schematic_pdf};
pub use xlsx::bom_to_xlsx;
