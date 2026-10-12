//! Protocol v19's device for text fields, prototyped: one store, one writer, the canonical branch
//! as the visible tree's pages, and a walker-rebased overlay (`arch/protocol.md` §4.1), over the
//! store's LSM engine and the sequenced protocol's engine (`crates/sequence`).

mod copy;
mod device;

pub use device::{Device, Error, State};
