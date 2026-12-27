//! docs/spec/runtime/host.yaml, Station

#[cfg(target_vendor = "apple")]
mod advertised;
#[cfg(target_vendor = "apple")]
mod discovery;
mod net;
mod station;

pub use ::endpoint::*;
#[cfg(target_vendor = "apple")]
pub use advertised::Seen;
#[cfg(target_vendor = "apple")]
pub use discovery::Discovery;
pub use net::{Net, Resolve, Resolved};
pub use station::{Heard, Station};
