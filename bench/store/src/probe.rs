//! The store's probes: white-box checks over the outbox and the driver, reached through the hooks
//! `storage` opens with its `counters` feature.

mod cuts;
mod driver;
mod outbox;

pub use cuts::{Cuts, cuts};
pub use driver::*;
pub use outbox::*;
