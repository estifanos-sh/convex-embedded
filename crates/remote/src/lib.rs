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
/// `pull` and `push` stay private implementation modules.
mod pull;
mod push;
mod store;
mod tick;
pub mod transport;
pub mod upload;

use std::collections::BTreeMap;

#[cfg(not(target_arch = "wasm32"))]
pub use client::RemoteClient;
pub use config::{ConvexClientHeader, DeploymentUrl, RemoteAuth, RemoteConfig, RemoteTiming};
pub use driver::{
    remote_command_channel, RemoteCommands, RemoteCursor, RemoteDriver, RemoteHandle, RemoteScope,
    RemoteSubscription,
};
pub use error::RemoteError;
/// The clock the public [`RemoteDriver`] defaults its `C` parameter to, so it has to be nameable
/// at the same visibility as the driver itself.
#[cfg(not(target_arch = "wasm32"))]
pub use store::SystemRemoteClock;
#[cfg(target_arch = "wasm32")]
pub use store::UnavailableRemoteClock;
pub use store::{RemoteClock, RemoteStore, RemoteStoreFuture};
pub use tick::{
    RemoteMutationCause, RemoteMutationOutcome, RemoteMutationSettlement, RemotePending, RemoteTick,
};
pub use transport::{
    host_ingress, ConnectRequest, HostIngress, HostIngressReceiver, RemoteTransport, TransportEvent,
};

pub type ConvexArgs = BTreeMap<String, convex::Value>;
pub type RemoteResult<T> = Result<T, RemoteError>;
