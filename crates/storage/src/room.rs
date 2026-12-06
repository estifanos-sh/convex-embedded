//! One room as this end holds it (docs/spec/sync/peers.yaml, Room, Ranked, Checked, Forked,
//! Released): the frames it took, indexed by their author's turn (the conviction index) and by
//! digest, each write placed at its cell by rank; each fold unit's landed marks and each cell's
//! landed floor; the signed facts that decide a frame (its author's `rejected`, a proof's cut, an
//! account's `Remove`); the audience log's chain as far as this end verified it; and its own chain,
//! whose frames go only behind the fence of their send burst
//! (docs/spec/storage/durability.md, Marker).
//! The order itself is `sequence::room`'s.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound::{Excluded, Unbounded};

use sequence::room::{self, Author, Era, Header, Marks, Rank, Reference};

/// docs/spec/sync/peers.yaml, Ranked: a placed write's effect on its cell, a reset or a sum of an
/// amount.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Reset,
    Sum(i64),
}

/// What a cell renders over its landed content: its standing reset, by its author, turn and op
/// index, and the amounts of the sums that add over it, or over the landed content where none
/// stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rendered {
    pub standing: Option<(Author, u32, u32)>,
    pub sum: i64,
}

/// One write of a frame: the fold unit it is in (a row's plain fields, or one collaborative
/// field), its cell, and its effect there; its op index is its place in the frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Write {
    pub unit: u32,
    pub cell: u32,
    pub effect: Effect,
}

/// A room frame as an end takes it: its signed header and its writes.
#[derive(Clone, Debug)]
pub struct Frame {
    pub header: Header,
    pub writes: Vec<Write>,
}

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
}

/// The work every room's paths did, which the bench reads: frames taken, lookups of the
/// conviction and digest indexes a take made, writes placed at their cells, placed writes a
/// landing, a verdict, a removal or a cut took out, placed writes a render walked, fences a send
/// burst carrying a room frame took, frames a conviction visited, and waiting frames a log's growth
/// visited.
#[cfg(feature = "counters")]
pub static WORK: [std::sync::atomic::AtomicU64; 8] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 8];

#[cfg(feature = "counters")]
fn count(at: usize, by: usize) {
    if let Some(counter) = WORK.get(at) {
        counter.fetch_add(
            u64::try_from(by).unwrap_or(u64::MAX),
            std::sync::atomic::Ordering::Relaxed,
        );
    }
}

#[cfg(not(feature = "counters"))]
const fn count(_: usize, _: usize) {}

const TAKEN: usize = 0;
const LOOKED: usize = 1;
const PLACED: usize = 2;
const UNPLACED: usize = 3;
const WALKED: usize = 4;
const FENCES: usize = 5;
const CONVICTED: usize = 6;
const SCANNED: usize = 7;

struct Held {
    header: Header,
    writes: Vec<Write>,
    depth: u64,
}

impl Held {
    fn rank(&self, op: usize) -> Rank {
        Rank {
            era: self.header.era,
            depth: self.depth,
            author: self.header.author,
            turn: self.header.turn,
            op: u32::try_from(op).unwrap_or(u32::MAX),
        }
    }
}

/// A cell's landed floor and its placed writes: its resets and its sums in rank order with the
/// sums' total, and each write by its author's turn, so a landing's marks take out exactly the
/// writes they decide.
#[derive(Default)]
struct Cell {
    floor: Option<Rank>,
    resets: BTreeSet<Rank>,
    sums: BTreeMap<Rank, i64>,
    total: i128,
    authored: BTreeMap<(Author, u32, u32), (Rank, Effect)>,
}

impl Cell {
    fn place(&mut self, rank: Rank, effect: Effect) {
        self.authored
            .insert((rank.author, rank.turn, rank.op), (rank, effect));
        match effect {
            Effect::Reset => {
                self.resets.insert(rank);
            }
            Effect::Sum(amount) => {
                self.sums.insert(rank, amount);
                self.total += i128::from(amount);
            }
        }
    }

    fn unplace(&mut self, key: (Author, u32, u32)) -> bool {
        let Some((rank, effect)) = self.authored.remove(&key) else {
            return false;
        };
        match effect {
            Effect::Reset => self.resets.remove(&rank),
            Effect::Sum(amount) => {
                self.total -= i128::from(amount);
                self.sums.remove(&rank).is_some()
            }
        }
    }
}

