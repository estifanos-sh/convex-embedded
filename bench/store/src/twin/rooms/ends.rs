//! The ends a rooms world runs: each a device's rendering rule behind one trait, so the world's
//! checks read only what an end shows and never how it decided it.
//!
//! - [`Main`] is main today: a device places the frames of its own principal's devices
//!   (docs/spec/sync/peers.yaml, Placed, Released: a placed record folds over the view until a
//!   landed status shows it folded) and no other's, for a session is one principal and rooms are
//!   not built.
//! - [`Rev6`] is rooms as revision 6 states them (`arch/rooms.md`; `RoomOrder.lean` of
//!   `rift/wrooms6`): every write of the room, own and sibling alike, placed from its room frame and
//!   ranked `(removals, depth, author, turn, op)`; each row landed from one snapshot with the
//!   decided-through vector its delta subscription reconstructs, read by a cursor over the stamp each
//!   room push computed; the record floor; the fork and lie proofs; `deepest` naming the source's
//!   author where an answer carried it.
//! - [`Rev6`] with `marks` is revision 7 (`arch/rooms.md`, `rift/wrooms7`): each fold unit (here a
//!   row: the counter, or the plain cells) carries a mark a room author, one past the greatest turn
//!   its render took in, landed with the unit's cells; no delta, no cursor; a restore pushes the
//!   signed headers it holds.
//!
//! - [`Product`] is the device's own room rule: `storage::room::Room` over `sequence::room`'s rank,
//!   marks and sorted fold, fed what the world's frames state, and each row's answer as the
//!   deployment's `Answer.rooms` bytes, decoded and landed by name as the core lands them
//!   (`remote::link::room::units`, `Stream::land`).
//!
//! [`Main`] and [`Rev6`] are models in the harness, not product code.

use std::collections::{BTreeMap, BTreeSet};

use remote::link::room::{Lease, Motion, Named, Principal, Stream};
use sequence::room::{self as order, Author, Era, Header, Marks, Rank, Reference};
use storage::room::{self as rooms, Effect, Write};
use value::{Hex, Writer};

use super::{Act, Answer, CELLS, Content, Frame, NAMES, ROWS, Record, Ref, row};

/// revision 6's peers Ranked: an honest end names no frame of its own removal count at or
/// past this depth.
pub(super) const B: u64 = 1 << 62;
/// `deepest` is read in the capped window, a reference near the bound (revision 6's peers Checked,
/// `capped_window`).
const WINDOW: u64 = B >> 1;

/// The table the product end names the world's rows in.
const TABLE: &str = "rooms";

/// A write's rank: removals at the anchor, depth, room author, room turn, op index.
pub(super) type Key = (u32, u64, u32, u32, u32);

pub(super) trait End {
    /// The frame of this end's own write, built and signed in the commit of the write; none where
    /// a proof convicted the end (docs/spec/sync/peers.yaml, Forked).
    fn write(&mut self, record: &Record, principal: u32) -> Option<Frame>;
    /// A frame another end sent or relayed.
    fn receive(&mut self, frame: &Frame);
    /// This end sends `frame` on a link: its burst's fence (docs/spec/storage/durability.md, Marker).
    fn send(&mut self, _frame: &Frame) {}
    /// One row's answer, landed whole.
    fn land(&mut self, answer: &Answer<'_>);
    /// The deployment's answer to this end's own push of `record`.
    fn verdict(&mut self, record: usize, refused: bool);
    /// The `rejected` verdict of `record` its author's device signed, as a link brought it
    /// (docs/spec/sync/peers.yaml, Released): an end whose design takes refusals from its
    /// landings alone ignores it.
    fn rejected(&mut self, _record: usize) {}
    /// The store closed and opened again under a fresh writer (docs/spec/sync/reclaim.yaml, Fresh).
    fn reopen(&mut self);
    /// A backup restored onto a new device: no device key, so a new room author
    /// (docs/spec/sync/keys.yaml, Slot).
    fn restore(&mut self, author: u32);
    fn render(&self, cell: usize) -> Content;
    /// Frames held that wait on an event still to come.
    fn waits(&self) -> usize;
    /// Room authors this end convicted.
    fn convicted(&self) -> Vec<u32>;
    /// Room authors this end's `deepest` names.
    fn blamed(&self) -> Vec<u32>;
    /// What the end's order decided since it was last asked, as lines the TypeScript port checks
    /// (`bench/oracle/rooms.ts`): each header it took, each landing's marks, each cell's standing
    /// reset.
    fn parity(&mut self, _out: &mut Vec<String>) {}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Design {
    Main,
    Rev6,
    Rev7,
    Product,
}

impl Design {
    pub(super) const ALL: [Self; 4] = [Self::Main, Self::Rev6, Self::Rev7, Self::Product];

    pub(super) const fn name(self) -> &'static str {
        match self {
            Self::Main => "main",
            Self::Rev6 => "rev6",
            Self::Rev7 => "rev7",
            Self::Product => "product",
        }
    }

    pub(super) fn decode(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|design| design.name() == name)
    }

