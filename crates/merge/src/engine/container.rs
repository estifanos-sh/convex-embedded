//! One container of the field: the root or one a group created.

use super::{ContainerActivity, ContainerKind, Engine};
use crate::protocol::Address;

/// `engine.container(id).activity()`: a root or created container's kind and activity.
#[derive(Clone, Copy)]
pub struct Container<'a> {
    pub(super) engine: &'a Engine,
    pub(super) id: Address,
}

impl Container<'_> {
    #[must_use]
    pub fn kind(&self) -> Option<ContainerKind> {
        match self.id {
            Address::Root => Some(self.engine.root_kind),
            Address::Created(id) => self.engine.creates.get(&id).map(|record| record.kind),
        }
    }

    #[must_use]
    pub fn activity(&self) -> Option<ContainerActivity> {
        if self.engine.active.contains(&self.id) {
            return Some(ContainerActivity::Active);
        }
        self.kind().map(|_| ContainerActivity::Dormant)
    }
}
