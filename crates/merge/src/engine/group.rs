//! One applied group, addressed by its wire identity.

use super::{Engine, GroupRecord, Operation};
use crate::GroupId;

/// `engine.group(&id).visibility()`: what the applied history says of one ordinary group.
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

    /// Whether the group is applied and carries no visibility control.
    #[must_use]
    pub fn ordinary(&self) -> bool {
        self.record().is_some_and(ordinary)
    }

    /// Whether the winning visibility control shows this ordinary group; `None` when the group
    /// is not an applied ordinary group.
    #[must_use]
    pub fn visibility(&self) -> Option<bool> {
        let actor = crate::bytes::hex(self.id.actor().as_bytes());
        let counter = self.id.counter();
        self.ordinary().then(|| {
            self.engine
                .controls
                .get(&format!("{actor}:{counter}"))
                .is_none_or(|(_, shown)| *shown)
        })
    }

    /// Every applied ordinary group whose author had merged this one, this one included.
    #[must_use]
    pub fn descendants(&self) -> Vec<GroupId> {
        let Some(target) = self.record() else {
            return Vec::new();
        };
        self.engine
            .reachable
            .values()
            .filter(|group| ordinary(group) && (group.id == target.id || group.knows(target)))
            .filter_map(|group| group.operation_id(0).map(|operation| operation.group()))
            .collect()
    }
}

fn ordinary(group: &GroupRecord) -> bool {
    group
        .operations
        .iter()
        .all(|operation| !matches!(operation, Operation::GroupVisibilityAssign { .. }))
}