    /// Device `principal`'s end as room author `author`, among devices of `principals`.
    pub(super) fn open(self, principal: u32, author: u32, principals: &[u32]) -> Box<dyn End> {
        match self {
            Self::Main => Box::new(Main::new(principal, author)),
            Self::Rev6 => Box::new(Rev6::new(author, false)),
            Self::Rev7 => Box::new(Rev6::new(author, true)),
            Self::Product => Box::new(Product::new(author, principals)),
        }
    }

    /// Whether a restore pushes its queued records with their room frames dropped (revision 6's
    /// keys Slot), not with the signed headers the store holds (revision 7's).
    pub(super) const fn drops(self) -> bool {
        matches!(self, Self::Rev6)
    }
}

/// One row's landing as main reads it: the served cells and the status of every record.
#[derive(Default)]
struct Landed {
    cells: BTreeMap<usize, Content>,
    folded: BTreeSet<usize>,
}

pub(super) struct Main {
    principal: u32,
    author: u32,
    turn: u32,
    clock: u64,
    frames: Vec<Frame>,
    rows: [Landed; ROWS],
    refused: BTreeSet<usize>,
}

impl Main {
    fn new(principal: u32, author: u32) -> Self {
        Self {
            principal,
            author,
            turn: 0,
            clock: 0,
            frames: Vec::new(),
            rows: [Landed::default(), Landed::default()],
            refused: BTreeSet::new(),
        }
    }
}

impl End for Main {
    fn write(&mut self, record: &Record, principal: u32) -> Option<Frame> {
        self.clock += 1;
        let frame = Frame {
            record: record.clone(),
            principal,
            author: self.author,
            turn: self.turn,
            stamp: self.clock,
            id: Frame::digest(record.id),
            succ: 0,
            rem: 0,
            anchor: 0,
            log: 0,
            refs: Vec::new(),
            chain: [0; 32],
        };
        self.turn += 1;
        self.frames.push(frame.clone());
        Some(frame)
    }

    fn receive(&mut self, frame: &Frame) {
        // docs/spec/sync/peers.yaml, Effects: a session is one principal's devices.
        if frame.principal != self.principal {
            return;
        }
        self.clock = self.clock.max(frame.stamp);
        self.frames.push(frame.clone());
    }

    fn land(&mut self, answer: &Answer<'_>) {
        let landed = Landed {
            cells: answer
                .cells
                .iter()
                .map(|(cell, content, _)| (*cell, *content))
                .collect(),
            folded: answer.folded(),
        };
        self.refused.extend(answer.refused());
        if let Some(slot) = self.rows.get_mut(answer.row) {
            *slot = landed;
        }
    }

    fn verdict(&mut self, record: usize, refused: bool) {
        if refused {
            self.refused.insert(record);
        }
    }

