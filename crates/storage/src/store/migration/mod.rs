//! The migration engine: the phase machine that carries an active store's originated ledger into a
//! fresh generation, and the bounded, resumable steps each phase advances.
//!
//! Every step is crash-safe by design — durable cursors,
//! bounded pages, and a restart-detecting sentinel for payload collection — and the whole engine is
//! driven from TypeScript through the bindings.

mod copy;
mod materialize;
mod payload_gc;
mod phases;
mod policy;
