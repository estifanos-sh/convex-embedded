//! One room as this end holds it (docs/spec/sync/peers.yaml, Room, Ranked, Checked, Forked,
//! Released): the frames it took, indexed by their author's turn (the conviction index) and by
//! digest, each write placed at its cell by rank; the landed marks of each fold unit and the
//! landed floor of each cell a write stands placed at, read from the store in the event that opens
//! the cell and gone with its last write; the signed facts that decide a frame (its author's
//! `rejected`, a proof's cut, an account's `Remove`); the audience log's chain as far as this end
//! verified it; and its own chain, whose frames go only behind the fence of their send burst
//! (docs/spec/storage/durability.md, Marker). A frame every unit it writes decided keeps only its
//! signed header, while it is its author's last or an undecided frame held names it, then nothing
//! (Forked), so what a room holds grows with its undecided frames and never with its history. The
//! store holds each room's order among its residents and lends it to one event's transaction at a
//! time ([`Order`]). The order itself is `sequence::room`'s.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound::{Excluded, Included, Unbounded};

use sequence::room::{Author, Era, Header, Marks, Rank, Reference, Scope};

use super::check::Conviction;
use super::render::{Change, note};
use crate::store::order::Event;
use crate::store::room::claims::Claims;
use crate::store::room::moves::Motion;

/// docs/spec/sync/peers.yaml, Effects, Ranked: what frames a run's record in each room it wrote
/// rows of, inside the transaction of its commit, given that transaction, the record's mutation
/// id and what its run wrote; a failure fails the commit.
pub type Projector<'a> = dyn FnMut(&Event<'_, '_>, &str, crate::types::Writes) -> Result<(), crate::error::StorageError>
    + 'a;

/// docs/spec/sync/peers.yaml, Ranked: a placed write's effect on its cell, a reset or a sum of an
/// amount.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Reset,
    Sum(i64),
}

/// docs/spec/sync/peers.yaml, Forked: what [`Room::prune`] left of a decided frame: its signed
/// header alone, or nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pruned {
    Header,
    Gone,
}

/// docs/spec/sync/peers.yaml, Departed: a row's epoch in a room, named by the arrival frame that
/// opened it, `(room author, room turn, digest)`; a row that never arrived is in none.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Epoch {
    pub author: Author,
    pub turn: u32,
    pub digest: [u8; 32],
}

/// A row as the Documents keyspace packs its id: inline where it packs to at most [`ROW`] bytes,
/// as a hosted or client-minted id does, else one shared copy, so a key is fixed-width and a
/// row's cells copy no bytes of it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RowKey {
    Packed { length: u8, bytes: [u8; ROW] },
    Shared(std::sync::Arc<[u8]>),
}

/// The packed row ids a [`RowKey`] holds inline: a hosted id packs to 22 bytes, a client-minted
/// one to at most 26.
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

    /// The row's packed bytes.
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

/// docs/spec/sync/peers.yaml, Projected, Departed: a fold unit, a row's plain fields or one
/// collaborative field of it: its table by its `Names` ordinal, its row as the Documents keyspace
/// packs its id, and the collaborative field's `Names` ordinal (none for the plain fields). It
/// names no epoch, so a landing's marks decide its writes in every epoch of the row.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UnitKey {
    pub table: u32,
    pub row: RowKey,
    pub field: Option<u32>,
}

/// One cell of a fold unit: its field by its `Names` ordinal (the empty name's for the row's own
/// cell) and the row's epoch it is a cell of, shared by every key in it, for a cell of a row no
/// move touched names none. The ordinals are minted in the transaction of the event that first
/// meets the cell, so every end numbers a cell its own way and the wire names it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CellKey {
    pub unit: UnitKey,
    pub field: u32,
    pub epoch: Option<std::sync::Arc<Epoch>>,
}

impl CellKey {
    /// The least key, below every cell's.
    #[must_use]
    pub fn low() -> Self {
        Self {
            unit: UnitKey {
                table: 0,
                row: RowKey::default(),
                field: None,
            },
            field: 0,
            epoch: None,
        }
    }

