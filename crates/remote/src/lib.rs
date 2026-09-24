//! Native Convex remote protocol driver for the local-first storage engine.
//!
//! This crate owns networking and Convex protocol progress for native runtimes. The durable
//! local engine remains [`storage`]; this crate depends on it, and storage stays network-free.

mod chunk;
#[cfg(not(target_arch = "wasm32"))]
mod client;
mod codec;
mod config;
pub mod driver;
mod error;
#[cfg(test)]
mod parity;
mod protocol;
pub mod pull;
pub mod push;
mod store;
#[cfg(feature = "testkit")]
pub mod testkit;
mod tick;
pub mod transport;
pub mod upload;

use std::collections::BTreeMap;

#[cfg(not(target_arch = "wasm32"))]
pub use client::RemoteClient;
pub use codec::Number;
pub use config::{ConvexClientHeader, DeploymentUrl, RemoteAuth, RemoteConfig, RemoteTiming};
pub use driver::{
    RemoteCursor, RemoteDriver, RemoteEnd, RemoteExit, RemoteHandle, RemoteScope,
    RemoteSubscription,
};
pub use error::RemoteError;
pub use push::RuntimeWireIdentity;
#[cfg(not(target_arch = "wasm32"))]
pub use store::NativeStore;
pub use store::{RemoteClock, RemoteStore, RemoteStoreFuture, StoreJob, StoreJobs, SystemClock};
pub use tick::{
    RemoteMutationCause, RemoteMutationOutcome, RemoteMutationSettlement, RemotePending, RemoteTick,
};
pub use transport::{
    ConnectRequest, HostIngress, HostIngressReceiver, RemoteTransport, TransportEvent,
};

pub(crate) type ConvexArgs = BTreeMap<String, convex::Value>;
pub type RemoteResult<T> = Result<T, RemoteError>;