/// The two deepest references of one era by distinct authors, so the deepest not this end's own
/// is one lookup (docs/spec/sync/peers.yaml, Ranked: `top`).
#[derive(Default)]
struct Tops {
    first: Option<Reference>,
    second: Option<Reference>,
}

impl Tops {
    fn offer(&mut self, reference: Reference) {
        let deeper = |held: Option<Reference>| held.is_none_or(|held| held.depth < reference.depth);
        if self
            .first
            .is_some_and(|first| first.author == reference.author)
        {
            if deeper(self.first) {
                self.first = Some(reference);
            }
        } else if deeper(self.first) {
            self.second = self.first.replace(reference);
        } else if deeper(self.second) {
            self.second = Some(reference);
        }
    }

    /// A conviction cut `author`'s chain from `cut`: those frames are no longer named.
    fn cut(&mut self, author: Author, cut: u32) {
        let kept =
            |held: Option<Reference>| held.filter(|held| held.author != author || held.turn < cut);
        self.first = kept(self.first);
        self.second = kept(self.second);
        if self.first.is_none() {
            self.first = self.second.take();
        }
    }

    fn other(&self, me: Author) -> Option<Reference> {
        self.first
            .filter(|first| first.author != me)
            .or_else(|| self.second.filter(|second| second.author != me))
    }
}

/// docs/spec/sync/peers.yaml, Room: one room at this end.
pub struct Room {
    me: Author,
    turn: u32,
    prev: Option<Reference>,
    /// Each root's audience log as far as this end verified it, a succession starting the next
    /// (docs/spec/sync/keys.yaml, Succeeded): its chain digest and era at each length, from 0.
    logs: Vec<Vec<([u8; 32], Era)>>,
    frames: BTreeMap<(Author, u32), Held>,
    digests: BTreeMap<[u8; 32], (Author, u32)>,
    /// Who names each digest: a header that arrives later is checked against them.
    naming: BTreeMap<[u8; 32], Vec<(Author, u32)>>,
    /// Frames anchored past the log held: by root and anchor, then author and turn.
    waiting: BTreeSet<(u32, u32, Author, u32)>,
    cells: BTreeMap<u32, Cell>,
    units: BTreeMap<u32, Marks>,
    rejected: BTreeSet<(Author, u32)>,
    removed: BTreeSet<u32>,
    cuts: BTreeMap<Author, u32>,
    tops: BTreeMap<Era, Tops>,
    sources: BTreeSet<[u8; 32]>,
    /// One past the last own turn a fence holds.
    fenced: u32,
}

impl Room {
    #[must_use]
    pub fn new(me: Author) -> Self {
        Self {
            me,
            turn: 0,
            prev: None,
            logs: vec![vec![([0; 32], Era::default())]],
            frames: BTreeMap::new(),
            digests: BTreeMap::new(),
            naming: BTreeMap::new(),
            waiting: BTreeSet::new(),
            cells: BTreeMap::new(),
            units: BTreeMap::new(),
            rejected: BTreeSet::new(),
            removed: BTreeSet::new(),
            cuts: BTreeMap::new(),
            tops: BTreeMap::new(),
            sources: BTreeSet::new(),
            fenced: 0,
        }
    }

    /// The newest root's audience log length this end verified.
    #[must_use]
    pub fn length(&self) -> u32 {
        let held = self.logs.last().map_or_default(Vec::len);
        u32::try_from(held.saturating_sub(1)).unwrap_or(u32::MAX)
    }

    /// The successions this end verified.
    #[must_use]
    pub fn successions(&self) -> u32 {
        u32::try_from(self.logs.len().saturating_sub(1)).unwrap_or(u32::MAX)
    }

    fn head(&self) -> ([u8; 32], Era) {
        self.logs
            .last()
            .and_then(|log| log.last())
            .copied()
            .unwrap_or_default()
    }

    /// The log entry a header anchors at: the chain digest and era there, where this end holds it.
    fn entry(&self, header: &Header) -> Option<([u8; 32], Era)> {
        let root = usize::try_from(header.era.successions).ok()?;
        let at = usize::try_from(header.anchor).ok()?;
        self.logs.get(root)?.get(at).copied()
    }

