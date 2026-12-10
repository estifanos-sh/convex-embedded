//! A collaborative field as the device holds it under hybrid H (arch/writers build5.md, lane 7):
//! the head the deployment last answered, in chunks of keyed chars under a router, and the
//! device's pending records over it, kept as the positions they were authored at until a call
//! mints their keys (wmint2.md C1, C2). The view is head ⊕ pending: the fold the deployment runs,
//! with each pending record's inserts placed in their gaps and its deletes hiding what they name,
//! so a record refused or folded leaves the view by its own overlay alone. Nothing in the product
//! reaches it yet.

mod align;
mod base;
mod call;
mod containers;
mod field;
mod fine;
mod flush;
mod follow;
mod image;
mod owners;
pub(crate) mod paged;
mod readers;
mod record;
mod records;
mod runs;
mod saved;
mod session;
mod undo;
mod view;

use std::collections::BTreeMap;
use std::rc::Rc;

use rustc_hash::{FxHashMap, FxHashSet};
use sequence::Writer;
use sequence::chunk::ChosenSet;
use sequence::chunk::codec::Chunk;
use sequence::chunk::fold::{Bound, Chunks, Content, Fold};
use sequence::chunk::key::{Author, El, Inc, Part, Run, Tie, Who, author, resolve};
use sequence::chunk::map::{Map, Maps};
use sequence::chunk::op::Op;
use sequence::chunk::router::{Entry, Router};
use sequence::chunk::text::{Seg, Span, Text};

#[cfg(feature = "counters")]
pub use call::Controls;
pub use call::{ROW_BOUND, Sweep};
pub use containers::{Container, Containers, Docs, Draft, Folds, Head, Roomed, Unkeyed, Written};
#[cfg(feature = "counters")]
pub use containers::{Room, Tables};
pub use field::{Field, Recorded, Texts, digest};
pub use flush::{
    Doc, Flush, Stored, Tip, Unsaved, laid, mapped, relaid, shape, unlaid, unmapped, unshape,
};
pub use owners::{Owners, Retired};
pub use record::{
    Anchor, Answer, Delete, Dot, Insert, Mutation, Pair, Phase, Place, Pushed, Record, Stage,
    Target, Version,
};
pub use records::Records;
pub use runs::Runs;
pub use saved::{Kept, Minted, Remnant, Saved};
pub use session::{Member, Members, ROOMED, reindexed};
#[cfg(feature = "counters")]
pub use view::WALKED;
pub use view::{Cell, Count, Handle, Keyed, Piece, State, View};

/// The client a held field's acknowledgement of the sequence its document shows is kept under
/// while a pass decides whether it files its view, apart from the core's clients' (client 0)
/// (docs/spec/fields/log.yaml, Unrendered).
pub const SHOWN: u32 = u32::MAX;

use crate::error::StorageError;
use view::{fits, inc_of, lost};

/// The deployment's chunk bound (`BOUND` in `component/chunked/container.ts`), which a first state
/// is born under (docs/spec/fields/merge.yaml, Born).
// docs/spec/fields/log.yaml, Paged
pub const BOUND: Bound = Bound {
    bytes: 4096,
    chars: 4096,
    runs: Bound::RUNS,
};

/// The one chunk a seed's cut reads, moved out rather than copied.
struct Seed(Option<Chunk>);

impl Chunks for Seed {
    fn read(&mut self, inc: Inc) -> Result<Chunk, sequence::Error> {
        Ok(self
            .0
            .take()
            .unwrap_or_else(|| Chunk::new(inc, Text::default())))
    }
}

/// Work a call did, counted: what the gates read in place of time.
#[derive(Clone, Copy, Debug, Default)]
pub struct Work {
    pub placed: u64,
    pub removed: u64,
    pub hidden: u64,
    pub translated: u64,
    pub rekeyed: u64,
    /// Records a mint or a send stepped over to reach the unsent ones.
    pub stepped: u64,
    /// Records a refusal walked: to keep the images of those after it, and to find the unsent
    /// inserts that followed its chars.
    pub walked: u64,
}

/// The cells one landing inserted, by handle runs, kept while a live client can still name a
/// version before it (build5.md §9.2). `client` is the device's own call that committed it, none
/// for another writer's.
#[derive(Clone, Debug, Default)]
pub struct Landed {
    pub client: Option<u32>,
    pub inserted: Vec<(Handle, u32)>,
}

/// What one landing changed in the view while a record stood pending, kept until no pending
/// record precedes it, and in its store beside the held rows: the runs of cells it placed, and
/// the cells it took out of the head.
#[derive(Clone, Debug, Default)]
pub struct Arrived {
    pub placed: Vec<(Handle, u32)>,
    pub hid: Vec<(Handle, u32)>,
}

pub struct Chars {
    pub view: View,
    pub maps: Maps,
    /// The writer index the field's dictionary gave this device, once an answer named it.
    pub own: Option<u32>,
    /// The tie of the writer this device mints under ([`sequence::Writer::tie`]).
    pub tie: Tie,
    /// The writer `own` and `tie` are, and each writer it succeeded whose records the field still
    /// holds, its keys told apart by their tie (docs/spec/sync/reclaim.yaml, Owners).
    pub owners: Owners,
    /// The device's last record counter.
    pub counter: i64,
    /// The writer's key counter: the offset its next minted run starts at.
    pub offs: i64,
    pub records: Records,
    /// Records a window stepped over.
    pub windowed: std::cell::Cell<u64>,
    /// Every record below it is on the wire: where a mint, a size or a send starts.
    unsent: i64,
    pub work: Work,
    /// The store's landing sequence: one a local commit, one an applied fold.
    pub sequence: u64,
    /// The landings above the floor, by sequence.
    pub retained: BTreeMap<u64, Landed>,
    /// The cells landings took out, kept in the view as gaps, each with every landing that
    /// deleted it (sequence, own client): a base restores one only when it sees none of them, and
    /// the floor collects one once it passes any.
    pub dead: FxHashMap<Handle, Vec<(u64, Option<u32>)>>,
    /// Each live client's acknowledged transition; the floor is their least, the head with none.
    pub acks: BTreeMap<u32, u64>,
    /// docs/spec/mutations/revisions.yaml, Shown: the landings after the first pending record's
    /// commit, or after the state its document shows ([`Chars::keeps`]), by the sequence each
    /// took.
    pub arrived: BTreeMap<u64, Arrived>,
    /// docs/spec/fields/log.yaml, Unrendered: the sequence its document shows while its view waits
    /// filed unrendered, kept in its store (docs/spec/fields/base.yaml, Restart).
    pub shown_at: Option<u64>,
    /// docs/spec/fields/base.yaml, Restart: the store's landing token of its last landing past
    /// its own calls, kept in its store, and the one its store held when it was read in.
    pub token: u64,
    pub opened: u64,
    /// docs/spec/mutations/revisions.yaml, Shown: each pending record's image, kept when a record
    /// before it left the view.
    pub images: BTreeMap<i64, String>,
    pub unsaved: Unsaved,
    /// The row's value while the deployment holds the field raw (docs/spec/fields/log.yaml, Raw).
    pub raw: Option<Box<value::Value>>,
    /// docs/spec/fields/log.yaml, Unlanded: the 16 B digest of the value the head was seeded
    /// from, while no started answer laid it, which a record keyed on it carries in its pair.
    pub origin: Option<u128>,
    #[cfg(feature = "counters")]
    pub controls: Controls,
}

