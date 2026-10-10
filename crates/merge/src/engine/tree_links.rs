//! The forest of selected placements as a link-cut tree (Sleator and Tarjan), so the cycle law's
//! questions about a node's ancestry cost a logarithm amortized rather than the tree's depth: the
//! top of a node's tree, whether one node is below another, the lowest selected placement on a
//! path, the nearest demoted ancestor, and how many demoted nodes a subtree holds. The forest is
//! never re-rooted, so no path is reversed.
//!
//! Each node keeps, over its splay subtree, the demoted nodes on its preferred path, the demoted
//! nodes in everything it represents (its virtual children's totals included), and the node of
//! lowest key on its preferred path.

use super::Priority;

const NONE: usize = usize::MAX;

#[derive(Clone)]
struct Link {
    left: usize,
    right: usize,
    /// The splay parent, or for a splay root the path parent.
    up: usize,
    demoted: bool,
    /// Demoted nodes in the splay subtree.
    path: usize,
    /// Demoted nodes under the virtual children.
    virtual_total: usize,
    /// Demoted nodes the splay subtree represents.
    total: usize,
    key: Option<Priority>,
    /// The node of lowest key in the splay subtree.
    lowest: usize,
}

#[derive(Clone, Default)]
pub(super) struct Links {
    links: Vec<Link>,
}

impl Links {
    pub(super) fn push(&mut self) {
        let at = self.links.len();
        self.links.push(Link {
            left: NONE,
            right: NONE,
            up: NONE,
            demoted: false,
            path: 0,
            virtual_total: 0,
            total: 0,
            key: None,
            lowest: at,
        });
    }

    /// Hang `child`, the top of its tree, under `parent`.
    pub(super) fn link(&mut self, child: usize, parent: usize) {
        self.access(child);
        self.access(parent);
        self.links[child].up = parent;
        self.links[parent].virtual_total += self.links[child].total;
        self.pull(parent);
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

    pub(super) fn set_demoted(&mut self, node: usize, demoted: bool) {
        if self.links[node].demoted == demoted {
            return;
        }
        self.access(node);
        self.links[node].demoted = demoted;
        self.pull(node);
    }

    pub(super) fn set_key(&mut self, node: usize, key: Option<Priority>) {
        if self.links[node].key == key {
            return;
        }
        self.access(node);
        self.links[node].key = key;
        self.pull(node);
    }

    /// Demoted nodes in `node`'s subtree, itself included.
    pub(super) fn demoted_below(&mut self, node: usize) -> usize {
        self.access(node);
        let link = &self.links[node];
        usize::from(link.demoted) + link.virtual_total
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

    /// The nearest strict ancestor of `node` that is demoted.
    pub(super) fn demoted_above(&mut self, node: usize) -> Option<usize> {
        self.access(node);
        let mut cursor = self.links[node].left;
        if cursor == NONE || self.links[cursor].path == 0 {
            return None;
        }
        loop {
            let right = self.links[cursor].right;
            if right != NONE && self.links[right].path > 0 {
                cursor = right;
            } else if self.links[cursor].demoted {
                break;
            } else {
                cursor = self.links[cursor].left;
            }
        }
        self.splay(cursor);
        Some(cursor)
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
        let Link {
            left,
            right,
            demoted,
            virtual_total,
            ..
        } = self.links[node];
        let mut path = usize::from(demoted);
        let mut total = path + virtual_total;
        let mut lowest = node;
        for child in [left, right] {
            if child == NONE {
                continue;
            }
            let held = &self.links[child];
            path += held.path;
            total += held.total;
            if self.links[held.lowest].key < self.links[lowest].key {
                lowest = held.lowest;
            }
        }
        let link = &mut self.links[node];
        link.path = path;
        link.total = total;
        link.lowest = lowest;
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
            let right = self.links[cursor].right;
            if right != NONE {
                self.links[cursor].virtual_total += self.links[right].total;
            }
            if last != NONE {
                self.links[cursor].virtual_total -= self.links[last].total;
            }
            self.links[cursor].right = last;
            self.pull(cursor);
            last = cursor;
            cursor = self.links[cursor].up;
        }
        self.splay(node);
        last
    }
}
