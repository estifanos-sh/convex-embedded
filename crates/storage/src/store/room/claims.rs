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
    standing: BTreeMap<Claimed, Claim>,
    queued: BTreeSet<(String, Claimed)>,
    placed: BTreeMap<Open, u32>,
    open: BTreeSet<Open>,
}

/// docs/spec/sync/peers.yaml, Superseded
type Open = (CellKey, Author, u32);

impl Claims {
    #[must_use]
    pub fn holds(&self, claimed: &(Author, u32, CellKey)) -> bool {
        self.standing.contains_key(claimed)
    }

    /// docs/spec/sync/peers.yaml, Superseded
    pub fn open<'a>(&'a self, cell: &'a CellKey) -> impl Iterator<Item = (Author, u32)> + 'a {
        self.open
            .range((cell.clone(), Author::default(), 0)..)
            .take_while(move |(at, _, _)| at == cell)
            .map(|(_, author, turn)| (*author, *turn))
    }

    /// docs/spec/sync/peers.yaml, Superseded
    pub(crate) fn placed(&mut self, cell: &CellKey, author: Author, turn: u32) {
        let held = self.placed.entry((cell.clone(), author, turn)).or_default();
        *held = held.saturating_add(1);
        if *held == 1 && !self.standing.contains_key(&(author, turn, cell.clone())) {
            self.open.insert((cell.clone(), author, turn));
        }
    }

    /// docs/spec/sync/peers.yaml, Superseded
    pub(crate) fn left(&mut self, cell: &CellKey, author: Author, turn: u32) {
        let key = (cell.clone(), author, turn);
        let Some(held) = self.placed.get_mut(&key) else {
            return;
        };
        *held = held.saturating_sub(1);
        if *held == 0 {
            self.placed.remove(&key);
            self.open.remove(&key);
        }
    }

    fn freed(&mut self, (author, turn, cell): Claimed) {
        let key = (cell, author, turn);
        if self.placed.contains_key(&key) {
            self.open.insert(key);
        }
    }

    pub fn claim(&mut self, push: &str, claimed: Vec<(Author, u32, CellKey)>) {
        for key in claimed {
            self.open.remove(&(key.2.clone(), key.0, key.1));
            let claim = Claim::Queued {
                push: push.to_owned(),
            };
            if let Some(Claim::Queued { push: before }) = self.standing.insert(key.clone(), claim) {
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
                self.standing.remove(&key);
                self.freed(key);
            } else if let Some(claim) = self.standing.get_mut(&key) {
                *claim = Claim::Accepted;
            }
        }
    }

    pub(crate) fn unclaim(&mut self, (author, turn): (Author, u32)) {
        let claimed: Vec<Claimed> = self
            .standing
            .range((author, turn, CellKey::low())..)
            .map(|(key, _)| key)
            .take_while(|(by, at, _)| (*by, *at) == (author, turn))
            .cloned()
            .collect();
        for key in claimed {
            if let Some(Claim::Queued { push }) = self.standing.remove(&key) {
                self.queued.remove(&(push, key.clone()));
            }
            self.freed(key);
        }
    }

    pub fn clear(&mut self) {
        self.standing.clear();
        self.queued.clear();
        self.open = self.placed.keys().cloned().collect();
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.standing.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.standing.is_empty()
    }
}
