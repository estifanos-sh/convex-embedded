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
//! Both are models in the harness, not product code: the product lanes replace them with the
//! device's own end.

use std::collections::{BTreeMap, BTreeSet};

use super::{Act, Answer, CELLS, Content, Frame, ROWS, Record, Ref, row};

/// revision 6's peers Ranked: an honest end names no frame of its own removal count at or
/// past this depth.
pub(super) const B: u64 = 1 << 62;
/// `deepest` is read in the capped window, a reference near the bound (revision 6's peers Checked,
/// `capped_window`).
const WINDOW: u64 = B >> 1;

/// A write's rank: removals at the anchor, depth, room author, room turn, op index.
pub(super) type Key = (u32, u64, u32, u32, u32);

pub(super) trait End {
    /// The frame of this end's own write, built and signed in the commit of the write.
    fn write(&mut self, record: &Record, principal: u32) -> Frame;
    /// A frame another end sent or relayed.
    fn receive(&mut self, frame: &Frame);
    /// One row's answer, landed whole.
    fn land(&mut self, answer: &Answer<'_>);
    /// The deployment's answer to this end's own push of `record`.
    fn verdict(&mut self, record: usize, refused: bool);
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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Design {
    Main,
    Rev6,
    Rev7,
}

impl Design {
    pub(super) const ALL: [Self; 3] = [Self::Main, Self::Rev6, Self::Rev7];

    pub(super) const fn name(self) -> &'static str {
        match self {
            Self::Main => "main",
            Self::Rev6 => "rev6",
            Self::Rev7 => "rev7",
        }
    }

    pub(super) fn decode(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|design| design.name() == name)
    }

    pub(super) fn open(self, principal: u32, author: u32) -> Box<dyn End> {
        match self {
            Self::Main => Box::new(Main::new(principal, author)),
            Self::Rev6 => Box::new(Rev6::new(author, false)),
            Self::Rev7 => Box::new(Rev6::new(author, true)),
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
    fn write(&mut self, record: &Record, principal: u32) -> Frame {
        self.clock += 1;
        let frame = Frame {
            record: record.clone(),
            principal,
            author: self.author,
            turn: self.turn,
            stamp: self.clock,
            id: Frame::digest(record.id),
            rem: 0,
            anchor: 0,
            refs: Vec::new(),
        };
        self.turn += 1;
        self.frames.push(frame.clone());
        frame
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
    fn write(&mut self, record: &Record, principal: u32) -> Frame {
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
            rem: self.removals,
            anchor: self.removals,
            refs,
        };
        self.turn += 1;
        self.prev = Some(frame.reference());
        self.frames.push(frame.clone());
        frame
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

/// Every cell an end shows.
pub(super) fn shown(end: &dyn End) -> [Content; CELLS] {
    let mut cells = [Content::None; CELLS];
    for (cell, slot) in cells.iter_mut().enumerate() {
        *slot = end.render(cell);
    }
    cells
}
