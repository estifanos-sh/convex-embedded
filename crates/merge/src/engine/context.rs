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
//! The scope binds the epoch and not the field lineage. Lineage binding is the host's admission
//! guard over published contexts, which is component-side; here both the author and the resolver
//! are the same local engine, so what the root has to identify is which applied set the author saw.
//!
//! A context is also downward closed: every leaf's own context is below it, so one counter per
//! actor names the author's whole causal past, never a cut that skips an ancestor of a group it
//! holds. With the actor-chain law this is transitive. The check joins only the cut's heads —
//! leaves in descending height, skipping one a heavier head's cut already covers — so its work is
//! the sum of the heads' cut sizes. `packages/embedded/src/merge/clock.ts` is the same law.

use std::cell::OnceCell;

use imbl::{HashMap, OrdMap};

use crate::checkpoint::{actor_clock_root, context_digest, ActorClockLeaf, CausalScope};

/// What a recognized root resolves to.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Context {
    /// The author had applied exactly what this engine has applied.
    pub(super) prefix_closed: bool,
    /// How many groups the clock had applied when this was resolved: a sibling promoted since
    /// invalidates the full-prefix shortcut.
    pub(super) applied: usize,
    /// The greatest terminal height among the leaves.
    pub(super) maximum_height: u64,
}

#[derive(Clone)]
pub(super) struct ContextClock {
    scope: CausalScope,
    leaves: OrdMap<[u8; 16], ActorClockLeaf>,
    /// The height every applied group was placed at, by actor and counter.
    heights: HashMap<([u8; 16], u64), u64>,
    /// The context every applied group was authored against. A group authored on this whole clock
    /// shares its map, so a single-writer history stores no cut of its own.
    cuts: HashMap<([u8; 16], u64), OrdMap<[u8; 16], ActorClockLeaf>>,
    /// Derived from `leaves` when first asked for: a root is 129 hashes, and a clock that only
    /// ever applies never needs one.
    root: OnceCell<[u8; 32]>,
    /// Cleared by a group whose actor is not a wire identity, because the clock cannot hold it and
    /// a root derived without it would name a set this engine does not actually have.
    usable: bool,
}

impl ContextClock {
    pub(super) fn new(epoch: u64) -> Self {
        let scope = CausalScope {
            lineage_key: [0u8; 32],
            epoch,
        };
        Self {
            scope,
            leaves: OrdMap::new(),
            heights: HashMap::new(),
            cuts: HashMap::new(),
            root: OnceCell::new(),
            usable: true,
        }
    }

    fn current_root(&self) -> [u8; 32] {
        *self.root.get_or_init(|| digest(&self.scope, &self.leaves))
    }

    /// Resolve the context a group claims: its leaves must all be applied at the heights they
    /// name and, when `verify` is set, digest to `root`. A group replayed from frames this replica
    /// already verified once skips the digest; its placement still comes from the leaves.
    pub(super) fn resolve(
        &self,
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
        if verify {
            let derived = if prefix_closed {
                self.current_root()
            } else {
                digest(&self.scope, &leaves)
            };
            if derived != *root {
                return None;
            }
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
    pub(super) fn root(&self) -> Option<[u8; 32]> {
        self.usable.then(|| self.current_root())
    }

    /// The leaves that root digests, sorted by actor.
    pub(super) fn leaves(&self) -> Option<Vec<ActorClockLeaf>> {
        self.usable.then(|| self.leaves.values().copied().collect())
    }

    /// Whether `claimed` is downward closed over the cuts of the groups it names.
    fn closed(&self, claimed: &OrdMap<[u8; 16], ActorClockLeaf>) -> bool {
        let mut heads: Vec<&ActorClockLeaf> = claimed.values().collect();
        heads.sort_by(|left, right| right.terminal_height.cmp(&left.terminal_height));
        let mut covered: std::collections::HashMap<[u8; 16], u64> =
            std::collections::HashMap::with_capacity(claimed.len());
        for head in heads {
            if covered
                .get(&head.actor)
                .is_some_and(|through| *through >= head.through_counter)
            {
                continue;
            }
            let Some(cut) = self.cuts.get(&(head.actor, head.through_counter)) else {
                return false;
            };
            covered.insert(head.actor, head.through_counter);
            for leaf in cut.values() {
                if claimed
                    .get(&leaf.actor)
                    .is_none_or(|bound| bound.through_counter < leaf.through_counter)
                {
                    return false;
                }
                let through = covered.entry(leaf.actor).or_insert(leaf.through_counter);
                *through = (*through).max(leaf.through_counter);
            }
        }
        true
    }

    /// Fold one applied group, authored against `claimed`, into the clock.
    pub(super) fn apply(
        &mut self,
        actor: &str,
        counter: &str,
        height: u64,
        claimed: &[ActorClockLeaf],
    ) {
        if !self.usable {
            return;
        }
        let (Some(actor), Ok(counter)) = (actor_bytes(actor), counter.parse::<u64>()) else {
            self.usable = false;
            return;
        };
        let cut = if self.leaves.values().eq(claimed.iter()) {
            self.leaves.clone()
        } else {
            claimed.iter().map(|leaf| (leaf.actor, *leaf)).collect()
        };
        self.cuts.insert((actor, counter), cut);
        self.heights.insert((actor, counter), height);
        let leaf = self.leaves.entry(actor).or_insert(ActorClockLeaf {
            actor,
            through_counter: counter,
            terminal_height: height,
        });
        if counter >= leaf.through_counter {
            leaf.through_counter = counter;
            leaf.terminal_height = height;
        }
        self.root = OnceCell::new();
    }
}

/// The root a group authored against an empty clock commits to: what a field's first group, and
/// any group written before the author has applied anything, carries.
#[must_use]
pub fn empty_context_root(epoch: u64) -> [u8; 32] {
    ContextClock::new(epoch).current_root()
}

fn digest(scope: &CausalScope, leaves: &OrdMap<[u8; 16], ActorClockLeaf>) -> [u8; 32] {
    let leaves: Vec<ActorClockLeaf> = leaves.values().copied().collect();
    let clock = actor_clock_root(&leaves).expect("a map keyed by actor cannot repeat one");
    context_digest(scope, &clock)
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