    fn reopen(&mut self) {}

    fn restore(&mut self, author: u32) {
        self.author = author;
        self.turn = 0;
    }

    fn render(&self, cell: usize) -> Content {
        let Some(landed) = self.rows.get(row(cell)) else {
            return Content::None;
        };
        let mut content = landed.cells.get(&cell).copied().unwrap_or(Content::None);
        let mut over: Vec<&Frame> = self
            .frames
            .iter()
            .filter(|frame| {
                !landed.folded.contains(&frame.record.id)
                    && !self.refused.contains(&frame.record.id)
                    && frame.record.writes.iter().any(|(at, _)| *at == cell)
            })
            .collect();
        over.sort_by_key(|frame| (frame.stamp, frame.author, frame.turn));
        for frame in over {
            for (at, act) in &frame.record.writes {
                if *at == cell {
                    content = content.apply(*act);
                }
            }
        }
        content
    }

    fn waits(&self) -> usize {
        0
    }

    fn convicted(&self) -> Vec<u32> {
        Vec::new()
    }

    fn blamed(&self) -> Vec<u32> {
        Vec::new()
    }
}

/// One row's landing as revision 6 reads it: each cell's content and floor (its source's rank),
/// and the decided-through vector of the snapshot it came from.
#[derive(Default, Clone)]
struct Snap {
    cells: BTreeMap<usize, (Content, Option<Key>)>,
    thru: BTreeMap<u32, u32>,
}

pub(super) struct Rev6 {
    /// Revision 7: decided by the landed unit's marks, not a delta.
    marks: bool,
    author: u32,
    turn: u32,
    prev: Option<Ref>,
    frames: Vec<Frame>,
    rows: [Snap; ROWS],
    vector: BTreeMap<u32, u32>,
    cursor: u64,
    rejected: BTreeSet<usize>,
    removed: BTreeSet<u32>,
    removals: u32,
    sources: Vec<Ref>,
}

impl Frame {
    pub(super) const fn digest(record: usize) -> u64 {
        record as u64 + 1
    }

    fn eff(&self, reference: &Ref) -> u64 {
        if reference.rem == self.rem {
            reference.d
        } else {
            0
        }
    }

    /// One past the greatest depth the frame carries in its own removal count.
    pub(super) fn depth(&self) -> u64 {
        1 + self
            .refs
            .iter()
            .map(|reference| self.eff(reference))
            .max()
            .unwrap_or(0)
    }

    pub(super) fn reference(&self) -> Ref {
        Ref {
            author: self.author,
            turn: self.turn,
            id: self.id,
            succ: self.succ,
            rem: self.rem,
            d: self.depth(),
        }
    }

    fn key(&self, op: usize) -> Key {
        (
            self.rem,
            self.depth(),
            self.author,
            self.turn,
            u32::try_from(op).unwrap_or(u32::MAX),
        )
    }

    fn malformed(&self) -> bool {
        B < self.depth()
            || self.refs.len() > 2
            || self
                .refs
                .iter()
                .any(|r| r.author == self.author && r.turn + 1 != self.turn)
            || self.refs.iter().any(|r| self.rem < r.rem)
    }
}

impl Rev6 {
    fn new(author: u32, marks: bool) -> Self {
        Self {
            marks,
            author,
            turn: 0,
            prev: None,
            frames: Vec::new(),
            rows: [Snap::default(), Snap::default()],
            vector: BTreeMap::new(),
            cursor: 0,
            rejected: BTreeSet::new(),
            removed: BTreeSet::new(),
            removals: 0,
            sources: Vec::new(),
        }
    }

    /// revision 6's peers Checked: a proof against `frame`'s chain at its turn.
    fn proof(&self, frame: &Frame) -> bool {
        frame.malformed()
            || self.frames.iter().any(|other| {
                other.author == frame.author && other.turn == frame.turn && other.id != frame.id
            })
            || frame.refs.iter().any(|reference| {
                self.frames
                    .iter()
                    .any(|held| reference.id == held.id && *reference != held.reference())
            })
    }

