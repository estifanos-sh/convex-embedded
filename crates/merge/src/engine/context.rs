//! The actor clock a causal-context root resolves against.
//!
//! A production group commits to the actor clock its author had applied: one leaf per actor,
//! carried on the frame, digested into the root the prelude also carries. Resolving a context
//! therefore never depends on this engine having passed through the same clock in its own
//! delivery order — concurrent authors never do. A leaf is checked against what this engine has
//! actually delivered: the named group must be applied and must have been placed at the height
//! the leaf claims, and the leaves must digest to the root. An author can only name work that
//! exists, at the height every replica agrees on.
//!
//! The scope binds the epoch and the lineage the group's frame names, so a context proven for one
//! field never resolves for another.
//!
//! A context is also downward closed: every leaf's own context is below it, so one counter per
//! actor names the author's whole causal past, never a cut that skips an ancestor of a group it
//! holds. With the actor-chain law this is transitive. The check joins only the cut's heads —
//! leaves in descending height, skipping one a heavier head's cut already covers — so its work is
//! the sum of the heads' cut sizes. A cut is interned by the root it digests to, so heads authored
//! on one clock share one cut, which is joined once. `packages/embedded/src/merge/clock.ts` is the
//! same law.

use std::cell::{Cell, OnceCell, RefCell};

use imbl::{HashMap, OrdMap};

use super::clock_tree::ClockTree;
use crate::checkpoint::{context_digest, ActorClockLeaf, CausalScope, ClockRoot};

/// What a recognized root resolves to.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "testkit", visibility::make(pub))]
pub(super) struct Context {
    /// The author had applied exactly what this engine has applied.
    pub prefix_closed: bool,
    /// How many groups the clock had applied when this was resolved: a sibling promoted since
    /// invalidates the full-prefix shortcut.
    pub applied: usize,
    /// The greatest terminal height among the leaves.
    pub maximum_height: u64,
}

#[derive(Clone)]
#[cfg_attr(feature = "testkit", visibility::make(pub))]
pub(super) struct ContextClock {
    epoch: u64,
    leaves: OrdMap<[u8; 16], ActorClockLeaf>,
    /// The height every applied group was placed at, by actor and counter.
    heights: HashMap<([u8; 16], u64), u64>,
    /// The root of the context every applied group was authored against; `None` for a group
    /// that committed to none, whose cut is empty.
    cuts: HashMap<([u8; 16], u64), Option<[u8; 32]>>,
    /// Each distinct authored context by its root. A group authored on this whole clock shares
    /// its map, so a single-writer history stores no cut of its own.
    /// Each distinct authored context by its root, held as a trie that shares every leaf and path
    /// it did not change with the cut it was derived from.
    contexts: HashMap<[u8; 32], ClockTree>,
    work: Cell<Work>,
    /// The trie over `leaves` as of the last root, and the leaves applied since, folded in when a
    /// root is next asked for.
    tree: RefCell<(ClockTree, Vec<ActorClockLeaf>)>,
    /// The trie root over `leaves`, derived when first asked for: a clock that only ever applies
    /// never needs one.
    root: OnceCell<ClockRoot>,
    /// Cleared by a group whose actor is not a wire identity, because the clock cannot hold it and
    /// a root derived without it would name a set this engine does not actually have.
    usable: bool,
    /// How many roots this clock has digested: the work a cost gate counts.
    digests: std::cell::Cell<usize>,
}

impl ContextClock {
    #[must_use]
    #[cfg_attr(feature = "testkit", visibility::make(pub))]
    pub(super) fn new(epoch: u64) -> Self {
        Self {
            epoch,
            leaves: OrdMap::new(),
            heights: HashMap::new(),
            cuts: HashMap::new(),
            contexts: HashMap::new(),
            work: Cell::new(Work::default()),
            tree: RefCell::new((ClockTree::default(), Vec::new())),
            root: OnceCell::new(),
            usable: true,
            digests: std::cell::Cell::new(0),
        }
    }

    fn current_tree(&self) -> ClockTree {
        let mut tree = self.tree.borrow_mut();
        let (current, pending) = &mut *tree;
        for leaf in pending.drain(..) {
            *current = current.with(&leaf);
        }
        current.clone()
    }

