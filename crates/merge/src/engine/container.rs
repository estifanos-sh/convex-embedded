//! One container of the field, addressed by its name.

use super::{ContainerActivity, ContainerKind, Engine};
use crate::ContainerId;

/// `engine.container(id).activity()`: a root or created container's kind, activity, and identity.
#[derive(Clone, Copy)]
pub struct Container<'a> {
    pub(super) engine: &'a Engine,
    pub(super) id: &'a str,
}

impl Container<'_> {
    #[must_use]
    pub fn kind(&self) -> Option<ContainerKind> {
        self.engine
            .root_kinds
            .get(self.id)
            .copied()
            .or_else(|| self.engine.creates.get(self.id).map(|record| record.kind))
    }

    #[must_use]
    pub fn activity(&self) -> Option<ContainerActivity> {
        if self.engine.active.contains(self.id) {
            return Some(ContainerActivity::Active);
        }
        self.kind().map(|_| ContainerActivity::Dormant)
    }

    /// The wire identity of a created container.
    #[must_use]
    pub fn identity(&self) -> Option<ContainerId> {
        self.engine
            .creates
            .get(self.id)
            .map(|record| record.identity)
    }
}
