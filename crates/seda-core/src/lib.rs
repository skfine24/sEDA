//! Core data model, geometry and deterministic identifiers for sEDA.
//!
//! Everything here is platform-independent and independent of KiCad I/O.
//! The native project schema is `seda/1`.

pub mod geom;
pub mod model;
pub mod util;

pub use geom::*;
pub use model::*;
pub use util::*;

/// Native sEDA project schema identifier.
pub const SCHEMA_VERSION: &str = "seda/1";
/// Component library part schema.
pub const PART_SCHEMA: &str = "seda-part/1";
/// Design skill pack schema.
pub const SKILL_SCHEMA: &str = "seda-skill/1";
/// Project settings schema (`.seda/project.json`).
pub const PROJECT_SCHEMA: &str = "seda-project/1";
/// Global skill index schema (`.seda/skills/index.json`).
pub const SKILL_INDEX_SCHEMA: &str = "seda-skill-index/1";