    /// revision 6's peers Forked: an author's frames from a proof's turn on leave.
    fn cut(&self, author: u32, turn: u32) -> bool {
        self.frames
            .iter()
            .any(|frame| frame.author == author && frame.turn <= turn && self.proof(frame))
    }

    fn waiting(&self, frame: &Frame) -> bool {
        frame.anchor > self.removals
    }

    fn decides(&self, cell: usize, frame: &Frame) -> bool {
        let thru = self
            .rows
            .get(row(cell))
            .and_then(|snap| snap.thru.get(&frame.author).copied())
            .unwrap_or(0);
        frame.turn < thru
            || self.rejected.contains(&frame.record.id)
            || self.removed.contains(&frame.principal)
    }

    fn floor(&self, cell: usize) -> Option<Key> {
        self.rows
            .get(row(cell))
            .and_then(|snap| snap.cells.get(&cell))
            .and_then(|(_, floor)| *floor)
    }

    /// The record floor: a placed record some cell's source outranks is absorbed at every cell
    /// it resets.
    fn absorbed(&self, frame: &Frame) -> bool {
        frame
            .record
            .writes
            .iter()
            .enumerate()
            .any(|(op, (cell, act))| {
                matches!(act, Act::Set(_))
                    && !self.decides(*cell, frame)
                    && self
                        .floor(*cell)
                        .is_some_and(|source| frame.key(op) < source)
            })
    }

    fn placed(&self, cell: usize) -> Vec<(Key, Act)> {
        let mut writes = Vec::new();
        for frame in &self.frames {
            if self.decides(cell, frame)
                || self.cut(frame.author, frame.turn)
                || self.waiting(frame)
            {
                continue;
            }
            let absorbed = self.absorbed(frame);
            for (op, (at, act)) in frame.record.writes.iter().enumerate() {
                if *at == cell && !(absorbed && matches!(act, Act::Set(_))) {
                    writes.push((frame.key(op), *act));
                }
            }
        }
        writes.sort_by_key(|(key, _)| *key);
        writes
    }

    /// The deepest frame of the end's removal count it knows, held or a landed source, not its own.
    fn top(&self) -> Option<Ref> {
        self.frames
            .iter()
            .map(Frame::reference)
            .chain(self.sources.iter().cloned())
            .filter(|reference| reference.rem == self.removals && reference.author != self.author)
            .max_by_key(|reference| reference.d)
    }
}

impl End for Rev6 {
    fn write(&mut self, record: &Record, principal: u32) -> Option<Frame> {
        let mut refs: Vec<Ref> = self.prev.iter().cloned().collect();
        if let Some(top) = self.top() {
            refs.push(top);
        }
        let frame = Frame {
            record: record.clone(),
            principal,
            author: self.author,
            turn: self.turn,
            stamp: 0,
            id: Frame::digest(record.id),
            succ: 0,
            rem: self.removals,
            anchor: self.removals,
            log: super::log(0, self.removals),
            refs,
            chain: [0; 32],
        };
        self.turn += 1;
        self.prev = Some(frame.reference());
        self.frames.push(frame.clone());
        Some(frame)
    }

    fn receive(&mut self, frame: &Frame) {
        self.frames.push(frame.clone());
    }

