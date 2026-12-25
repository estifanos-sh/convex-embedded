//! docs/spec/fields/held.yaml, Cells

mod align;
mod base;
mod call;
mod containers;
mod dead;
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

/// docs/spec/sync/peers.yaml, Bounded
pub(crate) fn framed(rows: &[u8], own: Tie) -> Result<(), value::Refusal> {
    session::Rows::default().framed(rows, own).map(drop)
}

#[cfg(feature = "counters")]
pub use call::Controls;
pub use call::{Sweep, sized};
pub use containers::{
    Container, Containers, Docs, Draft, Folds, Head, Roomed, Seat, Unkeyed, Written,
};
#[cfg(feature = "counters")]
pub use containers::{Room, Tables};
pub use field::{Basis, Field, Local, Recorded, Rendition, Texts, digest};
pub use flush::{
    Doc, Flush, Stored, Tip, Unsaved, laid, mapped, relaid, shape, unlaid, unmapped, unshape,
};
pub use follow::Answered;
#[cfg(feature = "counters")]
pub use owners::OWNED;
pub use owners::{Owners, Retired};
pub use record::{
    Anchor, Answer, Delete, Dot, Emptied, Insert, Mutation, Pair, Phase, Place, Pushed, Record,
    Stage, Target, Version,
};
pub use records::Records;
pub use runs::Runs;
pub use saved::{Kept, Minted, Remnant, Saved};
pub use session::{Member, Members, ROOMED, reindexed};
pub use view::{Cell, Count, Handle, Keyed, Piece, State, View};
#[cfg(feature = "counters")]
pub use view::{LOOKED, WALKED};

/// docs/spec/fields/log.yaml, Unrendered
pub const SHOWN: u32 = u32::MAX;

/// docs/spec/fields/base.yaml, Restart, Trailed
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shows {
    #[default]
    Head,
    /// docs/spec/fields/log.yaml, Unrendered
    Behind(u64),
    /// docs/spec/fields/base.yaml, Trailed
    Ahead {
        since: u64,
        /// docs/spec/fields/log.yaml, Unrendered
        fold: Option<u64>,
    },
}

impl Shows {
    /// docs/spec/fields/log.yaml, Unrendered
    #[must_use]
    pub const fn at(self) -> Option<u64> {
        match self {
            Self::Head => None,
            Self::Behind(at) => Some(at),
            Self::Ahead { fold, .. } => fold,
        }
    }

    /// docs/spec/fields/base.yaml, Trailed
    #[must_use]
    pub const fn since(self) -> Option<u64> {
        match self {
            Self::Head | Self::Behind(_) => None,
            Self::Ahead { since, .. } => Some(since),
        }
    }

    /// docs/spec/fields/base.yaml, Trailed
    #[must_use]
    pub const fn folded(self) -> Self {
        match self.at() {
            Some(at) => Self::Behind(at),
            None => Self::Head,
        }
    }

    /// docs/spec/fields/log.yaml, Unrendered
    #[must_use]
    pub const fn behind(self, at: u64) -> Self {
        match self {
            Self::Head | Self::Behind(_) => Self::Behind(at),
            Self::Ahead { since, .. } => Self::Ahead {
                since,
                fold: Some(at),
            },
        }
    }
}

use crate::error::StorageError;
use view::{fits, inc_of, lost};

/// docs/spec/fields/merge.yaml, Born
// docs/spec/fields/log.yaml, Paged
pub const BOUND: Bound = Bound {
    bytes: 4096,
    chars: 4096,
    runs: Bound::RUNS,
};

struct Seed(Option<Chunk>);

