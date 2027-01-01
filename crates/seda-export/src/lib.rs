//! Output generators that do not need KiCad or external tools:
//! A4 landscape PDF drawings (schematic, component placement), XLSX BOM,
//! and 2D/3D PCB PNG images. Pure Rust, deterministic, dependency-free at runtime.

mod csg;
pub mod image;
pub mod font;
pub mod pdf;
pub mod pos;
pub mod step;
pub mod xlsx;
pub mod zip;

pub use image::{
    board_mesh3d_binary, board_png_2d, board_png_3d, board_png_3d_with_base,
    board_png_3d_with_base_view, load_footprint_model_triangles, model_inventory,
};
pub use pdf::{placement_pdf, schematic_pdf};
pub use pos::pos_to_csv;
pub use step::{
    board_step, board_step_with_options, load_step_mesh, mesh_to_ascii_stl, mesh_to_obj,
    parse_step_mesh, StepExport, StepMesh, StepOptions,
};
pub use xlsx::bom_to_xlsx;
pub use zip::{deflated_zip, read_stored_zip, read_zip, stored_zip};
