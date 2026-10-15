//! One order-tree entry (architecture v2 §3.1): a run of key-consecutive placements with one
//! parent and one placing entry. Item `i` of a run is a child of item `i - 1`, so a run is a
//! chain in the origin tree and its items' depths rise by one.

use crate::id::{Id, Writer};

use super::tag::{Tag, Under};

/// The origins a placement's record resolved: the item it went after and the item after that,
/// tombstones included. They are never rewritten.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Origins {
    pub left: Option<Id>,
    pub right: Option<Id>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub first: Id,
    pub len: u32,
    /// The item a move's placement places; absent when the placement is keyed by its item.
    pub item: Option<Id>,
    /// The first item's parent in the shared tree: the visible item it was placed right after,
    /// contracted onto a purged parent's parent.
    pub parent: Option<Id>,
    pub depth: u32,
    pub placed: Tag,
    pub origins: Origins,
    /// The first entry that took the placement out.
    pub deleted: Option<Tag>,
    /// The head seq the drop that took the run out of every view was appended at.
    pub dropped: Option<u64>,
    /// The newest seq a placement made the run readable at (§8.3).
    pub named: u64,
    pub under: Option<Under>,
    pub retracted: Option<Tag>,
    /// Per writer, the seq of a placed record of that writer that deleted the run (FIX 4).
    pub authored: Vec<(Writer, u64)>,
}

impl Run {
    #[must_use]
    pub fn last(&self) -> Id {
        self.first.add(self.len - 1)
    }

    /// The offset of `id` in the run.
    #[must_use]
    pub fn offset(&self, id: &Id) -> Option<u32> {
        if id.writer != self.first.writer || id.clock < self.first.clock {
            return None;
        }
        u32::try_from(id.clock - self.first.clock)
            .ok()
            .filter(|offset| *offset < self.len)
    }

    #[must_use]
    pub fn writer(&self) -> Writer {
        self.first.writer
    }

    #[must_use]
    pub const fn visible(&self) -> bool {
        self.deleted.is_none() && self.retracted.is_none()
    }

    /// The items from `at` on, as a run of their own; this run keeps those before.
    #[must_use]
    pub fn split(&mut self, at: u32) -> Self {
        let before = self.first.add(at - 1);
        let tail = Self {
            first: self.first.add(at),
            len: self.len - at,
            item: self.item.map(|item| item.add(at)),
            parent: Some(before),
            depth: self.depth + at,
            placed: self.placed,
            origins: Origins {
                left: Some(before),
                right: self.origins.right,
            },
            deleted: self.deleted,
            dropped: self.dropped,
            named: self.named,
            under: None,
            retracted: self.retracted,
            authored: self.authored.clone(),
        };
        self.len = at;
        tail
    }

    /// Whether `next`, right after this run in the order, continues it.
    #[must_use]
    pub fn joins(&self, next: &Self) -> bool {
        let last = self.last();
        last.precedes(&next.first)
            && next.parent == Some(last)
            && next.origins.left == Some(last)
            && next.origins.right == self.origins.right
            && next.depth == self.depth + self.len
            && next.placed == self.placed
            && next.item.is_none()
            && self.item.is_none()
            && next.under.is_none()
            && next.deleted == self.deleted
            && next.dropped == self.dropped
            && next.named == self.named
            && next.retracted == self.retracted
            && next.authored == self.authored
    }
}
