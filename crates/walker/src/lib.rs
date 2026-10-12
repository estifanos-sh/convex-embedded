//! The sequenced protocol's merge (`arch/protocol.md` §4.3), apart from the product: Eg-walker's
//! partial replay over a field's log, with `FugueMax` placement and the log sequence as the
//! tie-break, on the W8 run rope. `packages/embedded/src/sequence` is the same walker in
//! TypeScript, for the deployment; `examples/parity.rs` and `tool bench --race merge` hold the two
//! together on Eg-walker's concurrent traces and on generated histories.

mod branch;
mod graph;
mod history;
mod log;
mod siblings;
mod source;
mod tree;
mod walker;

pub use branch::{Branch, Sequence};
pub use graph::{Entry, Graph, Lv};
pub use history::{Entries, History, Ranges, Side};
pub use log::{Edit, Log, Run};
pub use source::Source;
pub use tree::{Tree, NONE, PLACEHOLDER};
pub use walker::{Length, Out, Walker};
