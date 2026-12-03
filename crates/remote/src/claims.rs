//! Which token provider the replication session takes its tokens from
//! (docs/spec/sync/auth/claims.yaml). A store's clients each hold one provider; the session
//! authenticates as one of them, decided here from what the core is told: a client arrived, set its
//! source, was admitted or withdrawn, was shown or hidden, or left.

use std::collections::BTreeMap;

struct Claimant {
    /// The client replicates: only such a client's provider can authenticate the session.
    hosted: bool,
    /// The store holds the identity its source names.
    served: bool,
    set: Option<Set>,
    /// Its page is hidden: since the stamp at which it hid while it claimed, or 0 when it hid
    /// before it claimed (docs/spec/sync/auth/claims.yaml, Shown).
    hidden: Option<u64>,
}

/// Where a claim stands: one that can answer (set fresh, or its identity served) above every
/// other, then a visible claim above every hidden one, a hidden one by when it hid, then by rank
/// and the latest set.
type Rank = (bool, bool, u64, u8, u64);

#[derive(Clone, Copy)]
struct Set {
    /// The application set the source now, or the client held the session before its leader or
    /// worker was replaced.
    fresh: bool,
    /// When the source was set, among every set of every provider: the latest of a rank takes
    /// the session.
    stamp: u64,
}

impl Claimant {
    /// Where the claimant stands among the claims, while it can hold the session.
    fn rank(&self) -> Option<Rank> {
        let set = self.set.filter(|_| self.hosted)?;
        let rank = if set.fresh { 2 } else { u8::from(self.served) };
        Some((
            rank > 0,
            self.hidden.is_none(),
            self.hidden.unwrap_or(0),
            rank,
            set.stamp,
        ))
    }
}

/// The providers that can hold the session and how each claims it. A fresh set always takes it;
/// a source carried to a new leader takes it from no holder, or from a holder of no higher rank:
/// one whose identity the store holds (`served`) ranks above one whose identity it left, and
/// one whose identity it left never outranks a fresh or served claim, visible or not. Among
/// claims alike in that, a visible page's ranks above every hidden one, and the hidden one that
/// hid last ranks highest among them, so with every page hidden the latest holder keeps the
/// session.
#[derive(Default)]
pub struct Claims {
    claimants: BTreeMap<u32, Claimant>,
    /// The claimants that can hold the session, by rank and then stamp; the last holds it. A
    /// provider that replicates no session or set no source is never in it, so judging the
    /// holder or moving one claim costs a logarithm of the claims, never a walk of them.
    ranked: BTreeMap<Rank, u32>,
    stamps: u64,
    hosted: usize,
    /// Something the holder is judged from moved since `moved` was last asked.
    moved: bool,
    #[cfg(feature = "counters")]
    visits: u64,
}

impl Claims {
    pub fn arrive(&mut self, provider: u32, hosted: bool) {
        if hosted {
            self.hosted += 1;
        }
        let gone = self.claimants.insert(
            provider,
            Claimant {
                hosted,
                served: true,
                set: None,
                hidden: None,
            },
        );
        if let Some(gone) = gone {
            self.unrank(&gone);
        }
        self.moved = true;
    }

    /// The client of `provider` set its source. A carried source never lowers a claim it holds.
    pub fn set(&mut self, provider: u32, fresh: bool) {
        let Some(claimant) = self.claimants.get_mut(&provider) else {
            return;
        };
        if !fresh && claimant.set.is_some() {
            return;
        }
        if let Some(rank) = claimant.rank() {
            self.ranked.remove(&rank);
            #[cfg(feature = "counters")]
            {
                self.visits += 1;
            }
        }
        self.stamps += 1;
        claimant.set = Some(Set {
            fresh,
            stamp: self.stamps,
        });
        if let Some(rank) = claimant.rank() {
            self.ranked.insert(rank, provider);
            #[cfg(feature = "counters")]
            {
                self.visits += 1;
            }
        }
        self.moved = true;
    }

    /// Whether the store holds the identity `provider`'s source names, as its admission moved.
    pub fn serve(&mut self, provider: u32, served: bool) {
        let Some(claimant) = self.claimants.get_mut(&provider) else {
            return;
        };
        if claimant.served == served {
            return;
        }
        let before = claimant.rank();
        claimant.served = served;
        let after = claimant.rank();
        self.rerank(provider, before, after);
    }

    /// The page of `provider` was shown or hidden (docs/spec/sync/auth/claims.yaml, Shown):
    /// whether a hide was stamped, its claim then standing, or none where nothing moved, a page
    /// shown or hidden again keeping the stamp it holds.
    pub fn show(&mut self, provider: u32, visible: bool) -> Option<bool> {
        let claimant = self.claimants.get_mut(&provider)?;
        if claimant.hidden.is_none() == visible {
            return None;
        }
        let before = claimant.rank();
        let stamped = !visible && before.is_some();
        claimant.hidden = if visible {
            None
        } else if stamped {
            self.stamps += 1;
            Some(self.stamps)
        } else {
            Some(0)
        };
        let after = claimant.rank();
        self.rerank(provider, before, after);
        Some(stamped)
    }

    fn rerank(&mut self, provider: u32, before: Option<Rank>, after: Option<Rank>) {
        if before == after {
            return;
        }
        if let Some(rank) = before {
            self.ranked.remove(&rank);
            #[cfg(feature = "counters")]
            {
                self.visits += 1;
            }
        }
        if let Some(rank) = after {
            self.ranked.insert(rank, provider);
            #[cfg(feature = "counters")]
            {
                self.visits += 1;
            }
        }
        self.moved = true;
    }

    /// The client of `provider` left; whether it was the last that replicates.
    pub fn leave(&mut self, provider: u32) -> bool {
        let Some(gone) = self.claimants.remove(&provider) else {
            return false;
        };
        self.unrank(&gone);
        self.moved = true;
        gone.hosted && self.hosted == 0
    }

    fn unrank(&mut self, gone: &Claimant) {
        if gone.hosted {
            self.hosted -= 1;
        }
        if let Some(rank) = gone.rank() {
            self.ranked.remove(&rank);
            #[cfg(feature = "counters")]
            {
                self.visits += 1;
            }
        }
    }

    /// Whether a client arrived, set its source, was admitted or withdrawn, was shown or hidden,
    /// or left since the last time this was asked.
    pub fn moved(&mut self) -> bool {
        std::mem::take(&mut self.moved)
    }

    /// The provider the session takes its tokens from: of the replicating clients that set a
    /// source, the highest ranked (a fresh or served claim first, then a visible page's), the
    /// latest of a rank; none while no such client is left.
    pub fn holder(&mut self) -> Option<u32> {
        #[cfg(feature = "counters")]
        {
            self.visits += 1;
        }
        self.ranked.last_key_value().map(|(_, provider)| *provider)
    }

    /// The claims examined so far, which the scale gates count.
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn visits(&self) -> u64 {
        self.visits
    }
}
