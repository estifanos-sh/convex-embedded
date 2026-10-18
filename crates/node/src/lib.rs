//! The store artifacts over the device's core (`crates/device`): the Node and Bun addon over
//! N-API, and the browser module, which exports its calls directly. Convex function execution
//! stays in JavaScript; both answer the storage port's call table (`crates/binding`), one encoded
//! call in and one encoded reply out, and one exchange a turn carries the core's inputs and
//! effects.

// A failure crosses the binding as the crate's typed error; a panic crosses as nothing.
#![deny(clippy::unwrap_used, clippy::expect_used)]

#[cfg(not(target_arch = "wasm32"))]
pub mod addon;
#[cfg(all(feature = "heap", not(target_arch = "wasm32")))]
pub mod counted;
#[cfg(target_arch = "wasm32")]
pub mod web;
