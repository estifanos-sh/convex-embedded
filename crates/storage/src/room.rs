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

use sequence::room::{self, Author, Era, Header, Marks, Rank, Reference};

pub use crate::store::order::{Event, Facts, Order};
pub use crate::store::room::claims::Claims;
pub use crate::store::room::landing::Unit;
pub use crate::store::room::moves::{Motion, Moved, Moves};
pub use crate::store::room::named::Named;
pub use crate::store::room::own::Record;
pub use crate::store::room::presence::Presence;
#[cfg(feature = "counters")]
pub use crate::store::room::presence::STOOD;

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

/// What a cell renders over its landed content: its standing reset, by its author, turn and op
/// index, and the amounts of the sums that add over it, or over the landed content where none
/// stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rendered {
    pub standing: Option<(Author, u32, u32)>,
    pub sum: i64,
}

/// docs/spec/sync/peers.yaml, Released: what a room shows at one cell of a row, which the row's
/// render folds over the row's landed copy. A plain field's cell shows the value of the
/// write standing there, whoever wrote it (`Value`, none for an unset), or none (`Landed`: the
/// landed copy's value). The row's own cell (the field `""`) shows a standing insert (`Value`, the
/// row's image: the row is present where the landed copy holds none), a standing delete
/// (`Deleted`), a departure standing in the row's epoch (`Withheld`: fields/disclosure.yaml,
/// Withheld), or none (`Landed`). A collaborative field's cell shows the field-log rows other
/// accounts' records stand placed with there (`Logged`), each filed as its writer's pending row and
/// folded with the field (Placed), with the rows a verdict took back since its last render; or, for
/// a count, the sum the standing records add over the landed copy's value (`Summed`, 0 where none
/// stands; Ranked). A held field's cell shows the room records other accounts' frames stand
/// placed with there (`Held`), each filed in the field's held engine as a room record (Placed) and
/// ranked by its frame's room rank, with the records a landing's marks decided or a switch held
/// out since its last render (`taken`) and those a verdict, a `Remove`, a conviction or a cut took
/// back (`dropped`).
#[derive(Clone, Debug, PartialEq)]
pub enum Shown {
    Landed,
    Value(Option<value::Value>),
    Deleted,
    Withheld,
    Logged {
        rows: Vec<Vec<u8>>,
        taken: Vec<Vec<u8>>,
    },
    Summed(i64),
    Held {
        principal: [u8; sequence::chunk::rank::PRINCIPAL],
        placed: Vec<Placed>,
        taken: Vec<(sequence::Writer, i64)>,
        dropped: Vec<(sequence::Writer, i64)>,
    },
}

/// docs/spec/sync/peers.yaml, Ranked: a room record of a held field as its frame carries it: its
/// writer and counter, its frame's room rank, its rows as its frame spells them, and the index the
/// field's dictionary gave its writer where its author's view held one (Indexed).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placed {
    pub writer: sequence::Writer,
    pub counter: i64,
    pub rank: Rank,
    pub rows: Vec<u8>,
    pub index: Option<u32>,
}

/// docs/spec/sync/peers.yaml, Ranked, Indexed: an own held record as a room frame carries it: the
/// writer it pushes under, that writer's dictionary index where the field holds one, and its rows
/// spelled for rooms.
pub type Framed = (sequence::Writer, Option<u32>, Vec<u8>);

/// docs/spec/sync/peers.yaml, Departed: a row's epoch in a room, named by the arrival frame that
/// opened it, `(room author, room turn, digest)`; a row that never arrived is in none.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Epoch {
    pub author: Author,
    pub turn: u32,
    pub digest: [u8; 32],
}

/// docs/spec/sync/peers.yaml, Ranked, Departed
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnitLanded {
    pub ts: Option<i64>,
    pub marks: Marks,
    pub cells: Vec<(String, Option<(Reference, u32)>)>,
    pub minted: Vec<String>,
    pub epoch: Option<Epoch>,
}