    /// The context root binds the field: the same leaves digest differently for another lineage.
    #[cfg_attr(feature = "testkit", visibility::make(pub))]
    pub(super) const fn scope(&self, lineage: &[u8; 32]) -> CausalScope {
        CausalScope {
            lineage_key: *lineage,
            epoch: self.epoch,
        }
    }

    fn current_root(&self, lineage: &[u8; 32]) -> [u8; 32] {
        let clock = *self.root.get_or_init(|| {
            self.digests.set(self.digests.get() + 1);
            self.current_tree().root()
        });
        context_digest(&self.scope(lineage), &clock)
    }

    pub(super) fn digests(&self) -> usize {
        self.digests.get()
    }

    /// The leaves of the context that digests to `root`, shared with every group authored on it.
    pub(super) fn cut(&self, root: &[u8; 32]) -> Option<ClockTree> {
        self.contexts.get(root).cloned()
    }

    /// Resolve the context a group claims: its leaves must all be applied at the heights they
    /// name and, when `verify` is set, digest to `root`. A group replayed from frames this replica
    /// already verified once skips the digest; its placement still comes from the leaves.
    ///
    /// A resolved context is interned by its root. A root already interned with these leaves is
    /// verified without hashing; a new one is hashed from the trie of its heaviest head's cut,
    /// which the closure law puts below it, so only the leaves that cut lacks are hashed.
    #[cfg_attr(feature = "testkit", visibility::make(pub))]
    pub(super) fn resolve(
        &mut self,
        lineage: &[u8; 32],
        root: &[u8; 32],
        claimed: &[ActorClockLeaf],
        verify: bool,
    ) -> Option<Context> {
        if !self.usable {
            return None;
        }
        let mut leaves = OrdMap::new();
        for leaf in claimed {
            if self.heights.get(&(leaf.actor, leaf.through_counter)) != Some(&leaf.terminal_height)
                || leaves.insert(leaf.actor, *leaf).is_some()
            {
                return None;
            }
        }
        let prefix_closed = leaves == self.leaves;
        if !prefix_closed && !self.closed(&leaves) {
            return None;
        }
        let interned = self
            .contexts
            .get(root)
            .is_some_and(|cut| cut.len() == leaves.len() && cut.leaves().eq(leaves.values()));
        if !interned {
            let cut = if prefix_closed {
                self.current_tree()
            } else {
                self.derive(&leaves)
            };
            if verify {
                let derived = if prefix_closed {
                    self.current_root(lineage)
                } else {
                    self.digests.set(self.digests.get() + 1);
                    context_digest(&self.scope(lineage), &cut.root())
                };
                if derived != *root {
                    return None;
                }
            }
            self.contexts.insert(*root, cut);
        }
        Some(Context {
            prefix_closed,
            applied: self.heights.len(),
            maximum_height: leaves
                .values()
                .map(|leaf| leaf.terminal_height)
                .max()
                .unwrap_or(0),
        })
    }

    /// The root a group authored against this engine's current state commits to.
    pub(super) fn root(&self, lineage: &[u8; 32]) -> Option<[u8; 32]> {
        self.usable.then(|| self.current_root(lineage))
    }

    /// The leaves that root digests, sorted by actor.
    pub(super) fn leaves(&self) -> Option<Vec<ActorClockLeaf>> {
        self.usable.then(|| self.leaves.values().copied().collect())
    }

    /// `claimed` as a sparse summary of its heaviest head's cut: that cut's trie with only the
    /// leaves it lacks or holds older replaced, sharing every other leaf, path, and hash. The
    /// closure law puts that cut below `claimed`, so the delta is complete; a claim it does not
    /// fit is built whole. Hashing it for a root then hashes the delta's paths alone.
    fn derive(&self, claimed: &OrdMap<[u8; 16], ActorClockLeaf>) -> ClockTree {
        let whole = || {
            claimed
                .values()
                .fold(ClockTree::default(), |tree, leaf| tree.with(leaf))
        };
        let Some(base) = claimed
            .values()
            .max_by_key(|leaf| leaf.terminal_height)
            .and_then(|head| self.cuts.get(&(head.actor, head.through_counter)))
            .and_then(|root| root.as_ref())
            .and_then(|root| self.contexts.get(root))
            .filter(|cut| cut.len() <= claimed.len())
        else {
            return whole();
        };
        let derived = claimed
            .values()
            .filter(|leaf| base.get(&leaf.actor) != Some(*leaf))
            .fold(base.clone(), |tree, leaf| tree.with(leaf));
        if derived.len() == claimed.len() {
            derived
        } else {
            whole()
        }
    }

