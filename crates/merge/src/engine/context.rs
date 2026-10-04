//! The actor clock a causal-context root resolves against.
//!
//! A group commits to the actor clock its author had applied: one leaf per actor, digested into the
//! root its prelude carries. The frame does not carry that clock. It carries a witness: a base the
//! receiver already holds — nothing, or a group of the context's own past, whose context it
//! interned when it placed that group — and the actors the context holds past it. The receiver
//! rebuilds the clock from the base's trie with only those actors' leaves replaced, so the work is
//! the changes and their paths, never the clock's width. Resolving never depends on this engine
//! having passed through the same clock in its own delivery order: concurrent authors never do.
//! A leaf's height is this engine's own placement of the group it names, so an author can only
//! name work that exists, at the height every replica agrees on.
//!
//! The scope binds the epoch and the lineage the group's frame names, so a context proven for one
//! field never resolves for another.
//!
//! A context is also downward closed: every leaf's own context is below it, so one counter per
//! actor names the author's whole causal past. The base is closed by construction (an interned
//! cut is closed, and so is a group added to it), so only each change's own cut is checked, and a
//! check walks only the subtrees the two tries do not share. Changes authored on one clock share
//! one cut, which is checked once. `packages/embedded/src/merge/clock.ts` is the same law.

use std::cell::{Cell, OnceCell, RefCell};

use imbl::OrdMap;

use crate::hash::PersistentMap as HashMap;

use super::clock_tree::ClockTree;
use crate::checkpoint::{context_digest, ActorClockLeaf, CausalScope, ClockRoot};
use crate::witness::{Base, Change, Witness};

/// What a recognized root resolves to.
#[derive(Clone)]
#[cfg_attr(feature = "testkit", visibility::make(pub))]
pub(super) struct Context {
    /// The author had applied exactly what this engine has applied.
    pub prefix_closed: bool,
    /// How many groups the clock had applied when this was resolved: a sibling promoted since
    /// invalidates the full-prefix shortcut.
    pub applied: usize,
    /// The greatest terminal height among the leaves.
    pub maximum_height: u64,
    /// The context itself, shared with every group authored on it.
    pub tree: ClockTree,
}

/// Why a witness does not resolve to the root its frame carries.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "testkit", visibility::make(pub))]
pub(super) enum Unresolved {
    /// The witness spells a change its base already holds: one context, two spellings.
    NonCanonical,
    /// The rebuilt context does not digest to the root, or is not downward closed.
    Mismatch,
    /// The witness names a group an installed image placed whose height or cut this clock has
    /// not been told: the group waits until it is.
    Unknown,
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
    /// Each distinct authored context by its root, held as a trie that shares every leaf and path
    /// it did not change with the base it was rebuilt from.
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
    digests: Cell<usize>,
    /// Each actor's counter at the cut an installed image placed: every group of that actor
    /// through it is placed, whether or not this clock knows its height and cut.
    installed: OrdMap<[u8; 16], u64>,
}

/// A placed group's fact and, when it stood on one, its context as a store files it: the root, its
/// trie's summary, and every branch body.
pub(super) type Exported = (
    crate::image::Fact,
    Option<([u8; 32], Vec<u8>, Vec<Vec<u8>>)>,
);

impl ContextClock {
    #[must_use]
    #[cfg_attr(feature = "testkit", visibility::make(pub))]
    pub(super) fn new(epoch: u64) -> Self {
        Self {
            epoch,
            leaves: OrdMap::new(),
            heights: HashMap::default(),
            cuts: HashMap::default(),
            contexts: HashMap::default(),
            work: Cell::new(Work::default()),
            tree: RefCell::new((ClockTree::default(), Vec::new())),
            root: OnceCell::new(),
            usable: true,
            digests: Cell::new(0),
            installed: OrdMap::new(),
        }
    }

    /// Place the cut an image names: each actor's latest group, with its height and the root of
    /// the context it stood on, as the clock's leaves.
    pub(super) fn install(&mut self, facts: &[crate::image::Fact]) {
        for fact in facts {
            self.installed.insert(fact.actor, fact.counter);
            self.apply_fact(fact);
        }
    }

    /// Learn the height and cut of a placed group, so a witness naming it resolves.
    pub(super) fn learn(&mut self, fact: &crate::image::Fact) {
        if !self.heights.contains_key(&(fact.actor, fact.counter)) {
            self.apply_fact(fact);
        }
    }

    fn apply_fact(&mut self, fact: &crate::image::Fact) {
        self.cuts.insert((fact.actor, fact.counter), fact.cut);
        self.heights.insert((fact.actor, fact.counter), fact.height);
        let leaf = self.leaves.entry(fact.actor).or_insert(ActorClockLeaf {
            actor: fact.actor,
            through_counter: fact.counter,
            terminal_height: fact.height,
        });
        if fact.counter >= leaf.through_counter {
            leaf.through_counter = fact.counter;
            leaf.terminal_height = fact.height;
            self.tree.get_mut().1.push(*leaf);
        }
        self.root = OnceCell::new();
    }

