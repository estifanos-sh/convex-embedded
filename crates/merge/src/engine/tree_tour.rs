//! The forest of selected placements as an Euler tour (each node an open and a close mark around
//! its subtree's) kept in treaps, and every refused candidate as a token inside its target's
//! subtree, right after the target's open mark.
//!
//! A refused candidate `(y → u)` is refused because `u` is below `y`, so its token lies inside
//! `y`'s subtree. When a placement moves, the candidates whose refusal ran through it are exactly
//! the tokens inside the moving node's subtree whose `y` is not: their `y` opens before the subtree
//! does. Each treap node keeps the token below it whose `y` opens first, so those tokens are found
//! in a logarithm squared each, and the subtree is searched no further where none is left.
//!
//! The order of two `y`s inside one treap never changes while both stay in it: a subtree moves
//! out of its tree whole, and every token whose `y` is outside it is taken out first, so the
//! token a treap node keeps stays the right one.

use super::super::arena::Arena;
use super::Priority;

const NONE: usize = usize::MAX;

#[derive(Clone)]
struct Element {
    left: usize,
    right: usize,
    up: usize,
    weight: u64,
    size: usize,
    token: Option<Token>,
    /// The token below whose `y` opens first.
    first: usize,
}

/// A refused candidate: the node that refused it and the candidate's priority.
#[derive(Clone)]
pub(super) struct Token {
    pub(super) node: usize,
    pub(super) priority: Priority,
}

#[derive(Clone, Default)]
pub(super) struct Tour {
    elements: Arena<Element>,
    free: imbl::Vector<usize>,
    open: imbl::Vector<usize>,
    close: imbl::Vector<usize>,
    minted: u64,
    /// Elements whose children changed, to recompute once the treaps are whole again.
    touched: Vec<usize>,
}

impl Tour {
    pub(super) fn push(&mut self) {
        let open = self.element(None);
        let close = self.element(None);
        self.open.push_back(open);
        self.close.push_back(close);
        self.merge(open, close);
        self.finish();
    }

    /// Hang `child`, the top of its tree, under `parent`.
    pub(super) fn link(&mut self, child: usize, parent: usize) {
        let moved = self.top(self.open[child]);
        let into = self.top(self.open[parent]);
        let at = self.rank(self.open[parent]) + 1;
        let (left, right) = self.split(into, at);
        let left = self.merge(left, moved);
        self.merge(left, right);
        self.finish();
    }

    /// Detach `child`'s subtree; no token inside it may belong to a node outside it.
    pub(super) fn cut(&mut self, child: usize) {
        let tree = self.top(self.open[child]);
        let from = self.rank(self.open[child]);
        let to = self.rank(self.close[child]);
        let (left, rest) = self.split(tree, from);
        let (_, right) = self.split(rest, to - from + 1);
        self.merge(left, right);
        self.finish();
    }

    /// A token for `node`'s refused candidate at `priority`, whose target `target` is below it.
    pub(super) fn refuse(&mut self, node: usize, priority: Priority, target: usize) -> usize {
        let token = self.element(Some(Token { node, priority }));
        let tree = self.top(self.open[target]);
        let at = self.rank(self.open[target]) + 1;
        let (left, right) = self.split(tree, at);
        let left = self.merge(left, token);
        self.merge(left, right);
        self.finish();
        token
    }

    /// Take a token out, answering what it held.
    pub(super) fn take(&mut self, token: usize) -> Option<Token> {
        let tree = self.top(token);
        let at = self.rank(token);
        let (left, rest) = self.split(tree, at);
        let (_, right) = self.split(rest, 1);
        self.merge(left, right);
        self.finish();
        self.free.push_back(token);
        self.elements[token].token.take()
    }

    /// The tokens inside `node`'s subtree whose node is outside it.
    pub(super) fn crossing(&self, node: usize) -> Vec<usize> {
        let tree = self.top(self.open[node]);
        let from = self.rank(self.open[node]);
        let to = self.rank(self.close[node]);
        let mut found = Vec::new();
        let mut pending = vec![(tree, 0)];
        while let Some((at, start)) = pending.pop() {
            if at == NONE {
                continue;
            }
            let end = start + self.elements[at].size;
            if end <= from || start > to {
                continue;
            }
            if from <= start && end <= to + 1 {
                let first = self.elements[at].first;
                if first == NONE || self.key(first) >= from {
                    continue;
                }
            }
            let element = &self.elements[at];
            let middle = start + self.size(element.left);
            if (from..=to).contains(&middle) && element.token.is_some() && self.key(at) < from {
                found.push(at);
            }
            pending.push((element.left, start));
            pending.push((element.right, middle + 1));
        }
        found
    }

