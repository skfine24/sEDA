//! KiCad file readers and CLI integration for sPCB-Routing.
//!
//! Tolerant of KiCad 9/10/11 file dialects: both `(net N "name")` and
//! `(net "name")` nets, `property` and `fp_text` fields, and unknown future
//! tokens are ignored rather than rejected.

pub mod board;
pub mod config;
pub mod dru;
pub mod kicad_cli;
pub mod netlist;
pub mod project;
pub mod sexpr;
pub mod step;

pub use board::{parse_board_file, parse_board_text};
pub use kicad_cli::{discover_kicad_cli, KicadCli};
pub use netlist::{export_and_compare_netlist, parse_netlist_text};

#[derive(Debug, thiserror::Error)]
pub enum KicadError {
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("s-expression parse error at byte {offset}: {message}")]
    SExpr { offset: usize, message: String },
    #[error("not a KiCad board: {0}")]
    NotBoard(String),
}

impl From<sexpr::SExprError> for KicadError {
    fn from(value: sexpr::SExprError) -> Self {
        KicadError::SExpr {
            offset: value.offset,
            message: value.message,
        }
    }
}
