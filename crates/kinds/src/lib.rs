//! Protocol v22's model A (`arch/protocol.md` §2.2) for every collaborative kind, spiked apart
//! from the product: a record's edits by the write law, the deployment's compile and merge (Merge
//! when it reproduces the record byte for byte, Head otherwise), canonical ops by visible rank with
//! container paths and expected ids, and the visible digest. `packages/embedded/src/sequence/kinds`
//! is the same in TypeScript; `examples/kinds.rs` and `tool bench --race merge` hold the two to one
//! trace over concurrent histories.

pub mod apps;
mod diff;
mod lanes;
mod op;
mod pages;
mod schema;
mod sim;
mod state;
mod value;

pub use diff::Diff;
pub use lanes::{direct, Atom, Fix, Lanes, Own, Row};
pub use op::{path, path_bytes, Canon, Change, Edit, Entry, Id, Op, Path, Record, Step};
pub use pages::{Page, Pager};
pub use schema::Kind;
pub use sim::{short, Deployment, Device, Outcome, Tally, Work};
pub use state::{
    child, kind_at, mark_runs, Atom as Placement, Char, Container, Seq, State, Tag, VIEW,
};
pub use value::{hex, unhex, Bytes, Value};