impl Chars {
    /// The field as its seed, born under the bound (docs/spec/fields/merge.yaml, Born): the value
    /// at offsets `0..n` of run `[Inc(1)]`, cut by the fold's own re-key, which every device and
    /// the deployment build alike when no chunk is stored.
    pub fn seed(value: &str) -> Result<Self, StorageError> {
        Self::born(value, &BOUND)
    }

    /// [`Chars::seed`] under the bound the deployment's first state is cut by.
    pub fn born(value: &str, bound: &Bound) -> Result<Self, StorageError> {
        let (router, chunks, _) = Self::first(value, bound)?;
        Self::install(router, &chunks, Maps::default())
    }

    /// The first state [`Chars::born`] builds of `value` as an answer carries it: its router, its
    /// chunks in router order, and the maps of the fold's re-key under `bound`.
    pub fn first(
        value: &str,
        bound: &Bound,
    ) -> Result<(Router, Vec<Chunk>, Vec<Map>), StorageError> {
        let run: Run = Rc::from([El::inc(1)].as_slice());
        let segs = if value.is_empty() {
            Vec::new()
        } else {
            vec![Seg::new(run, 0, value.to_owned())]
        };
        let chunk = Chunk::new(1, Text::new(segs));
        let chars = u32::try_from(chunk.text.chars()).map_err(|_| lost("length"))?;
        let router = Router::new(vec![Entry {
            inc: 1,
            version: 0,
            chars,
        }]);
        let maps = Maps::default();
        let mut seed = Seed(Some(chunk));
        let mut fold = Fold::new(Content::Text, router, &maps, &mut seed);
        fold.chunk(1).map_err(crate::fields::engine)?;
        let mut next = 1;
        let folded = fold
            .finish(bound, &mut next, 0)
            .map_err(crate::fields::engine)?;
        let mut chunks = folded.chunks;
        chunks.sort_by_key(|chunk| folded.router.rank(chunk.inc).unwrap_or(usize::MAX));
        Ok((folded.router, chunks, folded.maps))
    }

    /// The field as an answer's chunks, in router order.
    pub fn install(router: Router, chunks: &[Chunk], maps: Maps) -> Result<Self, StorageError> {
        let mut field = Self {
            view: View::new(router),
            maps,
            own: None,
            tie: 0,
            owners: Owners::default(),
            counter: 0,
            offs: 1,
            records: Records::default(),
            unsent: 0,
            windowed: std::cell::Cell::new(0),
            work: Work::default(),
            sequence: 0,
            retained: BTreeMap::new(),
            dead: FxHashMap::default(),
            acks: BTreeMap::new(),
            arrived: BTreeMap::new(),
            shown_at: None,
            token: 0,
            opened: 0,
            images: BTreeMap::new(),
            unsaved: Unsaved::default(),
            raw: None,
            origin: None,
            #[cfg(feature = "counters")]
            controls: Controls::default(),
        };
        field.unsaved.routed();
        for chunk in chunks {
            field.unsaved.received(chunk);
            for seg in &chunk.text.segs {
                field.work.placed += field.view.place(seg, State::Head)? as u64;
            }
        }
        Ok(field)
    }

    #[must_use]
    pub fn render(&self) -> String {
        self.view.render()
    }

    /// A record for a local commit of `client`'s call in `mutation`: the next counter, and the
    /// landing it takes.
    fn commit(&mut self, client: u32, mutation: Mutation) -> (i64, Record) {
        self.counter += 1;
        self.sequence += 1;
        let mut record = Record::new(mutation);
        record.client = client;
        record.sequence = self.sequence;
        (self.counter, record)
    }

    /// Inserts `text` before the shown char at `at`: a record whose chars are local, anchored at
    /// the cell before them, that no pushed mutation carries.
    pub fn insert(&mut self, at: u64, text: &str) -> Result<i64, StorageError> {
        #[cfg(feature = "counters")]
        let started = crate::Phase::enter("insert record");
        fits(text.chars().count())?;
        self.view.room(text.chars().count())?;
        let (counter, mut record) = self.commit(0, Mutation::default());
        #[cfg(feature = "counters")]
        drop(started);
        self.put(&mut record, at, text)?;
        #[cfg(feature = "counters")]
        let _records = crate::Phase::enter("insert records");
        self.records.push(counter, record)?;
        Ok(counter)
    }

    fn put(&mut self, record: &mut Record, at: u64, text: &str) -> Result<(), StorageError> {
        #[cfg(feature = "counters")]
        let locating = crate::Phase::enter("insert locate");
        let after = at.checked_sub(1).and_then(|left| self.view.shown(left));
        let items = match after {
            None => 0,
            Some(left) => self.view.locate(left)? + 1,
        };
        #[cfg(feature = "counters")]
        drop(locating);
        #[cfg(feature = "counters")]
        let placing = crate::Phase::enter("insert pieces");
        let handle = self.view.place_local(items, text)?;
        #[cfg(feature = "counters")]
        drop(placing);
        #[cfg(feature = "counters")]
        let _inserts = crate::Phase::enter("insert Vec");
        record.push_insert(Insert::new(
            after,
            u32::try_from(text.chars().count()).map_err(|_| lost("length"))?,
            handle,
        ));
        Ok(())
    }

