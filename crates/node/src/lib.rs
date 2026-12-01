//! The core as the Node and Bun addon and the browser module.
//!
//! The addon is one N-API class over the core (`crates/kernel`) and the module exports the same
//! calls directly. Both answer the storage port's call table (`crates/binding`), one encoded call in
//! and one encoded reply out, and one exchange a turn carries the core's inputs and effects.
//!
//! Architecture: `docs/content/architecture/crates/node.md`.

// A failure crosses the binding as the crate's typed error; a panic crosses as nothing.
#![deny(clippy::unwrap_used, clippy::expect_used)]

#[cfg(not(target_arch = "wasm32"))]
pub mod addon;
#[cfg(all(feature = "heap", not(target_arch = "wasm32")))]
pub mod counted;
#[cfg(not(target_arch = "wasm32"))]
pub mod endpoint;
#[cfg(target_arch = "wasm32")]
pub mod web;

#[cfg(not(feature = "heap"))]
#[global_allocator]
static REGIONS: value::region::Regions = value::region::Regions::new();