impl Chunks for Seed {
    fn read(&mut self, inc: Inc) -> Result<Chunk, sequence::Error> {
        Ok(self
            .0
            .take()
            .unwrap_or_else(|| Chunk::new(inc, Text::default())))
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Work {
    pub placed: u64,
    pub removed: u64,
    pub hidden: u64,
    pub translated: u64,
    pub rekeyed: u64,
    pub stepped: u64,
    pub walked: u64,
}

/// docs/spec/fields/held.yaml, Floored
#[derive(Clone, Debug, Default)]
pub struct Landed {
    pub client: Option<u32>,
    pub inserted: Vec<(Handle, u32)>,
}

/// docs/spec/fields/held.yaml, Floored
#[derive(Clone, Debug, Default)]
pub struct Arrived {
    pub placed: Vec<(Handle, u32)>,
    pub hid: Vec<(Handle, u32)>,
}

pub struct Chars {
    pub view: View,
    pub maps: Maps,
    /// docs/spec/sync/peers.yaml, Indexed
    pub own: Option<u32>,
    pub tie: Tie,
    /// docs/spec/sync/reclaim.yaml, Owners
    pub owners: Owners,
    pub counter: i64,
    pub offs: i64,
    pub records: Records,
    pub windowed: std::cell::Cell<u64>,
    /// docs/spec/fields/held.yaml, Stepped
    unsent: i64,
    pub work: Work,
    /// docs/spec/fields/base.yaml, Restart
    pub sequence: u64,
    /// docs/spec/fields/held.yaml, Floored
    pub retained: BTreeMap<u64, Landed>,
    /// docs/spec/fields/held.yaml, Gap
    pub dead: dead::Dead,
    /// docs/spec/fields/held.yaml, Floored
    pub acks: BTreeMap<u32, u64>,
    /// docs/spec/mutations/revisions.yaml, Shown
    pub arrived: dead::Arrivals,
    /// docs/spec/fields/log.yaml, Unrendered; docs/spec/fields/base.yaml, Restart
    pub stands: Shows,
    /// docs/spec/fields/base.yaml, Restart
    pub token: u64,
    pub opened: u64,
    /// docs/spec/fields/base.yaml, Restart
    pub carried: u64,
    /// docs/spec/mutations/revisions.yaml, Shown
    pub images: BTreeMap<i64, String>,
    pub unsaved: Unsaved,
    /// docs/spec/fields/log.yaml, Raw
    pub raw: Option<Box<value::Value>>,
    /// docs/spec/fields/log.yaml, Digested
    pub origin: Option<u128>,
    /// docs/spec/fields/log.yaml, Reseeded
    pub control: Option<Version>,
    #[cfg(feature = "counters")]
    pub(crate) controls: Controls,
}

impl Chars {
    /// docs/spec/fields/merge.yaml, Born
    pub fn seed(value: &str) -> Result<Self, StorageError> {
        Self::born(value, &BOUND)
    }

    /// docs/spec/fields/merge.yaml, Born
    pub fn born(value: &str, bound: &Bound) -> Result<Self, StorageError> {
        let (router, chunks, _) = Self::first(value, bound)?;
        Self::install(router, &chunks, Maps::default())
    }

    /// docs/spec/fields/merge.yaml, Born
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
            dead: dead::Dead::default(),
            acks: BTreeMap::new(),
            arrived: dead::Arrivals::default(),
            stands: Shows::Head,
            token: 0,
            opened: 0,
            carried: 0,
            images: BTreeMap::new(),
            unsaved: Unsaved::default(),
            raw: None,
            origin: None,
            control: None,
            #[cfg(feature = "counters")]
            controls: Controls::default(),
        };
        field.unsaved.routed();
        for chunk in chunks {
            field.unsaved.received(chunk);
            for seg in &chunk.text.segs {
                // docs/spec/storage/end.md, Corrupt
                if !field.view.router.holds(inc_of(&seg.run)?) {
                    return Err(StorageError::corrupt(
                        "a held chunk's segment",
                        "names an incarnation its router does not rank".to_owned(),
                    ));
                }
                field.work.placed += field.view.place(seg, State::Head)? as u64;
            }
        }
        Ok(field)
    }

    #[must_use]
    pub fn render(&self) -> String {
        self.view.render()
    }

    fn commit(&mut self, client: u32, mutation: Mutation) -> (i64, Record) {
        self.counter += 1;
        self.sequence += 1;
        let mut record = Record::new(mutation);
        record.client = client;
        record.sequence = self.sequence;
        (self.counter, record)
    }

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

    #[must_use]
    pub fn local(&self, record: i64, index: u32) -> Option<Handle> {
        self.records.get(&record)?.handle(index)
    }