    /// Deletes the `len` shown chars from `at`: a record that hides each cell it names, that no
    /// pushed mutation carries.
    pub fn delete(&mut self, at: u64, len: u64) -> Result<i64, StorageError> {
        let (counter, mut record) = self.commit(0, Mutation::default());
        self.strike(&mut record, at, len)?;
        self.records.push(counter, record)?;
        Ok(counter)
    }

    fn strike(&mut self, record: &mut Record, at: u64, len: u64) -> Result<(), StorageError> {
        let mut left = len;
        while left > 0 {
            let handle = self.view.shown(at).ok_or_else(|| lost("shown char"))?;
            let (cell, run) = self.cell(handle)?;
            let n = u64::from(run).min(left);
            let target = match cell {
                Cell::Keyed { run, off } => Target::Key(run, off, n),
                Cell::Local { record, index } => Target::Local(record, index, n),
            };
            let n = usize::try_from(n).map_err(|_| lost("length"))?;
            self.view
                .change(handle, n, &mut |piece| piece.hidden += 1)?;
            self.work.hidden += n as u64;
            record.push_delete(Delete {
                handle,
                len: u32::try_from(n).map_err(|_| lost("length"))?,
                target,
            });
            left -= n as u64;
        }
        Ok(())
    }

    /// The cell at `handle` as it stands, and the cells from it its identity runs on through: the
    /// rest of its piece for a key, the rest of its record's insert as well for a local char.
    pub fn cell(&self, handle: Handle) -> Result<(Cell, u32), StorageError> {
        let (piece, item) = self.view.piece(handle)?;
        let rest = piece.len - item;
        if !piece.keyed() {
            let (record, index, left) = self.records.local(handle)?;
            return Ok((Cell::Local { record, index }, rest.min(left)));
        }
        let (run, off) = self
            .view
            .key(piece)
            .ok_or_else(|| lost("origin of a keyed cell"))?;
        let off = off + i64::from(item);
        let run = Run::clone(run);
        Ok((Cell::Keyed { run, off }, rest))
    }

    /// The handle of a local cell, by its record and index.
    #[must_use]
    pub fn local(&self, record: i64, index: u32) -> Option<Handle> {
        self.records.get(&record)?.handle(index)
    }

    /// Applies what the deployment folded: each record's ops by its writer's index, in commit
    /// order, then the maps its re-keys made and the router it wrote. `own` is this writer's
    /// index once the field's dictionary gave it one, which its own keys take before anything is
    /// placed against them. A record of this device's raises its own cells to the head; a delete
    /// takes a cell out unless a local of its gap follows it, which keeps it as the gap's key.
    pub fn apply(
        &mut self,
        records: &[(u32, Option<i64>, &[Op])],
        made: Vec<Map>,
        router: Router,
        own: Option<u32>,
    ) -> Result<(), StorageError> {
        if let (None, Some(index)) = (self.own, own) {
            self.resolve(self.tie, index)?;
        }
        let writer = self.own;
        let retired: Vec<u32> = self
            .owners
            .retired
            .iter()
            .filter_map(|retired| retired.index)
            .collect();
        self.land(records, made, router, &|index| {
            writer == Some(index) || retired.contains(&index)
        })
    }

    /// docs/spec/sync/peers.yaml, Indexed: a writer of this device's, current or retired, holds
    /// `index` in the field's dictionary: its keys the view holds under its name, told by its
    /// tie, take the index.
    pub fn named_as(&mut self, writer: Writer, index: u32) -> Result<(), StorageError> {
        if self.owners.writer == Some(writer) {
            if self.own.is_none() {
                self.resolve(self.tie, index)?;
            }
            return Ok(());
        }
        let Some(retired) = self.owners.named(writer) else {
            return Ok(());
        };
        if retired.index.is_some() {
            return Ok(());
        }
        retired.index = Some(index);
        self.unsaved.owned();
        self.resolve(writer.tie(), index)
    }

    /// The writer this device writes under from now on (docs/spec/sync/reclaim.yaml, Owners): one
    /// other than the current one succeeds it, the current one retiring with every record the
    /// field holds of it, which keep their keys and tie, or, holding none, while the view holds
    /// its chars under its name, which no answer named; nothing is moved.
    pub fn write_as(&mut self, writer: Writer) -> Result<(), StorageError> {
        match self.owners.writer {
            Some(current) if current == writer => {}
            Some(_) => {
                if self
                    .records
                    .iter()
                    .next_back()
                    .is_some_and(|(counter, _)| self.owners.of(counter).is_none())
                    || self.own.is_none() && self.unnamed_chars()
                {
                    self.owners.retire(self.own, self.counter, i64::MIN)?;
                }
                self.owners.writer = Some(writer);
                self.own = None;
                self.unsaved.owned();
            }
            None => {
                self.owners.writer = Some(writer);
                self.unsaved.owned();
            }
        }
        self.tie = writer.tie();
        Ok(())
    }

    /// Whether the view holds a char the current writer keyed under its name (`Who::OWN`): one
    /// walk of its pieces, at a change of writer alone.
    fn unnamed_chars(&self) -> bool {
        self.view.pieces().any(|piece| match self.view.key(piece) {
            Some((run, _)) => run.iter().any(|element| {
                element
                    .author()
                    .is_some_and(|author| author.who() == Who::OWN)
                    && element.tie() == Some(self.tie)
            }),
            None => false,
        })
    }

    /// docs/spec/sync/reclaim.yaml, Rotate: a restored copy's collision moves every record its
    /// push has not answered to `fresh`; those answered stay the current writer's, which retires
    /// with them.
    pub fn disown(&mut self, fresh: Writer) -> Result<(), StorageError> {
        let sent = self
            .records
            .iter()
            .filter(|(_, record)| record.stage.landed())
            .map(|(counter, _)| counter)
            .max();
        if self.owners.writer != Some(fresh)
            && let Some(through) = sent
        {
            self.owners.retire(self.own, through, i64::MIN)?;
        }
        self.owners.writer = Some(fresh);
        self.own = None;
        self.tie = fresh.tie();
        self.unsaved.owned();
        Ok(())
    }

    /// docs/spec/sync/reclaim.yaml, Rotate: the last retired writer's records past `through`, which
    /// no answer reached, go on under the current writer as a rotation moves them ([`Self::disown`]).
    pub fn retake(&mut self, through: i64) {
        if let Some(retired) = self.owners.retired.last_mut() {
            retired.through = through;
            self.unsaved.owned();
        }
    }

