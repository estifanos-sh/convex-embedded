//! The sequenced protocol's engine, apart from the store: the v2 engine
//! (`v2`: one persistent state per collaborative field, placement from the left origin with
//! the log sequence ordering one gap); model A's write law for every collaborative kind over Convex values
//! (`diff`); the digest grammar; the wire messages in the one strict codec; and a record's claim.
//! Pages are read and written through a port (`v2::Nodes`), which the device's store and the
//! deployment's component adapt.
//! `packages/embedded/src/sequence` is the same engine in TypeScript, for the deployment;
//! `packages/embedded/bench/run.ts --race merge` holds the two together line for line.
//!
//! Architecture: `docs/content/architecture/crates/sequence.md`.

mod claim;
mod diff;
mod digest;
mod dir;
mod error;
mod fits;
pub mod fold;
mod id;
mod key;
mod logged;
mod op;
mod schema;
pub mod shared;
mod tree;
pub mod v2;
mod values;

pub use claim::Claim;
pub use diff::{Base, Diff, Prose};
pub use digest::{Digest, Grammar};
pub use error::{Error, Miss};
pub use fits::Fits;
pub use id::{Id, Writer, ID, WRITER};
pub use key::Key;
pub use logged::Logged;
pub use op::{
    Answer, Capability, Change, Edit, Edits, Entry, Failure, Fix, Own, Path, Record, Step, Write,
};
pub use schema::Kind;
pub use tree::Tree;
pub use values::Values;
