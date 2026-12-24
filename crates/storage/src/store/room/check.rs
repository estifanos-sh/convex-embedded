//! docs/spec/sync/peers.yaml, Checked, Forked

use std::collections::BTreeSet;
use std::ops::Bound::{Excluded, Included, Unbounded};

use sequence::room::{self, Author, Era, Header};

use crate::keyspace::key::Fields;

use super::order::{
    CONVICTED, Frame, Held, LOOKED, Log, Principal, REPORTED, Room, SCANNED, Snapshots, Stage,
    TAKEN, count,
};

/// docs/spec/sync/peers.yaml, Checked, Room
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Taken {
    Placed,
    Held,
    Waits,
    Split,
    Convicted,
    /// docs/spec/sync/peers.yaml, Projected
    Headed,
}

/// docs/spec/sync/peers.yaml, Forked
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proof {
    pub first: (Header, [u8; 64]),
    pub second: (Header, [u8; 64]),
}

impl Proof {
    #[must_use]
    pub fn cut(&self) -> Option<(Author, u32)> {
        let (first, second) = (&self.first.0, &self.second.0);
        let forked = first.author == second.author
            && if first.turn == second.turn {
                first.digest != second.digest
            } else {
                first.turn.checked_add(1) == Some(second.turn) && second.chain != first.chained()
            };
        forked.then_some((first.author, first.turn))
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
    #[must_use]
    pub fn length(&self) -> u32 {
        self.log.length()
    }

    #[must_use]
    pub fn successions(&self) -> u32 {
        self.first().saturating_add(self.log.succeeded())
    }

    /// docs/spec/sync/keys.yaml, Succeeded
    pub fn root(&mut self, successions: u32) {
        self.log.root(successions);
    }

    pub(super) fn head(&self) -> ([u8; 32], Era) {
        self.log.head()
    }

    fn entry(&self, header: &Header) -> Option<([u8; 32], Era)> {
        let root = usize::try_from(header.era.successions.checked_sub(self.first())?).ok()?;
        let at = usize::try_from(header.anchor).ok()?;
        self.log.entry(root, at)
    }

    /// docs/spec/sync/peers.yaml, Checked, Disclosed
    pub fn take(&mut self, frame: &Frame, landings: &mut dyn Snapshots, lying: bool) -> Taken {
        self.admit(frame, Some(landings), lying)
    }

    /// docs/spec/sync/peers.yaml, Projected, Forked
    pub fn take_header(&mut self, header: &Header, signature: [u8; 64], lying: bool) -> Taken {
        self.admit(
            &Frame {
                header: header.clone(),
                signature,
                writes: Vec::new(),
                motions: Vec::new(),
                values: Vec::new(),
            },
            None,
            lying,
        )
    }

    fn admit(
        &mut self,
        frame: &Frame,
        mut landings: Option<&mut dyn Snapshots>,
        lying: bool,
    ) -> Taken {
        let bodied = landings.is_some();
        let header = &frame.header;
        let key = (header.author, header.turn);
        count(TAKEN, 1);
        count(LOOKED, 1 + header.references.len());
        if let Some(held) = self.frames.get(&key) {
            if held.header.digest != header.digest {
                let proof = Proof {
                    first: (held.header.clone(), held.signature),
                    second: (header.clone(), frame.signature),
                };
                self.prove(proof);
                return Taken::Convicted;
            }
            let Some(landings) =
                landings.filter(|_| matches!(held.stage, Stage::Header | Stage::HeaderAhead))
            else {
                return Taken::Held;
            };
            return self.body(key, frame, landings);
        }
        if header.author == self.me && header.turn >= self.turn {
            // docs/spec/sync/peers.yaml, Forked
            self.turn = header.turn.saturating_add(1);
            self.prev = Some(header.reference());
            self.chain = header.chained();
        }
        let entry = self.entry(header);
        if let Some((log, era)) = entry {
            if log != header.log {
                return Taken::Split;
            }
            if era != header.era {
                self.hold(frame, bodied);
                self.convict(header.author, header.turn);
                return Taken::Convicted;
            }
        }
        let lying = header.author != self.me
            && (lying
                || landings
                    .as_mut()
                    .is_some_and(|landings| forged(frame, &mut **landings)));
        let proof = header.malformed()
            || (bodied && Held::refutes(header, &frame.writes))
            || lying
            || header.references.iter().any(|reference| {
                self.digests
                    .get(&reference.digest)
                    .and_then(|named| self.frames.get(named))
                    .is_some_and(|named| named.header.reference() != *reference)
            });
        let own = header.reference();
        let refuted: Vec<(Author, u32)> = self
            .naming
            .get(&header.digest)
            .into_iter()
            .flatten()
            .copied()
            .filter(|namer| {
                self.frames.get(namer).is_some_and(|namer| {
                    namer
                        .header
                        .references
                        .iter()
                        .any(|reference| reference.digest == own.digest && *reference != own)
                })
            })
            .collect();
        let split = self.split(header, frame.signature);
        self.hold(frame, bodied);
        for (author, turn) in refuted {
            self.convict(author, turn);
        }
        if let Some(split) = split {
            self.prove(split);
            return Taken::Convicted;
        }
        if proof {
            self.convict(header.author, header.turn);
            return Taken::Convicted;
        }
        if entry.is_none() {
            let ahead = match self.frames.get(&key).map(|held| held.stage) {
                Some(Stage::Placed { .. }) => Stage::BodyAhead,
                Some(Stage::Header) => Stage::HeaderAhead,
                Some(Stage::HeaderAhead | Stage::BodyAhead | Stage::Cut | Stage::Kept) | None => {
                    return if bodied { Taken::Waits } else { Taken::Headed };
                }
            };
            self.stage(key, ahead);
            return if bodied { Taken::Waits } else { Taken::Headed };
        }
        if self.cut(header.author, header.turn) {
            return Taken::Convicted;
        }
        let Some(landings) = landings else {
            return Taken::Headed;
        };
        self.place(key, landings);
        Taken::Placed
    }

    fn body(&mut self, key: (Author, u32), frame: &Frame, landings: &mut dyn Snapshots) -> Taken {
        self.unsettled.insert(key);
        // docs/spec/sync/peers.yaml, Checked
        if Held::refutes(&frame.header, &frame.writes) {
            self.convict(key.0, key.1);
        }
        if self.cut(key.0, key.1) {
            self.stage(key, Stage::Cut);
            return Taken::Convicted;
        }
        if key.0 != self.me && forged(frame, landings) {
            self.convict(key.0, key.1);
            return Taken::Convicted;
        }
        let waits = self
            .frames
            .get(&key)
            .is_some_and(|held| held.stage == Stage::HeaderAhead);
        if let Some(held) = self.frames.get_mut(&key) {
            held.writes.clone_from(&frame.writes);
            held.motions.clone_from(&frame.motions);
            held.values.clone_from(&frame.values);
        }
        if waits {
            self.stage(key, Stage::BodyAhead);
            return Taken::Waits;
        }
        self.stage(key, Stage::Placed { settled: 0 });
        self.place(key, landings);
        Taken::Placed
    }

    fn hold(&mut self, frame: &Frame, bodied: bool) {
        let header = &frame.header;
        let key = (header.author, header.turn);
        for reference in &header.references {
            self.naming.entry(reference.digest).or_default().push(key);
        }
        self.unnamed(&header.digest, false);
        self.digests.insert(header.digest, key);
        for reference in &header.references {
            if reference.depth >= room::BOUND >> 1 && !self.digests.contains_key(&reference.digest)
            {
                self.unheld.insert((
                    reference.depth,
                    reference.digest,
                    reference.author,
                    key.0,
                    key.1,
                ));
            }
        }
        self.unsettled.insert(key);
        if let Some((before, _)) = self.frames.range((header.author, 0)..key).next_back() {
            self.unsettled.insert(*before);
        }
        if self.principal_of(header.author) {
            self.principals
                .entry((header.writer, header.counter))
                .or_insert(key);
        }
        // docs/spec/sync/peers.yaml, Forked
        let cut = self.cut(header.author, header.turn);
        let (writes, motions, values) = if cut {
            (Vec::new(), Vec::new(), Vec::new())
        } else {
            (
                frame.writes.clone(),
                frame.motions.clone(),
                frame.values.clone(),
            )
        };
        let stage = match (bodied, cut) {
            (false, _) => Stage::Header,
            (true, true) => Stage::Cut,
            (true, false) => Stage::Placed { settled: 0 },
        };
        self.frames.insert(
            key,
            Held {
                header: header.clone(),
                signature: frame.signature,
                writes,
                motions,
                values,
                stage,
                depth: header.depth(),
                withdrawn: None,
                under: 0,
                placed: 0,
                principal: Principal::of(header),
            },
        );
    }

    pub(super) fn cut(&self, author: Author, turn: u32) -> bool {
        self.cuts
            .get(&author)
            .is_some_and(|conviction| conviction.from() <= turn)
    }

    /// docs/spec/sync/peers.yaml, Forked
    pub fn prove(&mut self, proof: Proof) -> bool {
        let Some((author, cut)) = proof.cut() else {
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
    fn split(&self, header: &Header, signature: [u8; 64]) -> Option<Proof> {
        let held = |turn: Option<u32>| {
            turn.and_then(|turn| self.frames.get(&(header.author, turn)))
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
        if let Some(held) = self.frames.get(&(author, turn)) {
            return Some(held.header.chain);
        }
        let before = turn.checked_sub(1)?;
        self.frames
            .get(&(author, before))
            .map(|held| held.header.chained())
    }

    #[must_use]
    pub fn headers(&self, author: Author, turn: u32) -> Vec<(Header, [u8; 64])> {
        self.frames
            .range((author, 0)..(author, turn))
            .map(|(_, held)| (held.header.clone(), held.signature))
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Forked
    fn convict(&mut self, author: Author, turn: u32) {
        if self.cut(author, turn) {
            return;
        }
        let cut = match self.cuts.get(&author) {
            Some(conviction) => conviction.from().min(turn),
            None => turn,
        };
        self.cuts.insert(author, Conviction::Cut { from: cut });
        let keys: Vec<(Author, u32)> = self
            .frames
            .range((author, cut)..=(author, u32::MAX))
            .map(|(key, _)| *key)
            .collect();
        count(CONVICTED, keys.len());
        for tops in self.tops.values_mut() {
            tops.cut(author, cut);
        }
        for key in keys {
            self.unplace(key);
            self.unsettled.insert(key);
            let Some(held) = self.frames.get_mut(&key) else {
                continue;
            };
            held.values = Vec::new();
            held.writes = Vec::new();
            match held.stage {
                Stage::BodyAhead | Stage::Placed { .. } => self.stage(key, Stage::Cut),
                Stage::HeaderAhead => self.stage(key, Stage::Header),
                Stage::Header | Stage::Cut | Stage::Kept => {}
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Room
    pub fn extend(&mut self, era: Era, digest: [u8; 32], landings: &mut dyn Snapshots) {
        self.log.grow((digest, era));
        self.ready(landings);
    }

    /// docs/spec/sync/keys.yaml, Succeeded
    pub fn succeed(&mut self, digest: [u8; 32], landings: &mut dyn Snapshots) {
        let era = Era {
            successions: self.successions().saturating_add(1),
            removals: 0,
        };
        self.log.succeed((digest, era));
        self.ready(landings);
    }

    /// docs/spec/sync/peers.yaml, Room
    pub(super) fn refuse(&mut self) {
        let newest = self.successions();
        let mut refused: Vec<(u32, u32, Author, u32)> = self
            .ahead
            .range(..(self.first(), 0, Author::default(), 0))
            .copied()
            .collect();
        let (roots, read) = match &self.log {
            Log::Fresh { .. } => (&[][..], false),
            Log::Open(roots) => (roots.as_slice(), false),
            Log::Read(roots) => (roots.as_slice(), true),
        };
        for (root, log) in (self.first()..=newest).zip(roots) {
            if root == newest && !read {
                continue;
            }
            let past = u32::try_from(log.len()).unwrap_or(u32::MAX);
            let end = root
                .checked_add(1)
                .map_or(Unbounded, |next| Excluded((next, 0, Author::default(), 0)));
            refused.extend(
                self.ahead
                    .range((Included((root, past, Author::default(), 0)), end))
                    .copied(),
            );
        }
        count(SCANNED, refused.len());
        for (_, _, author, turn) in refused {
            self.forget((author, turn));
            self.refused.push((author, turn));
        }
    }

    fn ready(&mut self, landings: &mut dyn Snapshots) {
        let root = self.successions();
        let length = self.length();
        let ready: Vec<(u32, u32, Author, u32)> = self
            .ahead
            .range(
                (root, 0, Author::default(), 0)
                    ..(root, length.saturating_add(1), Author::default(), 0),
            )
            .copied()
            .collect();
        count(SCANNED, ready.len());
        for (_, _, author, turn) in ready {
            let key = (author, turn);
            let Some(held) = self.frames.get(&key) else {
                continue;
            };
            let entry = self.entry(&held.header);
            let (log, era, landed) = (
                held.header.log,
                held.header.era,
                match held.stage {
                    Stage::BodyAhead => Stage::Placed { settled: 0 },
                    Stage::Header
                    | Stage::HeaderAhead
                    | Stage::Placed { .. }
                    | Stage::Cut
                    | Stage::Kept => Stage::Header,
                },
            );
            match entry {
                Some((held, _)) if held != log => {
                    self.forget(key);
                    self.refused.push(key);
                }
                Some((_, held)) if held != era => {
                    self.stage(key, landed);
                    self.convict(author, turn);
                }
                Some(_) => {
                    self.stage(key, landed);
                    if !self.cut(author, turn) {
                        self.place(key, landings);
                    }
                }
                None => {}
            }
        }
    }

    #[must_use]
    pub fn relays(&self, header: &Header) -> bool {
        !self.removed.contains(&header.author.account)
            && !self.cut(header.author, header.turn)
            && self
                .frames
                .get(&(header.author, header.turn))
                .is_none_or(|held| {
                    held.withdrawn.is_none() || held.stage.bodied() && !Self::settled(held)
                })
            && self.entry(header).is_some_and(|(log, _)| log == header.log)
    }

    #[must_use]
    pub fn waits(&self) -> usize {
        self.ahead.len()
    }

    pub fn convicted(&self) -> impl Iterator<Item = Author> + '_ {
        self.cuts.keys().copied()
    }

    /// docs/spec/sync/peers.yaml, Observed
    #[must_use]
    pub fn deepest(&self) -> Option<Author> {
        count(REPORTED, 1);
        self.unheld.last().map(|(_, digest, author, carrier, _)| {
            if self.sources.contains_key(digest)
                || self.tops.values().any(|tops| tops.sourced(digest))
            {
                *author
            } else {
                *carrier
            }
        })
    }

    pub(super) fn unnamed(&mut self, digest: &[u8; 32], unheld: bool) {
        let Some(namers) = self.naming.get(digest) else {
            return;
        };
        for namer in namers {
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
                    namer.0,
                    namer.1,
                );
                if unheld {
                    self.unheld.insert(entry);
                } else {
                    self.unheld.remove(&entry);
                }
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Room
    #[must_use]
    pub fn first(&self) -> u32 {
        self.log.first()
    }

    /// docs/spec/sync/peers.yaml, Kept
    #[must_use]
    pub fn past(&self, author: Author, turn: u32) -> bool {
        turn.checked_add(1).is_some_and(|next| {
            self.frames
                .range((author, next)..=(author, u32::MAX))
                .next()
                .is_some()
        })
    }
}

/// docs/spec/fields/ids.yaml, Prefix; docs/spec/sync/peers.yaml, Checked
fn forged(frame: &Frame, landings: &mut dyn Snapshots) -> bool {
    let prefix = sequence::Writer(frame.header.writer).prefix();
    frame.writes.iter().enumerate().any(|(op, write)| {
        landings.rowed(&write.cell)
            && matches!(frame.values.get(op), Some(Some(value::Value::Object(_))))
            && Fields::new(write.cell.unit.row.bytes(), 0)
                .packed()
                .ok()
                .and_then(|row| {
                    value::Minted::decode(&row).map(|minted| minted.bits[..8] != prefix)
                })
                .unwrap_or(true)
    })
}
