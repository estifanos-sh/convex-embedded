//! A tree's reads: one node, one parent's children from an offset, and a position's index.
//!
//! While membership is incremental, every answer comes from the parent it names: a point read is
//! one lookup, and a page or a position is a rank in that parent's ordered placements, so its
//! cost follows the output rather than the parent's history. The top also lists, after its
//! walked children, every node the cycle law left without a placement. Once membership has fallen
//! to the derived topology, the whole-tree read answers.

use std::borrow::Cow;

use super::super::order::{Cursor, Order};
use super::membership::Fallen;
use super::{MaterializedTreeEntry, Parent, Placed, Siblings, TreeState};
use crate::token::PositionAffinity;

/// What a reader of one tree container may ask it.
#[derive(Clone, Copy)]
pub struct TreeView<'a> {
    pub(super) state: &'a TreeState,
}

impl<'a> TreeView<'a> {
    #[must_use]
    pub fn get(self, node: &crate::NodeId) -> Option<Cow<'a, MaterializedTreeEntry>> {
        let membership = &self.state.membership;
        let entry = if membership.fallen {
            self.state.read().get(node).map(Cow::Borrowed)
        } else {
            let node = *membership.production.get(node)?;
            membership.records[node].entry.as_ref().map(Cow::Borrowed)
        };
        #[cfg(any(test, feature = "testkit"))]
        self.state.returned(entry.is_some());
        entry
    }

    #[must_use]
    pub fn list(self, parent: Option<&str>, start: usize) -> TreeList<'a> {
        let membership = &self.state.membership;
        if membership.fallen {
            let read = self.state.read();
            return TreeList {
                #[cfg(any(test, feature = "testkit"))]
                state: self.state,
                source: Source::Read(read, read.children(parent)),
                next: start,
            };
        }
        let Some(parent) = membership
            .parent(parent)
            .filter(|parent| !membership.hidden(*parent))
        else {
            return TreeList {
                #[cfg(any(test, feature = "testkit"))]
                state: self.state,
                source: Source::Empty,
                next: start,
            };
        };
        let siblings = membership.siblings_of(parent);
        let walked = siblings.map_or(0, |siblings| siblings.order.length());
        let top = parent == Parent::Root;
        let fallen = &membership.fallback.order;
        let fallback = top.then(|| (fallen, fallen.position(start.saturating_sub(walked))));
        let stranded = if top {
            fallen.length().saturating_sub(start.saturating_sub(walked))
        } else {
            0
        };
        TreeList {
            #[cfg(any(test, feature = "testkit"))]
            state: self.state,
            source: Source::Live {
                state: self.state,
                walk: siblings
                    .filter(|_| start < walked)
                    .map(|siblings| (siblings, siblings.order.position(start))),
                fallback,
                left: walked.saturating_sub(start) + stranded,
            },
            next: start,
        }
    }

    #[must_use]
    pub fn position(
        self,
        parent: Option<&str>,
        anchor: &str,
        affinity: PositionAffinity,
    ) -> Option<usize> {
        if self.state.membership.fallen {
            return self.state.read().position(parent, anchor, affinity);
        }
        let membership = &self.state.membership;
        let parent = membership.parent(parent)?;
        let siblings = membership.siblings_of(parent)?;
        #[cfg(any(test, feature = "testkit"))]
        let seeks = siblings
            .order
            .examined
            .load(std::sync::atomic::Ordering::Relaxed);
        let (before, visible) = siblings.before(anchor)?;
        #[cfg(any(test, feature = "testkit"))]
        self.state.work.fetch_add(
            1 + siblings
                .order
                .examined
                .load(std::sync::atomic::Ordering::Relaxed)
                - seeks,
            std::sync::atomic::Ordering::Relaxed,
        );
        if membership.retracted(parent) {
            return Some(0);
        }
        Some(before + usize::from(affinity == PositionAffinity::Left && visible))
    }

    #[must_use]
    #[cfg(feature = "testkit")]
    pub fn work(self) -> &'a std::sync::atomic::AtomicUsize {
        &self.state.work
    }
}

/// One parent's children from an offset, in order.
pub struct TreeList<'a> {
    #[cfg(any(test, feature = "testkit"))]
    state: &'a TreeState,
    source: Source<'a>,
    next: usize,
}

enum Source<'a> {
    Empty,
    Read(&'a super::TreeRead, &'a [usize]),
    Live {
        state: &'a TreeState,
        walk: Option<(&'a Siblings, Cursor<'a, Placed>)>,
        fallback: Option<(&'a Order<Fallen>, Cursor<'a, Fallen>)>,
        left: usize,
    },
}

impl<'a> Iterator for TreeList<'a> {
    type Item = Cow<'a, MaterializedTreeEntry>;

    fn next(&mut self) -> Option<Self::Item> {
        let entry = match &mut self.source {
            Source::Empty => None,
            Source::Read(read, children) => children
                .get(self.next)
                .map(|index| Cow::Borrowed(read.entry(*index))),
            Source::Live {
                state,
                walk,
                fallback,
                left,
            } => {
                let mut entry = None;
                if let Some((siblings, cursor)) = walk {
                    #[cfg(any(test, feature = "testkit"))]
                    let examined = cursor.examined;
                    entry = siblings
                        .order
                        .next(cursor)
                        .map(|placed| Cow::Borrowed(state.entry(placed.node)));
                    #[cfg(any(test, feature = "testkit"))]
                    state.work.fetch_add(
                        cursor.examined - examined,
                        std::sync::atomic::Ordering::Relaxed,
                    );
                    if entry.is_none() {
                        *walk = None;
                    }
                }
                if entry.is_none() {
                    entry = fallback.as_mut().and_then(|(fallen, cursor)| {
                        fallen
                            .next(cursor)
                            .map(|fallen| Cow::Borrowed(state.entry(fallen.node)))
                    });
                }
                *left = left.saturating_sub(usize::from(entry.is_some()));
                entry
            }
        };
        self.next += usize::from(entry.is_some());
        #[cfg(any(test, feature = "testkit"))]
        self.state.returned(entry.is_some());
        entry
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let left = match &self.source {
            Source::Empty => 0,
            Source::Read(_, children) => children.len().saturating_sub(self.next),
            Source::Live { left, .. } => *left,
        };
        (left, Some(left))
    }
}

impl ExactSizeIterator for TreeList<'_> {}

impl TreeState {
    #[cfg(any(test, feature = "testkit"))]
    fn returned(&self, returned: bool) {
        self.work
            .fetch_add(usize::from(returned), std::sync::atomic::Ordering::Relaxed);
    }

    fn entry(&self, node: usize) -> &MaterializedTreeEntry {
        self.membership.records[node]
            .entry
            .as_ref()
            .expect("a listed node renders")
    }
}