    fn land(&mut self, answer: &Answer<'_>) {
        self.removals = answer.removals;
        self.removed.extend(answer.removed.iter().copied());
        self.rejected.extend(answer.refused());
        // revision 6's peers Ranked: the rows that moved since the cursor, the cursor the
        // greatest stamp landed (review 6, F3: a stamp the mutation computed).
        let rows = if self.marks {
            Vec::new()
        } else {
            answer.thru_rows()
        };
        let mut cursor = self.cursor;
        for (author, thru, stamp) in rows {
            if stamp > self.cursor {
                let at = self.vector.entry(author).or_insert(0);
                *at = (*at).max(thru);
                cursor = cursor.max(stamp);
            }
        }
        self.cursor = cursor;
        let mut snap = Snap {
            cells: BTreeMap::new(),
            thru: if self.marks {
                answer.marks()
            } else {
                self.vector.clone()
            },
        };
        for (cell, content, source) in &answer.cells {
            let floor = source.as_ref().map(|(reference, op)| {
                (
                    reference.rem,
                    reference.d,
                    reference.author,
                    reference.turn,
                    *op,
                )
            });
            if let Some((reference, _)) = source
                && !self.sources.contains(reference)
            {
                self.sources.push(reference.clone());
            }
            snap.cells.insert(*cell, (*content, floor));
        }
        if let Some(slot) = self.rows.get_mut(answer.row) {
            *slot = snap;
        }
    }

    fn verdict(&mut self, record: usize, refused: bool) {
        if refused {
            self.rejected.insert(record);
        }
    }

    fn reopen(&mut self) {}

    fn restore(&mut self, author: u32) {
        self.author = author;
        self.turn = 0;
    }

    fn render(&self, cell: usize) -> Content {
        let (mut content, mut floor) = self
            .rows
            .get(row(cell))
            .and_then(|snap| snap.cells.get(&cell).copied())
            .unwrap_or((Content::None, None));
        for (key, act) in self.placed(cell) {
            match act {
                Act::Set(value) => {
                    if floor.is_none_or(|standing| standing < key) {
                        content = Content::Val(value);
                        floor = Some(key);
                    }
                }
                Act::Add => content = content.apply(Act::Add),
            }
        }
        content
    }

    fn waits(&self) -> usize {
        self.frames
            .iter()
            .filter(|frame| self.waiting(frame))
            .count()
    }

    fn convicted(&self) -> Vec<u32> {
        let mut authors: Vec<u32> = self
            .frames
            .iter()
            .filter(|frame| self.proof(frame))
            .map(|frame| frame.author)
            .collect();
        authors.dedup();
        authors
    }

    /// docs/spec/sync/peers.yaml, Observed: the deepest reference in the capped window a held frame
    /// carries that names no held header, blaming the source's author where an answer carried it, else the carrier.
    fn blamed(&self) -> Vec<u32> {
        let unheld = self
            .frames
            .iter()
            .flat_map(|frame| frame.refs.iter().map(move |reference| (frame, reference)))
            .filter(|(_, reference)| {
                reference.d >= WINDOW && self.frames.iter().all(|held| held.id != reference.id)
            })
            .max_by_key(|(_, reference)| reference.d);
        unheld
            .map(|(carrier, reference)| {
                if self.sources.contains(reference) {
                    reference.author
                } else {
                    carrier.author
                }
            })
            .into_iter()
            .collect()
    }
}

/// The world delivers every body: each end takes what it was handed.
struct Delivered;

impl Lease for Delivered {
    fn covers(&self, _: u32, _: &[remote::link::room::Named]) -> bool {
        true
    }
    fn read(&self, _: u32, _: &str, _: &str, _: &str) -> bool {
        false
    }
}

/// The device's own room stream over the world's frames and answers, its links the world's: a
/// harness room author is a device's place among the world's (`rooms::author`), its account the
/// device's principal.
pub(super) struct Product {
    room: Stream,
    principals: Vec<u32>,
    records: BTreeMap<(Author, u32), Record>,
    landed: BTreeMap<usize, Content>,
    /// Headers taken and marks landed since `parity` last asked.
    taken: Vec<Header>,
    marked: Vec<Marks>,
}