    /// The retired writers none of whose records the field holds leave it once a dictionary named
    /// them, or a status showed none will ([`super::Field::unlisted`]) (Containers'
    /// `retire_spent`).
    pub(super) fn retire_spent(&mut self) {
        let records = &self.records;
        let left = self.owners.retire_unheld(&|from, through| {
            records
                .range(from..)
                .next()
                .is_some_and(|(counter, _)| counter <= through)
        });
        if left {
            self.unsaved.owned();
        }
    }

    /// The retired writer `writer` leaves ([`Field::unlisted`]).
    pub(super) fn unlist(&mut self, writer: Writer) {
        if self.owners.spend(&|_, retired| retired.writer != writer) {
            self.unsaved.owned();
        }
    }

    /// `run` with each key a writer of this device minted under its name (`Who::OWN`), told by
    /// its tie, under the index the field's dictionary gave that writer; one not yet given keeps
    /// the name.
    pub(super) fn named(&self, run: &Run) -> Run {
        let index = |tie: Tie| {
            if tie == self.tie {
                return self.own;
            }
            self.owners
                .retired
                .iter()
                .find(|retired| retired.writer.tie() == tie)
                .and_then(|retired| retired.index)
        };
        let own = |element: &El| {
            element
                .author()
                .is_some_and(|author| author.who() == Who::OWN)
                && element.tie().and_then(index).is_some()
        };
        if !run.iter().any(own) {
            return Run::clone(run);
        }
        run.iter()
            .map(|element| match element.part() {
                Part::At(position, author, tie) if own(element) => match index(tie) {
                    Some(index) => El::at(
                        position,
                        Author::new(Who::Index(index), author.minter()),
                        tie,
                    ),
                    None => element.clone(),
                },
                _ => element.clone(),
            })
            .collect()
    }

    /// The author the writer `writer` of this device mints keys under: the current one's, or a
    /// retired one's by its index once named and its tie.
    pub(super) fn author_as(&self, writer: Option<Writer>) -> (Author, Tie) {
        match writer.and_then(|writer| {
            self.owners
                .retired
                .iter()
                .find(|retired| retired.writer == writer)
        }) {
            Some(retired) => (
                Author::device(retired.index.map_or(Who::OWN, Who::Index)),
                retired.writer.tie(),
            ),
            None => (
                Author::device(self.own.map_or(Who::OWN, Who::Index)),
                self.tie,
            ),
        }
    }

    /// [`Chars::apply`], with `mine` naming the writer indexes whose records are this device's
    /// writer's rows: one whose record has gone lands seen by every base, at sequence 0, and
    /// keeps no landing (docs/spec/fields/base.yaml, Device).
    fn land(
        &mut self,
        records: &[(u32, Option<i64>, &[Op])],
        made: Vec<Map>,
        router: Router,
        mine: &dyn Fn(u32) -> bool,
    ) -> Result<(), StorageError> {
        self.sequence += 1;
        let first = self.view.handles();
        let mut arrived = Arrived::default();
        let mut read = ChosenSet::default();
        let mut landings: BTreeMap<u64, Landed> = BTreeMap::new();
        for (own, counter, ops) in records {
            let (sequence, client) = match counter.and_then(|counter| self.records.get(&counter)) {
                Some(record) => (record.sequence, Some(record.client)),
                None if mine(*own) => (0, None),
                None => (self.sequence, None),
            };
            let landing = landings.entry(sequence).or_default();
            landing.client = client;
            for op in *ops {
                match op {
                    Op::Insert { spans, text } => {
                        let mut rest = text.as_str();
                        for span in spans {
                            let cut = sequence::chunk::text::byte(rest, span.len);
                            let (head, tail) = rest.split_at(cut);
                            rest = tail;
                            let mut from = head;
                            for piece in self.current(span, *own, &mut read)? {
                                let cut = sequence::chunk::text::byte(from, piece.len);
                                let (part, after) = from.split_at(cut);
                                from = after;
                                self.unsaved.changed(inc_of(&piece.run)?);
                                let seg = Seg::new(piece.run, piece.off, part.to_owned());
                                self.work.placed += self.view.place_into(
                                    &seg,
                                    State::Head,
                                    &mut landing.inserted,
                                )? as u64;
                            }
                        }
                    }
                    Op::Delete { spans } => {
                        for span in spans {
                            for piece in self.current(span, *own, &mut read)? {
                                self.unsaved.changed(inc_of(&piece.run)?);
                                self.unhead(&piece, (sequence, client), &mut arrived.hid)?;
                            }
                        }
                    }
                    Op::Mark { .. } => return Err(unmarked()),
                    Op::Put { .. }
                    | Op::Drop { .. }
                    | Op::Move { .. }
                    | Op::Set { .. }
                    | Op::Nest { .. }
                    | Op::Hang { .. }
                    | Op::Keyed { .. }
                    | Op::Ahead(_) => {
                        return Err(itemized());
                    }
                }
            }
        }
        for (sequence, landing) in landings.split_off(&1) {
            let held = self.retained.entry(sequence).or_default();
            held.client = landing.client;
            held.inserted.extend(landing.inserted);
        }
        let end = self.view.handles();
        if end > first {
            arrived.placed.push((first, end - first));
        }
        if self.keeps().is_some() && (!arrived.placed.is_empty() || !arrived.hid.is_empty()) {
            self.unsaved.arrived(self.sequence);
            self.arrived.insert(self.sequence, arrived);
        }
        self.adopt(made, router)?;
        self.collect()
    }

