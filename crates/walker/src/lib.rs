//! The sequenced protocol's merge (`arch/protocol.md` §4.3), apart from the product: Eg-walker's
//! partial replay over a field's log, with `FugueMax` placement and the log sequence as the
//! tie-break, on the W8 run rope. `packages/embedded/src/sequence` is the same walker in
//! TypeScript, for the deployment; `examples/parity.rs` and `tool bench --race merge` hold the two
//! together on Eg-walker's concurrent traces and on generated histories.

mod branch;
mod graph;
mod log;
mod tree;
mod walker;

pub use branch::{Branch, Sequence};
pub use graph::{Graph, Lv, Ranges, Side};
pub use log::{Edit, Log};
pub use tree::{Tree, NONE, PLACEHOLDER};
pub use walker::{Length, Out, Walker};
