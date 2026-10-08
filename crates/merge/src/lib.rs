//! Convex-native CRDT primitives, fixed-width causal identities, and the merge engine.
//!
//! The engine is the same one the language-neutral conformance suite executes. It is exposed here
//! rather than compiled per test binary so the product has one merge implementation instead of a
//! production copy and a reviewed copy that could drift apart.

#![forbid(unsafe_code)]
mod author;
mod author_history;
mod author_order;
mod author_sequence;
mod author_text;
mod author_tree;
pub mod bytes;
pub mod checkpoint;
mod encode;
pub mod engine;
pub mod hash;
pub mod hashing;
mod identity;
pub mod image;
pub mod protocol;
#[cfg(feature = "testkit")]
mod regions;
#[cfg(feature = "testkit")]
pub mod testkit;
pub mod token;
mod update;
mod wire;
pub mod witness;

pub use author::{
    item_id, raw_position, raw_scalar, raw_scalar_at, scalar_text, Author, AuthorSource,
    AuthoredGroup, GroupPosition, RawPosition, RawScalar, TextInsertion,
};
pub use author_history::AuthorHistory;
pub use author_sequence::AuthorSequence;
pub use author_text::AuthorText;
pub use author_tree::AuthorTree;
pub use identity::{
    ContainerId, ElementId, GroupId, NodeId, OperationId, PositionId, ScalarId, OPERATION_BYTES,
    SCALAR_BYTES,
};

pub use encode::{encode_group, AuthoredOperation, EncodeError, GroupHeader, Prelude};
pub use engine::{Engine, EngineError, Refusal};
pub use update::Update;
pub use wire::{canonical_bytes, decode_group, WireError};

/// The group a frame names, read off its prelude: the frame was decoded whole when it was held.
pub fn decode_group_id(bytes: &[u8]) -> Result<GroupId, String> {
    if bytes.len() < wire::PRELUDE_BYTES {
        return Err("a group frame is shorter than its prelude".to_owned());
    }
    GroupId::decode(&bytes[4..28]).map_err(|error| error.to_string())
}
