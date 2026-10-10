//! The forest of selected placements as a link-cut tree (Sleator and Tarjan), so the cycle law's
//! questions about a node's ancestry cost a logarithm amortized rather than the tree's depth: the
//! top of a node's tree, whether one node is below another, and the lowest selected placement on
//! a path. The forest is never re-rooted, so no path is reversed.
//!
//! Each node keeps, over its splay subtree, the node of lowest key on its preferred path.

use super::super::arena::Arena;
use super::Priority;

const NONE: usize = usize::MAX;

#[derive(Clone)]
struct Link {
    left: usize,
    right: usize,
    /// The splay parent, or for a splay root the path parent.
    up: usize,
    key: Option<Priority>,
    /// The node of lowest key in the splay subtree.
    lowest: usize,
}

#[derive(Clone, Default)]
pub(super) struct Links {
    links: Arena<Link>,
}

impl Links {
    pub(super) fn push(&mut self) {
        let at = self.links.len();
        self.links.push(Link {
            left: NONE,
            right: NONE,
            up: NONE,
            key: None,
            lowest: at,
        });
    }

    /// Hang `child`, the top of its tree, under `parent`.
    pub(super) fn link(&mut self, child: usize, parent: usize) {
        self.access(child);
        self.links[child].up = parent;
    }

    /// Detach `child` from its parent.
    pub(super) fn cut(&mut self, child: usize) {
        self.access(child);
        let above = self.links[child].left;
        if above != NONE {
            self.links[above].up = NONE;
            self.links[child].left = NONE;
            self.pull(child);
        }
    }

    pub(super) fn set_key(&mut self, node: usize, key: Option<Priority>) {
        if self.links[node].key == key {
            return;
        }
        self.access(node);
        self.links[node].key = key;
        self.pull(node);
    }

    /// The top of `node`'s tree, and the node below it on the way to `node` unless that is the top.
    pub(super) fn top(&mut self, node: usize) -> (usize, Option<usize>) {
        self.access(node);
        let top = self.leftmost(node);
        self.splay(top);
        let rest = self.links[top].right;
        if rest == NONE {
            return (top, None);
        }
        let next = self.leftmost(rest);
        self.splay(next);
        (top, Some(next))
    }

    /// Whether `above` is `node` or one of its ancestors.
    pub(super) fn holds(&mut self, above: usize, node: usize) -> bool {
        if self.top(above).0 != self.top(node).0 {
            return false;
        }
        self.access(node);
        self.access(above) == above
    }

    /// The node of lowest key from `node` up to just below `above`, which [`Self::holds`] it.
    pub(super) fn lowest(&mut self, node: usize, above: usize) -> Option<usize> {
        self.access(node);
        self.splay(above);
        let below = self.links[above].right;
        (below != NONE).then(|| self.links[below].lowest)
    }

    fn leftmost(&self, mut node: usize) -> usize {
        while self.links[node].left != NONE {
            node = self.links[node].left;
        }
        node
    }

    fn is_root(&self, node: usize) -> bool {
        let up = self.links[node].up;
        up == NONE || (self.links[up].left != node && self.links[up].right != node)
    }

    fn pull(&mut self, node: usize) {
        let Link { left, right, .. } = self.links[node];
        let mut lowest = node;
        for child in [left, right] {
            if child == NONE {
                continue;
            }
            let held = self.links[child].lowest;
            if self.links[held].key < self.links[lowest].key {
                lowest = held;
            }
        }
        self.links[node].lowest = lowest;
    }

    fn rotate(&mut self, node: usize) {
        let parent = self.links[node].up;
        let grand = self.links[parent].up;
        let parent_root = self.is_root(parent);
        if self.links[parent].left == node {
            let moved = self.links[node].right;
            self.links[parent].left = moved;
            if moved != NONE {
                self.links[moved].up = parent;
            }
            self.links[node].right = parent;
        } else {
            let moved = self.links[node].left;
            self.links[parent].right = moved;
            if moved != NONE {
                self.links[moved].up = parent;
            }
            self.links[node].left = parent;
        }
        self.links[parent].up = node;
        self.links[node].up = grand;
        if !parent_root {
            if self.links[grand].left == parent {
                self.links[grand].left = node;
            } else {
                self.links[grand].right = node;
            }
        }
        self.pull(parent);
        self.pull(node);
    }

    fn splay(&mut self, node: usize) {
        while !self.is_root(node) {
            let parent = self.links[node].up;
            if !self.is_root(parent) {
                let grand = self.links[parent].up;
                let zig_zig =
                    (self.links[grand].left == parent) == (self.links[parent].left == node);
                self.rotate(if zig_zig { parent } else { node });
            }
            self.rotate(node);
        }
    }

    /// Make the path from `node`'s top to `node` preferred and `node` its splay root; answers the
    /// last path parent crossed, which after an access of another node of the tree is their
    /// lowest common ancestor.
    fn access(&mut self, node: usize) -> usize {
        let mut last = NONE;
        let mut cursor = node;
        while cursor != NONE {
            self.splay(cursor);
            self.links[cursor].right = last;
            self.pull(cursor);
            last = cursor;
            cursor = self.links[cursor].up;
        }
        self.splay(node);
        last
    }
}
