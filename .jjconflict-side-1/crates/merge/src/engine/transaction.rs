use super::{Engine, EngineError};
use crate::protocol::Group;

pub struct EngineTxn<'a> {
    base: &'a Engine,
    overlay: Engine,
}

impl<'a> EngineTxn<'a> {
    pub(super) fn new(base: &'a Engine) -> Self {
        Self {
            base,
            overlay: base.clone(),
        }
    }

    pub fn deliver(&mut self, group: &Group) -> Result<(), EngineError> {
        self.overlay.deliver(group)
    }

    pub fn deliver_trusted(&mut self, group: &Group) -> Result<(), EngineError> {
        self.overlay.deliver_trusted(group)
    }

    #[must_use]
    pub const fn engine(&self) -> &Engine {
        &self.overlay
    }

    #[must_use]
    pub fn commit(self) -> Engine {
        self.overlay
    }

    #[must_use]
    pub fn rollback(self) -> &'a Engine {
        self.base
    }
}
