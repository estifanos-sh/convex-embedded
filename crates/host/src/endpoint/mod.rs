//! The iroh-compatible endpoint on the native loop (`crates/endpoint`, with its byte-stream relay
//! carrier): the loop's UDP and relay sockets ([`Net`]) and the local network's DNS-SD, each an
//! IO primitive the poll reads on its readiness, around the one sans-IO endpoint the browser
//! module also runs.

#[cfg(any(target_vendor = "apple", target_os = "linux", feature = "bench"))]
mod advertised;
#[cfg(target_vendor = "apple")]
mod discovery;
#[cfg(target_os = "linux")]
mod mdns;
mod net;
#[cfg(any(target_os = "linux", feature = "bench"))]
mod responder;
mod station;

pub use ::endpoint::*;
#[cfg(any(target_vendor = "apple", target_os = "linux", feature = "bench"))]
pub use advertised::Seen;
#[cfg(target_vendor = "apple")]
pub use discovery::Discovery;
#[cfg(target_os = "linux")]
pub use mdns::Discovery;
pub use net::{Net, Resolve};
#[cfg(any(target_os = "linux", feature = "bench"))]
pub use responder::Responder;
pub use station::{Heard, Station};