    /// The row's epoch the cell is a cell of.
    #[must_use]
    pub fn epoch(&self) -> Option<Epoch> {
        self.epoch.as_deref().copied()
    }
}

/// One write of a frame: its cell (and so its fold unit) and its effect there; its op index is
/// its place in the frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Write {
    pub cell: CellKey,
    pub effect: Effect,
}

impl Write {
    /// The fold unit the write is in.
    #[must_use]
    pub const fn unit(&self) -> &UnitKey {
        &self.cell.unit
    }
}

/// docs/spec/sync/peers.yaml, Ranked: what the store keeps of a fold unit's last landing, read in
/// the event that needs it: the unit's marks, and the source a cell's write stood at with its op
/// index, none where the unit or the cell in its epoch never landed. The order keeps them only
/// while a write stands placed at the unit, so nothing of a landing stays resident past its
/// writes.
pub trait Snapshots {
    fn marks(&mut self, unit: &UnitKey) -> Option<Marks>;
    fn source(&mut self, cell: &CellKey) -> Option<(Reference, u32)>;
}

/// A room frame as an end takes it: its signed header, its author's device key's signature of the
/// header's digest, its writes, and the value each write sets by its op index, where it sets one:
/// the room holds them with the frame's body, never apart from it.
#[derive(Clone, Debug)]
pub struct Frame {
    pub header: Header,
    pub signature: [u8; 64],
    pub writes: Vec<Write>,
    pub motions: Vec<(u32, Motion)>,
    pub values: Vec<Option<value::Value>>,
}

/// The work every room's paths did, which the bench reads: frames taken, lookups of the
/// conviction and digest indexes a take made, writes placed at their cells, placed writes a
/// landing, a verdict, a removal or a cut took out, placed writes a render walked, fences a send
/// burst carrying a room frame took, frames a conviction visited, waiting frames a log's growth
/// visited, placed resets a landed floor's move or a record's absorption crossed, placed writes a
/// claim or a render's changes visited, and unheld references the `deepest` report visited.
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

/// docs/spec/sync/peers.yaml, Frame: only [`Room::stage`] enters or leaves an anchor-awaiting
/// stage, so the `ahead` index holds exactly the frames in one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stage {
    /// Its signed header alone, its body awaited.
    Header,
    /// Its header alone, anchored past the log this end holds.
    HeaderAhead,
    /// Its body held, anchored past the log this end holds.
    BodyAhead,
    /// Its body held and checked: `settled` of its writes a landing's marks decided, all of them
    /// settling it.
    Placed { settled: u32 },
    /// Its body held past its author's cut: its writes let go, its record's at the next prune.
    Cut,
    /// Decided and let go to its signed header: a body is never taken again.
    Kept,
}

impl Stage {
    /// Whether the frame's record keeps its body.
    const fn bodied(self) -> bool {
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
    /// docs/spec/sync/peers.yaml, Released: its author's `rejected` names it.
    pub(super) rejected: bool,
    /// docs/spec/sync/peers.yaml, Ranked (the record floor): how many of its placed resets rank
    /// below their cell's landed floor; a record with any is absorbed at every cell it resets.
    pub(super) under: u32,
    /// docs/spec/sync/peers.yaml, Released: how many of its writes stand placed at their cells:
    /// one or more, and this end shows the record.
    pub(super) placed: u32,
    pub(super) principal: Principal,
}

/// docs/spec/sync/peers.yaml, Ranked, Released
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Principal {
    Unnamed,
    Named,
    Owed,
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
}

/// A cell's fold unit, its landed floor and its placed writes: its resets in rank order, those
/// whose record the record floor does not absorb apart, so a render reads the standing reset with
/// no walk; and its sums in rank order with their total. A write is found by its rank, which its
/// frame gives from its author, turn and op index, so the cell keeps no second index of them.
#[derive(Default)]
pub(super) struct Cell {
    pub(super) landed: Option<Landed>,
    pub(super) resets: BTreeSet<Rank>,
    pub(super) live: BTreeSet<Rank>,
    pub(super) sums: Sums,
}

/// docs/spec/sync/peers.yaml, Ranked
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

