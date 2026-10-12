//! The sequenced protocol's engine (`arch/protocol.md` v27), apart from the store: Eg-walker's
//! partial replay with `FugueMax` placement and the log sequence as the tie-break, on a run rope;
//! model A's write law, compile and merge for every collaborative kind; canonical entries by
//! visible rank with container paths and expected ids; and the visible digest.
//! `packages/embedded/src/sequence` is the same engine in TypeScript, for the deployment;
//! `tool bench --race merge` holds the two together line for line.

pub mod apps;
mod branch;
mod diff;
mod error;
mod graph;
mod history;
mod id;
mod lanes;
mod log;
mod op;
mod pages;
mod schema;
mod siblings;
mod sim;
mod source;
mod state;
pub mod text;
mod tree;
mod value;
mod walker;

pub use branch::{Branch, Sequence};
pub use diff::Diff;
pub use error::Error;
pub use graph::{Entry as GraphEntry, Graph, Lv};
pub use history::{Entries, History, Ranges, Side};
pub use id::{Hash, Scalar, Writer, SCALAR, WRITER};
pub use lanes::{direct, Atom, Fix, Lanes, Own, Row};
pub use log::{Edit as Event, Log, Run};
pub use op::{path, path_bytes, Canon, Change, Edit, Entry, Id, Op, Path, Record, Step};
pub use pages::{Page, Pager};
pub use schema::Kind;
pub use sim::{short, Deployment, Device, Outcome, Tally, Work};
pub use source::Source;
pub use state::{
    child, kind_at, mark_runs, Atom as Placement, Char, Container, Seq, State, Tag, VIEW,
};
pub use tree::{Tree, NONE, PLACEHOLDER};
pub use value::{hex, unhex, Bytes, Value};
pub use walker::{Length, Out, Walker};
