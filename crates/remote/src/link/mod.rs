//! The peer engine's transport (docs/spec/sync/peers.yaml, Room, Scope): every scope a stream of
//! its own on the endpoint's one link between two keys, its frames, marks and facts in the store.

pub mod fingers;
mod inbound;
pub mod room;
pub mod senders;
mod tree;
pub mod wire;

/// A message bound: a frame or a carried record writes and takes no more than a Convex mutation
/// may (docs/spec/runtime/limits/), so a longer one is refused `limit`
/// (docs/spec/sync/peers.yaml, Bounded).
pub const BOUND: usize = value::Limits::BYTES_WRITTEN + value::Limits::FUNCTION_ARGUMENT_BYTES;
