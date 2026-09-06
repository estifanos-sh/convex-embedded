//! The canonical protocol model: groups, operations, containers, and values.
//!
//! Promoted out of the test-support tree because the merge engine is production now. The model was
//! always the same shape the fixtures fix; what changes is that the library compiles it rather than
//! each integration binary pulling in the slice it happens to need.
#[allow(dead_code, unreachable_pub)]
#[path = "protocol_model.rs"]
mod model;

pub use model::*;
