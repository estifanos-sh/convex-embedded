//! docs/engineering/shape.yaml, Engines

pub mod chunk;
pub mod codec;
#[cfg(feature = "component")]
pub mod component;
mod diff;
mod dir;
mod doc;
mod error;
mod fits;
pub mod flat;
mod fold;
mod id;
mod key;
pub mod room;
mod schema;
pub mod shared;
pub mod tree;
mod values;
pub mod windows;

pub use chunk::key::{Inc, Tie};
pub use chunk::op::{Addressed, Op, Row};
pub use chunk::rank::Rank;
pub use diff::Diff;
pub use doc::{Address, Doc, DocId, Docs, Found, Moved, Step};
pub use error::Error;
pub use fold::{
    Applied, Bound, Counter, Edited, Field, Finish, Finished, Fold, Housed, Judged, Loaded, Part,
    Ran, Refused, Settled, Stop,
};
pub use id::{SAFE, WRITER, Writer};
pub use key::Key;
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
