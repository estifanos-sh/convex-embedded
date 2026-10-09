//! Native Convex remote protocol driver for the local-first storage engine.
//!
//! This crate owns networking and Convex protocol progress for native runtimes. The durable
//! local engine remains [`storage`]; this crate depends on it, and storage stays network-free.

/// An item whose visibility, and a struct's fields', widen to `pub` under the testkit feature so
/// `tests/` can drive the actor's lanes; without it the item keeps the visibility it declares.
/// A module's `pub` declaration under the testkit feature is written out beside the macro, which
/// emits only the other: cargo-mutants finds a module's file only from a `mod` item it can parse,
/// so a module the macro alone declared would never be scored, and one declared twice where it
/// can see both would be scored twice.
macro_rules! seam {
    (
        $(#[$meta:meta])*
        $vis:vis struct $name:ident {
            $($(#[$field_meta:meta])* $field_vis:vis $field:ident: $ty:ty),* $(,)?
        }
    ) => {
        #[cfg(feature = "testkit")]
        $(#[$meta])*
        pub struct $name { $($(#[$field_meta])* pub $field: $ty),* }
        #[cfg(not(feature = "testkit"))]
        $(#[$meta])*
        $vis struct $name { $($(#[$field_meta])* $field_vis $field: $ty),* }
    };
    ($($(#[$meta:meta])* $vis:vis mod $name:ident;)+) => {
        $(
            #[cfg(not(feature = "testkit"))]
            #[expect(unreachable_pub, reason = "public to tests/ through the testkit feature")]
            $(#[$meta])*
            $vis mod $name;
        )+
    };
    ($(#[$meta:meta])* $vis:vis enum $($rest:tt)*) => {
        #[cfg(feature = "testkit")]
        $(#[$meta])*
        pub enum $($rest)*
        #[cfg(not(feature = "testkit"))]
        $(#[$meta])*
        $vis enum $($rest)*
    };
}

pub mod channel;
mod chunk;
#[cfg(feature = "testkit")]
pub mod codec;
#[cfg(feature = "testkit")]
pub mod config;
seam! {
mod codec;
mod config;
}
pub mod download;
pub mod driver;
mod error;
pub mod executor;
mod fields;
#[cfg(feature = "testkit")]
pub mod protocol;
seam! {
mod protocol;
}
pub mod page;
pub mod pull;
pub mod push;
mod store;
pub mod sync;
#[cfg(feature = "testkit")]
pub mod testkit;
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
#[cfg(all(feature = "testkit", not(target_arch = "wasm32")))]
pub use store::NativeStore;
pub use store::{RemoteClock, RemoteStore, RemoteStoreFuture, StoreJob, StoreJobs, SystemClock};
pub use sync::AuthenticationToken;
pub use tick::{
    ChangedRow, QueryRefusal, RemoteMutationCause, RemoteMutationOutcome, RemoteMutationSettlement,
    RemotePending, RemoteTick,
};
pub use transport::{
    ConnectRequest, HostIngress, HostIngressReceiver, RemoteTransport, TransportEvent,
};

pub(crate) type ConvexArgs = BTreeMap<String, sync::Value>;
pub type RemoteResult<T> = Result<T, RemoteError>;