impl Product {
    fn new(author: u32, principals: &[u32]) -> Self {
        let principals = principals.to_vec();
        let mut room = Stream::new(
            "s1",
            [0; 32],
            [0; 32],
            Self::author(&principals, author),
            &[0; 32],
            &[],
        );
        // Names every cell in the world's numbering, so frames written and taken by number and
        // answers landed by name meet at the same cells and units.
        let named: Vec<Named> = (0..CELLS)
            .map(|cell| Named {
                table: TABLE.to_owned(),
                row: row(cell).to_string(),
                field: NAMES.get(cell).copied().unwrap_or("?").to_owned(),
                own: false,
                effect: Effect::Reset,
                epoch: None,
                motion: Motion::Stay,
                value: None,
            })
            .collect();
        room.number(&named);
        Self {
            room,
            principals,
            records: BTreeMap::new(),
            landed: BTreeMap::new(),
            taken: Vec::new(),
            marked: Vec::new(),
        }
    }

    fn author(principals: &[u32], author: u32) -> Author {
        if author == 0 {
            return Author::SYNTHESIZED;
        }
        let device = usize::try_from(author - 1).unwrap_or(usize::MAX) % 100;
        Author {
            account: principals.get(device).copied().unwrap_or(0),
            device: author,
        }
    }

    fn digest(id: u64) -> [u8; 32] {
        let mut digest = [0; 32];
        if let Some(head) = digest.first_chunk_mut::<8>() {
            *head = id.to_le_bytes();
        }
        digest
    }

    fn id(digest: &[u8; 32]) -> u64 {
        digest
            .first_chunk::<8>()
            .copied()
            .map_or(0, u64::from_le_bytes)
    }

    fn reference(&self, reference: &Ref) -> Reference {
        Reference {
            author: Self::author(&self.principals, reference.author),
            turn: reference.turn,
            digest: Self::digest(reference.id),
            era: Era {
                successions: reference.succ,
                removals: reference.rem,
            },
            depth: reference.d,
        }
    }

    /// The principal record a frame of the world's record `id` projects: one counter a record,
    /// so an end finds its own frame of a push its deployment answered.
    fn principal(id: usize) -> Principal {
        Principal {
            writer: [0; 17],
            counter: id as u64 + 1,
        }
    }

    fn writes(record: &Record) -> Vec<Write> {
        record
            .writes
            .iter()
            .map(|(cell, act)| Write {
                unit: u32::try_from(row(*cell)).unwrap_or(0),
                cell: u32::try_from(*cell).unwrap_or(0),
                effect: match act {
                    Act::Set(_) => Effect::Reset,
                    Act::Add => Effect::Sum(1),
                },
            })
            .collect()
    }

    /// The row's answer as the deployment's `Answer.rooms` writes it
    /// (`packages/embedded/src/server/answer.ts`; `component/room.ts`, `Room.render`): one row, its
    /// one fold unit `""` with its marks, its cells' distinct sources and each cell's source index,
    /// a cell no source names left out.
    fn rooms(&self, answer: &Answer<'_>, marks: &Marks) -> Vec<u8> {
        let mut kept: Vec<Reference> = Vec::new();
        let mut cells: Vec<(&str, usize)> = Vec::new();
        for (cell, _, source) in &answer.cells {
            let Some((reference, _)) = source else {
                continue;
            };
            let reference = self.reference(reference);
            let at = kept
                .iter()
                .position(|held| *held == reference)
                .unwrap_or_else(|| {
                    kept.push(reference);
                    kept.len() - 1
                });
            cells.push((NAMES.get(*cell).copied().unwrap_or("?"), at));
        }
        cells.sort_unstable();
        let mut encoded = Writer::new();
        marks.encode(&mut encoded);
        let mut sources = Writer::new();
        sources.count(kept.len());
        for reference in &kept {
            reference.encode(&mut sources);
        }
        let mut out = Writer::new();
        out.count(1);
        out.str(TABLE);
        out.str(&answer.row.to_string());
        out.count(1);
        out.str("");
        out.bytes(&encoded.finish());
        out.bytes(&sources.finish());
        out.count(cells.len());
        for (cell, at) in cells {
            out.str(cell);
            out.count(at);
        }
        out.finish()
    }

