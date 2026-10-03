//! One applied group, addressed by its wire identity.

use super::{Engine, GroupRecord};
use crate::GroupId;

/// `engine.group(&id)`: what the applied history says of one group.
#[derive(Clone, Copy)]
pub struct Group<'a> {
    pub(super) engine: &'a Engine,
    pub(super) id: &'a GroupId,
}

impl Group<'_> {
    fn record(&self) -> Option<&GroupRecord> {
        self.engine
            .reachable
            .values()
            .find(|group| {
                group
                    .operation_id(0)
                    .is_some_and(|operation| operation.group() == *self.id)
            })
            .map(AsRef::as_ref)
    }

    /// Every applied group whose author had merged this one, this one included.
    #[must_use]
    pub fn descendants(&self) -> Vec<GroupId> {
        let Some(target) = self.record() else {
            return Vec::new();
        };
        self.engine
            .reachable
            .values()
            .filter(|group| group.id == target.id || group.knows(target))
            .filter_map(|group| group.operation_id(0).map(|operation| operation.group()))
            .collect()
    }
}
