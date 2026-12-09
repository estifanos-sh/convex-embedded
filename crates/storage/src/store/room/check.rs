//! docs/spec/sync/peers.yaml, Checked, Forked

use std::collections::BTreeSet;
use std::ops::Bound::{Excluded, Included, Unbounded};

use sequence::room::{self, Author, Era, Header};

use super::order::{
    CONVICTED, Frame, Held, LOOKED, REPORTED, Room, SCANNED, Snapshots, Stage, TAKEN, count,
};

/// What taking a frame did (docs/spec/sync/peers.yaml, Checked, Room).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Taken {
    /// Placed at every cell it writes that no signed fact or landed mark decides.
    Placed,
    /// Already held.
    Held,
    /// Anchored past the audience log this end holds: it places as the log reaches its anchor.
    Waits,
    /// Its anchor's digest is not the log's there: refused, its author unconvicted.
    Split,
    /// A proof against its author's chain: the chain is cut from the proof's turn on.
    Convicted,
    /// Held as its signed header alone: checked as any header and kept for its body, it places
    /// nothing, and nothing waits on it (docs/spec/sync/peers.yaml, Projected).
    Headed,
}

/// docs/spec/sync/peers.yaml, Forked: two signed headers of one room author that its chain cannot
/// hold both of, each with its signature: two at one turn, or one and the next whose stated chain
/// is not the chain through the first. It proves itself to any end that verifies the signatures.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proof {
    pub first: (Header, [u8; 64]),
    pub second: (Header, [u8; 64]),
}

impl Proof {
    /// The author it convicts and the turn its chain is cut from, none for two headers that prove
    /// nothing.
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
    /// The newest root's audience log length this end verified.
    #[must_use]
    pub fn length(&self) -> u32 {
        let held = self.logs.last().map_or_default(Vec::len);
        u32::try_from(held.saturating_sub(1)).unwrap_or(u32::MAX)
    }

    /// The successions this end verified.
    #[must_use]
    pub fn successions(&self) -> u32 {
        let held = u32::try_from(self.logs.len().saturating_sub(1)).unwrap_or(u32::MAX);
        self.first().saturating_add(held)
    }

    /// docs/spec/sync/keys.yaml, Succeeded: the first log this end holds is its root's at the
    /// successions its `Succeeds` states, as a device that first met the row past a succession
    /// holds it, before any entry of it lands.
    pub fn root(&mut self, successions: u32) {
        if self.logs.len() == 1 && self.logs.first().is_some_and(|log| log.len() == 1) {
            self.logs = vec![vec![(
                [0; 32],
                Era {
                    successions,
                    removals: 0,
                },
            )]];
        }
    }

    pub(super) fn head(&self) -> ([u8; 32], Era) {
        self.logs
            .last()
            .and_then(|log| log.last())
            .copied()
            .unwrap_or_default()
    }

    /// The log entry a header anchors at: the chain digest and era there, where this end holds it.
    fn entry(&self, header: &Header) -> Option<([u8; 32], Era)> {
        let root = usize::try_from(header.era.successions.checked_sub(self.first())?).ok()?;
        let at = usize::try_from(header.anchor).ok()?;
        self.logs.get(root)?.get(at).copied()
    }

    /// A frame this end wrote or another end sent or relayed (docs/spec/sync/peers.yaml, Checked):
    /// checked against every header it holds, then placed, held to wait for its anchor, or refused;
    /// `landings` the store's landings of the units its writes open.
    pub fn take(&mut self, frame: &Frame, landings: &mut dyn Snapshots) -> Taken {
        self.admit(frame, Some(landings))
    }

    /// docs/spec/sync/peers.yaml, Projected, Forked: a frame whose body its sender no longer held,
    /// its signed header alone: checked and held as any header, kept for the body a later take
    /// brings, placing nothing until then.
    pub fn take_header(&mut self, header: &Header, signature: [u8; 64]) -> Taken {
        self.admit(
            &Frame {
                header: header.clone(),
                signature,
                writes: Vec::new(),
                motions: Vec::new(),
                values: Vec::new(),
            },
            None,
        )
    }

    /// `landings` is none for a header alone, which places nothing.
    fn admit(&mut self, frame: &Frame, landings: Option<&mut dyn Snapshots>) -> Taken {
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
            // A frame of this end's own the store kept, taken again as the store reopens: its
            // turns resume past it, and it went before (docs/spec/storage/durability.md, Marker).
            self.turn = header.turn.saturating_add(1);
            self.prev = Some(header.reference());
            self.chain = header.chained();
            self.fenced = self.turn;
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
        let proof = header.malformed()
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

    /// The body of a frame held as its header alone arrived: placed now, or as its anchor lands.
    fn body(&mut self, key: (Author, u32), frame: &Frame, landings: &mut dyn Snapshots) -> Taken {
        self.unsettled.insert(key);
        if self.cut(key.0, key.1) {
            self.stage(key, Stage::Cut);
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
        if header.author.account == self.me.account {
            self.principals
                .entry((header.writer, header.counter))
                .or_insert(key);
        }
        // docs/spec/sync/peers.yaml, Forked: a convicted chain's bodies past its cut are not kept.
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
                rejected: false,
                under: 0,
                placed: 0,
                owed: false,
            },
        );
    }

    pub(super) fn cut(&self, author: Author, turn: u32) -> bool {
        self.cuts
            .get(&author)
            .is_some_and(|conviction| conviction.from() <= turn)
    }

