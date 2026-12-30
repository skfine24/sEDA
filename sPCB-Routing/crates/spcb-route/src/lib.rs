//! 3D multi-layer grid router.
//!
//! The routing space is `(x, y, layer)` for every signal layer of the stack
//! (2/4/6/8 or any generic count). Through vias connect all copper layers.
//! Paths are octilinear; nets use negotiated congestion with soft obstructions
//! and targeted rip-up/reroute across passes.

pub mod router;

pub use router::{route_board, RouteOptions, RouterError};