    /// This end's own write, built in the commit of its write: its author's next turn, anchored
    /// at the log it holds, naming its previous frame and the deepest of its era it knows
    /// (docs/spec/sync/peers.yaml, Ranked). `sign` gives the signed header's digest.
    pub fn write(
        &mut self,
        writes: Vec<Write>,
        body: [u8; 32],
        sign: &mut dyn FnMut(&Header) -> [u8; 32],
    ) -> Frame {
        let (log, era) = self.head();
        let mut references: Vec<Reference> = self.prev.into_iter().collect();
        references.extend(self.tops.get(&era).and_then(|tops| tops.other(self.me)));
        let mut header = Header {
            author: self.me,
            turn: self.turn,
            anchor: self.length(),
            log,
            era,
            body,
            deletes: Vec::new(),
            references,
            digest: [0; 32],
        };
        header.digest = sign(&header);
        self.turn = self.turn.saturating_add(1);
        self.prev = Some(header.reference());
        let frame = Frame { header, writes };
        self.take(&frame);
        frame
    }

    /// docs/spec/storage/durability.md, Marker: whether sending this end's own frame at `turn`
    /// needs the burst's fence first; one fence holds every frame written before it.
    pub fn send(&mut self, author: Author, turn: u32) -> bool {
        if author != self.me || turn < self.fenced {
            return false;
        }
        self.fenced = self.turn;
        count(FENCES, 1);
        true
    }

