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

pub(crate) type ConvexArgs = ::value::Object;
pub type RemoteResult<T> = Result<T, RemoteError>;
