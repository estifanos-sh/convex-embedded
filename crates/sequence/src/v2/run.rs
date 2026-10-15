//! One order-tree entry (architecture v2 §3.1): a run of key-consecutive placements with one
//! parent and one placing entry. Item `i` of a run is a child of item `i - 1`, so a run is a
//! chain in the origin tree and its items' depths rise by one. What few runs carry (a move's
//! item, an override, a retraction, FIX 4 marks) is boxed apart, so a page of runs stays small to
//! copy along a write's path.
//!
//! A run keeps no origins: an author's own items are known to every record of its writer, so its
//! resolved origins are never read, and every other branch derives them from the tree. What drop
//! rule 3 asks of them, whether a placement above the floor names a tombstone, is the `named`
//! watermark its placement raised.

use crate::id::{Id, Writer};

use super::tag::{Tag, Under};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Extra {
    /// The item a move's placement places; absent when the placement is keyed by its item.
    pub item: Option<Id>,
    pub under: Option<Under>,
    pub retracted: Option<Tag>,
    /// Per writer, the seq of a placed record of that writer that deleted the run (FIX 4).
    pub authored: Vec<(Writer, u64)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub first: Id,
    pub len: u32,
    pub depth: u32,
    /// The first item's parent in the shared tree: the visible item it was placed right after,
    /// contracted onto a purged parent's parent.
    pub parent: Option<Id>,
    pub placed: Tag,
    /// The first entry that took the placement out.
    pub deleted: Option<Tag>,
    /// The head seq the drop that took the run out of every view was appended at.
    pub dropped: Option<u64>,
    /// The newest seq a placement made the run readable at (§8.3).
    pub named: u64,
    pub extra: Option<Box<Extra>>,
}

impl Run {
    #[must_use]
    pub const fn new(first: Id, len: u32, parent: Option<Id>, depth: u32, placed: Tag) -> Self {
        Self {
            first,
            len,
            depth,
            parent,
            placed,
            deleted: None,
            dropped: None,
            named: 0,
            extra: None,
        }
    }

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
    pub fn under(&self) -> Option<Under> {
        self.extra.as_ref().and_then(|extra| extra.under)
    }

    #[must_use]
    pub fn retracted(&self) -> Option<Tag> {
        self.extra.as_ref().and_then(|extra| extra.retracted)
    }

    #[must_use]
    pub fn authored(&self) -> &[(Writer, u64)] {
        self.extra.as_ref().map_or(&[], |extra| &extra.authored)
    }

    #[must_use]
    pub fn visible(&self) -> bool {
        self.deleted.is_none() && self.retracted().is_none()
    }

    /// The boxed fields, made when first written.
    pub fn extra(&mut self) -> &mut Extra {
        self.extra.get_or_insert_with(Box::default)
    }

    /// Drop the box once it holds nothing.
    pub fn settle(&mut self) {
        if self
            .extra
            .as_deref()
            .is_some_and(|extra| *extra == Extra::default())
        {
            self.extra = None;
        }
    }

    /// The items from `at` on, as a run of their own; this run keeps those before.
    #[must_use]
    pub fn split(&mut self, at: u32) -> Self {
        let mut tail = Self::new(
            self.first.add(at),
            self.len - at,
            Some(self.first.add(at - 1)),
            self.depth + at,
            self.placed,
        );
        tail.deleted = self.deleted;
        tail.dropped = self.dropped;
        tail.named = self.named;
        if let Some(extra) = &self.extra {
            tail.extra = Some(Box::new(Extra {
                item: extra.item.map(|item| item.add(at)),
                under: None,
                retracted: extra.retracted,
                authored: extra.authored.clone(),
            }));
            tail.settle();
        }
        self.len = at;
        tail
    }

    /// Whether `next`, right after this run in the order, continues it.
    #[must_use]
    pub fn joins(&self, next: &Self) -> bool {
        let last = self.last();
        last.precedes(&next.first)
            && next.parent == Some(last)
            && next.depth == self.depth + self.len
            && next.placed == self.placed
            && next.deleted == self.deleted
            && next.dropped == self.dropped
            && next.named == self.named
            && self.extra.as_ref().is_none_or(|extra| extra.item.is_none())
            && next
                .extra
                .as_ref()
                .is_none_or(|extra| extra.item.is_none() && extra.under.is_none())
            && next.retracted() == self.retracted()
            && next.authored() == self.authored()
    }
}
