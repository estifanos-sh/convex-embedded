//! Convex-native CRDT primitives and fixed-width causal identities.
//!
//! The production merge engine is intentionally absent while the language-neutral semantic suite
//! is under review. The crate exposes only its reviewed opaque identity newtypes; the conformance
//! model is compiled by tests directly and authoring and merge handles remain gated.

#![forbid(unsafe_code)]

mod identity;

pub use identity::{ContainerId, ElementId, GroupId, NodeId, OperationId, PositionId, ScalarId};
