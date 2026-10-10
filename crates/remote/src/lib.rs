//! Native Convex remote protocol driver for the local-first storage engine.
//!
//! This crate owns networking and Convex protocol progress for native runtimes. The durable
//! local engine remains [`storage`]; this crate depends on it, and storage stays network-free.

pub mod channel;
mod chunk;
mod codec;
mod config;
pub mod download;
pub mod driver;
mod error;
pub mod executor;
mod fields;
pub mod page;
mod protocol;
pub mod pull;
pub mod push;
mod store;
pub mod sync;
mod tick;
pub mod transport;
pub mod upload;

use std::collections::BTreeMap;

pub use codec::Number;
pub use config::{
    AuthTokenFetcher, ConvexClientHeader, DeploymentUrl, RemoteAuth, RemoteConfig, RemoteTiming,
};
pub use driver::{
    AcceptedIdentity, RemoteCursor, RemoteDriver, RemoteEnd, RemoteExit, RemoteHandle, RemoteScope,
    RemoteSubscription,
};
pub use error::RemoteError;
pub use push::RuntimeWireIdentity;
pub use store::{RemoteClock, RemoteStore, RemoteStoreFuture, StoreJob, StoreJobs, SystemClock};
pub use sync::AuthenticationToken;
pub use tick::{
    ChangedResults, ChangedRow, QueryRefusal, RemoteMutationCause, RemoteMutationOutcome,
    RemoteMutationSettlement, RemotePending, RemoteTick,
};
pub use transport::{
    ConnectRequest, HostIngress, HostIngressReceiver, RemoteTransport, TransportEvent,
};

pub(crate) type ConvexArgs = BTreeMap<String, sync::Value>;
pub type RemoteResult<T> = Result<T, RemoteError>;