    /// A head lands as a clean jump (build.md, Lane 7): its maps join and re-key the view, then
    /// each chunk it carries replaces the head's cells of its incarnation and those of the
    /// records it `folded`: a key it no longer holds leaves, one only a record held is placed in
    /// the head. A char this device's writer minted, or one of its records held, lands seen by
    /// every base (docs/spec/fields/base.yaml, Device). The records it did not fold stay pending,
    /// and the chunks are stored as they came.
    pub fn jump(
        &mut self,
        router: Router,
        chunks: &[Chunk],
        maps: Vec<Map>,
        own: Option<u32>,
        folded: &[i64],
    ) -> Result<(), StorageError> {
        self.apply(&[], maps, router.clone(), own)?;
        let mut deletes: Vec<Span> = Vec::new();
        let mut ops = Vec::new();
        let mut mine: Vec<(Span, String)> = Vec::new();
        for chunk in chunks {
            let mut keys: FxHashSet<(Run, i64)> = FxHashSet::default();
            let mut inserts: Vec<(Span, String)> = Vec::new();
            for seg in &chunk.text.segs {
                let authored = self.authored(&seg.run);
                for (k, char) in seg.text.chars().enumerate() {
                    let off = seg.off + sequence::chunk::text::count(k);
                    keys.insert((Run::clone(&seg.run), off));
                    let held = self.view.held(&seg.run, off)?;
                    if matches!(held, Some(keyed) if self.records.owner(keyed.handle).is_none()) {
                        continue;
                    }
                    let inserts = if authored || held.is_some() {
                        &mut mine
                    } else {
                        &mut inserts
                    };
                    match inserts.last_mut() {
                        Some((span, text))
                            if span.run == seg.run
                                && span.off + sequence::chunk::text::count(span.len) == off =>
                        {
                            span.len += 1;
                            text.push(char);
                        }
                        _ => inserts.push((
                            Span {
                                run: Run::clone(&seg.run),
                                off,
                                len: 1,
                            },
                            char.to_string(),
                        )),
                    }
                }
            }
            for (_, run, off, len) in self.view.of(chunk.inc)? {
                for k in 0..len {
                    let handle_off = off + i64::from(k);
                    let landed = match self.view.held(&run, handle_off)? {
                        Some(keyed) => self
                            .records
                            .owner(keyed.handle)
                            .is_none_or(|owner| folded.contains(&owner)),
                        None => false,
                    };
                    if landed && !keys.contains(&(Run::clone(&run), handle_off)) {
                        deletes.push(Span {
                            run: Run::clone(&run),
                            off: handle_off,
                            len: 1,
                        });
                    }
                }
            }
            for (span, text) in inserts {
                ops.push(Op::Insert {
                    spans: vec![span],
                    text,
                });
            }
        }
        if !deletes.is_empty() {
            ops.insert(0, Op::Delete { spans: deletes });
        }
        let own: Vec<Op> = mine
            .into_iter()
            .map(|(span, text)| Op::Insert {
                spans: vec![span],
                text,
            })
            .collect();
        let index = self.own.unwrap_or(0);
        if !ops.is_empty() {
            self.land(
                &[(index, None, ops.as_slice())],
                Vec::new(),
                router.clone(),
                &|_| false,
            )?;
        }
        if !own.is_empty() {
            self.land(
                &[(index, None, own.as_slice())],
                Vec::new(),
                router,
                &|_| true,
            )?;
        }
        for chunk in chunks {
            self.unsaved.received(chunk);
        }
        Ok(())
    }

    /// docs/spec/sync/reclaim.yaml, Owners: a retired writer no answer named yet whose chars
    /// `chunks` hold under an index of the field's dictionary, told by its tie, holds that index,
    /// so its chars in the view stand where the answer holds them before it lands. No walk while
    /// every retired writer is named.
    pub fn name_ties(&mut self, chunks: &[Chunk]) -> Result<(), StorageError> {
        let unnamed: Vec<(Writer, Tie)> = self
            .owners
            .retired
            .iter()
            .filter(|retired| retired.index.is_none())
            .map(|retired| (retired.writer, retired.writer.tie()))
            .collect();
        for (writer, tie) in unnamed {
            let index = chunks
                .iter()
                .flat_map(|chunk| &chunk.text.segs)
                .flat_map(|seg| seg.run.iter())
                .find_map(
                    |element| match element.author().map(|author| author.who()) {
                        Some(Who::Index(index)) if element.tie() == Some(tie) => Some(index),
                        _ => None,
                    },
                );
            if let Some(index) = index {
                self.named_as(writer, index)?;
            }
        }
        Ok(())
    }

    /// Whether `run` is a run this device's writer minted.
    fn authored(&self, run: &[El]) -> bool {
        author(run).is_some_and(|author| {
            author.who() == Who::OWN
                || self.own.is_some_and(|own| author.who() == Who::Index(own))
                || self.owners.retired.iter().any(|retired| {
                    retired
                        .index
                        .is_some_and(|own| author.who() == Who::Index(own))
                })
        })
    }

    /// The least transition a live client acknowledged or its document shows, or the head with
    /// none.
    #[must_use]
    pub fn floor(&self) -> u64 {
        self.acks
            .values()
            .chain(&self.shown_at)
            .copied()
            .min()
            .unwrap_or(self.sequence)
    }

    /// The sequence its store keeps each landing past: the first pending record's, or the one its
    /// document shows while its view waits filed (or a pass under way may file it,
    /// [`SHOWN`]), whichever is earlier; none where neither holds
    /// (docs/spec/mutations/revisions.yaml, Shown; docs/spec/fields/base.yaml, Restart).
    fn keeps(&self) -> Option<u64> {
        self.records
            .values()
            .next()
            .map(|record| record.sequence)
            .into_iter()
            .chain(self.shown_at)
            .chain(self.acks.get(&SHOWN).copied())
            .min()
    }

    /// docs/spec/fields/log.yaml, Unrendered: its document shows the sequence `at` while its view
    /// waits filed, none once it renders, which its store keeps.
    pub fn show(&mut self, at: Option<u64>) -> Result<(), StorageError> {
        if self.shown_at == at {
            return Ok(());
        }
        self.shown_at = at;
        self.collect()
    }

    /// The landings and gaps kept for a client behind the floor.
    #[must_use]
    pub fn trailing(&self) -> usize {
        self.retained.len() + self.dead.len()
    }

    /// `client` applied the transition at `sequence` (build5.md §9.2).
    pub fn ack(&mut self, client: u32, sequence: u64) -> Result<(), StorageError> {
        let held = self.acks.entry(client).or_insert(sequence);
        *held = (*held).max(sequence);
        self.collect()
    }

    /// `client`'s port closed: it names no version any more.
    pub fn leave(&mut self, client: u32) -> Result<(), StorageError> {
        self.acks.remove(&client);
        self.collect()
    }