    /// The fact of the placed group `actor:counter` and, when it stood on one, the context it stood
    /// on as a store files it (its root, its trie's summary and branch bodies); `None` when this
    /// clock never placed it or holds its context only as a root.
    pub(super) fn exported(&self, actor: [u8; 16], counter: u64) -> Option<Exported> {
        let height = *self.heights.get(&(actor, counter))?;
        let cut = *self.cuts.get(&(actor, counter))?;
        let context = match cut {
            None => None,
            Some(root) => {
                let (summary, bodies) = self.contexts.get(&root)?.stored_form()?;
                Some((root, summary, bodies))
            }
        };
        let fact = crate::image::Fact {
            actor,
            counter,
            height,
            cut,
        };
        Some((fact, context))
    }

    /// Intern the context `root` names, its trie as the deployment filed it.
    pub(super) fn intern(&mut self, root: [u8; 32], tree: ClockTree) {
        self.contexts.entry(root).or_insert(tree);
    }

    /// Whether the group `actor:counter` lies below the cut an installed image placed.
    pub(super) fn installed(&self, actor: &[u8; 16], counter: u64) -> bool {
        self.installed
            .get(actor)
            .is_some_and(|through| counter <= *through)
    }

    /// `Unknown` for a group below the installed cut whose facts are not held, else `Mismatch`.
    fn missing(&self, actor: [u8; 16], counter: u64) -> Unresolved {
        if self.installed(&actor, counter) {
            Unresolved::Unknown
        } else {
            Unresolved::Mismatch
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

    /// The leaf of the placed group `actor:counter`.
    fn leaf(&self, actor: [u8; 16], counter: u64) -> Option<ActorClockLeaf> {
        self.heights
            .get(&(actor, counter))
            .map(|height| ActorClockLeaf {
                actor,
                through_counter: counter,
                terminal_height: *height,
            })
    }

    /// The context the placed group `actor:counter` was authored on, with that group added.
    fn downset(&self, actor: [u8; 16], counter: u64) -> Option<ClockTree> {
        let leaf = self.leaf(actor, counter)?;
        let cut = match self.cuts.get(&(actor, counter))? {
            None => ClockTree::default(),
            Some(root) => self.contexts.get(root)?.clone(),
        };
        Some(cut.with(&leaf))
    }

    /// The groups a witness names, as `actor:counter`: what a group waits on before it resolves.
    pub(super) fn named(witness: &Witness) -> impl Iterator<Item = ([u8; 16], u64)> + '_ {
        witness.base_group().into_iter().chain(
            witness
                .changes
                .iter()
                .map(|change| (change.actor, change.counter)),
        )
    }

    /// Rebuild the context `witness` describes and resolve it against `root`: every group it
    /// names placed, each change past its base, the result downward closed and, when `verify` is
    /// set, digesting to `root`. A group replayed from frames this replica already verified once
    /// skips the digest; its placement still comes from the rebuilt context.
    ///
    /// A resolved context is interned by its root. A root already interned is checked by
    /// comparing tries, which shares what they share, and hashes nothing.
    #[cfg_attr(feature = "testkit", visibility::make(pub))]
    pub(super) fn resolve(
        &mut self,
        lineage: &[u8; 32],
        root: &[u8; 32],
        witness: &Witness,
        verify: bool,
    ) -> Result<Context, Unresolved> {
        if !self.usable {
            return Err(Unresolved::Mismatch);
        }
        let mut work = self.work.get();
        work.checks += 1;
        let base = match witness.base {
            Base::Empty => ClockTree::default(),
            Base::Group(_) => {
                let (actor, counter) = witness.base_group().ok_or(Unresolved::Mismatch)?;
                self.downset(actor, counter)
                    .ok_or_else(|| self.missing(actor, counter))?
            }
        };
        let mut tree = base.clone();
        for Change { actor, counter } in &witness.changes {
            if base
                .get(actor)
                .is_some_and(|held| held.through_counter >= *counter)
            {
                return Err(Unresolved::NonCanonical);
            }
            let leaf = self
                .leaf(*actor, *counter)
                .ok_or_else(|| self.missing(*actor, *counter))?;
            tree = tree.with(&leaf);
        }
        let mut heads: Vec<ActorClockLeaf> = witness
            .changes
            .iter()
            .filter_map(|change| self.leaf(change.actor, change.counter))
            .collect();
        heads.sort_by_key(|leaf| std::cmp::Reverse(leaf.terminal_height));
        let mut joined = crate::hash::HashSet::default();
        for head in &heads {
            let Some(cut) = self.cuts.get(&(head.actor, head.through_counter)) else {
                return Err(self.missing(head.actor, head.through_counter));
            };
            let Some(cut) = cut else {
                continue;
            };
            if !joined.insert(*cut) {
                continue;
            }
            let held = self
                .contexts
                .get(cut)
                .ok_or_else(|| self.missing(head.actor, head.through_counter))?;
            work.heads += 1;
            if !held.within(&tree, &mut work.leaves) {
                self.work.set(work);
                return Err(Unresolved::Mismatch);
            }
        }
        // Every leaf names a group this clock placed, so the context is pointwise below the clock
        // and equal to it exactly when their sizes and counter totals agree.
        let current = self.current_tree();
        let prefix_closed = tree.len() == current.len() && tree.total() == current.total();
        self.work.set(work);
        if let Some(interned) = self.contexts.get(root) {
            let mut compared = 0;
            if !interned.same(&tree, &mut compared) {
                return Err(Unresolved::Mismatch);
            }
            tree = interned.clone();
        } else {
            if verify {
                let derived = if prefix_closed {
                    self.current_root(lineage)
                } else {
                    self.digests.set(self.digests.get() + 1);
                    context_digest(&self.scope(lineage), &tree.root())
                };
                if derived != *root {
                    return Err(Unresolved::Mismatch);
                }
            }
            self.contexts.insert(*root, tree.clone());
        }
        Ok(Context {
            prefix_closed,
            applied: self.heights.len(),
            maximum_height: tree.maximum(),
            tree,
        })
    }

    /// The root a group authored against this engine's current state commits to.
    pub(super) fn root(&self, lineage: &[u8; 32]) -> Option<[u8; 32]> {
        self.usable.then(|| self.current_root(lineage))
    }

    /// The witness a group `actor` authors on this whole clock carries: against whichever base
    /// leaves the fewest changes — the author's own previous group, the group placed highest, or
    /// nothing — counted by walking only what the candidate's trie does not share with the clock.
    pub(super) fn witness(&self, actor: &[u8; 16]) -> Option<Witness> {
        if !self.usable {
            return None;
        }
        let current = self.current_tree();
        let mut best: Option<Witness> = None;
        let mut limit = current.len();
        let own = self
            .leaves
            .get(actor)
            .map(|leaf| (leaf.actor, leaf.through_counter));
        let highest = current
            .highest()
            .map(|leaf| (leaf.actor, leaf.through_counter));
        for (actor, counter) in own.into_iter().chain(highest) {
            let Some(base) = self.downset(actor, counter) else {
                continue;
            };
            let Some(changes) = current.changes(&base, limit) else {
                continue;
            };
            if best.is_some() && changes.len() >= limit {
                continue;
            }
            limit = changes.len();
            let mut id = [0u8; 24];
            id[..16].copy_from_slice(&actor);
            id[16..].copy_from_slice(&counter.to_be_bytes());
            best = Some(Witness {
                base: Base::Group(id),
                changes: changes.iter().map(Change::of).collect(),
            });
        }
        Some(best.unwrap_or_else(|| Witness {
            base: Base::Empty,
            changes: current.leaves().map(Change::of).collect(),
        }))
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

    /// Fold one applied group, authored against the context `root` names, into the clock. A rooted
    /// group's context was interned when it resolved.
    #[cfg_attr(feature = "testkit", visibility::make(pub))]
    pub(super) fn apply(
        &mut self,
        actor: &str,
        counter: &str,
        height: u64,
        root: Option<[u8; 32]>,
    ) {
        if !self.usable {
            return;
        }
        let (Some(actor), Ok(counter)) = (actor_bytes(actor), counter.parse::<u64>()) else {
            self.usable = false;
            return;
        };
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

/// Closure work: contexts resolved, distinct head cuts checked, and trie nodes those checks
/// compared; `stored` is the cut leaves the clock holds.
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

/// Each group's context root digested for `lineage` (or the group's own) at `epoch` instead, for
/// groups of one field and epoch in the order they were placed: what carrying a history into a
/// restored epoch rewrites. A group's context is rebuilt from its witness against the groups
/// before it, and must resolve to the root it carries, so a root its witness does not reproduce is
/// refused, not laundered into one that resolves.
pub fn rescoped_roots(
    groups: &[crate::protocol::Group],
    lineage: Option<[u8; 32]>,
    epoch: u64,
) -> Result<Vec<[u8; 32]>, super::Refusal> {
    let Some(first) = groups.first() else {
        return Ok(Vec::new());
    };
    let mut clock = ContextClock::new(
        first
            .epoch
            .parse()
            .map_err(|_| super::Refusal::ForeignEpoch)?,
    );
    groups
        .iter()
        .map(|group| {
            let root = group.context_root.ok_or(super::Refusal::ContextMismatch)?;
            let context = clock
                .resolve(&group.lineage, &root, &group.witness, true)
                .map_err(|unresolved| match unresolved {
                    Unresolved::NonCanonical => super::Refusal::NonCanonical,
                    Unresolved::Mismatch | Unresolved::Unknown => super::Refusal::ContextMismatch,
                })?;
            clock.apply(
                &group.actor_id,
                &group.counter,
                context.maximum_height + 1,
                Some(root),
            );
            Ok(context_digest(
                &CausalScope {
                    lineage_key: lineage.unwrap_or(group.lineage),
                    epoch,
                },
                &context.tree.root(),
            ))
        })
        .collect()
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
