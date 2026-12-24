//! docs/engineering/shape.yaml, Engines

pub mod chunk;
pub mod codec;
#[cfg(feature = "component")]
pub mod component;
mod diff;
mod dir;
mod error;
mod fits;
pub mod flat;
pub mod fold;
mod id;
mod key;
pub mod leaf;
pub mod marks;
pub mod mint;
mod op;
pub mod room;
mod schema;
pub mod shared;
pub mod tree;
mod values;
pub mod windows;

pub use diff::{Base, Diff, Prose};
pub use error::Error;
pub use fits::Fits;
pub use id::{ID, Id, SAFE, WRITER, Writer};
pub use key::Key;
pub use op::{Change, Edit, Path, Step};
pub use schema::Kind;
pub use tree::Tree;
pub use values::Values;

#[cfg(feature = "counters")]
pub static PHASES: std::sync::OnceLock<Hooks> = std::sync::OnceLock::new();

#[cfg(feature = "counters")]
pub type Hooks = (fn(&'static str), fn());

#[cfg(feature = "counters")]
#[must_use]
pub struct Phase;

#[cfg(feature = "counters")]
impl Phase {
    pub fn enter(label: &'static str) -> Self {
        if let Some((enter, _)) = PHASES.get() {
            enter(label);
        }
        Self
    }
}

#[cfg(feature = "counters")]
impl Drop for Phase {
    fn drop(&mut self) {
        if let Some((_, leave)) = PHASES.get() {
            leave();
        }
    }
}
