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
pub mod change;
pub mod checkpoint;
mod encode;
pub mod engine;
pub mod hashing;
mod identity;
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
    raw_position, raw_scalar, raw_scalar_at, scalar_text, Author, AuthorSource, AuthoredGroup,
    GroupPosition, RawPosition, RawScalar, TextInsertion,
};
pub use author_history::AuthorHistory;
pub use author_sequence::AuthorSequence;
pub use author_text::AuthorText;
pub use author_tree::AuthorTree;
pub use identity::{ContainerId, ElementId, GroupId, NodeId, OperationId, PositionId, ScalarId};

pub use encode::{
    encode_group, AuthoredOperation, Boundary, EncodeError, GroupHeader, Holds, Prelude, Selector,
    MAX_RANGE_MEMBERS,
};
pub use engine::{Engine, EngineError, Refusal};
pub use update::Update;
pub use wire::{canonical_bytes, decode_group, decode_requirements, Requirement, Slot, WireError};

pub fn decode_group_id(bytes: &[u8]) -> Result<GroupId, String> {
    let group = decode_group(bytes).map_err(|error| format!("{error:?}"))?;
    let actor: [u8; 16] = bytes::decode_hex(&group.actor_id)
        .map_err(|error| error.to_string())?
        .try_into()
        .map_err(|_| "group actor must be exactly 16 bytes".to_owned())?;
    let actor = identity::ActorId::decode(&actor).map_err(|error| error.to_string())?;
    let counter = group
        .counter
        .parse::<u64>()
        .map_err(|_| "group counter must be an exact unsigned integer".to_owned())?;
    Ok(GroupId::from_parts(actor, counter))
}
