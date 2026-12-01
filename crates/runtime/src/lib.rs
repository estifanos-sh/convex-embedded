//! The runtime: QuickJS-ng, the one engine that runs an application's handlers, and its pack
//! compiler (the `pack` binary, behind `compile`).
//!
//! QuickJS-ng (fetched and patched by `tools/sources.ts`) runs them inside the core on every
//! host: an application's modules as the [`APP`] section of a pack and the shim's as its [`SHIM`]
//! section, bytecode loaded once into a warm [`Engine`], and the engine half of the two-phase
//! handler port ([`Port`]).
//!
//! Architecture: `docs/content/architecture/crates/runtime.md`.

mod budget;
#[cfg(feature = "compile")]
mod compile;
mod contract;
mod engine;
mod error;
#[cfg(feature = "heap")]
mod heap;
mod modules;
mod native;
mod port;
mod sys;
mod walk;

#[cfg(feature = "compile")]
pub use compile::Compiler;
pub use contract::CURRENT_RUNTIME_CONTRACT_ID;
pub use engine::Engine;
pub use error::ScriptError;
pub use icu::DATA as ICU;
pub use modules::{APP, ENGINE, SHIM, functions, validator};
pub use port::{Answer, Answered, Effect, Kind, Now, Outcome, Port, Rejected, Run, RunId, Thrown};
#[cfg(feature = "counters")]
pub use sys::Memory;
