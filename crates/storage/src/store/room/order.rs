//! docs/spec/sync/peers.yaml, Room, Ranked, Checked, Forked, Overlaid, Committed, Lent;
//! docs/spec/storage/durability.md, Marker

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound::{Excluded, Included, Unbounded};

use sequence::room::{Author, Era, Header, Marks, Rank, Reference, Scope};

use super::check::Conviction;
use super::render::{Change, note};
use crate::store::order::Event;
use crate::store::room::claims::Claims;
use crate::store::room::moves::Motion;

/// docs/spec/sync/peers.yaml, Projected, Departed
pub type Audience<'a> = dyn Fn(&str, &str) -> bool + 'a;

/// docs/spec/sync/peers.yaml, Effects, Ranked
pub type Projector<'a> = dyn FnMut(&Event<'_, '_>, &str, crate::types::Writes) -> Result<(), crate::error::StorageError>
    + 'a;

/// docs/spec/sync/peers.yaml, Ranked
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Reset,
    Sum(i64),
}

/// docs/spec/sync/peers.yaml, Forked
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pruned {
    Header,
    Gone,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RowKey {
    Packed { length: u8, bytes: [u8; ROW] },
    Shared(std::sync::Arc<[u8]>),
}

pub const ROW: usize = 30;

impl RowKey {
    #[must_use]
    pub fn new(packed: &[u8]) -> Self {
        let mut bytes = [0; ROW];
        match (bytes.get_mut(..packed.len()), u8::try_from(packed.len())) {
            (Some(at), Ok(length)) => {
                at.copy_from_slice(packed);
                Self::Packed { length, bytes }
            }
            _ => Self::Shared(std::sync::Arc::from(packed)),
        }
    }

    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        match self {
            Self::Packed { length, bytes } => bytes.get(..usize::from(*length)).unwrap_or_default(),
            Self::Shared(bytes) => bytes,
        }
    }
}

impl Default for RowKey {
    fn default() -> Self {
        Self::Packed {
            length: 0,
            bytes: [0; ROW],
        }
    }
}