    /// docs/spec/sync/peers.yaml, Forked: `proof`, its signatures verified, convicts its author and
    /// cuts its chain from its turn on; it is kept where its cut is below the one this end holds,
    /// and named to [`Room::proved`]. Whether it was kept.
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

    /// The proof `header` and the frames this end holds of its author at its turn and the turns
    /// beside it make, where they make one (docs/spec/sync/peers.yaml, Forked).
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

    /// docs/spec/sync/peers.yaml, Forked: a signed header a link's chain exchange brought, checked
    /// against the frames this end holds at its turn and beside it, and never held. Whether it
    /// proved a fork this end did not hold.
    pub fn check(&mut self, header: &Header, signature: [u8; 64]) -> bool {
        self.split(header, signature)
            .is_some_and(|proof| self.prove(proof))
    }

    /// The proof this end holds against `author`.
    #[must_use]
    pub fn proof(&self, author: Author) -> Option<&Proof> {
        match self.cuts.get(&author)? {
            Conviction::Proved { proof, .. } => Some(proof),
            Conviction::Cut { .. } => None,
        }
    }

    /// The authors whose proof this end took since this was last asked.
    pub fn proved(&mut self) -> BTreeSet<Author> {
        std::mem::take(&mut self.proved)
    }

    /// Whether a proof convicted `author` here.
    #[must_use]
    pub fn convicts(&self, author: Author) -> bool {
        self.cuts.contains_key(&author)
    }

    /// docs/spec/sync/peers.yaml, Forked: whether a proof this end holds convicts it, so it writes
    /// no room frame.
    #[must_use]
    pub fn silenced(&self) -> bool {
        self.convicts(self.me)
    }

    /// docs/spec/sync/peers.yaml, Forked: `author`'s chain before `turn`, as the frame this end
    /// holds there states it, or as the chain through the frame it holds just before; none where it
    /// holds neither.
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

    /// `author`'s signed headers this end holds below `turn`, in turn order.
    #[must_use]
    pub fn headers(&self, author: Author, turn: u32) -> Vec<(Header, [u8; 64])> {
        self.frames
            .range((author, 0)..(author, turn))
            .map(|(_, held)| (held.header.clone(), held.signature))
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Forked: the author's chain is cut from the least proof's turn
    /// on, its frames there leaving every cell once.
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

    /// The newest root's audience log grew by one entry, at `era` with chain digest `digest`
    /// (docs/spec/sync/peers.yaml, Room): the frames anchored there place in this commit.
    pub fn extend(&mut self, era: Era, digest: [u8; 32], landings: &mut dyn Snapshots) {
        if let Some(log) = self.logs.last_mut() {
            log.push((digest, era));
        }
        self.ready(landings);
    }

    /// docs/spec/sync/keys.yaml, Succeeded: the audience succeeded to a new root whose log starts
    /// at `digest`; its era stands above every era before it, its removals counted from 0.
    pub fn succeed(&mut self, digest: [u8; 32], landings: &mut dyn Snapshots) {
        let era = Era {
            successions: self.successions().saturating_add(1),
            removals: 0,
        };
        self.logs.push(vec![(digest, era)]);
        self.read = false;
        self.ready(landings);
    }

    /// docs/spec/sync/peers.yaml, Room: refuses every frame waiting past a log this end holds
    /// whole, its author unconvicted: past a succeeded root's log, which grows no more, past the
    /// newest root's while that log is read through the deployment's answer, and on a root before
    /// the first this end holds, which it never reads. Each is forgotten, so it waits on nothing
    /// and a far end's `hello` may bring it again.
    pub(super) fn refuse(&mut self) {
        let newest = self.successions();
        let mut refused: Vec<(u32, u32, Author, u32)> = self
            .ahead
            .range(..(self.first(), 0, Author::default(), 0))
            .copied()
            .collect();
        for (root, log) in (self.first()..=newest).zip(&self.logs) {
            if root == newest && !self.read {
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

    /// Whether this end may relay the frame `header` names, as `chain` states.
    #[must_use]
    pub fn relays(&self, header: &Header) -> bool {
        !self.removed.contains(&header.author.account)
            && !self.cut(header.author, header.turn)
            && !self.rejected((header.author, header.turn))
            && self.entry(header).is_some_and(|(log, _)| log == header.log)
    }

    /// Frames held that wait for the audience log to reach their anchor.
    #[must_use]
    pub fn waits(&self) -> usize {
        self.ahead.len()
    }

    /// The room authors this end holds a proof against.
    pub fn convicted(&self) -> impl Iterator<Item = Author> + '_ {
        self.cuts.keys().copied()
    }

    /// docs/spec/sync/peers.yaml, Observed: the unheld reference of greatest depth a held frame
    /// carries in the capped window, and whom it blames: its own author where an answer carried it
    /// as a cell's source, else its carrier. One lookup, whatever the room holds.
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

    /// The references in the capped window that held frames carry of `digest`, unheld now
    /// (`unheld`) or held now: kept in or taken out of the `deepest` index.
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

    /// docs/spec/sync/peers.yaml, Room: the successions of the first root this end holds a log of;
    /// a frame anchored on a root before it is refused here.
    #[must_use]
    pub fn first(&self) -> u32 {
        self.logs
            .first()
            .and_then(|log| log.first())
            .map_or_default(|(_, era)| era.successions)
    }

    /// docs/spec/sync/peers.yaml, Released: whether this end holds a frame of `author` past `turn`,
    /// so a frame of that turn it does not hold is one it let go and takes no more.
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