impl UnitLanded {
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = value::Writer::new();
        out.option(self.ts.as_ref(), &mut |out, ts| out.i64(*ts));
        self.marks.encode(&mut out);
        out.list(&self.cells, &mut |out, (name, source)| {
            out.str(name);
            out.option(source.as_ref(), &mut |out, (reference, op)| {
                reference.encode(out);
                out.u32(*op);
            });
        });
        out.list(&self.minted, &mut |out, minted| out.str(minted));
        out.option(self.epoch.as_ref(), &mut |out, epoch| {
            out.u32(epoch.author.account);
            out.u32(epoch.author.device);
            out.u32(epoch.turn);
            out.raw(&epoch.digest);
        });
        out.finish()
    }

    /// # Errors
    /// Bytes that are not [`Self::encode`]'s.
    pub fn decode(bytes: &[u8]) -> Result<Self, value::Refusal> {
        let mut input = value::Reader::new(bytes);
        let ts = input.option(&mut value::Reader::i64)?;
        let marks = Marks::read(&mut input)?;
        let cells = input.list(&mut |input| {
            Ok((
                input.str()?,
                input.option(&mut |input| Ok((Reference::read(input)?, input.u32()?)))?,
            ))
        })?;
        let minted = input.list(&mut value::Reader::str)?;
        let epoch = input.option(&mut |input| {
            Ok(Epoch {
                author: Author {
                    account: input.u32()?,
                    device: input.u32()?,
                },
                turn: input.u32()?,
                digest: input.array()?,
            })
        })?;
        input.finish()?;
        Ok(Self {
            ts,
            marks,
            cells,
            minted,
            epoch,
        })
    }
}

/// docs/spec/sync/peers.yaml, Ranked: the room rows an answer carried, each by its table and
/// hosted id, with its fold units' landings by name (empty for the plain fields).
pub type LandedUnits = Vec<(String, String, Vec<(String, UnitLanded)>)>;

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
const FLOORED: usize = 8;
const VISITED: usize = 9;
const REPORTED: usize = 10;

/// docs/spec/sync/peers.yaml, Frame: only [`Room::stage`] enters or leaves an anchor-awaiting
/// stage, so the `ahead` index holds exactly the frames in one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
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

struct Held {
    header: Header,
    signature: [u8; 64],
    writes: Vec<Write>,
    values: Vec<Option<value::Value>>,
    stage: Stage,
    depth: u64,
    /// docs/spec/sync/peers.yaml, Released: its author's `rejected` names it.
    rejected: bool,
    /// docs/spec/sync/peers.yaml, Ranked (the record floor): how many of its placed resets rank
    /// below their cell's landed floor; a record with any is absorbed at every cell it resets.
    under: u32,
    /// docs/spec/sync/peers.yaml, Released: how many of its writes stand placed at their cells:
    /// one or more, and this end shows the record.
    placed: u32,
    /// docs/spec/sync/peers.yaml, Released: this device's own record it frames is owed its
    /// answer, which a verdict may yet go round for: decided, it stays until [`Room::answered`].
    owed: bool,
}

