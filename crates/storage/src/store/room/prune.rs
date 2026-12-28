//! docs/spec/sync/peers.yaml, Forked, Kept, Room

use std::collections::BTreeSet;
use std::ops::Bound::{Excluded, Included};

use sequence::room::{FrameId, Header};

use super::frame::{Held, Principal, Snapshots, Stage};
use super::state::Room;

/// docs/spec/sync/peers.yaml, Forked
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pruned {
    Header,
    Gone,
}

impl Room {
    /// docs/spec/sync/peers.yaml, Forked, Room
    pub(super) fn forget(&mut self, id: FrameId) {
        if self.frames.get(&id).is_some_and(|held| held.standing > 0) {
            self.unplace(id);
        }
        let Some(held) = self.frames.remove(&id) else {
            return;
        };
        for reference in &held.header.references {
            self.unheld.remove(&(
                reference.depth,
                reference.digest,
                reference.author,
                id.author,
                id.turn,
            ));
        }
        let digest = held.header.digest;
        if let Some(cited) = self.cited.get_mut(&digest)
            && cited.frame == Some(id)
        {
            cited.frame = None;
            self.unnamed(&digest, true);
        }
        if let Some(record) = held.header.record() {
            self.records.remove(&(record, id));
            // docs/spec/sync/peers.yaml, Stands
            let least = self.naming(record).next();
            self.unsettled.extend(least);
        }
        for reference in &held.header.references {
            if let Some(cited) = self.cited.get_mut(&reference.digest) {
                cited.namers.remove(&id);
                self.uncite(&reference.digest);
            }
        }
        self.uncite(&digest);
        if held.stage.ahead() {
            self.ahead.remove(&held.anchor());
        }
    }

    pub(super) fn uncite(&mut self, digest: &[u8; 32]) {
        if self
            .cited
            .get(digest)
            .is_some_and(super::frame::Cited::is_idle)
        {
            self.cited.remove(digest);
        }
    }

    pub(super) fn settled(held: &Held) -> bool {
        usize::try_from(held.stage.settled()).is_ok_and(|settled| settled >= held.writes.len())
            || held
                .withdrawn
                .as_ref()
                .is_some_and(|units| held.writes.iter().all(|write| units.contains(write.unit())))
    }

    fn last(&self, id: FrameId) -> bool {
        self.frames
            .range((Excluded(id), Included(FrameId::last(id.author))))
            .next()
            .is_none()
    }

    fn named(&self, digest: &[u8; 32]) -> bool {
        self.cited.get(digest).is_some_and(|cited| {
            cited.namers.iter().any(|namer| {
                self.frames.get(namer).is_some_and(|held| {
                    held.stage.bodied()
                        && !self.gone(namer.author)
                        && !self.cut(namer.author, namer.turn)
                        && !Self::settled(held)
                })
            })
        })
    }

    /// docs/spec/sync/peers.yaml, Stands
    fn shadows(&self, id: FrameId) -> bool {
        self.frames
            .get(&id)
            .and_then(|held| held.header.record())
            .is_some_and(|record| {
                self.naming(record)
                    .any(|other| other != id && self.staged(other) == Some(Stage::Shadowed))
            })
    }

    /// docs/spec/sync/peers.yaml, Forked, Room, Stands
    pub fn prune(
        &mut self,
        landings: &mut dyn Snapshots,
        judge: &mut dyn FnMut(&Header, bool),
    ) -> Vec<(FrameId, Pruned)> {
        self.refuse();
        let mut pruned: Vec<(FrameId, Pruned)> = std::mem::take(&mut self.refused)
            .into_iter()
            .map(|id| (id, Pruned::Gone))
            .collect();
        while let Some(id) = self.unsettled.pop_first() {
            self.stand(id, landings);
            let Some(held) = self.frames.get(&id) else {
                continue;
            };
            let removed = self.gone(id.author);
            let decided = removed || self.cut(id.author, id.turn);
            let bodied = held.stage.bodied();
            let owes = match &held.principal {
                Principal::Owed => true,
                Principal::Unsigned(_) => id.author == self.me,
                Principal::Unnamed | Principal::Named => false,
            };
            if owes || !decided && bodied && !Self::settled(held) {
                continue;
            }
            judge(&held.header, bodied && !decided);
            let named: Vec<[u8; 32]> = held
                .header
                .references
                .iter()
                .map(|reference| reference.digest)
                .collect();
            if !removed && (self.last(id) || self.named(&held.header.digest) || self.shadows(id)) {
                if !bodied {
                    continue;
                }
                self.stage(id, Stage::Kept);
                if let Some(held) = self.frames.get_mut(&id) {
                    held.empty();
                    held.motions = Vec::new();
                    held.withdrawn = held.withdrawn.take().map(|_| BTreeSet::new());
                }
                pruned.push((id, Pruned::Header));
            } else {
                self.forget(id);
                pruned.push((id, Pruned::Gone));
            }
            for digest in named {
                if let Some(named) = self.cited.get(&digest).and_then(|cited| cited.frame) {
                    self.unsettled.insert(named);
                }
            }
        }
        pruned
    }
}
