//! A sequence container as an author sees it: every placement in order, superseded ones
//! included, the element each one places, and the placement that currently holds each element.

use imbl::{HashMap as PersistentMap, HashSet as PersistentSet};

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

    /// Whether this sequence ever placed `element`.
    #[must_use]
    pub fn places(&self, element: &RawPosition) -> bool {
        self.elements.contains(element)
    }

    /// The placement that currently holds `element`.
    #[must_use]
    pub fn current(&self, element: &RawPosition) -> Option<&RawPosition> {
        self.current.get(element)
    }

    /// Whether `placement` is the one currently holding its element.
    #[must_use]
    pub fn holding(&self, placement: &RawPosition) -> bool {
        self.placements
            .get(placement)
            .and_then(|element| self.current.get(element))
            == Some(placement)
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