impl Held {
    fn frame(&self, moves: &Moved) -> Frame {
        Frame {
            header: self.header.clone(),
            signature: self.signature,
            writes: self.writes.clone(),
            motions: moves.motions((self.header.author, self.header.turn)),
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
struct Cell {
    floor: Option<Rank>,
    source: Option<[u8; 32]>,
    resets: BTreeSet<Rank>,
    live: BTreeSet<Rank>,
    sums: BTreeMap<Rank, i64>,
    total: i128,
}

impl Cell {
    fn below(&self, rank: Rank) -> bool {
        self.floor.is_some_and(|floor| rank < floor)
    }

    /// Every write placed here, by its author, turn and op index, in that order.
    fn placed(&self) -> BTreeSet<(Author, u32, u32)> {
        self.resets
            .iter()
            .chain(self.sums.keys())
            .map(|rank| (rank.author, rank.turn, rank.op))
            .collect()
    }

    fn is_empty(&self) -> bool {
        self.resets.is_empty() && self.sums.is_empty()
    }
}

fn saturate(sum: i128) -> i64 {
    i64::try_from(sum).unwrap_or(if sum < 0 { i64::MIN } else { i64::MAX })
}

/// docs/spec/sync/peers.yaml, Released: how a write moved at its cell since the last render:
/// placed, or taken out, then with whether its frame still stood (a landing's marks decided it)
/// or not (a verdict, a `Remove` or a cut took it back), and the collaborative value it set
/// (a field-log row's bytes, a held record), which the render that takes it out reads whatever
/// was pruned since.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Placed,
    Left {
        live: bool,
        value: Option<value::Value>,
    },
}

/// `key`'s write moved at `cell` since the last render ([`Room::took`]).
fn note(
    changes: &mut BTreeMap<CellKey, BTreeMap<(Author, u32, u32), Change>>,
    cell: &CellKey,
    key: (Author, u32, u32),
    change: Change,
) {
    let changes = match changes.get_mut(cell) {
        Some(changes) => changes,
        None => changes.entry(cell.clone()).or_default(),
    };
    // A write is placed and taken out in turn, so an entry held is always the other motion.
    if changes.remove(&key).is_none() {
        changes.insert(key, change);
    }
}

/// The two deepest references of one era by distinct authors, so the deepest not this end's own
/// is one lookup (docs/spec/sync/peers.yaml, Ranked: `top`).
#[derive(Default)]
struct Tops {
    first: Option<Reference>,
    second: Option<Reference>,
    /// docs/spec/sync/peers.yaml, Observed: which of the two an answer carried as a cell's source.
    sourced: [bool; 2],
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
    fn sourced(&self, digest: &[u8; 32]) -> bool {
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

    fn place(&mut self, reference: Reference) {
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

/// docs/spec/sync/peers.yaml, Ranked, Superseded: one room frame a queued push carries to the
/// deployment (`y`): its room's id, the audience row's, which its signature covers, its header's
/// bytes and the device key's signature of its digest; the claims its record makes in that
/// room (`z`), kept with it until the push settles; and the rows the frame arrives, each by its
/// table and the id the frame names it by, so the deployment states a moved row's epoch from an
/// arrival alone (Departed).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pushed {
    pub room: String,
    pub header: Vec<u8>,
    pub signature: [u8; 64],
    pub claims: Vec<Claimed>,
    pub arrivals: Vec<(String, String)>,
}

/// docs/spec/sync/peers.yaml, Superseded: a foreign record a push claims: the writer and counter
/// its signed header states, that header's bytes and signature, and the cells it overwrote in
/// plain, each `(table, row, field)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Claimed {
    pub writer: [u8; 17],
    pub counter: u64,
    pub header: Vec<u8>,
    pub signature: [u8; 64],
    pub cells: Vec<(String, String, String)>,
}

/// docs/spec/storage/durability.md, Marker: one frame record a room keeps, by its author (packed
/// account and device) and turn: the frame's wire form where it holds the frame, and its author's
/// signature of the `rejected` verdict that names it where it holds one; neither drops the record.
/// `owed`: the frame is this device's own, its record owed its answer (docs/spec/sync/peers.yaml,
/// Released), which the settle of the record's push clears in its commit.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Kept {
    pub author: u64,
    pub turn: u32,
    pub frame: Option<Vec<u8>>,
    pub verdict: Option<[u8; 64]>,
    pub owed: bool,
}

/// docs/spec/storage/durability.md, Marker: one signed fact a room keeps, by its kind and key,
/// with its entry, or none to drop it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fact {
    pub kind: u8,
    pub key: Vec<u8>,
    pub entry: Option<Vec<u8>>,
}

/// docs/spec/storage/durability.md, Marker: what a room changed since the store last took it, its
/// frame records and facts, each kept in place in the commit of its event or render.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Keep {
    pub frames: Vec<Kept>,
    pub facts: Vec<Fact>,
}

impl Keep {
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.frames.is_empty() && self.facts.is_empty()
    }
}

/// docs/spec/sync/peers.yaml, Released: one row's render, by its table and the id the store files
/// it under, and what the room shows at each of its cells.
#[derive(Clone, Debug, PartialEq)]
pub struct Render {
    pub table: String,
    pub id: String,
    pub cells: Vec<(String, Shown)>,
}

/// What the store holds of a row a frame names: the id it files the row under, whether the row
/// shows this device's own writes alone over its landed answer, and its value, none where it
/// holds no row (docs/spec/sync/peers.yaml, Released).
#[derive(Clone, Debug, PartialEq)]
pub struct RowState {
    pub id: String,
    pub switched: bool,
    pub image: Option<value::Value>,
}

/// What the store keeps of a room: its frame records in author and turn order, its facts. entries
/// by kind.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stored {
    pub frames: Vec<Kept>,
    pub facts: Vec<(u8, Vec<u8>)>,
}

impl Stored {
    /// How many records it holds.
    #[must_use]
    pub const fn records(&self) -> usize {
        self.frames.len() + self.facts.len()
    }

    /// The bytes its frames, verdicts and facts hold.
    #[must_use]
    pub fn bytes(&self) -> usize {
        let frames: usize = self
            .frames
            .iter()
            .map(|kept| {
                kept.frame.as_ref().map_or_default(Vec::len)
                    + kept.verdict.map_or_default(|verdict| verdict.len())
            })
            .sum();
        let facts: usize = self.facts.iter().map(|(_, entry)| entry.len()).sum();
        frames + facts
    }
}