    /// Every write placed here, by its author, turn and op index, in that order.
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

/// The two deepest references of one era by distinct authors, so the deepest not this end's own
/// is one lookup (docs/spec/sync/peers.yaml, Ranked: `top`).
#[derive(Default)]
pub(super) struct Tops {
    pub(super) first: Option<Reference>,
    pub(super) second: Option<Reference>,
    /// docs/spec/sync/peers.yaml, Observed: which of the two an answer carried as a cell's source.
    pub(super) sourced: [bool; 2],
}

impl Tops {
    /// `reference` offered as a source an answer carried.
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

    /// Whether an answer carried `digest`, one of the two, as a cell's source.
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

    /// The flags of the two as `held` stood, following each digest to where it now is.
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

    /// A conviction cut `author`'s chain from `cut`: those frames are no longer named.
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

/// What a room holds of one frame: its signed header, its signature, and its writes where it holds
/// its body.
pub type Hold<'a> = (&'a Header, &'a [u8; 64], Option<&'a [Write]>);

/// What a frame this end writes writes, given its signed header: its writes and the value each sets.
pub type Composed = (Vec<Write>, Vec<(u32, Motion)>, Vec<Option<value::Value>>);

/// What signs this end's own header: its digest, and the device key's signature of it.
pub type Sign<'a> = dyn FnMut(&Header) -> ([u8; 32], [u8; 64]) + 'a;

/// docs/spec/sync/peers.yaml, Room: one room at this end.
pub struct Room {
    pub(super) me: Author,
    /// docs/spec/sync/peers.yaml, Room
    pub(super) scope: Scope,
    pub(super) turn: u32,
    pub(super) prev: Option<Reference>,
    /// docs/spec/sync/peers.yaml, Forked: the chain through this end's own last frame, which its
    /// next frame states.
    pub(super) chain: [u8; 32],
    pub(super) log: Log,
    pub(super) frames: BTreeMap<(Author, u32), Held>,
    pub(super) digests: BTreeMap<[u8; 32], (Author, u32)>,
    /// docs/spec/sync/peers.yaml, Carried: each held frame of this end's own account by the
    /// principal record its header states, `(writer, counter)`, the first held: a record crosses
    /// only to its author's principal, so a carried record's frame is one lookup and no other
    /// account's header can stand for it.
    pub(super) principals: BTreeMap<([u8; 17], u64), (Author, u32)>,
    /// Who names each digest: a header that arrives later is checked against them.
    pub(super) naming: BTreeMap<[u8; 32], Vec<(Author, u32)>>,
    /// The frames in an anchor-awaiting [`Stage`]: by root and anchor, then author and turn.
    pub(super) ahead: BTreeSet<(u32, u32, Author, u32)>,
    /// The frames refused for their anchor since [`Room::prune`] last answered them.
    pub(super) refused: Vec<(Author, u32)>,
    /// Each cell a write stands placed at, gone with its last write.
    pub(super) cells: BTreeMap<CellKey, Cell>,
    /// Each placed write by its fold unit, author and turn, then its op index, so a landing's
    /// marks visit exactly the writes they decide.
    pub(super) index: BTreeSet<(UnitKey, Author, u32, u32)>,
    /// The landed marks of each fold unit a cell of which is held, read from the store as its
    /// first cell opens and gone with its last (docs/spec/sync/peers.yaml, Ranked).
    pub(super) units: BTreeMap<UnitKey, Marks>,
    pub(super) removed: BTreeSet<u32>,
    /// docs/spec/sync/peers.yaml, Room
    pub(super) deletes: BTreeMap<[u8; 32], (u32, Vec<u8>)>,
    /// docs/spec/sync/peers.yaml, Forked
    pub(super) cuts: BTreeMap<Author, Conviction>,
    pub(super) proved: BTreeSet<Author>,
    pub(super) tops: BTreeMap<Era, Tops>,
    /// Each cell's landed source, by digest, and how many cells it is the source of.
    pub(super) sources: BTreeMap<[u8; 32], u32>,
    /// The frames whose decision, place in their chain or namers moved since the last prune.
    pub(super) unsettled: BTreeSet<(Author, u32)>,
    /// One past the last own turn a fence holds.
    pub(super) fenced: u32,
    /// The cells whose render may have moved since [`Room::changed`] last took them.
    pub(super) moved: BTreeSet<CellKey>,
    /// docs/spec/sync/peers.yaml, Departed
    pub(super) departed: BTreeSet<CellKey>,
    /// docs/spec/sync/peers.yaml, Departed
    pub(super) arrivals: BTreeSet<([u8; 32], u32, u32)>,
    /// docs/spec/sync/peers.yaml, Observed: each reference in the capped window a held frame
    /// carries whose digest no held frame has, by its depth and digest, the author it names, and
    /// its carrier's author and turn, kept as frames are held and let go, so the deepest is the
    /// last and a report reads no frame.
    pub(super) unheld: BTreeSet<(u64, [u8; 32], Author, Author, u32)>,
    /// Each cell's writes placed there (`true`) or taken out (`false`) since the last render
    /// ([`Room::took`], [`Room::rendered`]), so a render costs what moved at the cell.
    pub(super) changes: BTreeMap<CellKey, BTreeMap<(Author, u32, u32), Change>>,
    /// The cells whose next render offers every write standing there: a render that reached no
    /// store, or a switched row's, which took back what it offered.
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
            departed: BTreeSet::new(),
            arrivals: BTreeSet::new(),
            unheld: BTreeSet::new(),
            changes: BTreeMap::new(),
            unoffered: BTreeSet::new(),
            claims: Claims::default(),
        }
    }

    /// docs/spec/storage/durability.md, Savepoint: what of the order no room event moves, kept
    /// when a failed event drops the rest: its author and scope, the audience logs as the keys
    /// verified them, whether the newest is read through, and the accounts an ordered `Remove`
    /// removed. The room's records seat the rest again.
    #[must_use]
    pub fn bare(&self) -> Self {
        let mut room = Self::new(self.me, self.scope.clone());
        room.log.clone_from(&self.log);
        room.removed.clone_from(&self.removed);
        room
    }

    /// How many cells and fold units it holds.
    #[must_use]
    pub fn resident(&self) -> usize {
        self.cells.len() + self.units.len()
    }

    /// The turn this end's next own frame takes.
    #[must_use]
    pub const fn turn(&self) -> u32 {
        self.turn
    }

    /// Every cell a write stands placed at.
    pub fn occupied(&self) -> impl Iterator<Item = &CellKey> + '_ {
        self.cells.keys()
    }

    /// The cells of the row `row` of the table `table` a write stands placed at, in every unit and
    /// epoch of it.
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
                    epoch: None,
                }..,
            )
            .map(|(cell, _)| cell)
            .take_while(move |cell| cell.unit.table == table && cell.unit.row == *row)
    }

    /// What `author`'s frame at `turn` sets at its op `op`, where this end holds its body.
    #[must_use]
    pub fn value(&self, author: Author, turn: u32, op: u32) -> Option<&value::Value> {
        self.frames
            .get(&(author, turn))
            .and_then(|held| held.values.get(usize::try_from(op).ok()?))
            .and_then(Option::as_ref)
    }

    /// docs/spec/sync/peers.yaml, Superseded: the records whose writes stand placed and undecided
    /// at `cell`, each once.
    #[must_use]
    pub fn placed(&self, cell: &CellKey) -> Vec<(Author, u32)> {
        let mut placed: Vec<(Author, u32)> = self
            .cells
            .get(cell)
            .map_or_default(Cell::placed)
            .into_iter()
            .map(|(author, turn, _)| (author, turn))
            .collect();
        count(VISITED, placed.len());
        placed.dedup();
        placed
    }

    /// This end's own write, built in the commit of its write: its author's next turn, anchored
    /// at the log it holds, naming its previous frame and the deepest of its era it knows, and its
    /// principal record `(writer, counter)` (docs/spec/sync/peers.yaml, Ranked); its writes, given
    /// the signed header, as an arrival's depend on the epoch its own digest opens (Departed).
    /// `sign` gives the header's digest and the device key's signature of it; `landings` the
    /// store's landings of the units its writes open.
    pub fn compose(
        &mut self,
        writes: &mut dyn FnMut(&Header) -> Composed,
        body: [u8; 32],
        principal: ([u8; 17], u64),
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
            counter: principal.1,
            chain: self.chain,
            deletes,
            references,
            digest: [0; 32],
        };
        let (digest, signature) = sign(&header);
        header.digest = digest;
        self.turn = self.turn.saturating_add(1);
        self.prev = Some(header.reference());
        self.chain = header.chained();
        let (writes, motions, values) = writes(&header);
        let frame = Frame {
            header,
            signature,
            writes,
            motions,
            values,
        };
        self.take(&frame, landings);
        self.owe(frame.header.author, frame.header.turn);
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

    /// Whether this end holds `author`'s frame at `turn` with its body.
    #[must_use]
    pub fn bodied(&self, author: Author, turn: u32) -> bool {
        self.frames
            .get(&(author, turn))
            .is_some_and(|held| held.stage.bodied())
    }

    /// Moves `key`'s frame to `stage`, keeping the `ahead` index.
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

    /// Places a checked frame's undecided writes; it is now one a later write of this end may
    /// name as `top`. A write the marks its unit landed decide is not placed and counts toward the
    /// frame's settling.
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
            if self.marked(write.unit(), key.0, key.1, landings) {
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
        let motion = self.motion(rank.author, rank.turn, rank.op);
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
        match motion {
            Motion::Depart => {
                self.departed.insert(write.cell.clone());
            }
            Motion::Arrive(departure) if rank.author == self.me => {
                self.arrivals.insert((departure, rank.turn, rank.op));
            }
            Motion::Arrive(_) | Motion::Stay | Motion::Withdraw(_) => {}
        }
        if write.effect == Effect::Reset {
            if !absorbed {
                cell.live.insert(rank);
            }
            if cell.below(rank) {
                self.shift(record, true);
            }
        }
        if placed {
            note(&mut self.changes, &write.cell, key, Change::Placed);
        }
    }

    /// docs/spec/sync/peers.yaml, Ranked: a cell a write first stands placed at opens with the
    /// floor and source of its unit's landing, read from the store in this event, and its unit
    /// with that landing's marks where it holds no other cell.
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

    /// A cell's landed source moved from `before` to `source`: each source counted by the cells
    /// it stands at, a new one offered as its era's `top`.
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

    /// Takes one placed write out of `cell`; whether it was placed. A cell left holding no write
    /// goes, its source with it, and a unit left holding no cell goes with its marks.
    fn out(&mut self, cell: &CellKey, key: (Author, u32, u32)) -> bool {
        self.moved.insert(cell.clone());
        let live = self.live(key.0, key.1);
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
            }
        }
        let empty = held.is_empty();
        self.index.remove(&(cell.unit.clone(), key.0, key.1, key.2));
        if let Motion::Arrive(departure) = self.motion(key.0, key.1, key.2)
            && key.0 == self.me
        {
            self.arrivals.remove(&(departure, key.1, key.2));
        }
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

    /// `cell` holds no placed write: it goes, and its unit with it where it was its last.
    fn close(&mut self, cell: &CellKey) {
        let Some(held) = self.cells.remove(cell) else {
            return;
        };
        self.unoffered.remove(cell);
        self.sourced(held.landed.map(|landed| landed.source), None);
        let low = CellKey {
            unit: cell.unit.clone(),
            field: 0,
            epoch: None,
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

    /// One of `record`'s placed resets went below its cell's floor, or came back above it or out:
    /// a record that becomes absorbed, or stops being, moves its placed resets out of every cell's
    /// live set, or back.
    fn shift(&mut self, record: (Author, u32), below: bool) {
        let Some(frame) = self.frames.get_mut(&record) else {
            return;
        };
        let held = frame.under;
        frame.under = if below {
            held.saturating_add(1)
        } else {
            held.saturating_sub(1)
        };
        let now = frame.under;
        if (held == 0) == (now == 0) {
            return;
        }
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
            if now == 0 {
                cell.live.insert(rank);
            } else {
                cell.live.remove(&rank);
            }
        }
        count(FLOORED, moved);
    }

    /// `cell`'s landed source moves to `source`: each placed reset its floor crosses goes below it
    /// or comes back above it.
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

    /// docs/spec/sync/peers.yaml, Departed: whether `author`'s frame at `turn` stands here: held
    /// with its body, and no `rejected`, ordered `Remove` or conviction taking it back.
    #[must_use]
    pub fn live(&self, author: Author, turn: u32) -> bool {
        self.frames
            .get(&(author, turn))
            .is_some_and(|held| held.stage.bodied())
            && !self.rejected((author, turn))
            && !self.removed.contains(&author.account)
            && !self.cut(author, turn)
    }

    pub(super) fn rejected(&self, key: (Author, u32)) -> bool {
        self.frames.get(&key).is_some_and(|held| held.rejected)
    }

    /// Whether `author`'s frame at `turn` is decided at the fold unit `unit`: its `rejected`, its
    /// account's `Remove`, or the unit's landed marks, `landings` giving those of a unit no cell
    /// of which is held.
    pub fn decided(
        &self,
        unit: &UnitKey,
        author: Author,
        turn: u32,
        landings: &mut dyn Snapshots,
    ) -> bool {
        self.rejected((author, turn))
            || self.removed.contains(&author.account)
            || self.marked(unit, author, turn, landings)
    }

    /// Whether the marks `unit` landed decide `author`'s frame at `turn`.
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

    /// The author, turn and cells, in op order, of the frame `reference` names, where this end
    /// holds it.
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

    /// What this end holds of `author`'s frame at `turn`, as its record keeps it: its signed
    /// header and signature, and its writes where it holds its body.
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

    /// The signed header this end holds of `author` at `turn`.
    #[must_use]
    pub fn header(&self, author: Author, turn: u32) -> Option<(&Header, &[u8; 64])> {
        self.frames
            .get(&(author, turn))
            .map(|held| (&held.header, &held.signature))
    }

    /// docs/spec/sync/peers.yaml, Carried, Scope: the signed header this end holds of the frame that
    /// projects the principal record `(writer, counter)`.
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

    /// docs/spec/sync/peers.yaml, Room: whether this end holds the newest root's audience log
    /// read through the length the deployment last answered; while it does, a frame waiting past
    /// that log is refused at the next [`Room::prune`], as are those past a root it succeeded.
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

    /// Lets `key`'s frame go: its writes out of every cell, its indexes and every fact kept of it.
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

    /// docs/spec/sync/peers.yaml, Forked: whether every write of `held` is decided at its unit by
    /// that unit's landed marks: no answer this end lands can place it again.
    fn settled(held: &Held) -> bool {
        usize::try_from(held.stage.settled()).is_ok_and(|settled| settled >= held.writes.len())
    }

    /// Whether `key` is its author's last frame held, which the author's next names as `prev` and
    /// which a `hello` vector names.
    fn last(&self, key: (Author, u32)) -> bool {
        self.frames
            .range((Excluded(key), Included((key.0, u32::MAX))))
            .next()
            .is_none()
    }

    /// Whether an undecided frame this end holds with its body names `digest`.
    fn named(&self, digest: &[u8; 32]) -> bool {
        self.naming.get(digest).is_some_and(|namers| {
            namers.iter().any(|namer| {
                self.frames.get(namer).is_some_and(|held| {
                    held.stage.bodied()
                        && !self.removed.contains(&namer.0.account)
                        && !held.rejected
                        && !self.cut(namer.0, namer.1)
                        && !Self::settled(held)
                })
            })
        })
    }

    /// docs/spec/sync/peers.yaml, Forked: the frames whose decision moved since the last prune,
    /// each judged once. A removed account's frame goes whole. A frame with its body that every
    /// unit it writes decided, its author's `rejected` decided or a conviction cut, and a signed
    /// header held without its body, keep their header while it is its author's last or an
    /// undecided frame held names it, and are let go otherwise, but for an own frame owed its
    /// record's answer; `judge` is told each, and whether it still stands (its landing alone
    /// decided it). Answers each frame pruned and what it left, in order.
    ///
    /// docs/spec/sync/peers.yaml, Room: first, every frame waiting past a log this end holds whole
    /// is refused ([`Room::answer`]); it and each frame a split refused are answered gone.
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
            let removed = self.removed.contains(&key.0.account);
            let decided = removed || held.rejected || self.cut(key.0, key.1);
            let bodied = held.stage.bodied();
            if held.principal == Principal::Owed || !decided && bodied && !Self::settled(held) {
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
    pub fn motions<'a>(
        &'a self,
        unit: &UnitKey,
    ) -> impl Iterator<Item = (u32, u32, Motion, Option<Epoch>)> + 'a {
        let me = self.me;
        self.index
            .range((unit.clone(), me, 0, 0)..=(unit.clone(), me, u32::MAX, u32::MAX))
            .filter_map(move |(_, _, turn, op)| {
                let held = self.frames.get(&(me, *turn))?;
                let motion = self.motion(me, *turn, *op);
                let write = held.writes.get(usize::try_from(*op).ok()?)?;
                (motion != Motion::Stay).then(|| (*turn, *op, motion, write.cell.epoch()))
            })
    }

    /// docs/spec/sync/peers.yaml, Departed
    #[must_use]
    pub fn arrived(&self, departure: &[u8; 32]) -> Option<(UnitKey, Epoch)> {
        self.arrivals
            .range((*departure, 0, 0)..=(*departure, u32::MAX, u32::MAX))
            .find_map(|&(_, turn, op)| {
                let held = self.frames.get(&(self.me, turn))?;
                let write = held.writes.get(usize::try_from(op).ok()?)?;
                Some((write.unit().clone(), write.cell.epoch()?))
            })
            .filter(|(unit, epoch)| {
                !self
                    .motions(unit)
                    .any(|(.., motion, _)| motion == Motion::Withdraw(epoch.digest))
            })
    }

    /// docs/spec/sync/peers.yaml, Departed
    #[must_use]
    pub fn moves(&self) -> usize {
        self.frames.values().map(|held| held.motions.len()).sum()
    }

    /// docs/spec/sync/peers.yaml, Released: the answer of this end's own record `(writer,
    /// counter)` came: its frame, owed it no more, is judged at the next prune.
    pub fn answered(&mut self, writer: &[u8; 17], counter: u64) {
        if let Some(key) = self.principals.get(&(*writer, counter)).copied()
            && let Some(held) = self.frames.get_mut(&key)
        {
            if held.principal == Principal::Owed {
                held.principal = Principal::Named;
            }
            self.unsettled.insert(key);
        }
    }

    /// docs/spec/sync/peers.yaml, Released: whether `author`'s frame at `turn` is this device's
    /// own, its record owed its answer.
    #[must_use]
    pub fn owed(&self, author: Author, turn: u32) -> bool {
        self.frames
            .get(&(author, turn))
            .is_some_and(|held| held.principal == Principal::Owed)
    }

    /// docs/spec/sync/peers.yaml, Released: `author`'s frame at `turn`, taken again as the room
    /// opens, is owed its record's answer, as its stored record states.
    pub fn owe(&mut self, author: Author, turn: u32) {
        if let Some(held) = self.frames.get_mut(&(author, turn))
            && held.principal == Principal::Named
        {
            held.principal = Principal::Owed;
        }
    }

    /// The op index of the write `reference`'s frame made at `cell`, where this end holds that
    /// frame; 0 where it does not, a synthesized source's and a frame's first.
    #[must_use]
    pub fn op(&self, reference: &Reference, cell: &CellKey) -> u32 {
        self.digests
            .get(&reference.digest)
            .and_then(|key| self.frames.get(key))
            .and_then(|held| held.writes.iter().position(|write| write.cell == *cell))
            .and_then(|op| u32::try_from(op).ok())
            .unwrap_or(0)
    }

    /// One fold unit's answer, landed whole: its cells' sources, each with the op index of the
    /// write that stands, and the unit's marks, one snapshot (docs/spec/sync/peers.yaml, Ranked).
    /// The marks take out the placed writes they decide, each found by its unit, author and turn,
    /// so a landing visits what it decides and never the unit's history; a cell no write stands
    /// at keeps nothing of it, for the store keeps the landing.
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
        if let Some(held) = self.units.get_mut(unit) {
            *held = marks;
        }
    }

    /// docs/spec/sync/peers.yaml, Released: the author's `rejected` verdict of its record at
    /// `turn`, which takes its writes back.
    pub fn reject(&mut self, author: Author, turn: u32) {
        let Some(held) = self.frames.get_mut(&(author, turn)) else {
            return;
        };
        if !held.rejected {
            held.rejected = true;
            self.unplace((author, turn));
            self.unsettled.insert((author, turn));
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
        self.removed.contains(&account) || self.deletes.values().any(|(held, _)| *held == account)
    }

    /// docs/spec/sync/keys.yaml, Slot: a restore is a new device, a new room author whose first
    /// frame names as `prev` the store's last room frame under the author before.
    pub fn restore(&mut self, author: Author) {
        self.me = author;
        self.turn = 0;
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

    /// The record floor: a placed record some cell's source outranks at a cell it resets, that
    /// cell's unit leaving it undecided, is absorbed at every cell it resets.
    pub(super) fn absorbed(&self, author: Author, turn: u32) -> bool {
        self.frames
            .get(&(author, turn))
            .is_some_and(|held| held.under > 0)
    }

    /// Each author this end holds a frame of and the turn past the greatest it holds, a room
    /// stream's `hello` (docs/spec/sync/peers.yaml, Link).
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
                .filter(|_| !self.removed.contains(&author.account))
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

    /// The frames past `held`, a far end's vector, that this end may relay: every author's.
    #[must_use]
    pub fn lacks(&self, held: &BTreeMap<Author, u32>) -> Vec<Frame> {
        let mut lacked = Vec::new();
        for (author, _) in self.vector() {
            lacked.extend(self.chain(author, held.get(&author).copied().unwrap_or(0)));
        }
        lacked
    }

    /// `author`'s frame at `turn`, where this end holds it and may relay it.
    #[must_use]
    pub fn frame(&self, author: Author, turn: u32) -> Option<Frame> {
        self.frames
            .get(&(author, turn))
            .filter(|held| self.relays(&held.header))
            .map(Held::frame)
    }

    /// `author`'s frames from `from` on that this end may relay: none its conviction cut, none
    /// its author's `rejected` or an ordered `Remove` decided, and none anchored past the log it
    /// holds or on a log whose digest there is not the frame's (docs/spec/sync/peers.yaml, Room,
    /// Projected).
    #[must_use]
    pub fn chain(&self, author: Author, from: u32) -> Vec<Frame> {
        self.frames
            .range((author, from)..=(author, u32::MAX))
            .filter(|(_, held)| self.relays(&held.header))
            .map(|(_, held)| held.frame())
            .collect()
    }
}

/// The bytes a B-tree of `n` entries of `K` and `V` holds, its leaves filled as a run of inserts in
/// key order leaves them (two thirds), one leaf at least where it holds any: an estimate the
/// bench reads to say where a room's resident bytes go, never a bound.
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
    /// The bytes each part of the order holds resident, by name, estimated from its entries
    /// ([`tree`]) and the vectors' capacities; a frame's values are counted by their encoded
    /// size.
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
            ("departed", tree::<CellKey, ()>(self.departed.len())),
            (
                "arrivals",
                tree::<([u8; 32], u32, u32), ()>(self.arrivals.len()),
            ),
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
