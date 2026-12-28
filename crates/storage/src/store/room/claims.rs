//! docs/spec/sync/peers.yaml, Superseded

use std::collections::{BTreeMap, BTreeSet};

use sequence::room::FrameId;

use super::key::CellKey;

pub(super) type Foreign = (FrameId, CellKey);

/// docs/spec/sync/peers.yaml, Superseded
enum Claim {
    Queued { push: String },
    Accepted,
}

struct Taken {
    standing: u32,
    claim: Claim,
}

/// docs/spec/sync/peers.yaml, Superseded
#[derive(Default)]
pub struct Claims {
    open: BTreeMap<(CellKey, FrameId), u32>,
    claimed: BTreeMap<Foreign, Taken>,
    queued: BTreeSet<(String, Foreign)>,
}

impl Claims {
    /// docs/spec/sync/peers.yaml, Superseded
    pub(super) fn open<'a>(&'a self, cell: &'a CellKey) -> impl Iterator<Item = FrameId> + 'a {
        self.open
            .range((cell.clone(), FrameId::default())..)
            .map(|(key, _)| key)
            .take_while(move |(at, _)| at == cell)
            .map(|(_, id)| *id)
    }

    /// docs/spec/sync/peers.yaml, Superseded
    pub(super) fn placed(&mut self, cell: &CellKey, id: FrameId) {
        let standing = match self.claimed.get_mut(&(id, cell.clone())) {
            Some(taken) => &mut taken.standing,
            None => self.open.entry((cell.clone(), id)).or_default(),
        };
        *standing = standing.saturating_add(1);
    }

    /// docs/spec/sync/peers.yaml, Superseded
    pub(super) fn left(&mut self, cell: &CellKey, id: FrameId) {
        if let Some(taken) = self.claimed.get_mut(&(id, cell.clone())) {
            taken.standing = taken.standing.saturating_sub(1);
            return;
        }
        let key = (cell.clone(), id);
        if let Some(standing) = self.open.get_mut(&key) {
            *standing = standing.saturating_sub(1);
            if *standing == 0 {
                self.open.remove(&key);
            }
        }
    }

    pub(super) fn claim(&mut self, push: &str, claimed: Vec<Foreign>) {
        for key in claimed {
            let standing = self.open.remove(&(key.1.clone(), key.0)).unwrap_or(0);
            let taken = self.claimed.entry(key.clone()).or_insert(Taken {
                standing,
                claim: Claim::Accepted,
            });
            let queued = Claim::Queued {
                push: push.to_owned(),
            };
            if let Claim::Queued { push: before } = std::mem::replace(&mut taken.claim, queued) {
                self.queued.remove(&(before, key.clone()));
            }
            self.queued.insert((push.to_owned(), key));
        }
    }

    pub fn settle(&mut self, push: &str, rejected: bool) {
        let settled: Vec<(String, Foreign)> = self
            .queued
            .range((push.to_owned(), (FrameId::default(), CellKey::low()))..)
            .take_while(|(by, _)| by == push)
            .cloned()
            .collect();
        for entry in settled {
            self.queued.remove(&entry);
            let (_, key) = entry;
            if rejected {
                self.release(key);
            } else if let Some(taken) = self.claimed.get_mut(&key) {
                taken.claim = Claim::Accepted;
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Superseded
    fn release(&mut self, key: Foreign) {
        if let Some(taken) = self.claimed.remove(&key)
            && taken.standing > 0
        {
            self.open.insert((key.1, key.0), taken.standing);
        }
    }

    /// docs/spec/sync/peers.yaml, Superseded
    pub(super) fn unclaim(&mut self, id: FrameId) {
        let claimed: Vec<Foreign> = self
            .claimed
            .range((id, CellKey::low())..)
            .map(|(key, _)| key)
            .take_while(|(by, _)| *by == id)
            .cloned()
            .collect();
        for key in claimed {
            if let Some(Claim::Queued { push }) = self.claimed.get(&key).map(|taken| &taken.claim) {
                self.queued.remove(&(push.clone(), key.clone()));
            }
            self.release(key);
        }
    }

    pub fn clear(&mut self) {
        self.queued.clear();
        let claimed = std::mem::take(&mut self.claimed);
        self.open.extend(
            claimed
                .into_iter()
                .filter(|(_, taken)| taken.standing > 0)
                .map(|((id, cell), taken)| ((cell, id), taken.standing)),
        );
    }
}
