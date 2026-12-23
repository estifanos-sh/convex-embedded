//! The store's probes: white-box checks over the outbox and the driver, reached through the hooks
//! `storage` opens with its `counters` feature.

mod cuts;
mod driver;
mod outbox;

pub use cuts::{Cuts, cuts};
pub use driver::*;
pub use outbox::*;

/// The claim a probe's call is laid under (docs/spec/storage/outbox.md, Claim).
pub(crate) const CLAIM: storage::Claim = storage::Claim {
    root: [1; 16],
    writer: [1; 16],
    key: None,
    counter: 0,
    clock: 1,
    minted: 0,
    time: 0,
};