/// What a room holds of one frame: its signed header, its signature, and its writes where it holds
/// its body.
pub type Hold<'a> = (&'a Header, &'a [u8; 64], Option<&'a [Write]>);

/// What a frame this end writes writes, given its signed header: its writes and the value each sets.
pub type Composed = (Vec<Write>, Vec<(u32, Motion)>, Vec<Option<value::Value>>);

/// What signs this end's own header: its digest, and the device key's signature of it.
pub type Sign<'a> = dyn FnMut(&Header) -> ([u8; 32], [u8; 64]) + 'a;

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
enum Conviction {
    Cut { from: u32 },
    Proved { proof: Box<Proof>, from: u32 },
}

impl Conviction {
    const fn from(&self) -> u32 {
        match self {
            Self::Cut { from } | Self::Proved { from, .. } => *from,
        }
    }
}

/// docs/spec/sync/peers.yaml, Room: one room at this end.
pub struct Room {
    me: Author,
    turn: u32,
    prev: Option<Reference>,
    /// docs/spec/sync/peers.yaml, Forked: the chain through this end's own last frame, which its
    /// next frame states.
    chain: [u8; 32],
    /// Each root's audience log as far as this end verified it, a succession starting the next
    /// (docs/spec/sync/keys.yaml, Succeeded): its chain digest and era at each length, from 0; the
    /// first held at the successions its first entry's era states ([`Room::first`]), the row's
    /// before it held by no log of this end's.
    logs: Vec<Vec<([u8; 32], Era)>>,
    frames: BTreeMap<(Author, u32), Held>,
    digests: BTreeMap<[u8; 32], (Author, u32)>,
    /// docs/spec/sync/peers.yaml, Carried: each held frame of this end's own account by the
    /// principal record its header states, `(writer, counter)`, the first held: a record crosses
    /// only to its author's principal, so a carried record's frame is one lookup and no other
    /// account's header can stand for it.
    principals: BTreeMap<([u8; 17], u64), (Author, u32)>,
    /// Who names each digest: a header that arrives later is checked against them.
    naming: BTreeMap<[u8; 32], Vec<(Author, u32)>>,
    /// The frames in an anchor-awaiting [`Stage`]: by root and anchor, then author and turn.
    ahead: BTreeSet<(u32, u32, Author, u32)>,
    /// docs/spec/sync/peers.yaml, Room: whether this end holds the newest root's log read through
    /// the length the deployment last answered, so a frame anchored past it is refused.
    read: bool,
    /// The frames refused for their anchor since [`Room::prune`] last answered them.
    refused: Vec<(Author, u32)>,
    /// Each cell a write stands placed at, gone with its last write.
    cells: BTreeMap<CellKey, Cell>,
    /// Each placed write by its fold unit, author and turn, then its op index, so a landing's
    /// marks visit exactly the writes they decide.
    index: BTreeSet<(UnitKey, Author, u32, u32)>,
    /// The landed marks of each fold unit a cell of which is held, read from the store as its
    /// first cell opens and gone with its last (docs/spec/sync/peers.yaml, Ranked).
    units: BTreeMap<UnitKey, Marks>,
    removed: BTreeSet<u32>,
    /// docs/spec/sync/peers.yaml, Forked
    cuts: BTreeMap<Author, Conviction>,
    proved: BTreeSet<Author>,
    tops: BTreeMap<Era, Tops>,
    /// Each cell's landed source, by digest, and how many cells it is the source of.
    sources: BTreeMap<[u8; 32], u32>,
    /// The frames whose decision, place in their chain or namers moved since the last prune.
    unsettled: BTreeSet<(Author, u32)>,
    /// One past the last own turn a fence holds.
    fenced: u32,
    /// The cells whose render may have moved since [`Room::changed`] last took them.
    moved: BTreeSet<CellKey>,
    /// docs/spec/sync/peers.yaml, Observed: each reference in the capped window a held frame
    /// carries whose digest no held frame has, by its depth and digest, the author it names, and
    /// its carrier's author and turn, kept as frames are held and let go, so the deepest is the
    /// last and a report reads no frame.
    unheld: BTreeSet<(u64, [u8; 32], Author, Author, u32)>,
    /// Each cell's writes placed there (`true`) or taken out (`false`) since the last render
    /// ([`Room::took`], [`Room::rendered`]), so a render costs what moved at the cell.
    changes: BTreeMap<CellKey, BTreeMap<(Author, u32, u32), Change>>,
    /// The cells whose next render offers every write standing there: a render that reached no
    /// store, or a switched row's, which took back what it offered.
    unoffered: BTreeSet<CellKey>,
    /// docs/spec/sync/peers.yaml, Departed
    moves: Moved,
    /// docs/spec/sync/peers.yaml, Superseded
    claims: Claims,
}

