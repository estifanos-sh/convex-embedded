//! The store artifacts over the Rust `EmbeddedStore`: the Node and Bun addon over N-API, and the
//! browser module, which exports its calls directly. Convex function execution stays in
//! JavaScript; both answer the storage port's call table (`crates/binding`), one encoded call in
//! and one encoded reply out, and call their host back through the table's host operations.

// A failure crosses the binding as the crate's typed error; a panic crosses as nothing.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

#[cfg(not(target_arch = "wasm32"))]
pub mod addon;
pub(crate) mod jobs;
#[cfg(not(target_arch = "wasm32"))]
pub mod lane;
#[cfg(not(target_arch = "wasm32"))]
pub mod remote;
#[cfg(feature = "testkit")]
pub mod testkit;
#[cfg(target_arch = "wasm32")]
pub mod web;
