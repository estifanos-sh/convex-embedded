use std::ops::{Deref, DerefMut};

use merge::Engine;

/// A field's materialized engine, held behind a trait object.
///
/// Proving `Engine: Send` descends through its nested persistent maps some 120 levels, and a
/// crate proving `EmbeddedStore: Send` stacks its own path on top, past the recursion limit
/// (rust-lang/rust#159228). The object ends that proof here: `Engine: Send` is proven once, where
/// `Engine` implements `Hold`.
pub(crate) struct Materialized(Box<dyn Hold>);

trait Hold: Send {
    fn engine(&self) -> &Engine;
    fn engine_mut(&mut self) -> &mut Engine;
}

impl Hold for Engine {
    fn engine(&self) -> &Engine {
        self
    }

    fn engine_mut(&mut self) -> &mut Engine {
        self
    }
}

impl Materialized {
    pub(crate) fn new(engine: Engine) -> Self {
        Self(Box::new(engine))
    }
}

impl Clone for Materialized {
    fn clone(&self) -> Self {
        Self::new(self.0.engine().clone())
    }
}

impl Deref for Materialized {
    type Target = Engine;

    fn deref(&self) -> &Engine {
        self.0.engine()
    }
}

impl DerefMut for Materialized {
    fn deref_mut(&mut self) -> &mut Engine {
        self.0.engine_mut()
    }
}
