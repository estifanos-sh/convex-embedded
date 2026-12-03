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
    AcceptedIdentity, ActionEnd, Answered, CarriedAnswer, Carry, CarryCounts, Command, Effect,
    Input, KeyringAnswer, KeyringAppend, KeyringRead, Lent, Listing, Operations, RemoteCursor,
    RemoteDriver, RemoteScope, RemoteSubscription, Route,
};
pub use error::{Ending, RemoteError, RemoteExit};
pub use push::RuntimeWireIdentity;
pub use sync::AuthenticationToken;
pub use tick::{
    ChangedRow, QueryRefusal, RemoteMutationCause, RemoteMutationOutcome, RemoteMutationSettlement,
    RemotePending, RemoteTick, TickEvent, Wedged,
};

/// For the bench alone: the next answer of a call carrying held records ends the driver once its
/// records settled, before the call's own end, as a process killed there ends
/// (docs/spec/storage/durability.md, Atomicity): what that turn committed is all a reopen finds.
#[cfg(feature = "counters")]
pub static CUT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// For the bench alone: the next commit settling a push and its held records' verdicts fails as a
/// transient store failure does once the verdicts ran over the store's held fields, rolling the
/// commit back; the answer is settled again on the driver's next turn.
#[cfg(feature = "counters")]
pub static FAIL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// For the bench alone: the store read that tells the gate which chunk reads the query set
/// answered fails as a transient store failure does, once, after the next transition that took
/// something up and answered anything committed (docs/spec/storage/durability.md, Cached).
#[cfg(feature = "counters")]
pub static TOLD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// For the bench alone: the records committed transitions settled, the commits that showed the
/// views they moved and the `rejected` revisions they kept, and of those the ones a tick answered,
/// which are to be equal (docs/spec/storage/durability.md, Cached).
#[cfg(feature = "counters")]
pub static TAKEN: [std::sync::atomic::AtomicU64; 2] = [
    std::sync::atomic::AtomicU64::new(0),
    std::sync::atomic::AtomicU64::new(0),
];

/// For the bench alone: the next transition that leaves a held field unnamed carries that field
/// besides, its chunk read refused and its page answer naming another value, and fails its commit
/// once those moved the held state, rolling it back; the transition then lands as it came.
#[cfg(feature = "counters")]
pub static REFUSE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// What such a failed commit left moved of its unnamed field's holding, which its rollback was to
/// take back: the refusal flag, and the value its page answer named; and how many of the read
/// answers and page pairs the failed transition took up the next transition did not take up again.
#[cfg(feature = "counters")]
pub static STUCK: [std::sync::atomic::AtomicU64; 3] = [
    std::sync::atomic::AtomicU64::new(0),
    std::sync::atomic::AtomicU64::new(0),
    std::sync::atomic::AtomicU64::new(0),
];

/// The store passes the held state began, the entries they copied to take themselves back should
/// their commit fail (each holding a pass first changed and its pending records, and the call, its
/// parts or the records answered retracted once a pass takes them up), and the bytes of the chunk
/// answers and row values those holdings held, which the bench reads.
#[cfg(feature = "counters")]
pub static SNAPSHOT: [std::sync::atomic::AtomicU64; 3] = [
    std::sync::atomic::AtomicU64::new(0),
    std::sync::atomic::AtomicU64::new(0),
    std::sync::atomic::AtomicU64::new(0),
];

pub(crate) type ConvexArgs = ::value::Object;
pub type RemoteResult<T> = Result<T, RemoteError>;