    /// Drops the landings at or below the floor, and the gaps every live client sees deleted
    /// that no local needs.
    fn collect(&mut self) -> Result<(), StorageError> {
        let floor = self.floor();
        self.retained = self.retained.split_off(&(floor + 1));
        self.unarrive();
        let pinned: FxHashSet<Handle> = self
            .arrived
            .values()
            .flat_map(|arrived| arrived.hid.iter())
            .flat_map(|(handle, len)| *handle..handle + len)
            .collect();
        let passed: Vec<Handle> = self
            .dead
            .iter()
            .filter(|(handle, removals)| {
                !pinned.contains(handle) && removals.iter().any(|(sequence, _)| *sequence <= floor)
            })
            .map(|(handle, _)| *handle)
            .collect();
        for handle in passed {
            self.dead.remove(&handle);
            let Ok((piece, _)) = self.view.piece(handle) else {
                continue;
            };
            if piece.state() == State::Gap
                && piece.hidden == 1
                && !self.view.local_follows(handle)?
            {
                self.view.remove(handle, 1)?;
                self.work.removed += 1;
            }
        }
        Ok(())
    }

    /// Drops the landings its store keeps no more ([`Chars::keeps`]).
    fn unarrive(&mut self) {
        let kept = match self.keeps() {
            Some(first) => self.arrived.split_off(&(first + 1)),
            None => BTreeMap::new(),
        };
        for sequence in std::mem::replace(&mut self.arrived, kept).into_keys() {
            self.unsaved.unarrived(sequence);
        }
    }

    fn current(
        &mut self,
        span: &Span,
        own: u32,
        read: &mut ChosenSet<u32>,
    ) -> Result<Vec<Span>, StorageError> {
        let span = Span {
            run: resolve(&span.run, &[own]).map_err(crate::fields::engine)?,
            off: span.off,
            len: span.len,
        };
        let out = self
            .maps
            .current(&span, u32::MAX, read)
            .map_err(crate::fields::engine)?;
        if out.len() != 1 || out.first().is_some_and(|piece| piece.run != span.run) {
            self.work.translated += 1;
        }
        Ok(out)
    }

    /// The head no longer holds the cells of `span`: each stays as a gap, naming the landing at
    /// `sequence`, until the floor passes a landing that deleted it.
    fn unhead(
        &mut self,
        span: &Span,
        (sequence, client): (u64, Option<u32>),
        hid: &mut Vec<(Handle, u32)>,
    ) -> Result<(), StorageError> {
        let mut off = span.off;
        let end = span.off + i64::try_from(span.len).map_err(|_| lost("length"))?;
        while off < end {
            let Some(keyed) = self.view.held(&span.run, off)? else {
                off += 1;
                continue;
            };
            let n = (i64::from(keyed.rest) + 1).min(end - off);
            let n32 = u32::try_from(n).map_err(|_| lost("length"))?;
            if keyed.state == State::Gap {
                for handle in keyed.handle..keyed.handle + n32 {
                    if let Some(removals) = self.dead.get_mut(&handle) {
                        removals.push((sequence, client));
                    }
                }
            } else {
                if keyed.state == State::Own {
                    for handle in keyed.handle..keyed.handle + n32 {
                        if let Some(owner) = self.records.owner(handle) {
                            self.unsaved.record(owner);
                        }
                    }
                }
                self.view.change(keyed.handle, n32 as usize, &mut |piece| {
                    piece.set_state(State::Gap);
                    piece.hidden += 1;
                })?;
                hid.push((keyed.handle, n32));
                for handle in keyed.handle..keyed.handle + n32 {
                    self.dead.insert(handle, vec![(sequence, client)]);
                }
            }
            off += n;
        }
        Ok(())
    }

    /// Every key a writer of this device of tie `tie` minted under its name (`Who::OWN`) names
    /// that writer's index `own` from now on: the view's cells, every record's deletes of them,
    /// the rows minted but not sent, and the stored row of every local record anchored on one;
    /// `own` is this field's own index when `tie` is the current writer's.
    fn resolve(&mut self, tie: Tie, own: u32) -> Result<(), StorageError> {
        let named = |element: &El| {
            element
                .author()
                .is_some_and(|author| author.who() == Who::OWN)
                && element.tie() == Some(tie)
        };
        let rename = |run: &Run| -> Run {
            run.iter()
                .map(|element| match element.part() {
                    Part::At(position, author, at) if named(element) => {
                        El::at(position, Author::new(Who::Index(own), author.minter()), at)
                    }
                    _ => element.clone(),
                })
                .collect()
        };
        let pieces: Vec<(Handle, u32, Run, i64)> = self
            .view
            .pieces()
            .filter_map(|piece| match self.view.key(piece) {
                Some((run, off)) if run.iter().any(named) => {
                    Some((piece.first, piece.len, Run::clone(run), off))
                }
                _ => None,
            })
            .collect();
        let mut renamed: Vec<(Handle, u32)> = Vec::with_capacity(pieces.len());
        for (handle, len, run, off) in pieces {
            let run = rename(&run);
            self.unsaved.changed(inc_of(&run)?);
            self.view.rekey(handle, len as usize, &run, off)?;
            renamed.push((handle, len));
        }
        renamed.sort_unstable();
        let anchored = |handle: Handle| {
            let at = renamed.partition_point(|(first, _)| *first <= handle);
            at.checked_sub(1)
                .and_then(|at| renamed.get(at))
                .is_some_and(|(first, len)| handle < first + len)
        };
        for (counter, record) in self.records.iter_mut() {
            if record.stage.phase() == Phase::Local
                && record
                    .inserts()
                    .iter()
                    .filter_map(Insert::after)
                    .any(anchored)
            {
                self.unsaved.record(counter);
            }
            for delete in record.deletes_mut() {
                if let Target::Key(run, _, _) = &mut delete.target
                    && run.iter().any(named)
                {
                    *run = rename(run);
                    self.unsaved.record(counter);
                }
            }
            if record.stage.phase() != Phase::Minted {
                continue;
            }
            self.unsaved.record(counter);
            for op in record
                .carried_mut()
                .into_iter()
                .flat_map(|pushed| pushed.row.iter_mut())
            {
                for span in op.spans_mut() {
                    if span.run.iter().any(named) {
                        span.run = rename(&span.run);
                    }
                }
            }
        }
        if tie == self.tie {
            self.own = Some(own);
        }
        Ok(())
    }

