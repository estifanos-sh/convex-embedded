//! A text's mark windows ordered by where they start in the document, each subtree carrying the
//! furthest end its windows reach, so a read finds the windows covering one scalar and those
//! opening after it without visiting any other.
//!
//! A window's boundaries are scalars, and no edit reorders two placed scalars — an insertion lands
//! between them, a retraction or hidden group only stops rendering one — so the tree stays sorted
//! as the text changes around it and is never rebuilt. Balance is a treap's, each node weighted by
//! a hash of its mark's priority, so the shape is the marks' alone.

use std::{cmp::Ordering, sync::Arc};

use super::{text::ScalarKey, text_order::TextOrder, Priority};

/// Where a window starts or ends in document order.
#[derive(Clone)]
pub(super) enum Point {
    /// Before every scalar.
    First,
    /// Beside one scalar: just before it (-1), on it (0), or just after it (1).
    At(ScalarKey, i8),
    /// After every scalar.
    Last,
}

impl Point {
    fn cmp(&self, other: &Self, order: &TextOrder) -> Ordering {
        match (self, other) {
            (Self::First, Self::First) | (Self::Last, Self::Last) => Ordering::Equal,
            (Self::First, _) | (_, Self::Last) => Ordering::Less,
            (_, Self::First) | (Self::Last, _) => Ordering::Greater,
            (Self::At(left, left_side), Self::At(right, right_side)) => if left == right {
                Ordering::Equal
            } else {
                order.place(left).cmp(&order.place(right))
            }
            .then(left_side.cmp(right_side)),
        }
    }
}

struct Node {
    left: Option<Arc<Node>>,
    right: Option<Arc<Node>>,
    weight: u64,
    mark: Priority,
    start: Point,
    end: Point,
    /// The furthest end of any window in this subtree.
    reach: Point,
}

/// The windows placed in the text's order, by start and then by mark priority.
#[derive(Clone, Default)]
pub(super) struct MarkTree {
    root: Option<Arc<Node>>,
}

type Link = Option<Arc<Node>>;

impl MarkTree {
    pub(super) fn insert(
        &mut self,
        mark: Priority,
        (start, end): (Point, Point),
        order: &TextOrder,
    ) {
        let (below, above) = Self::split(self.root.as_ref(), (&start, &mark), false, order);
        let node = Self::node(None, None, Self::weight(&mark), (mark, start, end), order);
        self.root = Self::join(Self::join(below, Some(node), order), above, order);
    }

    pub(super) fn remove(&mut self, mark: &Priority, start: &Point, order: &TextOrder) {
        let (below, rest) = Self::split(self.root.as_ref(), (start, mark), false, order);
        let (_, above) = Self::split(rest.as_ref(), (start, mark), true, order);
        self.root = Self::join(below, above, order);
    }

    /// Every window covering `at`, with its end, and how many nodes the search visited.
    pub(super) fn covering<'a>(
        &'a self,
        at: &Point,
        order: &TextOrder,
    ) -> (Vec<(&'a Priority, &'a Point)>, usize) {
        let mut found = Vec::new();
        let mut visited = 0;
        let mut pending: Vec<&Node> = self.root.as_deref().into_iter().collect();
        while let Some(node) = pending.pop() {
            visited += 1;
            if node.reach.cmp(at, order) == Ordering::Less {
                continue;
            }
            pending.extend(node.left.as_deref());
            if node.start.cmp(at, order) == Ordering::Greater {
                continue;
            }
            if node.end.cmp(at, order) != Ordering::Less {
                found.push((&node.mark, &node.end));
            }
            pending.extend(node.right.as_deref());
        }
        (found, visited)
    }

    /// The windows starting after `at`, in the order they start.
    pub(super) fn after<'a>(&'a self, at: &Point, order: &TextOrder) -> After<'a> {
        let mut stack = Vec::new();
        let mut cursor = self.root.as_deref();
        while let Some(node) = cursor {
            if node.start.cmp(at, order) == Ordering::Greater {
                stack.push(node);
                cursor = node.left.as_deref();
            } else {
                cursor = node.right.as_deref();
            }
        }
        After { stack }
    }

    /// The nodes below `key`, and the rest; with `through`, the nodes at or below it.
    fn split(
        node: Option<&Arc<Node>>,
        key: (&Point, &Priority),
        through: bool,
        order: &TextOrder,
    ) -> (Link, Link) {
        let Some(node) = node else {
            return (None, None);
        };
        let ordering = node
            .start
            .cmp(key.0, order)
            .then_with(|| node.mark.cmp(key.1));
        let left_of = ordering == Ordering::Less || (through && ordering == Ordering::Equal);
        if left_of {
            let (below, above) = Self::split(node.right.as_ref(), key, through, order);
            (
                Some(Self::rebuilt(node, node.left.clone(), below, order)),
                above,
            )
        } else {
            let (below, above) = Self::split(node.left.as_ref(), key, through, order);
            (
                below,
                Some(Self::rebuilt(node, above, node.right.clone(), order)),
            )
        }
    }

    /// Every node of `left` then every node of `right`.
    fn join(left: Link, right: Link, order: &TextOrder) -> Link {
        match (left, right) {
            (None, other) | (other, None) => other,
            (Some(left), Some(right)) => Some(if left.weight >= right.weight {
                let joined = Self::join(left.right.clone(), Some(right), order);
                Self::rebuilt(&left, left.left.clone(), joined, order)
            } else {
                let joined = Self::join(Some(left), right.left.clone(), order);
                Self::rebuilt(&right, joined, right.right.clone(), order)
            }),
        }
    }

    fn rebuilt(node: &Node, left: Link, right: Link, order: &TextOrder) -> Arc<Node> {
        Self::node(
            left,
            right,
            node.weight,
            (node.mark.clone(), node.start.clone(), node.end.clone()),
            order,
        )
    }

    fn node(
        left: Link,
        right: Link,
        weight: u64,
        (mark, start, end): (Priority, Point, Point),
        order: &TextOrder,
    ) -> Arc<Node> {
        let mut reach = end.clone();
        for child in [&left, &right].into_iter().flatten() {
            if child.reach.cmp(&reach, order) == Ordering::Greater {
                reach = child.reach.clone();
            }
        }
        Arc::new(Node {
            left,
            right,
            weight,
            mark,
            start,
            end,
            reach,
        })
    }

    /// FNV-1a over the mark's priority: a heap order no delivery order can skew.
    fn weight(mark: &Priority) -> u64 {
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        let height = mark.height.to_le_bytes();
        let ordinal = mark.ordinal.to_le_bytes();
        for byte in height
            .iter()
            .chain(mark.actor.as_bytes())
            .chain(mark.counter.as_bytes())
            .chain(&ordinal)
        {
            hash = (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
        }
        hash
    }
}

/// The windows starting after a point, walked in the order they start.
pub(super) struct After<'a> {
    stack: Vec<&'a Node>,
}

impl<'a> Iterator for After<'a> {
    type Item = (&'a Priority, &'a Point, &'a Point);

    fn next(&mut self) -> Option<Self::Item> {
        let node = self.stack.pop()?;
        let mut cursor = node.right.as_deref();
        while let Some(next) = cursor {
            self.stack.push(next);
            cursor = next.left.as_deref();
        }
        Some((&node.mark, &node.start, &node.end))
    }
}
