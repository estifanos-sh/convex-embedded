//! docs/spec/sync/peers.yaml, Checked, Room, Frame

use std::ops::Bound::{Excluded, Included, Unbounded};

use sequence::room::{self, Author, Era, Header};

use crate::keyspace::key::Fields;

use super::fork::Proof;
use super::frame::{Frame, Held, Snapshots, Stage};
use super::key::FrameId;
use super::log::Log;
use super::state::Room;
use super::work::{LOOKED, SCANNED, TAKEN, count};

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

impl Room {
    pub(super) fn entry(&self, header: &Header) -> Option<([u8; 32], Era)> {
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
        let id = FrameId::new(header.author, header.turn);
        count(TAKEN, 1);
        count(LOOKED, 1 + header.references.len());
        if let Some(held) = self.frames.get(&id) {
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
            return self.body(id, frame, landings);
        }
        if header.author == self.me && header.turn >= self.own.turn {
            // docs/spec/sync/peers.yaml, Forked
            self.own.turn = header.turn.saturating_add(1);
            self.own.prev = Some(header.reference());
            self.own.digest = header.chained();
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
                self.cited_frame(&reference.digest)
                    .is_some_and(|(_, named)| named.header.reference() != *reference)
            });
        let own = header.reference();
        let refuted: Vec<FrameId> = self
            .cited
            .get(&header.digest)
            .into_iter()
            .flat_map(|cited| &cited.namers)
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
        for namer in refuted {
            self.convict(namer.author, namer.turn);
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
            let ahead = match self.frames.get(&id).map(|held| held.stage) {
                Some(Stage::Placed { .. }) => Stage::BodyAhead,
                Some(Stage::Header) => Stage::HeaderAhead,
                Some(Stage::HeaderAhead | Stage::BodyAhead | Stage::Cut | Stage::Kept) | None => {
                    return if bodied { Taken::Waits } else { Taken::Headed };
                }
            };
            self.stage(id, ahead);
            return if bodied { Taken::Waits } else { Taken::Headed };
        }
        if self.cut(header.author, header.turn) {
            return Taken::Convicted;
        }
        let Some(landings) = landings else {
            return Taken::Headed;
        };
        self.place(id, landings);
        Taken::Placed
    }

    fn body(&mut self, id: FrameId, frame: &Frame, landings: &mut dyn Snapshots) -> Taken {
        self.unsettled.insert(id);
        // docs/spec/sync/peers.yaml, Checked
        if Held::refutes(&frame.header, &frame.writes) {
            self.convict(id.author, id.turn);
        }
        if self.cut(id.author, id.turn) {
            self.stage(id, Stage::Cut);
            return Taken::Convicted;
        }
        if id.author != self.me && forged(frame, landings) {
            self.convict(id.author, id.turn);
            return Taken::Convicted;
        }
        let waits = self
            .frames
            .get(&id)
            .is_some_and(|held| held.stage == Stage::HeaderAhead);
        if let Some(held) = self.frames.get_mut(&id) {
            held.fill(frame);
        }
        if waits {
            self.stage(id, Stage::BodyAhead);
            return Taken::Waits;
        }
        self.stage(id, Stage::Placed { settled: 0 });
        self.place(id, landings);
        Taken::Placed
    }

    fn hold(&mut self, frame: &Frame, bodied: bool) {
        let header = &frame.header;
        let id = FrameId::new(header.author, header.turn);
        for reference in &header.references {
            self.cited
                .entry(reference.digest)
                .or_default()
                .namers
                .insert(id);
        }
        self.unnamed(&header.digest, false);
        self.cited.entry(header.digest).or_default().frame = Some(id);
        for reference in &header.references {
            let held = self
                .cited
                .get(&reference.digest)
                .is_some_and(|cited| cited.frame.is_some());
            if reference.depth >= room::BOUND >> 1 && !held {
                self.unheld.insert((
                    reference.depth,
                    reference.digest,
                    reference.author,
                    id.author,
                    id.turn,
                ));
            }
        }
        self.unsettled.insert(id);
        if let Some((before, _)) = self.frames.range(FrameId::first(id.author)..id).next_back() {
            self.unsettled.insert(*before);
        }
        if self.principal_of(header.author) {
            self.principals
                .entry((header.writer, header.counter))
                .or_insert(id);
        }
        // docs/spec/sync/peers.yaml, Forked
        let cut = self.cut(header.author, header.turn);
        let stage = match (bodied, cut) {
            (false, _) => Stage::Header,
            (true, true) => Stage::Cut,
            (true, false) => Stage::Placed { settled: 0 },
        };
        let mut held = Held::new(header.clone(), frame.signature, stage);
        if !cut {
            held.fill(frame);
        }
        self.frames.insert(id, held);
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
            let id = FrameId::new(author, turn);
            self.forget(id);
            self.refused.push(id);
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
            let id = FrameId::new(author, turn);
            let Some(held) = self.frames.get(&id) else {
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
                    self.forget(id);
                    self.refused.push(id);
                }
                Some((_, held)) if held != era => {
                    self.stage(id, landed);
                    self.convict(author, turn);
                }
                Some(_) => {
                    self.stage(id, landed);
                    if !self.cut(author, turn) {
                        self.place(id, landings);
                    }
                }
                None => {}
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Kept
    #[must_use]
    pub fn past(&self, author: Author, turn: u32) -> bool {
        turn.checked_add(1).is_some_and(|next| {
            self.frames
                .range(FrameId::new(author, next)..=FrameId::last(author))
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
