//! The actor clock a causal-context root resolves against.
//!
//! A production group commits to one engine-derived context root rather than a dependency list
//! (`protocol/crdt/v1/AUTHORING.md`), and a recognized root resolves only to an actor clock and its
//! derived maximum height (`protocol/crdt/v1/DESIGN.md`). This is that resolution, on the receiving
//! side: the engine keeps the clock over what it has applied, and every clock it passes through is
//! remembered by its digest. A group authored against a clock this engine has held therefore names
//! a prefix of the delivery and a height, and one authored against anything else names nothing.
//!
//! The scope binds the epoch and not the field lineage. Lineage binding is the host's admission
//! guard over published contexts, which is component-side; here both the author and the resolver
//! are the same local engine, so what the root has to identify is which applied set the author saw.

use std::collections::{BTreeMap, HashMap};

use crate::checkpoint::{actor_clock_root, context_digest, ActorClockLeaf, CausalScope};

/// What a recognized root resolves to.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Context {
    /// How many delivered groups the author had applied.
    pub(super) applied: usize,
    /// The greatest terminal height among them.
    pub(super) maximum_height: u64,
}

#[derive(Clone)]
pub(super) struct ContextClock {
    scope: CausalScope,
    leaves: BTreeMap<[u8; 16], ActorClockLeaf>,
    known: HashMap<[u8; 32], Context>,
    applied: usize,
    root: [u8; 32],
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
        let root = digest(&scope, &BTreeMap::new());
        let mut known = HashMap::new();
        known.insert(
            root,
            Context {
                applied: 0,
                maximum_height: 0,
            },
        );
        Self {
            scope,
            leaves: BTreeMap::new(),
            known,
            applied: 0,
            root,
            usable: true,
        }
    }

    pub(super) fn resolve(&self, root: &[u8; 32]) -> Option<Context> {
        if !self.usable {
            return None;
        }
        self.known.get(root).copied()
    }

    /// The root a group authored against this engine's current state commits to.
    pub(super) fn root(&self) -> Option<[u8; 32]> {
        self.usable.then_some(self.root)
    }

    /// Fold one applied group into the clock and remember the context it produces.
    pub(super) fn apply(&mut self, actor: &str, counter: &str, height: u64) {
        if !self.usable {
            return;
        }
        let (Some(actor), Ok(counter)) = (actor_bytes(actor), counter.parse::<u64>()) else {
            self.usable = false;
            return;
        };
        let leaf = self.leaves.entry(actor).or_insert(ActorClockLeaf {
            actor,
            through_counter: counter,
            terminal_height: height,
        });
        if counter >= leaf.through_counter {
            leaf.through_counter = counter;
            leaf.terminal_height = height;
        }
        self.applied += 1;
        self.root = digest(&self.scope, &self.leaves);
        let maximum_height = self
            .leaves
            .values()
            .map(|leaf| leaf.terminal_height)
            .max()
            .unwrap_or(0);
        // The earliest set that produced this clock keeps the mapping: a clock summarises an actor
        // by its greatest counter, so a delivery that skipped one can reach a clock it has already
        // been at, and the smaller set is the one every replica agrees on.
        self.known.entry(self.root).or_insert(Context {
            applied: self.applied,
            maximum_height,
        });
    }
}

fn digest(scope: &CausalScope, leaves: &BTreeMap<[u8; 16], ActorClockLeaf>) -> [u8; 32] {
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