/// docs/spec/sync/peers.yaml, Projected, Departed
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UnitKey {
    pub table: u32,
    pub row: RowKey,
    pub field: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CellKey {
    pub unit: UnitKey,
    pub field: u32,
}

impl CellKey {
    #[must_use]
    pub fn low() -> Self {
        Self {
            unit: UnitKey {
                table: 0,
                row: RowKey::default(),
                field: None,
            },
            field: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Write {
    pub cell: CellKey,
    pub effect: Effect,
}

impl Write {
    #[must_use]
    pub const fn unit(&self) -> &UnitKey {
        &self.cell.unit
    }
}

/// docs/spec/sync/peers.yaml, Snapshot; docs/engineering/lexicon.yaml, Snapshots
pub trait Snapshots {
    /// docs/spec/fields/ids.yaml, Prefix
    fn rowed(&mut self, cell: &CellKey) -> bool;
    fn marks(&mut self, unit: &UnitKey) -> Option<Marks>;
    fn source(&mut self, cell: &CellKey) -> Option<(Reference, u32)>;
}

#[derive(Clone, Debug)]
pub struct Frame {
    pub header: Header,
    pub signature: [u8; 64],
    pub writes: Vec<Write>,
    pub motions: Vec<(u32, Motion)>,
    pub values: Vec<Option<value::Value>>,
}

#[cfg(feature = "counters")]
pub static WORK: [std::sync::atomic::AtomicU64; 11] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 11];

#[cfg(feature = "counters")]
pub(super) fn count(at: usize, by: usize) {
    if let Some(counter) = WORK.get(at) {
        counter.fetch_add(
            u64::try_from(by).unwrap_or(u64::MAX),
            std::sync::atomic::Ordering::Relaxed,
        );
    }
}

#[cfg(not(feature = "counters"))]
pub(super) const fn count(_: usize, _: usize) {}

pub(super) const TAKEN: usize = 0;
pub(super) const LOOKED: usize = 1;
pub(super) const PLACED: usize = 2;
pub(super) const UNPLACED: usize = 3;
pub(super) const WALKED: usize = 4;
pub(super) const FENCES: usize = 5;
pub(super) const CONVICTED: usize = 6;
pub(super) const SCANNED: usize = 7;
pub(super) const FLOORED: usize = 8;
pub(super) const VISITED: usize = 9;
pub(super) const REPORTED: usize = 10;

/// docs/spec/sync/peers.yaml, Frame
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stage {
    Header,
    HeaderAhead,
    BodyAhead,
    Placed { settled: u32 },
    Cut,
    Kept,
}

impl Stage {
    pub(super) const fn bodied(self) -> bool {
        matches!(self, Self::BodyAhead | Self::Placed { .. } | Self::Cut)
    }

    const fn ahead(self) -> bool {
        matches!(self, Self::HeaderAhead | Self::BodyAhead)
    }

    const fn settled(self) -> u32 {
        match self {
            Self::Placed { settled } => settled,
            Self::Header | Self::HeaderAhead | Self::BodyAhead | Self::Cut | Self::Kept => 0,
        }
    }
}

pub(super) type Entry = ([u8; 32], Era);

/// docs/spec/sync/peers.yaml, Room; docs/spec/sync/keys.yaml, Succeeded
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Log {
    Fresh { successions: u32 },
    Open(Vec<Vec<Entry>>),
    Read(Vec<Vec<Entry>>),
}

impl Log {
    const fn genesis(successions: u32) -> Entry {
        (
            [0; 32],
            Era {
                successions,
                removals: 0,
            },
        )
    }

    pub(super) fn roots(&self) -> &[Vec<Entry>] {
        match self {
            Self::Fresh { .. } => &[],
            Self::Open(roots) | Self::Read(roots) => roots,
        }
    }

    pub(super) fn first(&self) -> u32 {
        match self {
            Self::Fresh { successions } => *successions,
            Self::Open(roots) | Self::Read(roots) => roots
                .first()
                .and_then(|log| log.first())
                .map_or_default(|(_, era)| era.successions),
        }
    }

    pub(super) fn entry(&self, root: usize, at: usize) -> Option<Entry> {
        match self {
            Self::Fresh { successions } => {
                (root == 0 && at == 0).then(|| Self::genesis(*successions))
            }
            Self::Open(roots) | Self::Read(roots) => roots.get(root)?.get(at).copied(),
        }
    }

    pub(super) fn head(&self) -> Entry {
        match self {
            Self::Fresh { successions } => Self::genesis(*successions),
            Self::Open(roots) | Self::Read(roots) => roots
                .last()
                .and_then(|log| log.last())
                .copied()
                .unwrap_or_default(),
        }
    }

    pub(super) fn length(&self) -> u32 {
        let held = self.roots().last().map_or(1, Vec::len);
        u32::try_from(held.saturating_sub(1)).unwrap_or(u32::MAX)
    }

    pub(super) fn succeeded(&self) -> u32 {
        u32::try_from(self.roots().len().saturating_sub(1)).unwrap_or(u32::MAX)
    }

    /// docs/spec/sync/keys.yaml, Succeeded
    pub(super) fn root(&mut self, successions: u32) {
        match self {
            Self::Fresh { successions: held } => *held = successions,
            Self::Open(roots) | Self::Read(roots) => {
                if let [log] = roots.as_mut_slice()
                    && log.len() == 1
                {
                    *log = vec![Self::genesis(successions)];
                }
            }
        }
    }

    pub(super) fn grow(&mut self, entry: Entry) {
        match self {
            Self::Fresh { successions } => {
                *self = Self::Open(vec![vec![Self::genesis(*successions), entry]]);
            }
            Self::Open(roots) | Self::Read(roots) => {
                if let Some(log) = roots.last_mut() {
                    log.push(entry);
                }
            }
        }
    }

    pub(super) fn succeed(&mut self, entry: Entry) {
        match self {
            Self::Fresh { successions } => {
                *self = Self::Open(vec![vec![Self::genesis(*successions)], vec![entry]]);
            }
            Self::Open(roots) => roots.push(vec![entry]),
            Self::Read(roots) => {
                let mut roots = std::mem::take(roots);
                roots.push(vec![entry]);
                *self = Self::Open(roots);
            }
        }
    }

    pub(super) fn answer(&mut self, read: bool) {
        match (&mut *self, read) {
            (Self::Fresh { successions }, true) => {
                *self = Self::Read(vec![vec![Self::genesis(*successions)]]);
            }
            (Self::Open(roots), true) => *self = Self::Read(std::mem::take(roots)),
            (Self::Read(roots), false) => *self = Self::Open(std::mem::take(roots)),
            (Self::Fresh { .. } | Self::Open(_), false) | (Self::Read(_), true) => {}
        }
    }
}

pub(super) struct Held {
    pub(super) header: Header,
    pub(super) signature: [u8; 64],
    pub(super) writes: Vec<Write>,
    /// docs/spec/sync/peers.yaml, Departed
    pub(super) motions: Vec<(u32, Motion)>,
    pub(super) values: Vec<Option<value::Value>>,
    pub(super) stage: Stage,
    pub(super) depth: u64,
    /// docs/spec/sync/peers.yaml, Withdrawn
    pub(super) withdrawn: Option<BTreeSet<UnitKey>>,
    /// docs/spec/sync/peers.yaml, Ranked
    pub(super) under: u32,
    /// docs/spec/sync/peers.yaml, Committed
    pub(super) placed: u32,
    pub(super) principal: Principal,
}

/// docs/spec/sync/peers.yaml, Ranked, Own
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Principal {
    Unnamed,
    Named,
    Owed,
    /// docs/spec/sync/peers.yaml, Unsigned
    Unsigned(Vec<u32>),
}

/// docs/spec/sync/peers.yaml, Room
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Departed {
    Account(u32),
    Device(Author),
}

impl Departed {
    fn first(self) -> Author {
        match self {
            Self::Account(account) => Author { account, device: 0 },
            Self::Device(author) => author,
        }
    }

    fn holds(self, author: Author) -> bool {
        match self {
            Self::Account(account) => author.account == account,
            Self::Device(device) => author == device,
        }
    }
}

impl Principal {
    pub(super) fn of(header: &Header) -> Self {
        if header.writer == [0; 17] && header.counter == 0 {
            Self::Unnamed
        } else {
            Self::Named
        }
    }
}

impl Held {
    fn frame(&self) -> Frame {
        Frame {
            header: self.header.clone(),
            signature: self.signature,
            writes: self.writes.clone(),
            motions: self.motions.clone(),
            values: self.values.clone(),
        }
    }

    fn anchor(&self) -> (u32, u32, Author, u32) {
        (
            self.header.era.successions,
            self.header.anchor,
            self.header.author,
            self.header.turn,
        )
    }

    fn rank(&self, op: usize) -> Rank {
        Rank {
            era: self.header.era,
            depth: self.depth,
            author: self.header.author,
            turn: self.header.turn,
            op: u32::try_from(op).unwrap_or(u32::MAX),
        }
    }

    /// docs/spec/sync/peers.yaml, Absorbed
    const fn absorbed(&self) -> bool {
        self.under > 0
    }

    /// docs/spec/sync/peers.yaml, Checked, Superseded
    pub(super) fn refutes(header: &Header, writes: &[Write]) -> bool {
        !header.whole
            && writes.iter().any(|write| {
                write.cell.unit.field.is_some() || matches!(write.effect, Effect::Sum(_))
            })
    }
}

#[derive(Default)]
pub(super) struct Cell {
    pub(super) landed: Option<Landed>,
    pub(super) resets: BTreeSet<Rank>,
    pub(super) live: BTreeSet<Rank>,
    /// docs/spec/sync/peers.yaml, Absorbed, Whole, Superseded
    pub(super) whole: BTreeSet<Rank>,
    pub(super) sums: Sums,
}

/// docs/spec/sync/peers.yaml, Landed
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Landed {
    pub(super) floor: Rank,
    pub(super) source: [u8; 32],
}

impl Landed {
    fn of((reference, op): &(Reference, u32)) -> Self {
        Self {
            floor: reference.rank(*op),
            source: reference.digest,
        }
    }
}

#[derive(Default)]
pub(super) struct Sums {
    pub(super) amounts: BTreeMap<Rank, i64>,
    pub(super) total: i128,
}

impl Sums {
    fn put(&mut self, rank: Rank, amount: i64) -> bool {
        let std::collections::btree_map::Entry::Vacant(at) = self.amounts.entry(rank) else {
            return false;
        };
        at.insert(amount);
        self.total += i128::from(amount);
        true
    }

    fn out(&mut self, rank: &Rank) -> bool {
        let Some(amount) = self.amounts.remove(rank) else {
            return false;
        };
        self.total -= i128::from(amount);
        true
    }
}

impl Cell {
    pub(super) fn floor(&self) -> Option<Rank> {
        self.landed.map(|landed| landed.floor)
    }

    fn below(&self, rank: Rank) -> bool {
        self.floor().is_some_and(|floor| rank < floor)
    }

    /// docs/spec/sync/peers.yaml, Floored, Superseded
    pub(super) fn standing(&self, by: &dyn Fn(Author) -> bool) -> (Option<Rank>, usize) {
        let above = self.floor().map_or(Unbounded, Excluded);
        let mut walked = 0;
        let mut counted = |rank: &&Rank| {
            walked += 1;
            by(rank.author)
        };
        let live = self
            .live
            .range((above, Unbounded))
            .rev()
            .find(&mut counted)
            .copied();
        let whole = self.whole.iter().rev().find(&mut counted).copied();
        (live.max(whole), walked)
    }

    /// docs/spec/sync/peers.yaml, Absorbed, Waited
    pub(super) fn under(&self, rank: Rank) -> Option<Rank> {
        let live = self.live.range(..rank).next_back().copied();
        let live = live.filter(|under| self.floor().is_none_or(|floor| *under > floor));
        live.max(self.whole.range(..rank).next_back().copied())
    }

    pub(super) fn placed(&self) -> BTreeSet<(Author, u32, u32)> {
        self.resets
            .iter()
            .chain(self.sums.amounts.keys())
            .map(|rank| (rank.author, rank.turn, rank.op))
            .collect()
    }

    fn is_empty(&self) -> bool {
        self.resets.is_empty() && self.sums.amounts.is_empty()
    }
}

pub(super) fn saturate(sum: i128) -> i64 {
    i64::try_from(sum).unwrap_or(if sum < 0 { i64::MIN } else { i64::MAX })
}

/// docs/spec/sync/peers.yaml, Headed
#[derive(Default)]
pub(super) struct Tops {
    pub(super) first: Option<Reference>,
    pub(super) second: Option<Reference>,
    /// docs/spec/sync/peers.yaml, Observed
    pub(super) sourced: [bool; 2],
}

impl Tops {
    fn source(&mut self, reference: Reference) {
        self.offer(reference);
        for (at, top) in [self.first, self.second].iter().enumerate() {
            if top.is_some_and(|top| top.digest == reference.digest)
                && let Some(sourced) = self.sourced.get_mut(at)
            {
                *sourced = true;
            }
        }
    }

    pub(super) fn sourced(&self, digest: &[u8; 32]) -> bool {
        [self.first, self.second]
            .iter()
            .zip(self.sourced)
            .any(|(top, sourced)| sourced && top.is_some_and(|top| top.digest == *digest))
    }

    fn offer(&mut self, reference: Reference) {
        let held = self.held();
        self.place(reference);
        self.follow(held);
    }

    fn held(&self) -> [(Option<[u8; 32]>, bool); 2] {
        [
            (self.first.map(|top| top.digest), self.sourced[0]),
            (self.second.map(|top| top.digest), self.sourced[1]),
        ]
    }

    fn follow(&mut self, held: [(Option<[u8; 32]>, bool); 2]) {
        self.sourced = [self.first, self.second].map(|top| {
            top.is_some_and(|top| {
                held.iter()
                    .any(|(digest, sourced)| *sourced && *digest == Some(top.digest))
            })
        });
    }

    pub(super) fn place(&mut self, reference: Reference) {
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

    pub(super) fn cut(&mut self, author: Author, cut: u32) {
        let held = self.held();
        let kept =
            |held: Option<Reference>| held.filter(|held| held.author != author || held.turn < cut);
        self.first = kept(self.first);
        self.second = kept(self.second);
        if self.first.is_none() {
            self.first = self.second.take();
        }
        self.follow(held);
    }

    fn other(&self, me: Author) -> Option<Reference> {
        self.first
            .filter(|first| first.author != me)
            .or_else(|| self.second.filter(|second| second.author != me))
    }
}

pub type Hold<'a> = (&'a Header, &'a [u8; 64], Option<&'a [Write]>);

pub type Composed = (Vec<Write>, Vec<(u32, Motion)>, Vec<Option<value::Value>>);

pub type Sign<'a> = dyn FnMut(&Header) -> ([u8; 32], [u8; 64]) + 'a;

/// docs/spec/sync/peers.yaml, Room
pub struct Room {
    pub(super) me: Author,
    /// docs/spec/sync/peers.yaml, Room
    pub(super) scope: Scope,
    pub(super) turn: u32,
    pub(super) prev: Option<Reference>,
    /// docs/spec/sync/peers.yaml, Forked
    pub(super) chain: [u8; 32],
    pub(super) log: Log,
    pub(super) frames: BTreeMap<(Author, u32), Held>,
    pub(super) digests: BTreeMap<[u8; 32], (Author, u32)>,
    /// docs/spec/sync/peers.yaml, Carried
    pub(super) principals: BTreeMap<([u8; 17], u64), (Author, u32)>,
    pub(super) naming: BTreeMap<[u8; 32], Vec<(Author, u32)>>,
    pub(super) ahead: BTreeSet<(u32, u32, Author, u32)>,
    pub(super) refused: Vec<(Author, u32)>,
    pub(super) cells: BTreeMap<CellKey, Cell>,
    pub(super) index: BTreeSet<(UnitKey, Author, u32, u32)>,
    /// docs/spec/sync/peers.yaml, Marked
    pub(super) units: BTreeMap<UnitKey, Marks>,
    pub(super) removed: BTreeSet<Departed>,
    /// docs/spec/sync/peers.yaml, Room
    pub(super) deletes: BTreeMap<[u8; 32], (u32, Vec<u8>)>,
    /// docs/spec/sync/peers.yaml, Forked
    pub(super) cuts: BTreeMap<Author, Conviction>,
    pub(super) proved: BTreeSet<Author>,
    pub(super) tops: BTreeMap<Era, Tops>,
    pub(super) sources: BTreeMap<[u8; 32], u32>,
    pub(super) unsettled: BTreeSet<(Author, u32)>,
    pub(super) fenced: u32,
    pub(super) moved: BTreeSet<CellKey>,
    /// docs/spec/sync/peers.yaml, Observed
    pub(super) unheld: BTreeSet<(u64, [u8; 32], Author, Author, u32)>,
    pub(super) changes: BTreeMap<CellKey, BTreeMap<(Author, u32, u32), Change>>,
    pub(super) unoffered: BTreeSet<CellKey>,
    /// docs/spec/sync/peers.yaml, Superseded
    pub(super) claims: Claims,
}

impl Room {
    #[must_use]
    pub fn new(me: Author, scope: Scope) -> Self {
        Self {
            me,
            scope,
            turn: 0,
            prev: None,
            chain: [0; 32],
            log: Log::Fresh { successions: 0 },
            frames: BTreeMap::new(),
            digests: BTreeMap::new(),
            principals: BTreeMap::new(),
            naming: BTreeMap::new(),
            ahead: BTreeSet::new(),
            refused: Vec::new(),
            cells: BTreeMap::new(),
            index: BTreeSet::new(),
            units: BTreeMap::new(),
            removed: BTreeSet::new(),
            deletes: BTreeMap::new(),
            cuts: BTreeMap::new(),
            proved: BTreeSet::new(),
            tops: BTreeMap::new(),
            sources: BTreeMap::new(),
            unsettled: BTreeSet::new(),
            fenced: 0,
            moved: BTreeSet::new(),
            unheld: BTreeSet::new(),
            changes: BTreeMap::new(),
            unoffered: BTreeSet::new(),
            claims: Claims::default(),
        }
    }

    /// docs/spec/storage/durability.md, Savepoint
    #[must_use]
    pub fn bare(&self) -> Self {
        let mut room = Self::new(self.me, self.scope.clone());
        room.log.clone_from(&self.log);
        room.removed.clone_from(&self.removed);
        room
    }

    #[must_use]
    pub fn resident(&self) -> usize {
        self.cells.len() + self.units.len()
    }

    /// docs/spec/sync/peers.yaml, Forked
    pub(super) fn floor(&mut self, floor: u32) {
        self.turn = self.turn.max(floor);
    }

    #[must_use]
    pub const fn turn(&self) -> u32 {
        self.turn
    }

    pub fn occupied(&self) -> impl Iterator<Item = &CellKey> + '_ {
        self.cells.keys()
    }

    pub fn row_cells<'a>(
        &'a self,
        table: u32,
        row: &'a RowKey,
    ) -> impl Iterator<Item = &'a CellKey> + 'a {
        let low = UnitKey {
            table,
            row: row.clone(),
            field: None,
        };
        self.cells
            .range(
                CellKey {
                    unit: low,
                    field: 0,
                }..,
            )
            .map(|(cell, _)| cell)
            .take_while(move |cell| cell.unit.table == table && cell.unit.row == *row)
    }

    #[must_use]
    pub fn value(&self, author: Author, turn: u32, op: u32) -> Option<&value::Value> {
        self.frames
            .get(&(author, turn))
            .and_then(|held| held.values.get(usize::try_from(op).ok()?))
            .and_then(Option::as_ref)
    }

    /// docs/spec/sync/peers.yaml, Headed
    pub fn compose(
        &mut self,
        (writes, motions, values): Composed,
        (body, whole): ([u8; 32], bool),
        principal: ([u8; 17], [u8; 32], u64),
        deletes: Vec<[u8; 32]>,
        (sign, landings): (&mut Sign<'_>, &mut dyn Snapshots),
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
            writer: principal.0,
            commit: principal.1,
            counter: principal.2,
            chain: self.chain,
            whole,
            deletes,
            references,
            digest: [0; 32],
        };
        let (digest, signature) = sign(&header);
        header.digest = digest;
        self.turn = self.turn.saturating_add(1);
        self.prev = Some(header.reference());
        self.chain = header.chained();
        let frame = Frame {
            header,
            signature,
            writes,
            motions,
            values,
        };
        self.take(&frame, landings, false);
        self.owe(frame.header.author, frame.header.turn);
        frame
    }

    /// docs/spec/storage/durability.md, Marker
    pub fn send(&mut self, author: Author, turn: u32) -> bool {
        if author != self.me || turn < self.fenced {
            return false;
        }
        self.fenced = self.turn;
        count(FENCES, 1);
        true
    }

    #[must_use]
    pub fn bodied(&self, author: Author, turn: u32) -> bool {
        self.frames
            .get(&(author, turn))
            .is_some_and(|held| held.stage.bodied())
    }

    pub(super) fn stage(&mut self, key: (Author, u32), stage: Stage) {
        let Some(held) = self.frames.get_mut(&key) else {
            return;
        };
        if held.stage.ahead() {
            self.ahead.remove(&held.anchor());
        }
        if stage.ahead() {
            self.ahead.insert(held.anchor());
        }
        held.stage = stage;
    }

    pub(super) fn place(&mut self, key: (Author, u32), landings: &mut dyn Snapshots) {
        let Some(held) = self
            .frames
            .get(&key)
            .filter(|held| matches!(held.stage, Stage::Placed { .. }))
        else {
            return;
        };
        self.unsettled.insert(key);
        self.tops
            .entry(held.header.era)
            .or_default()
            .offer(held.header.reference());
        let writes: Vec<(Write, Rank)> = held
            .writes
            .iter()
            .enumerate()
            .map(|(op, write)| (write.clone(), held.rank(op)))
            .collect();
        let mut placed = Vec::with_capacity(writes.len());
        let mut settled = 0_u32;
        for (write, rank) in writes {
            if self.withdrawn(write.unit(), key)
                || self.marked(write.unit(), key.0, key.1, landings)
            {
                settled = settled.saturating_add(1);
            } else if !self.decided(write.unit(), key.0, key.1, landings) {
                placed.push((write, rank));
            }
        }
        if let Some(held) = self.frames.get_mut(&key)
            && let Stage::Placed { settled: was } = &mut held.stage
        {
            *was = was.saturating_add(settled);
        }
        count(PLACED, placed.len());
        for (write, rank) in placed {
            self.put(&write, rank, landings);
        }
    }

    fn put(&mut self, write: &Write, rank: Rank, landings: &mut dyn Snapshots) {
        self.moved.insert(write.cell.clone());
        self.index
            .insert((write.unit().clone(), rank.author, rank.turn, rank.op));
        let record = (rank.author, rank.turn);
        let absorbed = self.absorbed(record.0, record.1);
        let whole = self
            .frames
            .get(&record)
            .is_some_and(|frame| frame.header.whole);
        if !self.cells.contains_key(&write.cell) {
            self.open(&write.cell, landings);
        }
        let Some(cell) = self.cells.get_mut(&write.cell) else {
            return;
        };
        let key = (rank.author, rank.turn, rank.op);
        let placed = match write.effect {
            Effect::Sum(amount) => cell.sums.put(rank, amount),
            Effect::Reset => cell.resets.insert(rank),
        };
        if !placed {
            return;
        }
        if let Some(frame) = self.frames.get_mut(&record) {
            frame.placed = frame.placed.saturating_add(1);
        }
        if rank.author.account != self.me.account {
            self.claims.placed(&write.cell, rank.author, rank.turn);
        }
        if write.effect == Effect::Reset {
            if !absorbed {
                cell.live.insert(rank);
            }
            if whole {
                cell.whole.insert(rank);
            } else if cell.below(rank) {
                self.shift(record, true);
            }
        }
        if placed {
            note(&mut self.changes, &write.cell, key, Change::Placed);
        }
    }

    /// docs/spec/sync/peers.yaml, Snapshot
    fn open(&mut self, at: &CellKey, landings: &mut dyn Snapshots) {
        if !self.units.contains_key(&at.unit) {
            let marks = landings.marks(&at.unit).unwrap_or_default();
            self.units.insert(at.unit.clone(), marks);
        }
        let source = landings.source(at);
        self.sourced(None, source.as_ref().map(|(reference, _)| reference));
        self.cells.insert(
            at.clone(),
            Cell {
                landed: source.as_ref().map(Landed::of),
                ..Cell::default()
            },
        );
    }

    pub(super) fn sourced(&mut self, before: Option<[u8; 32]>, source: Option<&Reference>) {
        if before == source.map(|reference| reference.digest) {
            return;
        }
        if let Some(before) = before
            && let Some(count) = self.sources.get_mut(&before)
        {
            *count = count.saturating_sub(1);
            if *count == 0 {
                self.sources.remove(&before);
            }
        }
        if let Some(reference) = source {
            let count = self.sources.entry(reference.digest).or_default();
            *count = count.saturating_add(1);
            if *count == 1 && !self.cut(reference.author, reference.turn) {
                self.tops
                    .entry(reference.era)
                    .or_default()
                    .source(*reference);
            }
        }
    }

    fn out(&mut self, cell: &CellKey, key: (Author, u32, u32)) -> bool {
        self.moved.insert(cell.clone());
        let live = self.live(key.0, key.1) && !self.withdrawn(&cell.unit, (key.0, key.1));
        let value = self
            .value(key.0, key.1, key.2)
            .filter(|value| matches!(value, value::Value::Bytes(_) | value::Value::Array(_)))
            .cloned();
        let Some((rank, effect)) = self.frames.get(&(key.0, key.1)).and_then(|frame| {
            let op = usize::try_from(key.2).ok()?;
            Some((frame.rank(op), frame.writes.get(op)?.effect))
        }) else {
            return false;
        };
        let Some(held) = self.cells.get_mut(cell) else {
            return false;
        };
        let below = held.below(rank);
        match effect {
            Effect::Sum(_) => {
                if !held.sums.out(&rank) {
                    return false;
                }
            }
            Effect::Reset => {
                if !held.resets.remove(&rank) {
                    return false;
                }
                held.live.remove(&rank);
                held.whole.remove(&rank);
            }
        }
        let empty = held.is_empty();
        if key.0.account != self.me.account {
            self.claims.left(cell, key.0, key.1);
        }
        self.index.remove(&(cell.unit.clone(), key.0, key.1, key.2));
        note(&mut self.changes, cell, key, Change::Left { live, value });
        self.unsettled.insert((key.0, key.1));
        if let Some(frame) = self.frames.get_mut(&(key.0, key.1)) {
            frame.placed = frame.placed.saturating_sub(1);
            if frame.placed == 0 {
                self.claims.unclaim((key.0, key.1));
            }
        }
        if effect == Effect::Reset && below {
            self.shift((rank.author, rank.turn), false);
        }
        if empty {
            self.close(cell);
        }
        true
    }

    fn close(&mut self, cell: &CellKey) {
        let Some(held) = self.cells.remove(cell) else {
            return;
        };
        self.unoffered.remove(cell);
        self.sourced(held.landed.map(|landed| landed.source), None);
        let low = CellKey {
            unit: cell.unit.clone(),
            field: 0,
        };
        let others = self
            .cells
            .range(low..)
            .next()
            .is_some_and(|(other, _)| other.unit == cell.unit);
        if !others {
            self.units.remove(&cell.unit);
        }
    }

    fn shift(&mut self, record: (Author, u32), below: bool) {
        let Some(frame) = self
            .frames
            .get_mut(&record)
            .filter(|frame| !frame.header.whole)
        else {
            return;
        };
        let was = frame.absorbed();
        frame.under = if below {
            frame.under.saturating_add(1)
        } else {
            frame.under.saturating_sub(1)
        };
        if frame.absorbed() != was {
            self.lodge(record);
        }
    }

    /// docs/spec/sync/peers.yaml, Ranked, Own
    fn restate(&mut self, record: (Author, u32), from: &Principal, to: Principal) {
        if let Some(frame) = self
            .frames
            .get_mut(&record)
            .filter(|frame| frame.principal == *from)
        {
            frame.principal = to;
        }
    }

    /// docs/spec/sync/peers.yaml, Ranked
    fn lodge(&mut self, record: (Author, u32)) {
        let Some(frame) = self.frames.get(&record) else {
            return;
        };
        let absorbed = frame.absorbed();
        let mut moved = 0;
        for (op, write) in frame.writes.iter().enumerate() {
            if write.effect != Effect::Reset {
                continue;
            }
            let rank = frame.rank(op);
            let Some(cell) = self.cells.get_mut(&write.cell) else {
                continue;
            };
            if !cell.resets.contains(&rank) {
                continue;
            }
            moved += 1;
            if !self.moved.contains(&write.cell) {
                self.moved.insert(write.cell.clone());
            }
            if absorbed {
                cell.live.remove(&rank);
            } else {
                cell.live.insert(rank);
            }
        }
        count(FLOORED, moved);
    }

    fn landed(&mut self, cell: &CellKey, source: Option<&(Reference, u32)>) {
        let Some(held) = self.cells.get_mut(cell) else {
            return;
        };
        let landed = source.map(Landed::of);
        let before = std::mem::replace(&mut held.landed, landed);
        self.sourced(
            before.map(|before| before.source),
            source.map(|(reference, _)| reference),
        );
        let (old, floor) = (
            before.map(|before| before.floor),
            landed.map(|landed| landed.floor),
        );
        if old == floor {
            return;
        }
        let Some(held) = self.cells.get(cell) else {
            return;
        };
        let (below, low, high) = match (old, floor) {
            (None, Some(high)) => (true, None, Some(high)),
            (Some(high), None) => (false, None, Some(high)),
            (Some(old), Some(new)) if old < new => (true, Some(old), Some(new)),
            (Some(old), Some(new)) => (false, Some(new), Some(old)),
            (None, None) => return,
        };
        let crossed: Vec<(Author, u32)> = held
            .resets
            .range((
                low.map_or(Unbounded, Included),
                high.map_or(Unbounded, Excluded),
            ))
            .map(|rank| (rank.author, rank.turn))
            .collect();
        self.moved.insert(cell.clone());
        count(FLOORED, crossed.len());
        for record in crossed {
            self.shift(record, below);
        }
    }

    pub(super) fn unplace(&mut self, key: (Author, u32)) {
        let Some(held) = self.frames.get(&key) else {
            return;
        };
        let writes: Vec<(CellKey, Rank)> = held
            .writes
            .iter()
            .enumerate()
            .map(|(op, write)| (write.cell.clone(), held.rank(op)))
            .collect();
        for (cell, rank) in writes {
            if self.out(&cell, (rank.author, rank.turn, rank.op)) {
                count(UNPLACED, 1);
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Departed
    #[must_use]
    pub fn live(&self, author: Author, turn: u32) -> bool {
        self.frames
            .get(&(author, turn))
            .is_some_and(|held| held.stage.bodied())
            && !self.gone(author)
            && !self.cut(author, turn)
    }

    /// docs/spec/sync/peers.yaml, Withdrawn
    fn withdrawn(&self, unit: &UnitKey, key: (Author, u32)) -> bool {
        self.frames
            .get(&key)
            .and_then(|held| held.withdrawn.as_ref())
            .is_some_and(|units| units.contains(unit))
    }

    pub fn decided(
        &self,
        unit: &UnitKey,
        author: Author,
        turn: u32,
        landings: &mut dyn Snapshots,
    ) -> bool {
        self.withdrawn(unit, (author, turn))
            || self.gone(author)
            || self.marked(unit, author, turn, landings)
    }

    fn marked(
        &self,
        unit: &UnitKey,
        author: Author,
        turn: u32,
        landings: &mut dyn Snapshots,
    ) -> bool {
        match self.units.get(unit) {
            Some(marks) => marks.decides(&self.scope, author, turn),
            None => landings
                .marks(unit)
                .is_some_and(|marks| marks.decides(&self.scope, author, turn)),
        }
    }

    #[must_use]
    pub fn cells(&self, reference: &Reference) -> Option<(Author, u32, Vec<CellKey>)> {
        let key = self.digests.get(&reference.digest)?;
        let held = self.frames.get(key)?;
        Some((
            key.0,
            key.1,
            held.writes.iter().map(|write| write.cell.clone()).collect(),
        ))
    }

    #[must_use]
    pub fn held(&self, author: Author, turn: u32) -> Option<Hold<'_>> {
        self.frames.get(&(author, turn)).map(|held| {
            (
                &held.header,
                &held.signature,
                held.stage.bodied().then_some(held.writes.as_slice()),
            )
        })
    }

    #[must_use]
    pub fn header(&self, author: Author, turn: u32) -> Option<(&Header, &[u8; 64])> {
        self.frames
            .get(&(author, turn))
            .map(|held| (&held.header, &held.signature))
    }

    /// docs/spec/sync/peers.yaml, Carried, Scope
    #[must_use]
    pub fn principal(&self, writer: &[u8; 17], counter: u64) -> Option<(&Header, &[u8; 64])> {
        self.principals
            .get(&(*writer, counter))
            .and_then(|(author, turn)| self.header(*author, *turn))
            .filter(|(header, _)| self.principal_of(header.author))
    }

    /// docs/spec/sync/peers.yaml, Scope, Carried
    pub(super) fn principal_of(&self, author: Author) -> bool {
        matches!(self.scope, Scope::Account { .. }) || author.account == self.me.account
    }

    /// docs/spec/sync/peers.yaml, Room
    pub fn answer(&mut self, read: bool) {
        self.log.answer(read);
    }

    #[must_use]
    pub const fn me(&self) -> Author {
        self.me
    }

    /// docs/spec/sync/peers.yaml, Superseded
    #[must_use]
    pub const fn claims(&self) -> &Claims {
        &self.claims
    }

    /// docs/spec/sync/peers.yaml, Superseded
    pub const fn claims_mut(&mut self) -> &mut Claims {
        &mut self.claims
    }

    pub(super) fn forget(&mut self, key: (Author, u32)) {
        if self.frames.get(&key).is_some_and(|held| held.placed > 0) {
            self.unplace(key);
        }
        let Some(held) = self.frames.remove(&key) else {
            return;
        };
        for reference in &held.header.references {
            self.unheld.remove(&(
                reference.depth,
                reference.digest,
                reference.author,
                key.0,
                key.1,
            ));
        }
        if self.digests.get(&held.header.digest) == Some(&key) {
            self.digests.remove(&held.header.digest);
            self.unnamed(&held.header.digest, true);
        }
        let principal = (held.header.writer, held.header.counter);
        if self.principals.get(&principal) == Some(&key) {
            self.principals.remove(&principal);
        }
        for reference in &held.header.references {
            if let Some(namers) = self.naming.get_mut(&reference.digest) {
                namers.retain(|namer| *namer != key);
                if namers.is_empty() {
                    self.naming.remove(&reference.digest);
                }
            }
        }
        if held.stage.ahead() {
            self.ahead.remove(&held.anchor());
        }
    }

    /// docs/spec/sync/peers.yaml, Forked
    pub(super) fn settled(held: &Held) -> bool {
        usize::try_from(held.stage.settled()).is_ok_and(|settled| settled >= held.writes.len())
            || held
                .withdrawn
                .as_ref()
                .is_some_and(|units| held.writes.iter().all(|write| units.contains(write.unit())))
    }

    fn last(&self, key: (Author, u32)) -> bool {
        self.frames
            .range((Excluded(key), Included((key.0, u32::MAX))))
            .next()
            .is_none()
    }

    fn named(&self, digest: &[u8; 32]) -> bool {
        self.naming.get(digest).is_some_and(|namers| {
            namers.iter().any(|namer| {
                self.frames.get(namer).is_some_and(|held| {
                    held.stage.bodied()
                        && !self.gone(namer.0)
                        && !self.cut(namer.0, namer.1)
                        && !Self::settled(held)
                })
            })
        })
    }

    /// docs/spec/sync/peers.yaml, Forked, Room
    pub fn prune(&mut self, judge: &mut dyn FnMut(&Header, bool)) -> Vec<(Author, u32, Pruned)> {
        self.refuse();
        let mut pruned: Vec<(Author, u32, Pruned)> = std::mem::take(&mut self.refused)
            .into_iter()
            .map(|(author, turn)| (author, turn, Pruned::Gone))
            .collect();
        while let Some(key) = self.unsettled.pop_first() {
            let Some(held) = self.frames.get(&key) else {
                continue;
            };
            let removed = self.gone(key.0);
            let decided = removed || self.cut(key.0, key.1);
            let bodied = held.stage.bodied();
            let owes = match &held.principal {
                Principal::Owed => true,
                Principal::Unsigned(_) => key.0 == self.me,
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
            if !removed && (self.last(key) || self.named(&held.header.digest)) {
                if !bodied {
                    continue;
                }
                self.stage(key, Stage::Kept);
                if let Some(held) = self.frames.get_mut(&key) {
                    held.values = Vec::new();
                    held.writes = Vec::new();
                    held.motions = Vec::new();
                    held.withdrawn = held.withdrawn.take().map(|_| BTreeSet::new());
                }
                pruned.push((key.0, key.1, Pruned::Header));
            } else {
                self.forget(key);
                pruned.push((key.0, key.1, Pruned::Gone));
            }
            for digest in named {
                if let Some(named) = self.digests.get(&digest) {
                    self.unsettled.insert(*named);
                }
            }
        }
        pruned
    }

    /// docs/spec/sync/peers.yaml, Departed
    #[must_use]
    pub fn motion(&self, author: Author, turn: u32, op: u32) -> Motion {
        self.frames
            .get(&(author, turn))
            .and_then(|held| {
                let at = held.motions.binary_search_by_key(&op, |(at, _)| *at).ok()?;
                held.motions.get(at).map(|(_, motion)| *motion)
            })
            .unwrap_or_default()
    }

    /// docs/spec/sync/peers.yaml, Departed
    #[must_use]
    pub fn departs(&self, unit: &UnitKey) -> bool {
        let me = self.me;
        self.index
            .range((unit.clone(), me, 0, 0)..=(unit.clone(), me, u32::MAX, u32::MAX))
            .any(|(_, _, turn, op)| self.motion(me, *turn, *op) == Motion::Depart)
    }

    /// docs/spec/sync/peers.yaml, Departed
    #[must_use]
    pub fn moves(&self) -> usize {
        self.frames.values().map(|held| held.motions.len()).sum()
    }

    /// docs/spec/sync/peers.yaml, Own
    pub fn answered(&mut self, writer: &[u8; 17], counter: u64) {
        if let Some(key) = self.principals.get(&(*writer, counter)).copied()
            && let Some(held) = self.frames.get_mut(&key)
        {
            if held.principal != Principal::Unnamed {
                held.principal = Principal::Named;
            }
            self.unsettled.insert(key);
        }
    }

    /// docs/spec/sync/peers.yaml, Unproved, Unsigned, Unmade
    pub fn unsign(&mut self, key: (Author, u32), units: Vec<u32>) {
        if let Some(held) = self.frames.get_mut(&key) {
            let taken = units.iter().copied().collect();
            held.principal = Principal::Unsigned(units);
            self.withdraw(key, &taken);
        }
    }

    /// docs/spec/sync/peers.yaml, Kept
    #[must_use]
    pub fn awaits(&self, author: Author, turn: u32) -> crate::room::Answer {
        use crate::room::Answer;
        match self.frames.get(&(author, turn)).map(|held| &held.principal) {
            Some(Principal::Owed) => Answer::Owed,
            Some(Principal::Unsigned(units)) => Answer::Unsigned(units.clone()),
            Some(Principal::Unnamed | Principal::Named) | None => Answer::Heard,
        }
    }

    /// docs/spec/sync/peers.yaml, Unsigned
    #[must_use]
    pub fn unsigned(&self) -> Vec<((Author, u32), Vec<u32>)> {
        self.frames
            .range((self.me, 0)..=(self.me, u32::MAX))
            .filter_map(|(key, held)| match &held.principal {
                Principal::Unsigned(units) => Some((*key, units.clone())),
                Principal::Unnamed | Principal::Named | Principal::Owed => None,
            })
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Kept
    pub fn owe(&mut self, author: Author, turn: u32) {
        self.restate((author, turn), &Principal::Named, Principal::Owed);
    }

    #[must_use]
    pub fn op(&self, reference: &Reference, cell: &CellKey) -> u32 {
        self.digests
            .get(&reference.digest)
            .and_then(|key| self.frames.get(key))
            .and_then(|held| held.writes.iter().position(|write| write.cell == *cell))
            .and_then(|op| u32::try_from(op).ok())
            .unwrap_or(0)
    }

    /// docs/spec/sync/peers.yaml, Landed
    pub fn land(
        &mut self,
        unit: &UnitKey,
        cells: &[(CellKey, Option<(Reference, u32)>)],
        marks: Marks,
    ) {
        for (cell, source) in cells {
            if !self.cells.contains_key(cell) {
                if let Some((reference, _)) = source
                    && !self.cut(reference.author, reference.turn)
                {
                    self.tops
                        .entry(reference.era)
                        .or_default()
                        .source(*reference);
                }
                continue;
            }
            self.landed(cell, source.as_ref());
        }
        let mut decided = Vec::new();
        for (author, mark) in marks.iter(&self.scope) {
            decided.extend(
                self.index
                    .range((unit.clone(), author, 0, 0)..(unit.clone(), author, mark, 0))
                    .map(|(_, author, turn, op)| (*author, *turn, *op)),
            );
        }
        self.settle(decided);
        if let Some(held) = self.units.get_mut(unit) {
            *held = marks;
        }
    }

    /// docs/spec/sync/peers.yaml, Frame; docs/spec/sync/pages.yaml, Applied
    pub fn released(&mut self, table: u32, row: &RowKey) {
        let me = self.me;
        let last = Author {
            account: u32::MAX,
            device: u32::MAX,
        };
        let mut decided = Vec::new();
        let mut unit = UnitKey {
            table,
            row: row.clone(),
            field: None,
        };
        loop {
            decided.extend(
                self.index
                    .range((unit.clone(), me, 0, 0)..=(unit.clone(), me, u32::MAX, u32::MAX))
                    .filter(|(_, author, turn, _)| {
                        self.frames.get(&(*author, *turn)).is_some_and(|held| {
                            held.principal == Principal::Named
                                && matches!(held.stage, Stage::Placed { .. })
                        })
                    })
                    .map(|(_, author, turn, op)| (*author, *turn, *op)),
            );
            let past = (unit, last, u32::MAX, u32::MAX);
            match self.index.range((Excluded(past), Unbounded)).next() {
                Some((next, ..)) if next.table == table && next.row == *row => {
                    unit = next.clone();
                }
                _ => break,
            }
        }
        self.settle(decided);
    }

    /// docs/spec/sync/peers.yaml, Frame
    fn settle(&mut self, decided: Vec<(Author, u32, u32)>) {
        count(UNPLACED, decided.len());
        for key in decided {
            let Some(held) = self.frames.get_mut(&(key.0, key.1)) else {
                continue;
            };
            if let Stage::Placed { settled } = &mut held.stage {
                *settled = settled.saturating_add(1);
            }
            let Some(cell) = usize::try_from(key.2)
                .ok()
                .and_then(|op| held.writes.get(op))
                .map(|write| write.cell.clone())
            else {
                continue;
            };
            self.out(&cell, key);
        }
    }

    /// docs/spec/sync/peers.yaml, Listed
    #[must_use]
    pub fn units(&self, author: Author, turn: u32) -> Vec<u32> {
        let Some(held) = self.frames.get(&(author, turn)) else {
            return Vec::new();
        };
        let mut named = BTreeSet::new();
        held.writes
            .iter()
            .enumerate()
            .filter(|(_, write)| named.insert(write.unit()))
            .filter_map(|(op, _)| u32::try_from(op).ok())
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Union
    #[must_use]
    pub fn adds(&self, key: (Author, u32), units: &[u32], told: Option<&BTreeSet<u32>>) -> bool {
        let Some(held) = self.frames.get(&key) else {
            return false;
        };
        if held.writes.is_empty() {
            return told.is_none_or(|told| units.iter().any(|op| !told.contains(op)));
        }
        let unit = |op: &u32| {
            let write = held.writes.get(usize::try_from(*op).ok()?)?;
            Some(write.unit())
        };
        let told: BTreeSet<&UnitKey> = told.into_iter().flatten().filter_map(unit).collect();
        units
            .iter()
            .filter_map(unit)
            .any(|unit| !told.contains(unit))
    }

    /// docs/spec/sync/peers.yaml, Withdrawn
    pub fn withdraw(&mut self, key: (Author, u32), units: &BTreeSet<u32>) {
        let Some(held) = self.frames.get_mut(&key) else {
            return;
        };
        let withdrawn = held.withdrawn.get_or_insert_default();
        withdrawn.extend(units.iter().filter_map(|op| {
            let write = held.writes.get(usize::try_from(*op).ok()?)?;
            Some(write.unit().clone())
        }));
        let decided = held
            .writes
            .iter()
            .enumerate()
            .filter(|(_, write)| withdrawn.contains(write.unit()))
            .filter_map(|(op, write)| Some((write.unit(), u32::try_from(op).ok()?)))
            .filter(|(unit, op)| self.index.contains(&((*unit).clone(), key.0, key.1, *op)))
            .map(|(_, op)| (key.0, key.1, op))
            .collect();
        self.settle(decided);
        self.unsettled.insert(key);
    }

    /// docs/spec/sync/peers.yaml, Room
    #[must_use]
    pub fn gone(&self, author: Author) -> bool {
        self.removed.contains(&Departed::Account(author.account))
            || self.removed.contains(&Departed::Device(author))
    }

    /// docs/spec/sync/peers.yaml, Room
    pub fn remove(&mut self, departed: Departed) {
        if !self.removed.insert(departed) {
            return;
        }
        let keys: Vec<(Author, u32)> = self
            .frames
            .range((departed.first(), 0)..)
            .map(|(key, _)| *key)
            .take_while(|(author, _)| departed.holds(*author))
            .collect();
        for key in keys {
            self.unplace(key);
            self.unsettled.insert(key);
        }
    }

    /// docs/spec/sync/peers.yaml, Room
    pub fn delete(&mut self, statement: [u8; 32], account: u32, entry: Vec<u8>) {
        self.deletes.insert(statement, (account, entry));
    }

    /// docs/spec/sync/peers.yaml, Room
    pub fn undelete(&mut self, account: u32) -> Vec<[u8; 32]> {
        let dropped: Vec<[u8; 32]> = self
            .deletes
            .iter()
            .filter(|(_, (held, _))| *held == account)
            .map(|(statement, _)| *statement)
            .collect();
        for statement in &dropped {
            self.deletes.remove(statement);
        }
        dropped
    }

    /// docs/spec/sync/peers.yaml, Room
    pub fn deletes(&self) -> impl Iterator<Item = (&[u8; 32], u32, &[u8])> + '_ {
        self.deletes
            .iter()
            .map(|(statement, (account, entry))| (statement, *account, entry.as_slice()))
    }

    /// docs/spec/sync/peers.yaml, Room
    #[must_use]
    pub fn withholds(&self, account: u32) -> bool {
        self.removed.contains(&Departed::Account(account))
            || self.deletes.values().any(|(held, _)| *held == account)
    }

    /// docs/spec/sync/keys.yaml, Slot; docs/spec/sync/peers.yaml, Forked
    pub fn restore(&mut self, author: Author, floor: u32) {
        self.me = author;
        self.turn = floor;
        self.chain = [0; 32];
        self.fenced = 0;
        self.principals.clear();
        for (key, held) in &self.frames {
            if matches!(self.scope, Scope::Account { .. })
                || held.header.author.account == author.account
            {
                self.principals
                    .entry((held.header.writer, held.header.counter))
                    .or_insert(*key);
            }
        }
    }

    pub(super) fn absorbed(&self, author: Author, turn: u32) -> bool {
        self.frames.get(&(author, turn)).is_some_and(Held::absorbed)
    }

    /// docs/spec/sync/peers.yaml, Link
    #[must_use]
    pub fn vector(&self) -> Vec<(Author, u32)> {
        let mut vector = Vec::new();
        let mut from = Some((Author::default(), 0));
        while let Some(start) = from {
            let Some(((author, _), _)) = self.frames.range(start..).next() else {
                break;
            };
            let author = *author;
            if let Some(((_, turn), _)) = self
                .frames
                .range((author, 0)..=(author, u32::MAX))
                .next_back()
                .filter(|_| !self.gone(author))
            {
                vector.push((author, turn.saturating_add(1)));
            }
            from = Self::after(author).map(|next| (next, 0));
        }
        vector
    }

    const fn after(author: Author) -> Option<Author> {
        if author.device < u32::MAX {
            Some(Author {
                account: author.account,
                device: author.device + 1,
            })
        } else if author.account < u32::MAX {
            Some(Author {
                account: author.account + 1,
                device: 0,
            })
        } else {
            None
        }
    }

    #[must_use]
    pub fn lacks(&self, held: &BTreeMap<Author, u32>) -> Vec<Frame> {
        let mut lacked = Vec::new();
        for (author, _) in self.vector() {
            lacked.extend(self.chain(author, held.get(&author).copied().unwrap_or(0)));
        }
        lacked
    }

    #[must_use]
    pub fn frame(&self, author: Author, turn: u32) -> Option<Frame> {
        self.frames
            .get(&(author, turn))
            .filter(|held| self.relays(&held.header))
            .map(Held::frame)
    }

    /// docs/spec/sync/peers.yaml, Room, Projected
    #[must_use]
    pub fn chain(&self, author: Author, from: u32) -> Vec<Frame> {
        self.frames
            .range((author, from)..=(author, u32::MAX))
            .filter(|(_, held)| self.relays(&held.header))
            .map(|(_, held)| held.frame())
            .collect()
    }
}

#[cfg(feature = "counters")]
const fn tree<K, V>(n: usize) -> usize {
    if n == 0 {
        return 0;
    }
    let leaf = 11 * (size_of::<K>() + size_of::<V>()) + 16;
    let leaves = if n.div_ceil(8) > 1 { n.div_ceil(8) } else { 1 };
    leaves * leaf + (leaves / 8) * (leaf + 12 * size_of::<usize>())
}

#[cfg(feature = "counters")]
impl Room {
    #[must_use]
    pub fn footprint(&self) -> Vec<(&'static str, usize)> {
        let held: usize = self
            .frames
            .values()
            .map(|held| {
                held.header.references.capacity() * size_of::<Reference>()
                    + held.header.deletes.capacity() * 32
                    + held.writes.capacity() * size_of::<Write>()
                    + held.values.capacity() * size_of::<Option<value::Value>>()
                    + held
                        .values
                        .iter()
                        .flatten()
                        .map(|value| value.encode().len())
                        .sum::<usize>()
            })
            .sum();
        let cells: usize = self
            .cells
            .values()
            .map(|cell| {
                tree::<Rank, ()>(cell.resets.len())
                    + tree::<Rank, ()>(cell.live.len())
                    + tree::<Rank, ()>(cell.whole.len())
                    + tree::<Rank, i64>(cell.sums.amounts.len())
            })
            .sum();
        let changes: usize = self
            .changes
            .values()
            .map(|changes| tree::<(Author, u32, u32), Change>(changes.len()))
            .sum();
        vec![
            ("frames", tree::<(Author, u32), Held>(self.frames.len())),
            ("frame bodies", held),
            (
                "digests",
                tree::<[u8; 32], (Author, u32)>(self.digests.len()),
            ),
            (
                "naming",
                tree::<[u8; 32], Vec<(Author, u32)>>(self.naming.len())
                    + self
                        .naming
                        .values()
                        .map(|namers| namers.capacity() * size_of::<(Author, u32)>())
                        .sum::<usize>(),
            ),
            (
                "principals",
                tree::<([u8; 17], u64), (Author, u32)>(self.principals.len()),
            ),
            ("cells", tree::<CellKey, Cell>(self.cells.len())),
            ("cell sets", cells),
            (
                "index",
                tree::<(UnitKey, Author, u32, u32), ()>(self.index.len()),
            ),
            (
                "units",
                tree::<UnitKey, Marks>(self.units.len())
                    + self.units.len() * 4 * size_of::<(Author, u32)>(),
            ),
            ("unsettled", tree::<(Author, u32), ()>(self.unsettled.len())),
            ("tops", tree::<Era, Tops>(self.tops.len())),
            ("sources", tree::<[u8; 32], u32>(self.sources.len())),
            ("moved", tree::<CellKey, ()>(self.moved.len())),
            (
                "changes",
                tree::<CellKey, BTreeMap<(Author, u32, u32), Change>>(self.changes.len()) + changes,
            ),
            (
                "unheld",
                tree::<(u64, [u8; 32], Author, Author, u32), ()>(self.unheld.len()),
            ),
        ]
    }
}
