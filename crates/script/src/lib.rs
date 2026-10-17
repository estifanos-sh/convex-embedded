//! QuickJS-ng (vendored, `quickjs/`), the one engine that runs an application's handlers inside
//! the core on every host: an application's modules as a [`Pack`] of bytecode, loaded once into a
//! warm [`Engine`], and the engine half of the two-phase handler port ([`Port`]).

#[cfg(feature = "compile")]
mod compile;
mod contract;
mod engine;
mod error;
#[cfg(feature = "heap")]
mod heap;
mod pack;
mod port;
mod sys;
mod walk;

#[cfg(feature = "compile")]
pub use compile::Compiler;
pub use contract::CURRENT_SCRIPT_CONTRACT_ID;
pub use engine::{Engine, Memory};
pub use error::ScriptError;
pub use pack::Pack;
pub use port::{Answer, Effect, Now, Outcome, Port, Run, RunId, Thrown};
