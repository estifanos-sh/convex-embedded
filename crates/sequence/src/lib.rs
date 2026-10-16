//! The sequenced protocol's engine (`arch/protocol.md` v27), apart from the store: Eg-walker's
//! partial replay with `FugueMax` placement and the log sequence as the tie-break, on a run rope;
//! model A's write law, compile and merge for every collaborative kind over Convex values;
//! canonical entries by visible rank with container paths and expected ids; the visible digest;
//! the wire messages in the one strict codec; and a record's claim. Pages are read and written
//! through a port (`Pages`), which the device's store and the deployment's component adapt.
//! `packages/embedded/src/sequence` is the same engine in TypeScript, for the deployment;
//! `tool bench --race merge` holds the two together line for line.

mod branch;
mod claim;
mod diff;
mod digest;
mod error;
mod fits;
mod graph;
mod history;
mod id;
mod key;
mod lanes;
mod log;
mod op;
mod schema;
pub mod shared;
mod siblings;
mod source;
mod state;
mod store;
pub mod text;
mod tree;
pub mod v2;
mod values;
mod walker;

pub use branch::{Branch, Sequence};
pub use claim::Claim;
pub use diff::{Base, Diff};
pub use digest::{Digest, Grammar, Pager};
pub use error::Error;
pub use fits::Fits;
pub use graph::{Entry as GraphEntry, Graph, Lv};
pub use history::{Entries, History, Ranges, Side};
pub use id::{Id, Writer, ID, WRITER};
pub use key::Key;
pub use lanes::{direct, Atom, Fix, Lanes, Own, Row};
pub use log::{Edit as Event, Log, Run};
pub use op::{Answer, Canon, Change, Edit, Edits, Entry, Op, Path, Record, Step, Write};
pub use schema::Kind;
pub use source::Source;
pub use state::{mark_runs, Atom as Placement, Char, Container, Seq, State, Tag, VIEW};
pub use store::{Memory, Pages, Scope, StoreKey};
pub use tree::{Tree, NONE, PLACEHOLDER};
pub use values::Values;
pub use walker::{Length, Out, Walker};
