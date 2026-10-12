//! A text's mark windows ordered by where they start in the document, each subtree carrying the
//! furthest end its windows reach, so a read finds the windows covering one scalar and those
//! opening after it without visiting any other.
//!
//! A window's boundaries are scalars, and no edit reorders two placed scalars — an insertion lands
//! between them, a retraction only stops rendering one — so the tree stays sorted
//! as the text changes around it and is never rebuilt. Balance is a treap's, each node weighted by
//! a hash of its mark's priority keyed by the engine's random seed: a peer chooses the priorities
//! and where each mark starts, so an unkeyed weight would let it order them into a path, while a
//! keyed one leaves the expected depth logarithmic whatever it sends. The shape lives in memory
//! alone; nothing rendered or encoded reads it.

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
    seed: [u8; 16],
}

type Link = Option<Arc<Node>>;

impl MarkTree {
    pub(super) const fn seeded(seed: [u8; 16]) -> Self {
        Self { root: None, seed }
    }

    pub(super) fn insert(
        &mut self,
        mark: Priority,
        (start, end): (Point, Point),
        order: &TextOrder,
    ) {
        let (below, above) = Self::split(self.root.as_ref(), (&start, &mark), false, order);
        let weight = Self::weight(&self.seed, &mark);
        let node = Self::node(None, None, weight, (mark, start, end), order);
        self.root = Self::join(Self::join(below, Some(node), order), above, order);
    }

    /// Every window covering `at`, with its end.
    pub(super) fn covering<'a>(
        &'a self,
        at: &Point,
        order: &TextOrder,
    ) -> Vec<(&'a Priority, &'a Point)> {
        let mut found = Vec::new();
        let mut pending: Vec<&Node> = self.root.as_deref().into_iter().collect();
        while let Some(node) = pending.pop() {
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
        found
    }

    /// Every window covering `at` that ends past it: those a scalar inserted just after `at`
    /// lies inside.
    pub(super) fn past<'a>(&'a self, at: &Point, order: &TextOrder) -> Vec<&'a Priority> {
        self.covering(at, order)
            .into_iter()
            .filter(|(_, end)| end.cmp(at, order) == Ordering::Greater)
            .map(|(mark, _)| mark)
            .collect()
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

    /// The nodes below `key`, and the rest; with `through`, the nodes at or below it. The path is
    /// walked down and rebuilt on the way back up without recursion: a peer orders the marks and
    /// so the treap's shape, and a degenerate path must cost time, never the stack.
    fn split(
        node: Option<&Arc<Node>>,
        key: (&Point, &Priority),
        through: bool,
        order: &TextOrder,
    ) -> (Link, Link) {
        let mut path: Vec<(&Arc<Node>, bool)> = Vec::new();
        let mut cursor = node;
        while let Some(node) = cursor {
            let ordering = node
                .start
                .cmp(key.0, order)
                .then_with(|| node.mark.cmp(key.1));
            let left_of = ordering == Ordering::Less || (through && ordering == Ordering::Equal);
            path.push((node, left_of));
            cursor = if left_of {
                node.right.as_ref()
            } else {
                node.left.as_ref()
            };
        }
        let (mut below, mut above): (Link, Link) = (None, None);
        for (node, left_of) in path.into_iter().rev() {
            if left_of {
                below = Some(Self::rebuilt(node, node.left.clone(), below, order));
            } else {
                above = Some(Self::rebuilt(node, above, node.right.clone(), order));
            }
        }
        (below, above)
    }

    /// Every node of `left` then every node of `right`, joined down the spine without recursion.
    fn join(left: Link, right: Link, order: &TextOrder) -> Link {
        // Each step keeps one node and continues into one of its sides: `true` keeps a left node
        // whose right side is the rest, `false` a right node whose left side is.
        let mut path: Vec<(Arc<Node>, bool)> = Vec::new();
        let mut pair = (left, right);
        let mut joined = loop {
            pair = match pair {
                (None, other) | (other, None) => break other,
                (Some(held), Some(other)) => {
                    if held.weight >= other.weight {
                        let rest = (held.right.clone(), Some(other));
                        path.push((held, true));
                        rest
                    } else {
                        let rest = (Some(held), other.left.clone());
                        path.push((other, false));
                        rest
                    }
                }
            };
        };
        for (node, kept_left) in path.into_iter().rev() {
            joined = Some(if kept_left {
                Self::rebuilt(&node, node.left.clone(), joined, order)
            } else {
                Self::rebuilt(&node, joined, node.right.clone(), order)
            });
        }
        joined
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

    /// The mark's priority hashed under the seed: a heap order no delivery order can skew and
    /// no peer can predict.
    fn weight(seed: &[u8; 16], mark: &Priority) -> u64 {
        let mut hasher = value::Hasher::new(value::Domain::MARK_WEIGHT);
        hasher
            .fixed(seed)
            .fixed(&mark.height.to_be_bytes())
            .fixed(mark.group.as_bytes())
            .fixed(&mark.ordinal.to_be_bytes());
        let digest = hasher.finish();
        let mut weight = [0; 8];
        weight.copy_from_slice(&digest[..8]);
        u64::from_be_bytes(weight)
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