impl Room {
    #[must_use]
    pub fn new(me: Author) -> Self {
        Self {
            me,
            turn: 0,
            prev: None,
            chain: [0; 32],
            logs: vec![vec![([0; 32], Era::default())]],
            frames: BTreeMap::new(),
            digests: BTreeMap::new(),
            principals: BTreeMap::new(),
            naming: BTreeMap::new(),
            ahead: BTreeSet::new(),
            read: false,
            refused: Vec::new(),
            cells: BTreeMap::new(),
            index: BTreeSet::new(),
            units: BTreeMap::new(),
            removed: BTreeSet::new(),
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
            moves: Moved::default(),
            claims: Claims::default(),
        }
    }

    /// docs/spec/storage/durability.md, Savepoint: what of the order no room event moves, kept
    /// when a failed event drops the rest: its author, the audience logs as the keys verified
    /// them, whether the newest is read through, and the accounts an ordered `Remove` removed. The
    /// room's records seat the rest again.
    #[must_use]
    pub fn bare(&self) -> Self {
        let mut room = Self::new(self.me);
        room.logs.clone_from(&self.logs);
        room.read = self.read;
        room.removed.clone_from(&self.removed);
        room
    }

    /// docs/spec/sync/peers.yaml, Released: the cells a placement, a landing, a verdict, a removal,
    /// a cut or a floor's move touched since the last render, each once, so a render of the
    /// device's rows costs what moved and never the room.
    pub fn changed(&self) -> impl Iterator<Item = &CellKey> + '_ {
        self.moved.iter()
    }

    /// The cells of the row `row` of the table `table` whose render moved since the last render.
    pub fn row_changed<'a>(
        &'a self,
        table: u32,
        row: &'a RowKey,
    ) -> impl Iterator<Item = &'a CellKey> + 'a {
        let low = CellKey {
            unit: UnitKey {
                table,
                row: row.clone(),
                field: None,
            },
            field: 0,
            epoch: None,
        };
        self.moved
            .range(low..)
            .take_while(move |cell| cell.unit.table == table && cell.unit.row == *row)
    }

    /// How many cells and fold units it holds.
    #[must_use]
    pub fn resident(&self) -> usize {
        self.cells.len() + self.units.len()
    }

    /// Whether a cell's render moved since the last render, so a render is owed.
    #[must_use]
    pub fn owes(&self) -> bool {
        !self.moved.is_empty()
    }

    /// The turn this end's next own frame takes.
    #[must_use]
    pub const fn turn(&self) -> u32 {
        self.turn
    }

    /// docs/spec/sync/peers.yaml, Released: the writes placed at `cell` (`true`) or taken out of
    /// it (`false`) since the last render, or, where its last render reached no store or took
    /// back what it offered ([`Room::unoffer`]), none: its render then offers every write
    /// standing there.
    pub fn took(&mut self, cell: &CellKey) -> Option<BTreeMap<(Author, u32, u32), Change>> {
        let changes = self.changes.remove(cell).unwrap_or_default();
        if self.unoffered.remove(cell) {
            return None;
        }
        count(VISITED, changes.len());
        Some(changes)
    }

    /// `cell`'s next render offers every write standing there.
    pub fn unoffer(&mut self, cell: &CellKey) {
        if self.cells.contains_key(cell) {
            self.unoffered.insert(cell.clone());
        }
    }

    /// The renders of every cell that moved are made: what moves since is the next render's.
    pub fn rendered(&mut self) {
        self.changes.clear();
        self.moved.clear();
    }

    /// docs/spec/sync/peers.yaml, Released: this end's own write `key` stands at `cell`, which the
    /// row's document holds already from its commit: the cell renders again only where another
    /// write stands there.
    pub fn own(&mut self, cell: &CellKey, key: (Author, u32, u32)) {
        if self.render(cell).standing == Some(key) {
            self.moved.remove(cell);
        }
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

    /// docs/spec/sync/peers.yaml, Projected: the writes standing placed and undecided at `cell`,
    /// each by its record and op index, every one whatever its rank: a collaborative field's rows
    /// fold together (fields/conflicts.yaml, Siblings, Exact).
    pub fn writes(&self, cell: &CellKey) -> impl Iterator<Item = (Author, u32, u32)> + '_ {
        self.cells
            .get(cell)
            .map_or_default(Cell::placed)
            .into_iter()
    }

    /// docs/spec/sync/peers.yaml, Ranked: what the sums of the authors `counted` answers add at
    /// `cell`: those ranked above its standing reset, every placed one where none stands.
    #[must_use]
    pub fn summed(&self, cell: &CellKey, counted: &dyn Fn(Author) -> bool) -> i64 {
        let Some(held) = self.cells.get(cell) else {
            return 0;
        };
        let above = held.floor.map_or(Unbounded, Excluded);
        let standing = room::stand(
            &mut held.live.range((above, Unbounded)).rev().copied(),
            &mut |_| false,
        );
        let from = standing.map_or(Unbounded, Excluded);
        let sum = held
            .sums
            .range((from, Unbounded))
            .filter(|(rank, _)| counted(rank.author))
            .fold(0, |sum: i128, (_, amount)| sum + i128::from(*amount));
        saturate(sum)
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

    fn head(&self) -> ([u8; 32], Era) {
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
        if principal != ([0; 17], 0)
            && let Some(held) = self
                .frames
                .get_mut(&(frame.header.author, frame.header.turn))
        {
            held.owed = true;
        }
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

    /// Whether this end holds `author`'s frame at `turn` with its body.
    #[must_use]
    pub fn bodied(&self, author: Author, turn: u32) -> bool {
        self.frames
            .get(&(author, turn))
            .is_some_and(|held| held.stage.bodied())
    }

    /// Moves `key`'s frame to `stage`, keeping the `ahead` index.
    fn stage(&mut self, key: (Author, u32), stage: Stage) {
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
            held.values.clone_from(&frame.values);
        }
        self.moves
            .note(key, frame.header.digest, key.0 == self.me, frame);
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
        let (writes, values) = if cut {
            (Vec::new(), Vec::new())
        } else {
            (frame.writes.clone(), frame.values.clone())
        };
        if bodied && !cut {
            self.moves
                .note(key, header.digest, header.author == self.me, frame);
        }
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

    fn cut(&self, author: Author, turn: u32) -> bool {
        self.cuts
            .get(&author)
            .is_some_and(|conviction| conviction.from() <= turn)
    }

    /// Places a checked frame's undecided writes; it is now one a later write of this end may
    /// name as `top`. A write the marks its unit landed decide is not placed and counts toward the
    /// frame's settling.
    fn place(&mut self, key: (Author, u32), landings: &mut dyn Snapshots) {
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
        if !self.cells.contains_key(&write.cell) {
            self.open(&write.cell, landings);
        }
        let Some(cell) = self.cells.get_mut(&write.cell) else {
            return;
        };
        let key = (rank.author, rank.turn, rank.op);
        let placed = match write.effect {
            Effect::Sum(amount) => {
                let placed = cell.sums.insert(rank, amount).is_none();
                if placed {
                    cell.total += i128::from(amount);
                }
                placed
            }
            Effect::Reset => cell.resets.insert(rank),
        };
        if !placed {
            return;
        }
        if let Some(frame) = self.frames.get_mut(&record) {
            frame.placed = frame.placed.saturating_add(1);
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
                floor: source.map(|(reference, op)| reference.rank(op)),
                source: source.map(|(reference, _)| reference.digest),
                ..Cell::default()
            },
        );
    }

    /// A cell's landed source moved from `before` to `source`: each source counted by the cells
    /// it stands at, a new one offered as its era's `top`.
    fn sourced(&mut self, before: Option<[u8; 32]>, source: Option<&Reference>) {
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
            Effect::Sum(amount) => {
                if held.sums.remove(&rank).is_none() {
                    return false;
                }
                held.total -= i128::from(amount);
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
        self.sourced(held.source, None);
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

    /// `cell`'s landed floor moves to `floor`: each placed reset it crosses goes below it or comes
    /// back above it.
    fn floor(&mut self, cell: &CellKey, floor: Option<Rank>) {
        let Some(held) = self.cells.get_mut(cell) else {
            return;
        };
        let old = held.floor;
        if old == floor {
            return;
        }
        held.floor = floor;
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

    fn unplace(&mut self, key: (Author, u32)) {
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

    fn rejected(&self, key: (Author, u32)) -> bool {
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
            Some(marks) => marks.decides(author, turn),
            None => landings
                .marks(unit)
                .is_some_and(|marks| marks.decides(author, turn)),
        }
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

    /// docs/spec/sync/peers.yaml, Carried: the signed header this end holds of the frame that
    /// projects the principal record `(writer, counter)`.
    #[must_use]
    pub fn principal(&self, writer: &[u8; 17], counter: u64) -> Option<(&Header, &[u8; 64])> {
        self.principals
            .get(&(*writer, counter))
            .and_then(|(author, turn)| self.header(*author, *turn))
            .filter(|(header, _)| header.author.account == self.me.account)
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

    /// docs/spec/sync/peers.yaml, Room: whether this end holds the newest root's audience log
    /// read through the length the deployment last answered; while it does, a frame waiting past
    /// that log is refused at the next [`Room::prune`], as are those past a root it succeeded.
    pub const fn answer(&mut self, read: bool) {
        self.read = read;
    }

    /// docs/spec/sync/peers.yaml, Room: refuses every frame waiting past a log this end holds
    /// whole, its author unconvicted: past a succeeded root's log, which grows no more, past the
    /// newest root's while that log is read through the deployment's answer, and on a root before
    /// the first this end holds, which it never reads. Each is forgotten, so it waits on nothing
    /// and a far end's `hello` may bring it again.
    fn refuse(&mut self) {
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

    /// Lets `key`'s frame go: its writes out of every cell, its indexes and every fact kept of it.
    fn forget(&mut self, key: (Author, u32)) {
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
            if held.owed || !decided && bodied && !Self::settled(held) {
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
        for (author, turn, _) in &pruned {
            self.moves.decide((*author, *turn));
        }
        pruned
    }

    /// docs/spec/sync/peers.yaml, Departed
    #[must_use]
    pub const fn moves(&self) -> &Moved {
        &self.moves
    }

    /// docs/spec/sync/peers.yaml, Departed
    #[must_use]
    pub fn motion(&self, author: Author, turn: u32, op: u32) -> Motion {
        if self
            .frames
            .get(&(author, turn))
            .is_none_or(|held| held.writes.len() <= usize::try_from(op).unwrap_or(usize::MAX))
        {
            return Motion::Stay;
        }
        self.moves.motion((author, turn, op))
    }

    /// docs/spec/sync/peers.yaml, Departed
    pub const fn moves_mut(&mut self) -> &mut Moved {
        &mut self.moves
    }

    /// docs/spec/sync/peers.yaml, Released: the answer of this end's own record `(writer,
    /// counter)` came: its frame, owed it no more, is judged at the next prune.
    pub fn answered(&mut self, writer: &[u8; 17], counter: u64) {
        if let Some(key) = self.principals.get(&(*writer, counter)).copied()
            && let Some(held) = self.frames.get_mut(&key)
        {
            held.owed = false;
            self.unsettled.insert(key);
        }
    }

    /// docs/spec/sync/peers.yaml, Released: whether `author`'s frame at `turn` is this device's
    /// own, its record owed its answer.
    #[must_use]
    pub fn owed(&self, author: Author, turn: u32) -> bool {
        self.frames
            .get(&(author, turn))
            .is_some_and(|held| held.owed)
    }

    /// docs/spec/sync/peers.yaml, Released: `author`'s frame at `turn`, taken again as the room
    /// opens, is owed its record's answer, as its stored record states.
    pub fn owe(&mut self, author: Author, turn: u32) {
        if let Some(held) = self.frames.get_mut(&(author, turn)) {
            held.owed = true;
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
            let Some(held) = self.cells.get_mut(cell) else {
                if let Some((reference, _)) = source
                    && !self.cut(reference.author, reference.turn)
                {
                    self.tops
                        .entry(reference.era)
                        .or_default()
                        .source(*reference);
                }
                continue;
            };
            let before = std::mem::replace(
                &mut held.source,
                source.map(|(reference, _)| reference.digest),
            );
            self.sourced(before, source.as_ref().map(|(reference, _)| reference));
            self.floor(cell, source.map(|(reference, op)| reference.rank(op)));
        }
        let mut decided = Vec::new();
        for (author, mark) in marks.iter() {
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

    /// docs/spec/sync/peers.yaml, Released: the records with a write placed at a cell, in order:
    /// those whose cells this end shows.
    pub fn shown(&self) -> impl Iterator<Item = (Author, u32)> + '_ {
        self.frames
            .iter()
            .filter(|(_, held)| held.placed > 0)
            .map(|(key, _)| *key)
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

    /// docs/spec/sync/keys.yaml, Slot: a restore is a new device, a new room author whose first
    /// frame names as `prev` the store's last room frame under the author before.
    pub fn restore(&mut self, author: Author) {
        self.me = author;
        self.turn = 0;
        self.chain = [0; 32];
        self.fenced = 0;
        self.principals.clear();
        for (key, held) in &self.frames {
            if held.header.author.account == author.account {
                self.principals
                    .entry((held.header.writer, held.header.counter))
                    .or_insert(*key);
            }
        }
    }

    /// What `cell` renders over its landed content (docs/spec/sync/peers.yaml, Ranked; the record
    /// floor): its standing reset and the sums ranked above it, every placed sum where none
    /// stands, which the cell's total holds with no walk. A record the floor absorbs keeps no reset
    /// in a cell's live set, so the standing reset is the greatest live one above the floor.
    #[must_use]
    pub fn render(&self, cell: &CellKey) -> Rendered {
        let Some(held) = self.cells.get(cell) else {
            return Rendered::default();
        };
        let above = held.floor.map_or(Unbounded, Excluded);
        let standing = room::stand(
            &mut held.live.range((above, Unbounded)).rev().copied(),
            &mut |_| false,
        );
        let mut walked = usize::from(standing.is_some());
        let sum = standing.map_or(held.total, |rank| {
            held.sums
                .range((Excluded(rank), Unbounded))
                .fold(0, |sum: i128, (_, amount)| {
                    walked += 1;
                    sum + i128::from(*amount)
                })
        });
        let sum = saturate(sum);
        count(WALKED, walked);
        Rendered {
            standing: standing.map(|rank| (rank.author, rank.turn, rank.op)),
            sum,
        }
    }

    /// docs/spec/sync/peers.yaml, Released: the greatest undecided write `by` answers for at
    /// `cell` above its landed floor, by its author, turn and op index: a switched row's render
    /// takes this device's own alone.
    #[must_use]
    pub fn standing(
        &self,
        cell: &CellKey,
        by: &dyn Fn(Author) -> bool,
    ) -> Option<(Author, u32, u32)> {
        let held = self.cells.get(cell)?;
        let above = held.floor.map_or(Unbounded, Excluded);
        let mut walked = 0;
        let found = held
            .live
            .range((above, Unbounded))
            .rev()
            .find(|rank| {
                walked += 1;
                by(rank.author)
            })
            .map(|rank| (rank.author, rank.turn, rank.op));
        count(WALKED, walked);
        found
    }

    /// The record floor: a placed record some cell's source outranks at a cell it resets, that
    /// cell's unit leaving it undecided, is absorbed at every cell it resets.
    fn absorbed(&self, author: Author, turn: u32) -> bool {
        self.frames
            .get(&(author, turn))
            .is_some_and(|held| held.under > 0)
    }

    /// `cell`'s placed resets from the greatest rank down, each with whether the record floor
    /// absorbs its record: what its standing reset is decided from.
    #[must_use]
    pub fn resets(&self, cell: &CellKey) -> Vec<(Rank, bool)> {
        self.cells
            .get(cell)
            .into_iter()
            .flat_map(|held| held.resets.iter().rev())
            .map(|rank| (*rank, self.absorbed(rank.author, rank.turn)))
            .collect()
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

    /// Whether this end may relay the frame `header` names, as `chain` states.
    #[must_use]
    pub fn relays(&self, header: &Header) -> bool {
        !self.removed.contains(&header.author.account)
            && !self.cut(header.author, header.turn)
            && !self.rejected((header.author, header.turn))
            && self.entry(header).is_some_and(|(log, _)| log == header.log)
    }

    /// `author`'s frame at `turn`, where this end holds it and may relay it.
    #[must_use]
    pub fn frame(&self, author: Author, turn: u32) -> Option<Frame> {
        self.frames
            .get(&(author, turn))
            .filter(|held| self.relays(&held.header))
            .map(|held| held.frame(&self.moves))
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
            .map(|(_, held)| held.frame(&self.moves))
            .collect()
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
    fn unnamed(&mut self, digest: &[u8; 32], unheld: bool) {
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
                    + tree::<Rank, i64>(cell.sums.len())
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