    fn header(&self, frame: &Frame) -> Header {
        Header {
            author: Self::author(&self.principals, frame.author),
            turn: frame.turn,
            anchor: frame.anchor,
            log: Self::digest(frame.log),
            era: Era {
                successions: frame.succ,
                removals: frame.rem,
            },
            body: Self::digest(frame.id),
            writer: [0; 17],
            counter: Self::principal(frame.record.id).counter,
            chain: frame.chain,
            deletes: Vec::new(),
            references: frame
                .refs
                .iter()
                .map(|reference| self.reference(reference))
                .collect(),
            digest: Self::digest(frame.id),
        }
    }
}

impl End for Product {
    fn write(&mut self, record: &Record, principal: u32) -> Option<Frame> {
        let digest = Self::digest(Frame::digest(record.id));
        let written = self.room.write(
            Self::writes(record),
            digest,
            Self::principal(record.id),
            &mut |_| (digest, [0; 64]),
            &Delivered,
        )?;
        let header = &written.header;
        self.records
            .insert((header.author, header.turn), record.clone());
        self.taken.push(header.clone());
        Some(Frame {
            record: record.clone(),
            principal,
            author: header.author.device,
            turn: header.turn,
            stamp: 0,
            id: Self::id(&header.digest),
            succ: header.era.successions,
            rem: header.era.removals,
            anchor: header.anchor,
            log: Self::id(&header.log),
            refs: header
                .references
                .iter()
                .map(|reference| Ref {
                    author: reference.author.device,
                    turn: reference.turn,
                    id: Self::id(&reference.digest),
                    succ: reference.era.successions,
                    rem: reference.era.removals,
                    d: reference.depth,
                })
                .collect(),
            chain: header.chain,
        })
    }

    fn receive(&mut self, frame: &Frame) {
        let header = self.header(frame);
        self.records
            .insert((header.author, header.turn), frame.record.clone());
        self.taken.push(header.clone());
        self.room.take(
            None,
            &rooms::Frame {
                header,
                signature: [0; 64],
                writes: Self::writes(&frame.record),
            },
            &Delivered,
        );
    }

    fn send(&mut self, frame: &Frame) {
        self.room
            .order()
            .send(Self::author(&self.principals, frame.author), frame.turn);
    }

    fn land(&mut self, answer: &Answer<'_>) {
        while self.room.room().successions() < answer.successions {
            let successions = self.room.room().successions() + 1;
            self.room
                .order()
                .succeed(Self::digest(super::log(successions, 0)));
        }
        while self.room.room().length() < answer.removals {
            let removals = self.room.room().length() + 1;
            let successions = self.room.room().successions();
            self.room.order().extend(
                Era {
                    successions,
                    removals,
                },
                Self::digest(super::log(successions, removals)),
            );
        }
        for principal in &answer.removed {
            self.room.order().remove(*principal);
        }
        let mut marks = Marks::default();
        for (author, mark) in answer.marks() {
            if let Some(turn) = mark.checked_sub(1) {
                marks.take(Self::author(&self.principals, author), turn);
            }
        }
        for (cell, content, _) in &answer.cells {
            self.landed.insert(*cell, *content);
        }
        let bytes = self.rooms(answer, &marks);
        let Ok(rows) = remote::link::room::units(&bytes) else {
            return;
        };
        for (table, row, units) in rows {
            for (unit, marks, cells) in units {
                self.marked.push(marks.clone());
                self.room.land(&table, &row, &unit, &cells, marks);
            }
        }
    }

    fn verdict(&mut self, record: usize, refused: bool) {
        if refused {
            self.room
                .rejected(Self::principal(record), &mut |_| [0; 64]);
        }
    }

    fn rejected(&mut self, record: usize) {
        let written = self
            .records
            .iter()
            .find(|(_, held)| held.id == record)
            .map(|(key, _)| *key);
        if let Some((author, turn)) = written {
            self.room.decide(None, author, turn, [0; 64]);
        }
    }