    /// A frame this end wrote or another end sent or relayed (docs/spec/sync/peers.yaml, Checked):
    /// checked against every header it holds, then placed, held to wait for its anchor, or refused.
    pub fn take(&mut self, frame: &Frame) -> Taken {
        let header = &frame.header;
        let key = (header.author, header.turn);
        count(TAKEN, 1);
        count(LOOKED, 1 + header.references.len());
        if let Some(held) = self.frames.get(&key) {
            if held.header.digest == header.digest {
                return Taken::Held;
            }
            self.convict(header.author, header.turn);
            return Taken::Convicted;
        }
        let entry = self.entry(header);
        if let Some((log, era)) = entry {
            if log != header.log {
                return Taken::Split;
            }
            if era != header.era {
                self.hold(frame);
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
        self.hold(frame);
        for (author, turn) in refuted {
            self.convict(author, turn);
        }
        if proof {
            self.convict(header.author, header.turn);
            return Taken::Convicted;
        }
        if entry.is_none() {
            self.waiting.insert((
                header.era.successions,
                header.anchor,
                header.author,
                header.turn,
            ));
            return Taken::Waits;
        }
        if self.cut(header.author, header.turn) {
            return Taken::Convicted;
        }
        self.place(key);
        Taken::Placed
    }

    fn hold(&mut self, frame: &Frame) {
        let header = &frame.header;
        let key = (header.author, header.turn);
        for reference in &header.references {
            self.naming.entry(reference.digest).or_default().push(key);
        }
        self.digests.insert(header.digest, key);
        // docs/spec/sync/peers.yaml, Forked: a convicted chain's bodies past its cut are not kept.
        let writes = if self.cut(header.author, header.turn) {
            Vec::new()
        } else {
            frame.writes.clone()
        };
        self.frames.insert(
            key,
            Held {
                header: header.clone(),
                writes,
                depth: header.depth(),
            },
        );
    }

    fn cut(&self, author: Author, turn: u32) -> bool {
        self.cuts.get(&author).is_some_and(|cut| *cut <= turn)
    }

    fn decides(&self, unit: u32, author: Author, turn: u32) -> bool {
        self.rejected.contains(&(author, turn))
            || self.removed.contains(&author.account)
            || self
                .units
                .get(&unit)
                .is_some_and(|marks| marks.decides(author, turn))
    }

    /// Places a checked frame's undecided writes; it is now one a later write of this end may
    /// name as `top`.
    fn place(&mut self, key: (Author, u32)) {
        let Some(held) = self.frames.get(&key) else {
            return;
        };
        self.tops
            .entry(held.header.era)
            .or_default()
            .offer(held.header.reference());
        let mut placed = Vec::with_capacity(held.writes.len());
        for (op, write) in held.writes.iter().enumerate() {
            if !self.decides(write.unit, key.0, key.1) {
                placed.push((write.cell, held.rank(op), write.effect));
            }
        }
        count(PLACED, placed.len());
        for (cell, rank, effect) in placed {
            self.cells.entry(cell).or_default().place(rank, effect);
        }
    }

    fn unplace(&mut self, key: (Author, u32)) {
        let Some(held) = self.frames.get(&key) else {
            return;
        };
        for (op, write) in held.writes.iter().enumerate() {
            let rank = held.rank(op);
            if self
                .cells
                .get_mut(&write.cell)
                .is_some_and(|cell| cell.unplace((rank.author, rank.turn, rank.op)))
            {
                count(UNPLACED, 1);
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Forked: the author's chain is cut from the least proof's turn
    /// on, its frames there leaving every cell once.
    fn convict(&mut self, author: Author, turn: u32) {
        if self.cut(author, turn) {
            return;
        }
        let cut = self
            .cuts
            .get(&author)
            .map_or(turn, |held| (*held).min(turn));
        self.cuts.insert(author, cut);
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
            if let Some(held) = self.frames.get_mut(&key) {
                held.writes = Vec::new();
            }
        }
    }

    /// The newest root's audience log grew by one entry, at `era` with chain digest `digest`
    /// (docs/spec/sync/peers.yaml, Room): the frames anchored there place in this commit.
    pub fn extend(&mut self, era: Era, digest: [u8; 32]) {
        if let Some(log) = self.logs.last_mut() {
            log.push((digest, era));
        }
        self.ready();
    }

    /// docs/spec/sync/keys.yaml, Succeeded: the audience succeeded to a new root whose log starts
    /// at `digest`; its era stands above every era before it, its removals counted from 0.
    pub fn succeed(&mut self, digest: [u8; 32]) {
        let era = Era {
            successions: self.successions().saturating_add(1),
            removals: 0,
        };
        self.logs.push(vec![(digest, era)]);
        self.ready();
    }

    fn ready(&mut self) {
        let root = self.successions();
        let length = self.length();
        let ready: Vec<(u32, u32, Author, u32)> = self
            .waiting
            .range(
                (root, 0, Author::default(), 0)
                    ..(root, length.saturating_add(1), Author::default(), 0),
            )
            .copied()
            .collect();
        count(SCANNED, ready.len());
        for key in ready {
            self.waiting.remove(&key);
            let (_, _, author, turn) = key;
            let Some(held) = self.frames.get(&(author, turn)) else {
                continue;
            };
            match self.entry(&held.header) {
                Some((log, _)) if log != held.header.log => self.forget((author, turn)),
                Some((_, era)) if era != held.header.era => self.convict(author, turn),
                Some(_) => {
                    if !self.cut(author, turn) {
                        self.place((author, turn));
                    }
                }
                None => {
                    self.waiting.insert(key);
                }
            }
        }
    }

    fn forget(&mut self, key: (Author, u32)) {
        if let Some(held) = self.frames.remove(&key) {
            self.digests.remove(&held.header.digest);
        }
    }

    /// One fold unit's answer, landed whole: its cells' sources, each with the op index of the
    /// write that stands, and the unit's marks, one snapshot (docs/spec/sync/peers.yaml, Ranked).
    pub fn land(&mut self, unit: u32, cells: &[(u32, Option<(Reference, u32)>)], marks: Marks) {
        for (cell, source) in cells {
            let floor = source.map(|(reference, op)| reference.rank(op));
            if let Some((reference, _)) = source
                && self.sources.insert(reference.digest)
                && !self.cut(reference.author, reference.turn)
            {
                self.tops
                    .entry(reference.era)
                    .or_default()
                    .offer(*reference);
            }
            self.cells.entry(*cell).or_default().floor = floor;
        }
        for (cell, _) in cells {
            let Some(held) = self.cells.get_mut(cell) else {
                continue;
            };
            for (author, mark) in marks.iter() {
                let decided: Vec<(Author, u32, u32)> = held
                    .authored
                    .range((author, 0, 0)..(author, mark, 0))
                    .map(|(key, _)| *key)
                    .collect();
                count(UNPLACED, decided.len());
                for key in decided {
                    held.unplace(key);
                }
            }
        }
        self.units.insert(unit, marks);
    }

    /// docs/spec/sync/peers.yaml, Released: the author's `rejected` verdict of its record at
    /// `turn`, which takes its writes back.
    pub fn reject(&mut self, author: Author, turn: u32) {
        if self.rejected.insert((author, turn)) {
            self.unplace((author, turn));
        }
    }

    /// docs/spec/sync/peers.yaml, Room: the ordered `Remove` of `account`, which decides its
    /// devices' undecided frames.
    pub fn remove(&mut self, account: u32) {
        if !self.removed.insert(account) {
            return;
        }
        let first = Author { account, device: 0 };
        let keys: Vec<(Author, u32)> = self
            .frames
            .range((first, 0)..)
            .map(|(key, _)| *key)
            .take_while(|(author, _)| author.account == account)
            .collect();
        for key in keys {
            self.unplace(key);
        }
    }

    /// docs/spec/sync/keys.yaml, Slot: a restore is a new device, a new room author whose first
    /// frame names as `prev` the store's last room frame under the author before.
    pub const fn restore(&mut self, author: Author) {
        self.me = author;
        self.turn = 0;
        self.fenced = 0;
    }

    /// What `cell` renders over its landed content (docs/spec/sync/peers.yaml, Ranked; the record
    /// floor): its standing reset and the sums ranked above it, every placed sum where none
    /// stands, which the cell's total holds with no walk.
    #[must_use]
    pub fn render(&self, cell: u32) -> Rendered {
        let Some(held) = self.cells.get(&cell) else {
            return Rendered::default();
        };
        let mut walked = 0;
        // Every placed reset below the landed source is one the record floor absorbs, and none is
        // the source (its record's render wrote the mark that took it out), so the walk starts
        // above the floor: the bound changes no answer, only what a render walks.
        let above = held.floor.map_or(Unbounded, Excluded);
        let standing = room::stand(
            &mut held.resets.range((above, Unbounded)).rev().copied(),
            &mut |rank| {
                walked += 1;
                self.absorbed(rank.author, rank.turn)
            },
        );
        let sum = standing.map_or(held.total, |rank| {
            held.sums
                .range((Excluded(rank), Unbounded))
                .fold(0, |sum: i128, (_, amount)| {
                    walked += 1;
                    sum + i128::from(*amount)
                })
        });
        let sum = i64::try_from(sum).unwrap_or(if sum < 0 { i64::MIN } else { i64::MAX });
        count(WALKED, walked);
        Rendered {
            standing: standing.map(|rank| (rank.author, rank.turn, rank.op)),
            sum,
        }
    }

    /// The record floor: a placed record some cell's source outranks at a cell it resets, that
    /// cell's unit leaving it undecided, is absorbed at every cell it resets.
    fn absorbed(&self, author: Author, turn: u32) -> bool {
        let Some(held) = self.frames.get(&(author, turn)) else {
            return false;
        };
        held.writes.iter().enumerate().any(|(op, write)| {
            write.effect == Effect::Reset
                && !self.decides(write.unit, author, turn)
                && self
                    .cells
                    .get(&write.cell)
                    .and_then(|cell| cell.floor)
                    .is_some_and(|floor| held.rank(op) < floor)
        })
    }

    /// `cell`'s placed resets from the greatest rank down, each with whether the record floor
    /// absorbs its record: what its standing reset is decided from.
    #[must_use]
    pub fn resets(&self, cell: u32) -> Vec<(Rank, bool)> {
        self.cells
            .get(&cell)
            .into_iter()
            .flat_map(|held| held.resets.iter().rev())
            .map(|rank| (*rank, self.absorbed(rank.author, rank.turn)))
            .collect()
    }

    /// Frames held that wait for the audience log to reach their anchor.
    #[must_use]
    pub fn waits(&self) -> usize {
        self.waiting.len()
    }

    /// The room authors this end holds a proof against.
    pub fn convicted(&self) -> impl Iterator<Item = Author> + '_ {
        self.cuts.keys().copied()
    }

    /// docs/spec/sync/peers.yaml, Observed: the unheld reference of greatest depth a held frame
    /// carries in the capped window, and whom it blames: its own author where an answer carried it
    /// as a cell's source, else its carrier.
    #[must_use]
    pub fn deepest(&self) -> Option<Author> {
        self.frames
            .values()
            .flat_map(|held| {
                held.header
                    .references
                    .iter()
                    .map(move |reference| (held.header.author, reference))
            })
            .filter(|(_, reference)| {
                reference.depth >= room::BOUND >> 1 && !self.digests.contains_key(&reference.digest)
            })
            .max_by_key(|(_, reference)| reference.depth)
            .map(|(carrier, reference)| {
                if self.sources.contains(&reference.digest) {
                    reference.author
                } else {
                    carrier
                }
            })
    }
}
