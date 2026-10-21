//! Which token provider the replication session takes its tokens from (docs/laws/identity.md,
//! the session of a store several clients share). A store's clients each hold one provider; the
//! session authenticates as one of them, decided here from what the core is told: a client
//! arrived, set its source, or left.

use std::collections::BTreeMap;

struct Claimant {
    /// The client replicates: only such a client's provider can authenticate the session.
    hosted: bool,
    set: Option<Set>,
}

#[derive(Clone, Copy)]
struct Set {
    /// The application set the source now, or the client held the session before its leader or
    /// worker was replaced.
    fresh: bool,
    /// The fresh sets before it, which order claims of one rank: the latest takes the session.
    order: u64,
}

/// The providers that can hold the session and how each claims it. A fresh set always takes it;
/// a source carried to a new leader takes it from no holder, or from a holder of no higher rank:
/// one whose identity the store holds (`served`) ranks above one whose identity it left.
#[derive(Default)]
pub struct Claims {
    claimants: BTreeMap<u32, Claimant>,
    fresh: u64,
    /// Something the holder is judged from moved since `holder` last ran.
    moved: bool,
}

impl Claims {
    pub fn arrive(&mut self, provider: u32, hosted: bool) {
        self.claimants
            .insert(provider, Claimant { hosted, set: None });
        self.moved = true;
    }

    /// The client of `provider` set its source. A carried source never lowers a claim it holds.
    pub fn set(&mut self, provider: u32, fresh: bool) {
        let Some(claimant) = self.claimants.get_mut(&provider) else {
            return;
        };
        if fresh {
            self.fresh = self.fresh.wrapping_add(1);
            claimant.set = Some(Set {
                fresh,
                order: self.fresh,
            });
        } else if claimant.set.is_none() {
            claimant.set = Some(Set {
                fresh,
                order: self.fresh,
            });
        }
        self.moved = true;
    }

    /// The client of `provider` left; whether it was the last that replicates.
    pub fn leave(&mut self, provider: u32) -> bool {
        let Some(gone) = self.claimants.remove(&provider) else {
            return false;
        };
        self.moved = true;
        gone.hosted && !self.claimants.values().any(|claimant| claimant.hosted)
    }

    /// Whether a client arrived, set its source or left since the last time this was asked.
    pub fn moved(&mut self) -> bool {
        std::mem::take(&mut self.moved)
    }

    /// The provider the session takes its tokens from: of the replicating clients that set a
    /// source, the highest ranked, the latest of a rank; none while no such client is left.
    pub fn holder(&self, served: &mut dyn FnMut(u32) -> bool) -> Option<u32> {
        self.claimants
            .iter()
            .filter(|(_, claimant)| claimant.hosted)
            .filter_map(|(provider, claimant)| {
                let set = claimant.set?;
                let rank = if set.fresh {
                    2
                } else {
                    u8::from(served(*provider))
                };
                Some(((rank, set.order), *provider))
            })
            .max_by_key(|(rank, _)| *rank)
            .map(|(_, provider)| provider)
    }
}
