//! docs/spec/sync/peers.yaml, Room, Scope

pub mod fingers;
mod inbound;
pub mod room;
pub mod senders;
pub mod wire;

pub(super) type Key = [u8; 32];

/// docs/spec/sync/peers.yaml, Bounded
pub const BOUND: usize = value::Limits::BYTES_WRITTEN + value::Limits::FUNCTION_ARGUMENT_BYTES;
