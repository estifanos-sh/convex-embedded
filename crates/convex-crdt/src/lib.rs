//! Convex-native CRDT primitives, fixed-width causal identities, and the merge engine.
//!
//! The engine is the same one the language-neutral conformance suite executes. It is exposed here
//! rather than compiled per test binary so the product has one merge implementation instead of a
//! production copy and a reviewed copy that could drift apart.

#![forbid(unsafe_code)]

pub mod checkpoint;
mod encode;
pub mod engine;
mod identity;
pub mod protocol;
mod reference;
mod wire;

pub use identity::{ContainerId, ElementId, GroupId, NodeId, OperationId, PositionId, ScalarId};

/// Deliberately broken text-mark evaluations, exported because they are what proves the engine.
///
/// A mutant that no test kills is a rule nothing checks, so the conformance suite runs the engine
/// against each of these and requires it to disagree. They belong beside the engine rather than in
/// one test binary: a second copy of the engine compiled only for mutation would be mutating
/// something the product does not ship.
pub use encode::{encode_group, AuthoredOperation, EncodeError, GroupHeader};
pub use engine::{Engine, EngineError};
pub use reference::{evaluate, evaluate_with_text_mark_mutant, TextMarkMutant};
pub use wire::{decode_group, WireError};