    fn element(&mut self, token: Option<Token>) -> usize {
        self.minted += 1;
        let element = Element {
            left: NONE,
            right: NONE,
            up: NONE,
            weight: mix(self.minted),
            size: 1,
            first: NONE,
            token,
        };
        if let Some(at) = self.free.pop_back() {
            self.elements.set(at, element);
            self.touched.push(at);
            at
        } else {
            self.elements.push(element);
            self.touched.push(self.elements.len() - 1);
            self.elements.len() - 1
        }
    }

    /// Where the token's node opens.
    fn key(&self, token: usize) -> usize {
        let node = self.elements[token]
            .token
            .as_ref()
            .map_or(NONE, |token| token.node);
        self.rank(self.open[node])
    }

    fn size(&self, at: usize) -> usize {
        if at == NONE {
            0
        } else {
            self.elements[at].size
        }
    }

    fn top(&self, mut at: usize) -> usize {
        while self.elements[at].up != NONE {
            at = self.elements[at].up;
        }
        at
    }

    fn rank(&self, mut at: usize) -> usize {
        let mut rank = self.size(self.elements[at].left);
        while self.elements[at].up != NONE {
            let up = self.elements[at].up;
            if self.elements[up].right == at {
                rank += self.size(self.elements[up].left) + 1;
            }
            at = up;
        }
        rank
    }

    fn depth(&self, mut at: usize) -> usize {
        let mut depth = 0;
        while self.elements[at].up != NONE {
            at = self.elements[at].up;
            depth += 1;
        }
        depth
    }

    fn attach(&mut self, at: usize, left: usize, right: usize) {
        self.elements[at].left = left;
        self.elements[at].right = right;
        for child in [left, right] {
            if child != NONE {
                self.elements[child].up = at;
            }
        }
        self.elements[at].size = 1 + self.size(left) + self.size(right);
        self.touched.push(at);
    }

    /// The first `count` elements of `tree`, and the rest.
    fn split(&mut self, tree: usize, count: usize) -> (usize, usize) {
        if tree == NONE {
            return (NONE, NONE);
        }
        self.elements[tree].up = NONE;
        let Element { left, right, .. } = self.elements[tree];
        let before = self.size(left);
        if count <= before {
            let (head, tail) = self.split(left, count);
            self.attach(tree, tail, right);
            if head != NONE {
                self.elements[head].up = NONE;
            }
            (head, tree)
        } else {
            let (head, tail) = self.split(right, count - before - 1);
            self.attach(tree, left, head);
            if tail != NONE {
                self.elements[tail].up = NONE;
            }
            (tree, tail)
        }
    }

    fn merge(&mut self, left: usize, right: usize) -> usize {
        if left == NONE {
            return right;
        }
        if right == NONE {
            return left;
        }
        if self.elements[left].weight > self.elements[right].weight {
            let below = self.elements[left].right;
            let joined = self.merge(below, right);
            let kept = self.elements[left].left;
            self.attach(left, kept, joined);
            self.elements[left].up = NONE;
            left
        } else {
            let below = self.elements[right].left;
            let joined = self.merge(left, below);
            let kept = self.elements[right].right;
            self.attach(right, joined, kept);
            self.elements[right].up = NONE;
            right
        }
    }

    /// Recompute the first token of every touched element, children before parents, once every
    /// rank reads a whole treap again.
    fn finish(&mut self) {
        let mut touched = std::mem::take(&mut self.touched);
        touched.sort_unstable();
        touched.dedup();
        let mut ordered: Vec<(usize, usize)> =
            touched.iter().map(|&at| (self.depth(at), at)).collect();
        ordered.sort_unstable_by(|left, right| right.cmp(left));
        for (_, at) in ordered {
            let Element { left, right, .. } = self.elements[at];
            let mut first = self.elements[at].token.as_ref().map_or(NONE, |_| at);
            for child in [left, right] {
                if child == NONE {
                    continue;
                }
                let candidate = self.elements[child].first;
                if candidate != NONE && (first == NONE || self.key(candidate) < self.key(first)) {
                    first = candidate;
                }
            }
            self.elements[at].first = first;
        }
        self.touched = touched;
        self.touched.clear();
    }
}

/// A treap weight from a counter (splitmix64), so the treaps balance whatever order the
/// operations arrive in.
const fn mix(seed: u64) -> u64 {
    let mut z = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}
