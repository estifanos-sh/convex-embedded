//! docs/spec/sync/auth/claims.yaml, Holder, Fresh, Latest, Shown

use std::collections::BTreeMap;

struct Claimant {
    /// docs/spec/sync/auth/claims.yaml, Holder, Fresh
    hosted: bool,
    /// docs/spec/sync/auth/claims.yaml, Holder, Fresh
    served: bool,
    set: Option<Set>,
    /// docs/spec/sync/auth/claims.yaml, Shown
    hidden: Option<u64>,
}

/// docs/spec/sync/auth/claims.yaml, Fresh, Shown, Latest
type Rank = (bool, bool, u64, u8, u64);

#[derive(Clone, Copy)]
struct Set {
    /// docs/spec/sync/auth/claims.yaml, Fresh
    fresh: bool,
    /// docs/spec/sync/auth/claims.yaml, Latest
    stamp: u64,
}

impl Claimant {
    /// docs/spec/sync/auth/claims.yaml, Fresh, Shown, Latest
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

/// docs/spec/sync/auth/claims.yaml, Holder, Fresh, Latest, Shown
#[derive(Default)]
pub struct Claims {
    claimants: BTreeMap<u32, Claimant>,
    /// docs/spec/sync/auth/claims.yaml, Latest
    ranked: BTreeMap<Rank, u32>,
    stamps: u64,
    hosted: usize,
    /// docs/spec/sync/auth/claims.yaml, Holder, Fresh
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

    /// docs/spec/sync/auth/claims.yaml, Fresh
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

    /// docs/spec/sync/auth/claims.yaml, Fresh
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

    /// docs/spec/sync/auth/claims.yaml, Shown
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

    /// docs/spec/sync/auth/claims.yaml, Holder, Fresh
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

    /// docs/spec/sync/auth/claims.yaml, Holder, Fresh
    pub fn moved(&mut self) -> bool {
        std::mem::take(&mut self.moved)
    }

    /// docs/spec/sync/auth/claims.yaml, Holder, Fresh, Shown
    pub fn holder(&mut self) -> Option<u32> {
        #[cfg(feature = "counters")]
        {
            self.visits += 1;
        }
        self.ranked.last_key_value().map(|(_, provider)| *provider)
    }

    /// docs/spec/sync/link.yaml, Counted
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn visits(&self) -> u64 {
        self.visits
    }
}
