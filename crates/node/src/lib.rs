//! docs/spec/runtime/addon.yaml, Native, Module

// docs/engineering/shape.yaml, Types
#![deny(clippy::unwrap_used, clippy::expect_used)]

#[cfg(not(target_arch = "wasm32"))]
pub mod addon;
#[cfg(all(feature = "heap", not(target_arch = "wasm32")))]
pub mod counted;
#[cfg(not(target_arch = "wasm32"))]
pub mod endpoint;
#[cfg(not(target_arch = "wasm32"))]
pub mod hosted;
#[cfg(target_arch = "wasm32")]
pub mod web;

#[cfg(not(feature = "heap"))]
#[global_allocator]
static REGIONS: value::region::Regions = value::region::Regions::new();
