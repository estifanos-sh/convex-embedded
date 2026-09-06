//! Convex-native CRDT primitives, fixed-width causal identities, and the merge engine.
//!
//! The engine is the same one the language-neutral conformance suite executes. It is exposed here
//! rather than compiled per test binary so the product has one merge implementation instead of a
//! production copy and a reviewed copy that could drift apart.

#![forbid(unsafe_code)]

mod identity;
pub mod protocol;
mod reference;

pub use identity::{ContainerId, ElementId, GroupId, NodeId, OperationId, PositionId, ScalarId};
pub use reference::evaluate;
