//! Native Convex remote protocol driver for the local-first storage engine.
//!
//! The driver is a state machine its host advances with inputs (frames, completions, the clocks'
//! events, the host's calls) and that answers with effects for the host to perform: it never
//! touches a socket, never waits on anything but the store, and keeps no timer (`Input`,
//! `Effect`). The durable local engine remains [`storage`]; this crate depends on it, and storage
//! stays network-free.

mod chunk;
mod codec;
mod config;
pub mod driver;
mod error;
mod feed;
mod fields;
mod json;
pub mod page;
mod protocol;
pub mod pull;
pub mod push;
mod snapshot;
pub mod stack;
mod store;
pub mod sync;
mod tick;
pub mod upload;

pub use codec::Number;
pub use config::{ConvexClientHeader, DeploymentUrl, RemoteConfig};
pub use driver::clock::{Cause, Wake};
pub use driver::{
    AcceptedIdentity, Answered, Command, Effect, Input, Lent, Operations, RemoteCursor,
    RemoteDriver, RemoteScope, RemoteSubscription,
};
pub use error::{RemoteError, RemoteExit};
pub use push::RuntimeWireIdentity;
pub use store::{Erased, RemoteStore, StoreJob, StoreJobs, StoreRun};
pub use sync::AuthenticationToken;
pub use tick::{
    ChangedRow, QueryRefusal, RemoteMutationCause, RemoteMutationOutcome, RemoteMutationSettlement,
    RemotePending, RemoteTick, TickEvent,
};

pub(crate) type ConvexArgs = ::value::Object;
pub type RemoteResult<T> = Result<T, RemoteError>;