    /// docs/spec/mutations/scheduler.yaml, Unreplicated: the local record `counter` folds into
    /// the head as the deployment folds one, the device its own folder. Its chars, keyed under
    /// this device's writer, are the head's; each head cell it deletes leaves the head as a
    /// landing's delete does, and a pending record's char it deletes is no work, as a key the head
    /// does not hold is to a fold, so that record shows it over the head
    /// (docs/spec/fields/base.yaml, Device). It lands as no client's call, so a base handed before
    /// it lacks it, and nothing of it stays pending or goes on the wire.
    pub fn fold(&mut self, counter: i64) -> Result<(), StorageError> {
        let author = self.author_as(self.owners.writer);
        self.key(&[counter], author, &mut Sweep::default())?;
        let record = self
            .records
            .remove(&counter)
            .ok_or_else(|| lost("record"))?;
        self.images.remove(&counter);
        self.unsaved.left(counter);
        let mut landing = Landed::default();
        for insert in record.inserts() {
            let end = insert.handle + insert.len;
            let mut handle = insert.handle;
            while handle < end {
                let run = self.run(handle, end)?;
                if !self.headed(handle, run, State::Own, State::Head)? {
                    return Err(lost("key of a folded char"));
                }
                handle += run;
            }
            landing.inserted.push((insert.handle, insert.len));
        }
        for delete in record.deletes() {
            let end = delete.handle + delete.len;
            let mut handle = delete.handle;
            while handle < end {
                let run = self.run(handle, end)?;
                if self.headed(handle, run, State::Head, State::Gap)? {
                    for each in handle..handle + run {
                        self.dead.insert(each, vec![(record.sequence, None)]);
                    }
                } else {
                    self.view.change(handle, cells(run)?, &mut |piece| {
                        piece.hidden = piece.hidden.saturating_sub(1);
                    })?;
                }
                handle += run;
            }
        }
        self.retained.insert(record.sequence, landing);
        self.collect()
    }

    /// The cells from `handle` before `end` that stand in its piece.
    fn run(&self, handle: Handle, end: Handle) -> Result<u32, StorageError> {
        let (piece, item) = self.view.piece(handle)?;
        Ok((piece.len - item).min(end - handle))
    }

    /// Moves the `len` cells from `handle`, all of one piece, from `from` to `to` when they are
    /// keyed and stand in `from`, their chunk written again: whether they moved.
    fn headed(
        &mut self,
        handle: Handle,
        len: u32,
        from: State,
        to: State,
    ) -> Result<bool, StorageError> {
        let (piece, _) = self.view.piece(handle)?;
        let Some((run, _)) = self.view.key(piece) else {
            return Ok(false);
        };
        if piece.state() != from {
            return Ok(false);
        }
        self.unsaved.changed(inc_of(run)?);
        self.view
            .change(handle, cells(len)?, &mut |piece| piece.set_state(to))?;
        Ok(true)
    }

    /// C5: a folded record's ghosts are forgotten. Its targets lose its hide, and a gap's key
    /// no local follows any more goes.
    pub fn forget(&mut self, counter: i64) -> Result<(), StorageError> {
        let Some(record) = self.records.remove(&counter) else {
            return Ok(());
        };
        self.images.remove(&counter);
        self.unsaved.left(counter);
        for delete in record.deletes() {
            for handle in delete.handle..delete.handle + delete.len {
                if let Some(removals) = self.dead.get_mut(&handle) {
                    removals.push((record.sequence, Some(record.client)));
                }
            }
        }
        self.unhide(&record)
    }

    fn unhide(&mut self, record: &Record) -> Result<(), StorageError> {
        for delete in record.deletes() {
            let end = delete.handle + delete.len;
            let mut handle = delete.handle;
            while handle < end {
                let Ok((piece, item)) = self.view.piece(handle) else {
                    handle += 1;
                    continue;
                };
                let (state, hidden) = (piece.state(), piece.hidden);
                let run = (piece.len - item).min(end - handle);
                if state == State::Gap {
                    self.ungap(handle, run, hidden)?;
                } else {
                    self.view.change(handle, cells(run)?, &mut |piece| {
                        piece.hidden = piece.hidden.saturating_sub(1);
                    })?;
                }
                handle += run;
            }
        }
        Ok(())
    }

    /// The `len` gap keys from `handle`, of one piece hidden `hidden` times, one delete no longer
    /// hides: each gone when nothing else keeps it, else shown one hide less. Only the last can
    /// have a local after it; the others are followed by the next key of the piece.
    fn ungap(&mut self, handle: Handle, len: u32, hidden: u32) -> Result<(), StorageError> {
        let last = handle + len - 1;
        let follows = self.view.local_follows(last)?;
        let gone = |each: Handle| {
            hidden <= 2 && !self.dead.contains_key(&each) && !(each == last && follows)
        };
        let mut stretches: Vec<(Handle, u32, bool)> = Vec::new();
        for each in handle..=last {
            let goes = gone(each);
            match stretches.last_mut() {
                Some((_, n, went)) if *went == goes => *n += 1,
                _ => stretches.push((each, 1, goes)),
            }
        }
        for (first, n, goes) in stretches {
            if goes {
                self.view.remove(first, cells(n)?)?;
                self.work.removed += u64::from(n);
            } else {
                self.view.change(first, cells(n)?, &mut |piece| {
                    piece.hidden = piece.hidden.saturating_sub(1);
                })?;
            }
        }
        Ok(())
    }

    /// The records `counters` the deployment refused (after the wire, never logged) leave the
    /// view: their deletes show their targets again, and their chars go, each key kept as a gap's
    /// while a local follows it. A local char goes whole, for no local cell outlives its record:
    /// an unsent insert that followed one follows the nearest cell before it that is no later
    /// record's. Their revisions are the caller's to keep (docs/spec/mutations/revisions.yaml).
    pub fn refuse(&mut self, counters: &[i64]) -> Result<(), StorageError> {
        self.refuse_where(counters, &|_, _| true)
    }

    /// Each of the records `counters` that `leaves` leaves as [`Chars::refuse`] has it, in counter
    /// order, at the cost of one refusal plus what each takes out: the images of the records
    /// after the first frozen once, and the unsent inserts that followed their chars found in one
    /// walk of the records after it.
    fn refuse_where(
        &mut self,
        counters: &[i64],
        leaves: &dyn Fn(&Self, &Record) -> bool,
    ) -> Result<(), StorageError> {
        let mut leaving = counters.to_vec();
        leaving.sort_unstable();
        leaving.dedup();
        let mut first = None;
        let mut gone = FxHashSet::default();
        for counter in leaving {
            let Some(record) = self.records.get(&counter) else {
                continue;
            };
            if !leaves(self, record) {
                continue;
            }
            if first.is_none() {
                self.freeze(counter);
                first = Some(counter);
            }
            self.vacate(counter, &mut gone)?;
        }
        match first {
            Some(first) => self.follow(&gone, first),
            None => Ok(()),
        }
    }

