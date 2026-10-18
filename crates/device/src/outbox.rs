//! The one queue of what the core hands its host, in the order the core released it: the answers
//! to the host's calls and the effects for its performers. It alone builds a `settle`
//! (`.ast-grep/rules/outbox-only.yml`), so no answer can overtake what was released before it.

use binding::{CoreAnswer, CoreEffect, Writer};

#[derive(Default)]
pub(crate) struct Outbox {
    released: Writer,
}

impl Outbox {
    /// Answers the host's call `call`.
    pub(crate) fn settle(&mut self, call: u32, answer: CoreAnswer) {
        CoreEffect::Settle { call, answer }.encode(&mut self.released);
    }

    pub(crate) fn effect(&mut self, effect: &CoreEffect) {
        effect.encode(&mut self.released);
    }

    /// Everything released since the last exchange, encoded in order.
    pub(crate) fn release(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.released).finish()
    }
}
