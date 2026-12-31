//! Core data model and geometry for sEDA-Routing.
//!
//! Everything here is independent of KiCad I/O. The board is modelled as a
//! true 3D volume: X/Y in millimetres plus a Z axis built from the copper
//! layer stack (2/4/6/8 or any generic layer count) and component bodies.

pub mod geometry;
pub mod glob;
pub mod model;
pub mod rules;

pub use geometry::*;
pub use glob::*;
pub use model::*;
pub use rules::*;

/// Schema identifier written to every JSON artifact so consumers can reject
/// incompatible files early.
pub const SCHEMA_VERSION: &str = "seda-routing/1";
