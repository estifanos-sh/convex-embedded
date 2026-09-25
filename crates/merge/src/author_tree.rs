//! A tree container as an author sees it: its nodes, the order of placements under each parent,
//! superseded ones included, the node each placement stands for, and each node's current one.

use imbl::{HashMap as PersistentMap, HashSet as PersistentSet};

use crate::author::RawPosition;
use crate::author_order::AuthorOrder;

#[derive(Clone, Default)]
pub struct AuthorTree {
    nodes: PersistentSet<RawPosition>,
    children: PersistentMap<Option<RawPosition>, AuthorOrder<RawPosition>>,
    placements: PersistentMap<RawPosition, RawPosition>,
    current: PersistentMap<RawPosition, RawPosition>,
    /// Each node's parent at the placement it was last placed at; a retraction keeps it, since a
    /// node under a retracted one is still below it.
    parents: PersistentMap<RawPosition, Option<RawPosition>>,
}

impl AuthorTree {
    #[must_use]
    pub fn has(&self, node: &RawPosition) -> bool {
        self.nodes.contains(node)
    }

    /// The placements under `parent`, in order.
    #[must_use]
    pub(crate) fn children(&self, parent: Option<&RawPosition>) -> AuthorOrder<RawPosition> {
        self.children
            .get(&parent.copied())
            .cloned()
            .unwrap_or_default()
    }

    /// The placement that currently holds `node`.
    #[must_use]
    pub fn current(&self, node: &RawPosition) -> Option<&RawPosition> {
        self.current.get(node)
    }

    /// Whether `placement` is the one currently holding its node.
    #[must_use]
    pub fn holding(&self, placement: &RawPosition) -> bool {
        self.placements
            .get(placement)
            .and_then(|node| self.current.get(node))
            == Some(placement)
    }

    /// Whether `node` is `parent` or one of its ancestors, so a move of `node` under `parent`
    /// closes a loop the author can see.
    #[must_use]
    pub(crate) fn encloses(&self, node: &RawPosition, parent: Option<&RawPosition>) -> bool {
        let mut at = parent.copied();
        for _ in 0..=self.nodes.len() {
            let Some(ancestor) = at else {
                return false;
            };
            if ancestor == *node {
                return true;
            }
            at = self.parents.get(&ancestor).copied().flatten();
        }
        false
    }

    /// Place `node` at `placement` under `parent`, right after `after`, or first when `after` is
    /// `None` or a placement that parent does not hold.
    pub fn place(
        &mut self,
        parent: Option<RawPosition>,
        after: Option<&RawPosition>,
        placement: RawPosition,
        node: RawPosition,
    ) {
        self.nodes.insert(node);
        self.children
            .entry(parent)
            .or_default()
            .insert(after, [placement]);
        self.placements.insert(placement, node);
        self.current.insert(node, placement);
        self.parents.insert(node, parent);
    }

    /// Take `node` out of its current placement.
    pub fn retract(&mut self, node: &RawPosition) {
        self.current.remove(node);
    }
}
