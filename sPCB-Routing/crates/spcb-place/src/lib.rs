//! Connectivity-aware placement with fixed anchors and 3D body legality.

pub mod placer;

pub use placer::{place_board, PlaceError, PlaceOptions};
