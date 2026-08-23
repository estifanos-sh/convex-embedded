//! This file contains the methods to maintain the parent-child relationship in Loro.
//! The child-parent relationship is established when the child container is created.
//! It won't be changed. So the depth of a container is fixed.
//!
//!

use crate::{OpLog, arena::SharedArena, change::Change};

impl OpLog {
    /// Establish the link between the child container and the parent container.
    /// This relationship will never be broken.
    /// It's used at the entry of creating new ops to ensure all the valid containers
    /// in Loro are properly linked.
    pub(super) fn register_container_and_parent_link(&self, change: &Change) {
        let arena = &self.arena;
        register_container_and_parent_link(arena, change);
    }
}

pub(super) fn register_container_and_parent_link(arena: &SharedArena, change: &Change) {
    for op in change.ops.iter() {
        op.content.visit_created_children(arena, &mut |c| {
            let idx = arena.register_container(c);
            arena.set_parent(idx, Some(op.container));
        });
    }
}
