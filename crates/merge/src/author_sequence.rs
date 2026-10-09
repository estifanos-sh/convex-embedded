//! A sequence container as an author sees it: every placement in order, superseded ones
//! included, the element each one places, and the placement that currently holds each element.

use crate::hash::{PersistentMap, PersistentSet};

use crate::author::RawPosition;
use crate::author_order::AuthorOrder;

#[derive(Clone, Default)]
pub struct AuthorSequence {
    order: AuthorOrder<RawPosition>,
    elements: PersistentSet<RawPosition>,
    placements: PersistentMap<RawPosition, RawPosition>,
    current: PersistentMap<RawPosition, RawPosition>,
}

impl AuthorSequence {
    #[must_use]
    pub(crate) const fn order(&self) -> &AuthorOrder<RawPosition> {
        &self.order
    }

    /// The placement that currently holds `element`.
    #[must_use]
    pub fn current(&self, element: &RawPosition) -> Option<&RawPosition> {
        self.current.get(element)
    }

    /// Place `element` at `placement`, right after `after`, or first when `after` is `None` or
    /// a placement this sequence does not hold.
    pub fn place(
        &mut self,
        after: Option<&RawPosition>,
        placement: RawPosition,
        element: RawPosition,
    ) {
        self.order.insert(after, [placement]);
        self.elements.insert(element);
        self.placements.insert(placement, element);
        self.current.insert(element, placement);
    }

    /// Take `element` out of its current placement; whether it had one.
    pub fn retract(&mut self, element: &RawPosition) -> bool {
        self.current.remove(element).is_some()
    }
}
