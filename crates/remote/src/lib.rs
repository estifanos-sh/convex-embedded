//! The replication driver: Convex's sync protocol over the local store.
//!
//! The driver is a state machine its host advances with inputs (frames, completions, the clocks'
//! events, the host's calls) and that answers with effects for the host to perform: it never touches
//! a socket, never waits on anything but the store, and keeps no timer (`Input`, `Effect`). The
//! durable local engine remains [`storage`]; this crate depends on it, and storage stays
//! network-free.
//!
//! Architecture: `docs/content/architecture/crates/remote.md`.

mod chunk;
mod claims;
mod codec;
mod config;
pub mod driver;
mod error;
mod fields;
pub mod held;
mod json;
pub mod link;
pub mod page;
mod protocol;
pub mod pull;
pub mod push;
pub mod stack;
mod store;
pub mod sync;
mod tick;
pub mod upload;

pub use claims::Claims;
pub use config::{ConvexClientHeader, DeploymentUrl, RemoteConfig};
pub use driver::clock::{Cause, Wake};
pub use driver::{
    AcceptedIdentity, ActionEnd, Answered, Card, CarriedAnswer, Carry, Command, Effect, Home,
    Input, KeyringAnswer, KeyringAppend, KeyringRead, KeyringRefusal, Lent, Operations,
    RemoteCursor, RemoteDriver, RemoteScope, RemoteSubscription, Route,
};
pub use error::{Halt, RemoteError, RemoteExit};
pub use push::{Hosted, RuntimeWireIdentity};
pub use sync::AuthenticationToken;
pub use tick::{
    ChangedRow, Paused, QueryRefusal, RemoteMutationCause, RemoteMutationOutcome,
    RemoteMutationSettlement, RemoteTick, RemoteWork, TickEvent, Wedged,
};

/// For the bench alone: the next answer of a call carrying held records ends the driver once its
/// records settled, before the call's own end, as a process killed there ends
/// (docs/spec/storage/durability.md, Atomicity): what that turn committed is all a reopen finds.
#[cfg(feature = "counters")]
pub static CUT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// For the bench alone: the room records the held state visited as their rooms' decisions let
/// them go (docs/spec/sync/peers.yaml, Ranked).
#[cfg(feature = "counters")]
pub static ROOMED_VISITED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// For the bench alone: the inserts a queued push's revision checkpoints were looked up among as
/// it was bound (docs/spec/storage/ids.md, Behind).
#[cfg(feature = "counters")]
pub static PLACES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub(crate) type ConvexArgs = ::value::Object;
pub type RemoteResult<T> = Result<T, RemoteError>;