    /// docs/spec/fields/log.yaml, Viewed
    pub fn apply(
        &mut self,
        records: &[(u32, Option<i64>, &[Op])],
        made: Vec<Map>,
        router: Router,
        own: Option<u32>,
    ) -> Result<(), StorageError> {
        if let (None, Some(index)) = (self.own, own) {
            self.resolve(&FxHashMap::from_iter([(self.tie, index)]))?;
        }
        self.landed(records, made, router)
    }

    /// docs/spec/sync/peers.yaml, Indexed
    fn landed(
        &mut self,
        records: &[(u32, Option<i64>, &[Op])],
        made: Vec<Map>,
        router: Router,
    ) -> Result<(), StorageError> {
        let writer = self.own;
        let mine: FxHashSet<u32> = records
            .iter()
            .map(|(index, ..)| *index)
            .filter(|index| writer == Some(*index) || self.owners.holds(*index))
            .collect();
        self.land(records, made, router, &|index| mine.contains(&index))
    }

    /// docs/spec/sync/peers.yaml, Indexed
    pub fn named_as(&mut self, writer: Writer, index: u32) -> Result<(), StorageError> {
        if self.owners.writer == Some(writer) {
            if self.own.is_none() {
                self.resolve(&FxHashMap::from_iter([(self.tie, index)]))?;
            }
            return Ok(());
        }
        match self.named_by(writer, index) {
            Some(tie) => self.resolve(&FxHashMap::from_iter([(tie, index)])),
            None => Ok(()),
        }
    }

    /// docs/spec/sync/peers.yaml, Indexed
    fn named_by(&mut self, writer: Writer, index: u32) -> Option<Tie> {
        let retired = self.owners.name(writer, index)?;
        self.unsaved.owned();
        Some(retired.writer.tie())
    }

    /// docs/spec/sync/reclaim.yaml, Owners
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

    /// docs/spec/sync/peers.yaml, Indexed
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

    /// docs/spec/sync/reclaim.yaml, Rotate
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

