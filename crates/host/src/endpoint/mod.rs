//! docs/spec/runtime/host.yaml, Station

#[cfg(any(target_vendor = "apple", target_os = "linux"))]
mod advertised;
#[cfg(target_vendor = "apple")]
mod discovery;
#[cfg(target_os = "linux")]
mod mdns;
mod net;
#[cfg(target_os = "linux")]
mod responder;
mod station;

pub use ::endpoint::*;
#[cfg(any(target_vendor = "apple", target_os = "linux"))]
pub use advertised::Seen;
#[cfg(target_vendor = "apple")]
pub use discovery::Discovery;
#[cfg(target_os = "linux")]
pub use mdns::Discovery;
pub use net::{Net, Resolve, Resolved};
#[cfg(target_os = "linux")]
pub use responder::Responder;
pub use station::{Heard, Station};