    /// The record `counter` leaves the view as [`Chars::refuse`] has it, each local cell it takes
    /// into `gone`, which the caller hands [`Chars::follow`] once a batch of refusals is done: the
    /// caller froze the images of the records after the batch's first.
    fn vacate(&mut self, counter: i64, gone: &mut FxHashSet<Handle>) -> Result<(), StorageError> {
        self.images.remove(&counter);
        let Some(record) = self.records.remove(&counter) else {
            return Ok(());
        };
        self.unarrive();
        self.unsaved.left(counter);
        self.unhide(&record)?;
        for insert in record.inserts() {
            let end = insert.handle + insert.len;
            let mut handle = insert.handle;
            while handle < end {
                let Ok((piece, item)) = self.view.piece(handle) else {
                    handle += 1;
                    continue;
                };
                let run = (piece.len - item).min(end - handle);
                if !piece.keyed() {
                    self.view.remove(handle, cells(run)?)?;
                    self.work.removed += u64::from(run);
                    gone.extend(handle..handle + run);
                    handle += run;
                    continue;
                }
                let last = handle + run - 1;
                if last > handle {
                    self.view.remove(handle, cells(last - handle)?)?;
                    self.work.removed += u64::from(last - handle);
                }
                if self.view.local_follows(last)? {
                    self.view.change(last, 1, &mut |piece| {
                        piece.set_state(State::Gap);
                        piece.hidden += 1;
                    })?;
                } else {
                    self.view.remove(last, 1)?;
                    self.work.removed += 1;
                }
                handle = last + 1;
            }
        }
        Ok(())
    }

    /// Each unsent insert whose first char followed one of the cells `gone`, which left the view,
    /// follows the nearest cell before it that is no record's from its own on, as its record saw
    /// it. Every cell `gone` is a seed's or a record's from `from` on, and an unsent insert
    /// follows a key or a char of a record before its own ([`Chars::lead`]), so only the
    /// records after `from` are walked.
    fn follow(&mut self, gone: &FxHashSet<Handle>, from: i64) -> Result<(), StorageError> {
        if gone.is_empty() {
            return Ok(());
        }
        let mut anchored: Vec<(i64, usize, Handle)> = Vec::new();
        for (counter, record) in self.records.range(from.saturating_add(1)..) {
            self.work.walked += 1;
            if record.stage.phase() != Phase::Local {
                continue;
            }
            for (at, insert) in record.inserts().iter().enumerate() {
                if insert.after().is_some_and(|after| gone.contains(&after)) {
                    anchored.push((counter, at, insert.handle));
                }
            }
        }
        for (counter, at, handle) in anchored {
            let after = self.lead(handle, counter, &[])?;
            if let Some(insert) = self
                .records
                .get_mut(&counter)
                .and_then(|record| record.inserts_mut().get_mut(at))
            {
                insert.follow(after);
            }
        }
        Ok(())
    }

    /// The nearest cell before `handle` an unsent insert of the record `counter` follows: none
    /// of the record's own cells `own`, nor a local char of it or of a record after it, so that
    /// the unsent records, placed again in counter order each right after its anchor, show as
    /// they stand (a reopen places a record only after every one its anchor names).
    pub(super) fn lead(
        &self,
        handle: Handle,
        counter: i64,
        own: &[(Handle, Handle)],
    ) -> Result<Option<Handle>, StorageError> {
        let mut items = self.view.locate(handle)?;
        while let Some(before) = items.checked_sub(1) {
            let cell = self.view.at(before).ok_or_else(|| lost("cell"))?;
            let mine = own
                .iter()
                .any(|(first, end)| (*first..*end).contains(&cell));
            if !mine
                && !matches!(self.cell(cell)?.0, Cell::Local { record, .. } if record >= counter)
            {
                return Ok(Some(cell));
            }
            items = before;
        }
        Ok(None)
    }

    /// Re-keys every keyed cell of an incarnation a map retired into the incarnations that stand
    /// after every map of `made` (a catch-up's maps chain across its folds), and takes the router
    /// the last fold wrote.
    fn adopt(&mut self, made: Vec<Map>, router: Router) -> Result<(), StorageError> {
        #[cfg(feature = "counters")]
        if self.controls.unadopted {
            self.view.router = router;
            self.unsaved.routed();
            for map in made {
                self.unsaved.mapped(&map);
                self.maps.insert(map);
            }
            return Ok(());
        }
        let incs: Vec<u32> = made
            .iter()
            .map(|map| map.inc)
            .filter(|inc| self.view.router.holds(*inc))
            .collect();
        for map in made {
            self.unsaved.mapped(&map);
            self.unsaved.changed(map.inc);
            self.maps.insert(map);
        }
        let mut moved = Vec::new();
        let mut read = ChosenSet::default();
        for inc in incs {
            for (handle, run, off, len) in self.view.of(inc)? {
                let span = Span {
                    run,
                    off,
                    len: len as usize,
                };
                moved.push((
                    handle,
                    self.maps
                        .current(&span, u32::MAX, &mut read)
                        .map_err(crate::fields::engine)?,
                ));
            }
        }
        self.view.router = router;
        self.unsaved.routed();
        for (handle, spans) in moved {
            let mut at = handle;
            for span in spans {
                self.unsaved.changed(inc_of(&span.run)?);
                self.view.rekey(at, span.len, &span.run, span.off)?;
                self.work.rekeyed += span.len as u64;
                at += u32::try_from(span.len).map_err(|_| lost("length"))?;
            }
        }
        Ok(())
    }

    /// The incarnation a cell's key names, for a report.
    pub fn inc(run: &[El]) -> Result<u32, StorageError> {
        inc_of(run)
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unmarked() -> StorageError {
    StorageError::Invariant("marks reach the held field with lane 2".to_owned())
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn itemized() -> StorageError {
    StorageError::Invariant("a held text field takes no item ops".to_owned())
}

fn cells(len: u32) -> Result<usize, StorageError> {
    usize::try_from(len).map_err(|_| lost("length"))
}
