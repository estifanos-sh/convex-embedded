//! docs/spec/sync/peers.yaml, Superseded

use std::collections::{BTreeMap, BTreeSet};

use sequence::room::Author;

use crate::room::CellKey;

/// docs/spec/sync/peers.yaml, Superseded
pub(crate) type Claimed = (Author, u32, CellKey);

/// docs/spec/sync/peers.yaml, Superseded
#[derive(Clone, Debug, PartialEq, Eq)]
enum Claim {
    Queued { push: String },
    Accepted,
}

/// docs/spec/sync/peers.yaml, Superseded
#[derive(Default)]
pub struct Claims {
    claims: BTreeMap<Claimed, Claim>,
    queued: BTreeSet<(String, Claimed)>,
}

impl Claims {
    #[must_use]
    pub fn holds(&self, claimed: &(Author, u32, CellKey)) -> bool {
        self.claims.contains_key(claimed)
    }

    pub fn claim(&mut self, push: &str, claimed: Vec<(Author, u32, CellKey)>) {
        for key in claimed {
            let claim = Claim::Queued {
                push: push.to_owned(),
            };
            if let Some(Claim::Queued { push: before }) = self.claims.insert(key.clone(), claim) {
                self.queued.remove(&(before, key.clone()));
            }
            self.queued.insert((push.to_owned(), key));
        }
    }

    pub fn settle(&mut self, push: &str, rejected: bool) {
        let settled: Vec<(String, Claimed)> = self
            .queued
            .range((push.to_owned(), (Author::default(), 0, CellKey::low()))..)
            .take_while(|(by, _)| by == push)
            .cloned()
            .collect();
        for entry in settled {
            self.queued.remove(&entry);
            let (_, key) = entry;
            if rejected {
                self.claims.remove(&key);
            } else if let Some(claim) = self.claims.get_mut(&key) {
                *claim = Claim::Accepted;
            }
        }
    }

    pub(crate) fn unclaim(&mut self, (author, turn): (Author, u32)) {
        let claimed: Vec<Claimed> = self
            .claims
            .range((author, turn, CellKey::low())..)
            .map(|(key, _)| key)
            .take_while(|(by, at, _)| (*by, *at) == (author, turn))
            .cloned()
            .collect();
        for key in claimed {
            if let Some(Claim::Queued { push }) = self.claims.remove(&key) {
                self.queued.remove(&(push, key));
            }
        }
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.claims.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.claims.is_empty()
    }
}