    /// docs/spec/sync/reclaim.yaml, Rotate
    pub fn retake(&mut self, through: i64) {
        if self.owners.retake(through).is_some() {
            self.unsaved.owned();
        }
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    pub(super) fn retire_spent(&mut self) {
        let records = &self.records;
        let left = self
            .owners
            .retire_unheld(self.unsaved.records(), &|from, through| {
                records
                    .range(from..)
                    .next()
                    .is_some_and(|(counter, _)| counter <= through)
            });
        if left {
            self.unsaved.owned();
        }
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    pub(super) fn unlist(&mut self, writer: Writer) {
        if self.owners.spend(writer) {
            self.unsaved.owned();
        }
    }

    /// docs/spec/sync/peers.yaml, Indexed
    pub(super) fn named(&self, run: &Run) -> Run {
        let index = |tie: Tie| {
            if tie == self.tie {
                return self.own;
            }
            self.owners
                .retired()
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

    /// docs/spec/sync/reclaim.yaml, Owners
    pub(super) fn author_as(&self, writer: Option<Writer>) -> (Author, Tie) {
        match writer.and_then(|writer| {
            self.owners
                .retired()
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

    /// docs/spec/fields/base.yaml, Device
    fn land(
        &mut self,
        records: &[(u32, Option<i64>, &[Op])],
        made: Vec<Map>,
        router: Router,
        mine: &dyn Fn(u32) -> bool,
    ) -> Result<(), StorageError> {
        self.sequence += 1;
        if records.iter().any(|(own, ..)| !mine(*own)) {
            self.carried = self.sequence;
        }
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
                                let inc = inc_of(&piece.run)?;
                                // docs/spec/sync/link.yaml, Failed
                                if !router.holds(inc) {
                                    return Err(StorageError::undecoded(
                                        "a landed segment",
                                        format!("incarnation {inc} its router does not rank"),
                                    ));
                                }
                                self.unsaved.changed(inc);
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

    /// docs/spec/fields/base.yaml, Device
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
        self.lay(&ops, &own, router)?;
        for chunk in chunks {
            self.unsaved.received(chunk);
        }
        Ok(())
    }

    /// docs/spec/fields/base.yaml, Restart
    pub fn relayed(&mut self, ops: Vec<Op>, router: Router) -> Result<(), StorageError> {
        let (own, others): (Vec<Op>, Vec<Op>) = ops.into_iter().partition(|op| match op {
            Op::Insert { spans, .. } => spans.iter().all(|span| self.authored(&span.run)),
            _ => false,
        });
        self.lay(&others, &own, router)
    }

    /// docs/spec/fields/base.yaml, Device
    fn lay(&mut self, others: &[Op], own: &[Op], router: Router) -> Result<(), StorageError> {
        let index = self.own.unwrap_or(0);
        if !others.is_empty() {
            let router = router.clone();
            self.land(&[(index, None, others)], Vec::new(), router, &|_| false)?;
        }
        if !own.is_empty() {
            self.land(&[(index, None, own)], Vec::new(), router, &|_| true)?;
        }
        Ok(())
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    pub fn name_ties(&mut self, chunks: &[Chunk]) -> Result<(), StorageError> {
        if self.owners.unnamed_writers().next().is_none() {
            return Ok(());
        }
        let mut named: Vec<(Writer, u32)> = Vec::new();
        let mut seen: FxHashSet<Writer> = FxHashSet::default();
        for element in chunks
            .iter()
            .flat_map(|chunk| &chunk.text.segs)
            .flat_map(|seg| seg.run.iter())
        {
            owners::owned(1);
            let (Some(Who::Index(index)), Some(tie)) =
                (element.author().map(|author| author.who()), element.tie())
            else {
                continue;
            };
            if let Some(writer) = self.owners.unnamed_tie(tie)
                && seen.insert(writer)
            {
                named.push((writer, index));
            }
        }
        for (writer, index) in named {
            self.named_as(writer, index)?;
        }
        Ok(())
    }

    fn authored(&self, run: &[El]) -> bool {
        author(run).is_some_and(|author| {
            author.who() == Who::OWN
                || self.own.is_some_and(|own| author.who() == Who::Index(own))
                || matches!(author.who(), Who::Index(index) if self.owners.holds(index))
        })
    }

    /// docs/spec/fields/held.yaml, Floored
    #[must_use]
    pub fn floor(&self) -> u64 {
        self.acks
            .values()
            .copied()
            .chain(self.stands.at())
            .min()
            .unwrap_or(self.sequence)
    }

    /// docs/spec/mutations/revisions.yaml, Shown; docs/spec/fields/base.yaml, Restart
    fn keeps(&self) -> Option<u64> {
        self.records
            .values()
            .next()
            .map(|record| record.sequence)
            .into_iter()
            .chain(self.stands.at())
            .chain(self.acks.get(&SHOWN).copied())
            .min()
    }

    /// docs/spec/fields/log.yaml, Unrendered
    pub fn show(&mut self, stands: Shows) -> Result<(), StorageError> {
        if self.stands == stands {
            return Ok(());
        }
        self.stands = stands;
        self.collect()
    }

    /// docs/spec/fields/held.yaml, Floored
    #[must_use]
    pub fn trailing(&self) -> usize {
        self.retained.len() + self.dead.len()
    }

    /// docs/spec/fields/held.yaml, Floored
    pub fn ack(&mut self, client: u32, sequence: u64) -> Result<(), StorageError> {
        let held = self.acks.entry(client).or_insert(sequence);
        *held = (*held).max(sequence);
        self.collect()
    }

    /// docs/spec/fields/held.yaml, Floored
    pub fn leave(&mut self, client: u32) -> Result<(), StorageError> {
        self.acks.remove(&client);
        self.collect()
    }

    /// docs/spec/fields/held.yaml, Gap
    fn collect(&mut self) -> Result<(), StorageError> {
        #[cfg(feature = "counters")]
        let _phase = crate::Phase::enter("held collect");
        let floor = self.floor();
        self.retained = self.retained.split_off(&(floor + 1));
        self.unarrive();
        let mut passed: Vec<(Handle, u32)> = (self.dead.through(floor))
            .flat_map(|(first, len)| self.arrived.unpinned(first, len))
            .collect();
        // docs/spec/principles.yaml, Cost
        passed.sort_unstable();
        passed.dedup_by(|next, held| {
            let joins = held.0 + held.1 == next.0;
            if joins {
                held.1 += next.1;
            }
            joins
        });
        for (first, len) in passed {
            self.dead.remove(first, len);
            self.drop_gaps(first, len)?;
        }
        // docs/spec/fields/held.yaml, Joined
        if self.records.values().next().is_none()
            && self.retained.is_empty()
            && self.arrived.is_empty()
        {
            self.view.mend()?;
        }
        Ok(())
    }

    /// docs/spec/principles.yaml, Cost
    fn drop_gaps(&mut self, mut handle: Handle, len: u32) -> Result<(), StorageError> {
        let end = handle + len;
        while handle < end {
            let Ok((piece, item)) = self.view.piece(handle) else {
                handle += 1;
                continue;
            };
            let run = (piece.len - item).min(end - handle);
            let ends = item + run == piece.len;
            if piece.state() == State::Gap && piece.hidden == 1 {
                let kept = ends && self.view.local_follows(handle + run - 1)?;
                let n = run - u32::from(kept);
                if n > 0 {
                    self.view.remove(handle, cells(n)?)?;
                    self.work.removed += u64::from(n);
                }
            }
            handle += run;
        }
        Ok(())
    }

    fn unarrive(&mut self) {
        for sequence in self.arrived.leave(self.keeps()) {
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

    /// docs/spec/fields/held.yaml, Gap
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
                self.dead.push(keyed.handle, n32, (sequence, client));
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
                self.dead.insert(keyed.handle, n32, (sequence, client));
            }
            off += n;
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Indexed
    fn resolve(&mut self, ties: &FxHashMap<Tie, u32>) -> Result<(), StorageError> {
        if ties.is_empty() {
            return Ok(());
        }
        let index = |element: &El| {
            element
                .author()
                .filter(|author| author.who() == Who::OWN)
                .and_then(|_| element.tie())
                .and_then(|tie| ties.get(&tie).copied())
        };
        let named = |element: &El| index(element).is_some();
        let rename = |run: &Run| -> Run {
            run.iter()
                .map(|element| match (element.part(), index(element)) {
                    (Part::At(position, author, at), Some(own)) => {
                        El::at(position, Author::new(Who::Index(own), author.minter()), at)
                    }
                    _ => element.clone(),
                })
                .collect()
        };
        let pieces: Vec<(Handle, u32, Run, i64)> = self
            .view
            .owned()
            .inspect(|_| owners::owned(1))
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
        let unsaved = &mut self.unsaved;
        let mut each = |counter: i64, record: &mut Record| {
            if record.stage.phase() == Phase::Local
                && record
                    .inserts()
                    .iter()
                    .filter_map(Insert::after)
                    .any(anchored)
            {
                unsaved.record(counter);
            }
            for delete in record.deletes_mut() {
                if let Target::Key(run, _, _) = &mut delete.target
                    && run.iter().any(named)
                {
                    *run = rename(run);
                    unsaved.record(counter);
                }
            }
            if record.stage.phase() != Phase::Minted {
                return;
            }
            unsaved.record(counter);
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
        };
        if ties.contains_key(&self.tie) {
            owners::owned(self.records.len());
            for (counter, record) in self.records.iter_mut() {
                each(counter, record);
            }
        } else {
            for counter in self.records.naming(ties, &renamed) {
                if let Some(record) = self.records.get_mut(&counter) {
                    each(counter, record);
                }
            }
        }
        if let Some(own) = ties.get(&self.tie) {
            self.own = Some(*own);
        }
        Ok(())
    }

    /// docs/spec/mutations/scheduler.yaml, Unreplicated; docs/spec/fields/base.yaml, Device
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
                    self.dead.insert(handle, run, (record.sequence, None));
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

    fn run(&self, handle: Handle, end: Handle) -> Result<u32, StorageError> {
        let (piece, item) = self.view.piece(handle)?;
        Ok((piece.len - item).min(end - handle))
    }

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

    /// docs/spec/fields/held.yaml, Gap
    pub fn forget(&mut self, counter: i64) -> Result<(), StorageError> {
        let before = self.presence();
        let Some(record) = self.records.remove(&counter) else {
            return Ok(());
        };
        self.emptied_left(&record, before);
        self.images.remove(&counter);
        self.unsaved.left(counter);
        for delete in record.deletes() {
            self.dead.push(
                delete.handle,
                delete.len,
                (record.sequence, Some(record.client)),
            );
        }
        self.unhide(&record)
    }

    /// docs/spec/fields/log.yaml, Removed; docs/spec/fields/held.yaml, Moved
    fn emptied_left(&self, record: &Record, before: Option<bool>) {
        if record.emptied != record::Emptied::No && self.presence() != before {
            self.view.stale();
        }
    }

    /// docs/spec/fields/log.yaml, Removed
    #[must_use]
    pub fn presence(&self) -> Option<bool> {
        self.records
            .values()
            .next_back()
            .filter(|record| !record.stage.answered())
            .map(|record| record.emptied != record::Emptied::Removed)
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

    /// docs/spec/fields/held.yaml, Gap
    fn ungap(&mut self, handle: Handle, len: u32, hidden: u32) -> Result<(), StorageError> {
        let last = handle + len - 1;
        let follows = self.view.local_follows(last)?;
        let gone = |each: Handle| {
            hidden <= 2 && !self.dead.contains_key(each) && !(each == last && follows)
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

    /// docs/spec/mutations/revisions.yaml, Archive
    pub fn refuse(&mut self, counters: &[i64]) -> Result<(), StorageError> {
        let gone = self.refuse_where(counters, &|_, _| true)?;
        self.vacated(&gone);
        Ok(())
    }

    /// docs/spec/fields/held.yaml, Anchored
    fn refuse_where(
        &mut self,
        counters: &[i64],
        leaves: &dyn Fn(&Self, &Record) -> bool,
    ) -> Result<FxHashSet<Handle>, StorageError> {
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
        if let Some(first) = first {
            self.follow(&gone, first)?;
        }
        Ok(gone)
    }

    /// docs/spec/fields/held.yaml, Anchored
    fn vacate(&mut self, counter: i64, gone: &mut FxHashSet<Handle>) -> Result<(), StorageError> {
        self.images.remove(&counter);
        let before = self.presence();
        let Some(record) = self.records.remove(&counter) else {
            return Ok(());
        };
        self.emptied_left(&record, before);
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
                    gone.extend(handle..last);
                }
                if self.view.local_follows(last)? {
                    self.view.change(last, 1, &mut |piece| {
                        piece.set_state(State::Gap);
                        piece.hidden += 1;
                    })?;
                } else {
                    self.view.remove(last, 1)?;
                    self.work.removed += 1;
                    gone.insert(last);
                }
                handle = last + 1;
            }
        }
        Ok(())
    }

    /// docs/spec/fields/held.yaml, Anchored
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

    /// docs/spec/fields/held.yaml, Anchored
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

    /// docs/spec/fields/merge.yaml, Floor
    #[must_use]
    pub fn unmapped(&self, router: &Router, maps: &[Map]) -> bool {
        self.view.router.entries().iter().any(|entry| {
            !router.holds(entry.inc)
                && !self.maps.holds(entry.inc)
                && maps.iter().all(|map| map.inc != entry.inc)
        })
    }

    /// docs/spec/fields/merge.yaml, Floor
    pub fn retire(&mut self, floor: Option<Inc>) -> Result<(), StorageError> {
        let Some(floor) = floor else {
            return Ok(());
        };
        if self.records.values().next().is_some() {
            return Ok(());
        }
        for inc in self.maps.below(floor) {
            // docs/spec/fields/log.yaml, Repointed
            if !self.view.router.holds(inc) || self.view.of(inc)?.is_empty() {
                self.maps.remove(inc);
                self.unsaved.unmapped(inc);
            }
        }
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Repointed
    fn adopt(&mut self, mut made: Vec<Map>, router: Router) -> Result<(), StorageError> {
        // docs/spec/fields/log.yaml, Carried
        made.retain(|map| !self.maps.holds(map.inc));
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