    /// Whether `claimed` is downward closed over the cuts of the groups it names.
    fn closed(&self, claimed: &OrdMap<[u8; 16], ActorClockLeaf>) -> bool {
        let mut heads: Vec<&ActorClockLeaf> = claimed.values().collect();
        heads.sort_by_key(|leaf| std::cmp::Reverse(leaf.terminal_height));
        let mut covered: std::collections::HashMap<[u8; 16], u64> =
            std::collections::HashMap::with_capacity(claimed.len());
        let mut joined = std::collections::HashSet::new();
        let mut work = self.work.get();
        work.checks += 1;
        let closed = heads.into_iter().all(|head| {
            if covered
                .get(&head.actor)
                .is_some_and(|through| *through >= head.through_counter)
            {
                return true;
            }
            covered.insert(head.actor, head.through_counter);
            let Some(root) = self.cuts.get(&(head.actor, head.through_counter)) else {
                return false;
            };
            let Some(root) = root else {
                return true;
            };
            if !joined.insert(*root) {
                return true;
            }
            let Some(cut) = self.contexts.get(root) else {
                return false;
            };
            work.heads += 1;
            work.leaves += cut.len();
            cut.leaves().all(|leaf| {
                if claimed
                    .get(&leaf.actor)
                    .is_none_or(|bound| bound.through_counter < leaf.through_counter)
                {
                    return false;
                }
                let through = covered.entry(leaf.actor).or_insert(leaf.through_counter);
                *through = (*through).max(leaf.through_counter);
                true
            })
        });
        self.work.set(work);
        closed
    }

    /// The closure work spent so far, and the cut leaves stored.
    #[cfg(feature = "testkit")]
    #[cfg_attr(feature = "testkit", visibility::make(pub))]
    pub(super) fn work(&self) -> Work {
        Work {
            stored: self.contexts.values().map(ClockTree::len).sum(),
            ..self.work.get()
        }
    }

    /// Fold one applied group, authored against `claimed` digesting to `root`, into the clock.
    #[cfg_attr(feature = "testkit", visibility::make(pub))]
    pub(super) fn apply(
        &mut self,
        actor: &str,
        counter: &str,
        height: u64,
        root: Option<[u8; 32]>,
        claimed: &[ActorClockLeaf],
    ) {
        if !self.usable {
            return;
        }
        let (Some(actor), Ok(counter)) = (actor_bytes(actor), counter.parse::<u64>()) else {
            self.usable = false;
            return;
        };
        if let Some(root) = root {
            if !self.contexts.contains_key(&root) {
                let cut = claimed
                    .iter()
                    .fold(ClockTree::default(), |tree, leaf| tree.with(leaf));
                self.contexts.insert(root, cut);
            }
        }
        self.cuts.insert((actor, counter), root);
        self.heights.insert((actor, counter), height);
        let leaf = self.leaves.entry(actor).or_insert(ActorClockLeaf {
            actor,
            through_counter: counter,
            terminal_height: height,
        });
        if counter >= leaf.through_counter {
            leaf.through_counter = counter;
            leaf.terminal_height = height;
            self.tree.get_mut().1.push(*leaf);
        }
        self.root = OnceCell::new();
    }
}

/// Closure work: contexts checked, distinct head cuts joined, and cut leaves visited; `stored` is
/// the cut leaves the clock holds.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[cfg_attr(feature = "testkit", visibility::make(pub))]
pub(super) struct Work {
    pub checks: usize,
    pub heads: usize,
    pub leaves: usize,
    pub stored: usize,
}

/// The root a group authored against an empty clock commits to: what a field's first group, and
/// any group written before the author has applied anything, carries.
#[must_use]
pub fn empty_context_root(epoch: u64, lineage: &[u8; 32]) -> [u8; 32] {
    ContextClock::new(epoch).current_root(lineage)
}

/// Sixteen actor bytes from the hex spelling the wire decoder produces.
fn actor_bytes(actor: &str) -> Option<[u8; 16]> {
    if actor.len() != 32 {
        return None;
    }
    let mut out = [0u8; 16];
    for (at, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(actor.get(at * 2..at * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}
