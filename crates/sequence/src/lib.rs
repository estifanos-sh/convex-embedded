//! The collaborative fields' engine, apart from the store: the chunk core every plain kind runs
//! on (`chunk`: a container's router of chunks, each an incarnation's live chars in key order
//! with their marks, and the fold that applies records' ops in commit order), the order-free fold
//! rich texts and lists or trees of objects run on (`fold`), model A's write law for every
//! collaborative kind over Convex values (`diff`), ids and keys, and the
//! codec the fold's rows spell their ids in (`codec`).
//! `packages/embedded/src/sequence` is the same engine in TypeScript, for the deployment;
//! `packages/embedded/bench/run.ts --race merge` holds the two together line for line.
//!
//! Architecture: `docs/content/architecture/crates/sequence.md`.

pub mod chunk;
pub mod codec;
mod diff;
mod dir;
mod error;
mod fits;
pub mod flat;
pub mod fold;
mod id;
mod key;
pub mod leaf;
pub mod marks;
pub mod mint;
mod op;
mod schema;
pub mod shared;
pub mod tree;
mod values;

pub use diff::{Base, Diff, Prose};
pub use error::Error;
pub use fits::Fits;
pub use id::{ID, Id, SAFE, WRITER, Writer};
pub use key::Key;
pub use op::{Change, Edit, Path, Step};
pub use schema::Kind;
pub use tree::Tree;
pub use values::Values;