    fn reopen(&mut self) {}

    fn restore(&mut self, author: u32) {
        self.room
            .order()
            .restore(Self::author(&self.principals, author));
    }

    fn render(&self, cell: usize) -> Content {
        let rendered = self.room.room().render(u32::try_from(cell).unwrap_or(0));
        let standing = rendered.standing.and_then(|(author, turn, op)| {
            self.records
                .get(&(author, turn))
                .and_then(|record| record.writes.get(usize::try_from(op).ok()?))
                .map(|(_, act)| *act)
        });
        let landed = self.landed.get(&cell).copied().unwrap_or(Content::None);
        let mut content = standing.map_or(landed, |act| landed.apply(act));
        for _ in 0..rendered.sum {
            content = content.apply(Act::Add);
        }
        content
    }

    fn waits(&self) -> usize {
        self.room.room().waits()
    }

    fn convicted(&self) -> Vec<u32> {
        self.room
            .room()
            .convicted()
            .map(|author| author.device)
            .collect()
    }

    fn parity(&mut self, out: &mut Vec<String>) {
        for header in std::mem::take(&mut self.taken) {
            let mut bytes = Writer::new();
            header.encode(&mut bytes);
            let ranks: Vec<String> = (0..3).map(|op| rank(&header.rank(op))).collect();
            out.push(format!(
                "{{\"header\":\"{}\",\"digest\":\"{}\",\"depth\":\"{}\",\"malformed\":{},\"ranks\":[{}]}}",
                Hex::encode(&bytes.finish()),
                Hex::encode(&header.digest),
                header.depth(),
                header.malformed(),
                ranks.join(",")
            ));
        }
        for marks in std::mem::take(&mut self.marked) {
            let mut bytes = Writer::new();
            marks.encode(&mut bytes);
            let authors: BTreeSet<Author> =
                self.records.keys().map(|(author, _)| *author).collect();
            let mut asks = Vec::new();
            for author in authors {
                for turn in 0..4 {
                    asks.push(format!(
                        "[{},{},{turn},{}]",
                        author.account,
                        author.device,
                        marks.decides(author, turn)
                    ));
                }
            }
            out.push(format!(
                "{{\"marks\":\"{}\",\"asks\":[{}]}}",
                Hex::encode(&bytes.finish()),
                asks.join(",")
            ));
        }
        for cell in 0..CELLS {
            let resets = self.room.room().resets(u32::try_from(cell).unwrap_or(0));
            if resets.is_empty() {
                continue;
            }
            let standing = order::stand(&mut resets.iter().map(|(rank, _)| *rank), &mut |rank| {
                resets
                    .iter()
                    .any(|(held, absorbed)| held == rank && *absorbed)
            });
            let spelled: Vec<String> = resets
                .iter()
                .map(|(at, absorbed)| format!("[{},{absorbed}]", rank(at)))
                .collect();
            out.push(format!(
                "{{\"resets\":[{}],\"standing\":{}}}",
                spelled.join(","),
                standing.as_ref().map_or_else(|| "null".to_owned(), rank)
            ));
        }
    }

    fn blamed(&self) -> Vec<u32> {
        self.room
            .room()
            .deepest()
            .map(|author| author.device)
            .into_iter()
            .collect()
    }
}

/// A rank as the parity lines spell it: successions, removals, depth (text), account, device,
/// turn, op.
fn rank(rank: &Rank) -> String {
    format!(
        "[{},{},\"{}\",{},{},{},{}]",
        rank.era.successions,
        rank.era.removals,
        rank.depth,
        rank.author.account,
        rank.author.device,
        rank.turn,
        rank.op
    )
}

/// Every cell an end shows.
pub(super) fn shown(end: &dyn End) -> [Content; CELLS] {
    let mut cells = [Content::None; CELLS];
    for (cell, slot) in cells.iter_mut().enumerate() {
        *slot = end.render(cell);
    }
    cells
}
