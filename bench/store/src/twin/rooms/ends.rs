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
//!   (`remote::link::room::units`, `Stream::land`). Its stream is seated among every device the
//!   world's history makes, each under its own Ed25519 key; it keeps what it holds in a store of
//!   its own at every input's end, as the core's turn does (docs/spec/storage/durability.md,
//!   Marker), and a reopen opens a new stream from that store alone (`kernel::Rooms::stand`). Its
//!   own refusals are signed by its device key, and a co-member's verdict reaches it over a link
//!   from the device that relayed it, verified as the link's `Rejected` is.
//!
//! [`Main`] and [`Rev6`] are models in the harness, not product code.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use remote::link::room::{Device, Lease, Member, Message, Motion, Named, Principal, Stream};
use sequence::room::{self as order, Author, Era, Header, Marks, Rank, Reference};
use storage::room::{self as rooms, Effect, Write};
use storage::{EmbeddedStore, StoreSchema};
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
/// The product end's room.
const NAME: &str = "s1";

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
    /// The deployment's answer to this end's own push of `record`: where refused, the `rejected`
    /// verdict its device key signed, for the links to carry (docs/spec/sync/peers.yaml, Released).
    fn verdict(&mut self, record: usize, refused: bool) -> Option<[u8; 64]>;
    /// The `rejected` verdict of `record`, `signature` its author's account's device's, as the link
    /// from the device whose room author is `from` brought it (docs/spec/sync/peers.yaml,
    /// Released): whether the end took it. An end whose design takes refusals from its landings
    /// alone ignores it.
    fn rejected(&mut self, _record: usize, _from: u32, _signature: [u8; 64]) -> bool {
        true
    }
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
    /// The store's refusal of what the end kept or took again, or an honest verdict its link
    /// refused as forged, where one came.
    fn fault(&self) -> Option<&str> {
        None
    }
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

    /// Device `principal`'s end as room author `author`, among devices of `principals`, the room
    /// authors `seated` every device the history makes.
    pub(super) fn open(
        self,
        principal: u32,
        author: u32,
        principals: &[u32],
        seated: &[u32],
    ) -> Box<dyn End> {
        match self {
            Self::Main => Box::new(Main::new(principal, author)),
            Self::Rev6 => Box::new(Rev6::new(author, false)),
            Self::Rev7 => Box::new(Rev6::new(author, true)),
            Self::Product => Box::new(Product::new(author, principals, seated)),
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
            signed: None,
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

    fn verdict(&mut self, record: usize, refused: bool) -> Option<[u8; 64]> {
        if refused {
            self.refused.insert(record);
        }
        None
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
            digest: self.signed.as_ref().map(|signed| signed.0.digest),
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
            signed: None,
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

    fn verdict(&mut self, record: usize, refused: bool) -> Option<[u8; 64]> {
        if refused {
            self.rejected.insert(record);
        }
        None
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

/// A link id no world link takes: the one a verdict arrives on, opened to the device that relays
/// it and closed once it is heard.
const RELAYED: u32 = u32::MAX;

/// The stores the product ends keep, numbered in the process.
static OPENED: AtomicU64 = AtomicU64::new(0);

thread_local! {
    /// The stores of ended product ends, their room cleared, which the next world's ends take
    /// rather than open more: opening one costs a directory and its files.
    static IDLE: std::cell::RefCell<Vec<(PathBuf, EmbeddedStore)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// An audience log step as the keys verified it, which a reopen's stream is opened with
/// (docs/spec/sync/keys.yaml, Succeeded).
#[derive(Clone, Copy)]
enum Logged {
    Succeed([u8; 32]),
    Extend(Era, [u8; 32]),
}

/// The device's own room stream over the world's frames and answers, its links the world's: a
/// harness room author is a device's place among the world's (`rooms::author`), its account the
/// device's principal.
pub(super) struct Product {
    room: Stream,
    principals: Vec<u32>,
    me: Author,
    /// Every device the history makes, seated from the start: a restore's new device among them
    /// (docs/spec/sync/keys.yaml, Slot).
    members: Vec<Member>,
    seed: Option<seal::Seed>,
    /// Closed before its directory goes, as the end drops.
    store: Option<EmbeddedStore>,
    home: PathBuf,
    fault: Option<String>,
    /// The audience logs and the `Remove`s the keys hold, oldest first, which a reopen's stream is
    /// opened with as `kernel::Rooms::stand` opens it.
    logs: Vec<Logged>,
    removed: Vec<u32>,
    /// This device's own records framed whose answer has not come: a reopen finds them queued.
    owed: BTreeSet<usize>,
    records: BTreeMap<(Author, u32), Record>,
    landed: BTreeMap<usize, Content>,
    /// Headers taken and marks landed since `parity` last asked.
    taken: Vec<Header>,
    marked: Vec<Marks>,
}

impl Product {
    fn new(author: u32, principals: &[u32], seated: &[u32]) -> Self {
        let principals = principals.to_vec();
        let me = Self::author(&principals, author);
        let members = Self::members(&principals, seated);
        let seed = Self::seed(author);
        let room = Self::stream(me, &members, seed.as_ref());
        let idle = IDLE.with_borrow_mut(Vec::pop);
        let (home, opened) = if let Some((home, store)) = idle {
            (home, Ok(store))
        } else {
            let home = Self::root().join(OPENED.fetch_add(1, Ordering::Relaxed).to_string());
            let opened = Self::open(&home);
            (home, opened)
        };
        let (store, fault) = match opened {
            Ok(store) => (Some(store), None),
            Err(error) => (None, Some(format!("the store refused: {error}"))),
        };
        Self {
            room,
            principals,
            me,
            members,
            seed,
            store,
            home,
            fault,
            logs: Vec::new(),
            removed: Vec::new(),
            owed: BTreeSet::new(),
            records: BTreeMap::new(),
            landed: BTreeMap::new(),
            taken: Vec::new(),
            marked: Vec::new(),
        }
    }

    fn root() -> PathBuf {
        std::env::temp_dir()
            .join("device-harness")
            .join(format!("twin-rooms-{}", std::process::id()))
    }

    /// Every idle store closed and the directory of all of them removed, as the run ends.
    pub(super) fn close() {
        IDLE.with_borrow_mut(Vec::clear);
        std::fs::remove_dir_all(Self::root()).ok();
    }

    fn open(home: &std::path::Path) -> Result<EmbeddedStore, String> {
        std::fs::remove_dir_all(home).ok();
        std::fs::create_dir_all(home).map_err(|error| error.to_string())?;
        let path = home.join("store").to_string_lossy().into_owned();
        let now = value::Time::decode(1.0, 1.7e12).unwrap_or(value::Time::ZERO);
        let store = EmbeddedStore::open(&path, "", "identity", [0; 32], bench_trace::KEY, now)
            .map_err(|error| error.to_string())?;
        store
            .migration()
            .prepare(&StoreSchema {
                hash: "0".repeat(64),
                tables: Vec::new(),
            })
            .map_err(|error| error.to_string())?;
        Ok(store)
    }

    /// The seed of the device key of the world's room author `author`.
    fn seed(author: u32) -> Option<seal::Seed> {
        seal::Seed::take(author.to_le_bytes().repeat(8))
    }

    fn key(author: u32) -> [u8; 32] {
        Self::seed(author).map_or([0; 32], |seed| seed.key())
    }

    /// The room's members as the verified logs name them: each principal an account, its devices
    /// the room authors of `seated` it holds.
    fn members(principals: &[u32], seated: &[u32]) -> Vec<Member> {
        let mut accounts: BTreeMap<u32, Vec<Device>> = BTreeMap::new();
        for author in seated {
            let named = Self::author(principals, *author);
            accounts.entry(named.account).or_default().push(Device {
                key: Self::key(*author),
                author: named,
            });
        }
        accounts
            .into_iter()
            .map(|(account, devices)| {
                let mut root = [1; 32];
                let mut admitted = [2; 32];
                if let (Some(root), Some(admitted)) =
                    (root.first_chunk_mut::<4>(), admitted.first_chunk_mut::<4>())
                {
                    *root = account.to_le_bytes();
                    *admitted = account.to_le_bytes();
                }
                Member {
                    root,
                    admitted,
                    devices,
                }
            })
            .collect()
    }

    /// The stream of the device `me` among `members`, every cell numbered in the world's order.
    fn stream(me: Author, members: &[Member], seed: Option<&seal::Seed>) -> Stream {
        let secret = seed.map_or([0; 32], |seed| *seed.bytes());
        let key = seed.map_or([0; 32], seal::Seed::key);
        let mut room = Stream::new(NAME, [0; 32], key, me, &secret, members);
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
        room
    }

    /// docs/spec/storage/durability.md, Marker: what the stream took or wrote this input, kept in
    /// the store before the turn ends.
    fn kept(&mut self) {
        let (Some(store), None) = (&self.store, &self.fault) else {
            return;
        };
        if let Err(error) = self.room.persist(store) {
            self.fault = Some(format!("the store refused: {error}"));
        }
    }

    fn log(room: &mut Stream, logged: Logged) {
        match logged {
            Logged::Succeed(digest) => room.order().succeed(digest),
            Logged::Extend(era, digest) => room.order().extend(era, digest),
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
            digest: reference
                .digest
                .unwrap_or_else(|| Self::digest(reference.id)),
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

    /// The header an end taking `frame` holds, and its signature: its author's as written, or,
    /// where the world rewrote the frame after it was signed (a split log, a forged reference), the
    /// header it now states under the digest of its own bytes and no signature.
    fn header(&self, frame: &Frame) -> (Header, [u8; 64]) {
        let Some(signed) = &frame.signed else {
            let header = Header {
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
            };
            return (header, [0; 64]);
        };
        let (mut header, signature) = (signed.0.clone(), signed.1);
        let log = Self::digest(frame.log);
        let stated = header.references.len();
        if header.log == log && frame.refs.len() <= stated {
            return (header, signature);
        }
        header.log = log;
        header.references.extend(
            frame
                .refs
                .iter()
                .skip(stated)
                .map(|reference| self.reference(reference)),
        );
        let mut bytes = Writer::new();
        header.encode(&mut bytes);
        header.digest = remote::link::room::digest(NAME, &bytes.finish());
        (header, [0; 64])
    }
}

impl End for Product {
    fn write(&mut self, record: &Record, principal: u32) -> Option<Frame> {
        let seed = self.seed.as_ref();
        let written = self.room.write(
            Self::writes(record),
            Self::digest(Frame::digest(record.id)),
            Self::principal(record.id),
            &mut |header| {
                let mut bytes = Writer::new();
                header.encode(&mut bytes);
                let digest = remote::link::room::digest(NAME, &bytes.finish());
                (digest, seed.map_or([0; 64], |seed| seed.roomed(&digest)))
            },
            &Delivered,
        )?;
        let header = &written.header;
        self.records
            .insert((header.author, header.turn), record.clone());
        self.taken.push(header.clone());
        self.owed.insert(record.id);
        self.kept();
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
                    digest: Some(reference.digest),
                })
                .collect(),
            chain: header.chain,
            signed: Some(Box::new((header.clone(), written.signature))),
        })
    }

    fn receive(&mut self, frame: &Frame) {
        let (header, signature) = self.header(frame);
        self.records
            .insert((header.author, header.turn), frame.record.clone());
        self.taken.push(header.clone());
        self.room.take(
            None,
            &rooms::Frame {
                header,
                signature,
                writes: Self::writes(&frame.record),
            },
            &Delivered,
        );
        self.kept();
    }

    fn send(&mut self, frame: &Frame) {
        self.room
            .order()
            .send(Self::author(&self.principals, frame.author), frame.turn);
    }

    fn land(&mut self, answer: &Answer<'_>) {
        while self.room.room().successions() < answer.successions {
            let successions = self.room.room().successions() + 1;
            let logged = Logged::Succeed(Self::digest(super::log(successions, 0)));
            self.logs.push(logged);
            Self::log(&mut self.room, logged);
        }
        while self.room.room().length() < answer.removals {
            let removals = self.room.room().length() + 1;
            let successions = self.room.room().successions();
            let logged = Logged::Extend(
                Era {
                    successions,
                    removals,
                },
                Self::digest(super::log(successions, removals)),
            );
            self.logs.push(logged);
            Self::log(&mut self.room, logged);
        }
        for principal in &answer.removed {
            if !self.removed.contains(principal) {
                self.removed.push(*principal);
            }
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
        if let Ok(rows) = remote::link::room::units(&bytes) {
            for (table, row, units) in rows {
                for (unit, marks, cells) in units {
                    self.marked.push(marks.clone());
                    self.room.land(&table, &row, &unit, &cells, marks);
                }
            }
        }
        self.kept();
    }

    /// As `kernel::Rooms::settled` answers it: the frame no longer owed, and where refused, the
    /// device key's signed verdict.
    fn verdict(&mut self, record: usize, refused: bool) -> Option<[u8; 64]> {
        self.owed.remove(&record);
        let principal = Self::principal(record);
        self.room.answered(principal);
        let mut said = None;
        if refused && let Some(seed) = &self.seed {
            self.room.rejected(principal, &mut |statement| {
                let signature = seed.said(statement);
                said = Some(signature);
                signature
            });
        }
        self.kept();
        said
    }

    fn rejected(&mut self, record: usize, from: u32, signature: [u8; 64]) -> bool {
        let written = self
            .records
            .iter()
            .find(|(_, held)| held.id == record)
            .map(|(key, _)| *key);
        let Some((author, turn)) = written else {
            return false;
        };
        let (before, forged) = (self.room.counts.verdicts, self.room.counts.forged);
        self.room.linked(RELAYED, &Self::key(from));
        self.room.received(
            RELAYED,
            Message::Rejected {
                author,
                turn,
                signature,
            },
            &Delivered,
        );
        self.room.unlinked(RELAYED);
        self.room.effects().for_each(drop);
        if self.room.counts.forged > forged && self.fault.is_none() {
            self.fault = Some(format!(
                "the verdict of {}'s turn {turn}, signed by its account's device, faulted its link",
                author.device
            ));
        }
        self.kept();
        self.room.counts.verdicts > before
    }

    /// As `kernel::Rooms::stand` opens a room the keys seat: a new stream, the audience logs as
    /// the keys hold them, the store's frames, verdicts, proofs and landings taken again, each
    /// `Remove` the logs ordered, and the records still queued owed their answers.
    fn reopen(&mut self) {
        let mut room = Self::stream(self.me, &self.members, self.seed.as_ref());
        for logged in &self.logs {
            Self::log(&mut room, *logged);
        }
        if let (Some(store), None) = (&self.store, &self.fault)
            && let Err(error) = room.restore(store)
        {
            self.fault = Some(format!("the store refused: {error}"));
        }
        for principal in &self.removed {
            room.order().remove(*principal);
        }
        room.owing(&mut self.owed.iter().map(|record| Self::principal(*record)));
        self.room = room;
        self.kept();
    }

    /// The keys seat the restored device as a new room author (docs/spec/sync/keys.yaml, Slot).
    fn restore(&mut self, author: u32) {
        self.me = Self::author(&self.principals, author);
        self.seed = Self::seed(author);
        self.room.seat(self.me, &self.members);
        self.kept();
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

    fn fault(&self) -> Option<&str> {
        self.fault.as_deref()
    }
}

impl Drop for Product {
    fn drop(&mut self) {
        let Some(store) = self.store.take() else {
            return;
        };
        if self.fault.is_none() && store.rooms().clear(NAME).is_ok() {
            let home = std::mem::take(&mut self.home);
            IDLE.with_borrow_mut(|idle| idle.push((home, store)));
        } else {
            drop(store);
            std::fs::remove_dir_all(&self.home).ok();
        }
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
