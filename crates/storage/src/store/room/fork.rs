//! docs/spec/sync/peers.yaml, Forked, Checked, Observed

use std::collections::BTreeSet;

use sequence::room::{self, Author, FrameId, Header};

use super::frame::Stage;
use super::state::Room;
use super::work::{CONVICTED, REPORTED, count};

/// docs/spec/sync/peers.yaml, Forked
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proof {
    pub first: (Header, [u8; 64]),
    pub second: (Header, [u8; 64]),
}

impl Proof {
    #[must_use]
    pub fn cut(&self) -> Option<FrameId> {
        let (first, second) = (&self.first.0, &self.second.0);
        let forked = first.author == second.author
            && if first.turn == second.turn {
                first.digest != second.digest
            } else {
                first.turn.checked_add(1) == Some(second.turn) && second.chain != first.chained()
            };
        forked.then_some(FrameId::new(first.author, first.turn))
    }
}

/// docs/spec/sync/peers.yaml, Forked
#[derive(Clone, Debug)]
pub(super) enum Conviction {
    Cut { from: u32 },
    Proved { proof: Box<Proof>, from: u32 },
}

impl Conviction {
    pub(super) const fn from(&self) -> u32 {
        match self {
            Self::Cut { from } | Self::Proved { from, .. } => *from,
        }
    }
}

impl Room {
    pub(super) fn cut(&self, author: Author, turn: u32) -> bool {
        self.cuts
            .get(&author)
            .is_some_and(|conviction| conviction.from() <= turn)
    }

    /// docs/spec/sync/peers.yaml, Forked
    pub fn prove(&mut self, proof: Proof) -> bool {
        let Some(FrameId { author, turn: cut }) = proof.cut() else {
            return false;
        };
        match self.cuts.get(&author) {
            Some(Conviction::Proved { from, .. }) if *from <= cut => return false,
            Some(Conviction::Cut { from }) if *from < cut => return false,
            _ => {}
        }
        self.convict(author, cut);
        self.cuts.insert(
            author,
            Conviction::Proved {
                proof: Box::new(proof),
                from: cut,
            },
        );
        self.proved.insert(author);
        true
    }

    /// docs/spec/sync/peers.yaml, Forked
    pub(super) fn split(&self, header: &Header, signature: [u8; 64]) -> Option<Proof> {
        let held = |turn: Option<u32>| {
            turn.and_then(|turn| self.frames.get(&FrameId::new(header.author, turn)))
                .map(|held| (held.header.clone(), held.signature))
        };
        let signed = (header.clone(), signature);
        [
            held(Some(header.turn)).map(|first| Proof {
                first,
                second: signed.clone(),
            }),
            held(header.turn.checked_sub(1)).map(|first| Proof {
                first,
                second: signed.clone(),
            }),
            held(header.turn.checked_add(1)).map(|second| Proof {
                first: signed.clone(),
                second,
            }),
        ]
        .into_iter()
        .flatten()
        .find(|proof| proof.cut().is_some())
    }

    /// docs/spec/sync/peers.yaml, Forked
    pub fn check(&mut self, header: &Header, signature: [u8; 64]) -> bool {
        self.split(header, signature)
            .is_some_and(|proof| self.prove(proof))
    }

    #[must_use]
    pub fn proof(&self, author: Author) -> Option<&Proof> {
        match self.cuts.get(&author)? {
            Conviction::Proved { proof, .. } => Some(proof),
            Conviction::Cut { .. } => None,
        }
    }

    pub fn proved(&mut self) -> BTreeSet<Author> {
        std::mem::take(&mut self.proved)
    }

    #[must_use]
    pub fn convicts(&self, author: Author) -> bool {
        self.cuts.contains_key(&author)
    }

    /// docs/spec/sync/peers.yaml, Forked
    #[must_use]
    pub fn silenced(&self) -> bool {
        self.convicts(self.me)
    }

    /// docs/spec/sync/peers.yaml, Forked
    #[must_use]
    pub fn chained(&self, author: Author, turn: u32) -> Option<[u8; 32]> {
        if let Some(held) = self.frames.get(&FrameId::new(author, turn)) {
            return Some(held.header.chain);
        }
        let before = turn.checked_sub(1)?;
        self.frames
            .get(&FrameId::new(author, before))
            .map(|held| held.header.chained())
    }

    #[must_use]
    pub fn headers(&self, author: Author, turn: u32) -> Vec<(Header, [u8; 64])> {
        self.frames
            .range(FrameId::first(author)..FrameId::new(author, turn))
            .map(|(_, held)| (held.header.clone(), held.signature))
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Forked
    pub(super) fn convict(&mut self, author: Author, turn: u32) {
        if self.cut(author, turn) {
            return;
        }
        let cut = match self.cuts.get(&author) {
            Some(conviction) => conviction.from().min(turn),
            None => turn,
        };
        self.cuts.insert(author, Conviction::Cut { from: cut });
        let keys: Vec<FrameId> = self
            .frames
            .range(FrameId::new(author, cut)..=FrameId::last(author))
            .map(|(key, _)| *key)
            .collect();
        count(CONVICTED, keys.len());
        for tops in self.tops.values_mut() {
            tops.cut(author, cut);
        }
        for id in keys {
            self.unplace(id);
            self.unsettled.insert(id);
            let Some(held) = self.frames.get_mut(&id) else {
                continue;
            };
            held.empty();
            match held.stage {
                Stage::BodyAhead | Stage::Placed { .. } | Stage::Shadowed => {
                    self.stage(id, Stage::Cut);
                }
                Stage::HeaderAhead => self.stage(id, Stage::Header),
                Stage::Header | Stage::Cut | Stage::Kept => {}
            }
        }
    }

    pub fn convicted(&self) -> impl Iterator<Item = Author> + '_ {
        self.cuts.keys().copied()
    }

    /// docs/spec/sync/peers.yaml, Observed
    #[must_use]
    pub fn deepest(&self) -> Option<Author> {
        count(REPORTED, 1);
        self.unheld.last().map(|(_, digest, author, carrier, _)| {
            if self
                .cited
                .get(digest)
                .is_some_and(|cited| cited.sourced > 0)
                || self.tops.values().any(|tops| tops.sourced(digest))
            {
                *author
            } else {
                *carrier
            }
        })
    }

    pub(super) fn unnamed(&mut self, digest: &[u8; 32], unheld: bool) {
        let Some(cited) = self.cited.get(digest) else {
            return;
        };
        for namer in &cited.namers {
            let Some(held) = self.frames.get(namer) else {
                continue;
            };
            for reference in &held.header.references {
                if reference.digest != *digest || reference.depth < room::BOUND >> 1 {
                    continue;
                }
                let entry = (
                    reference.depth,
                    reference.digest,
                    reference.author,
                    namer.author,
                    namer.turn,
                );
                if unheld {
                    self.unheld.insert(entry);
                } else {
                    self.unheld.remove(&entry);
                }
            }
        }
    }
}
