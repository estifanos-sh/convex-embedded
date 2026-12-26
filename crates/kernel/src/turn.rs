//! docs/spec/runtime/kernel.yaml, Turn

#![allow(dead_code, reason = "docs/spec/runtime/kernel.yaml, Turn")]

use storage::EmbeddedStore;
use value::Time;

use crate::outbox::Outbox;
use crate::step::Budgets;

/// docs/spec/runtime/kernel.yaml, Turn
pub(crate) struct Turn<'t> {
    pub(crate) now: Time,
    pub(crate) store: &'t EmbeddedStore,
    pub(crate) out: &'t mut Outbox,
    pub(crate) budget: &'t mut Budgets,
}

impl crate::Core {
    /// docs/spec/runtime/kernel.yaml, Turn
    pub(crate) fn turn(&mut self, now: Time) -> Turn<'_> {
        Turn {
            now,
            store: &self.store,
            out: &mut self.outbox,
            budget: &mut self.budgets,
        }
    }
}
