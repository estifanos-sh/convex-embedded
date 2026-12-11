//! docs/spec/sync/peers.yaml, Room, Scope

pub mod fingers;
mod inbound;
pub mod room;
pub mod senders;
mod tree;
pub mod wire;

/// docs/spec/sync/peers.yaml, Bounded
pub const BOUND: usize = value::Limits::BYTES_WRITTEN + value::Limits::FUNCTION_ARGUMENT_BYTES;
