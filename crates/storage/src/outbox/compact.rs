//! docs/spec/storage/outbox.md, Compact

use super::Behind;
use super::Count;
use super::Durability;
use super::FRAMES;
use super::Looked;
use super::Other;
use super::Outbox;
use super::Shelf;
use super::base::Based;
use super::base::unbased;
use super::file::HEAD;
use super::file::Header;
use super::file::MARK;
use super::file::Place;
use super::file::RESERVE;
use super::file::Reader;
use super::file::Seal;
use super::file::Writer;
use super::file::zero;
use super::frame::Called;
use super::indeterminate;
use super::index::Call;
use super::index::Index;
use super::index::Rows;
use super::index::Saved;
use super::io;
use super::item::Item;
use super::item::ItemRecord;
use super::items::Items;
use super::record::BASED;
use super::record::BATCH;
use super::record::CODED;
use super::record::Kept;
use super::record::Plain;
use super::record::RECORD;
use super::record::Row;
use super::record::Run;
use super::record::STORE;
use super::record::Spot;
use super::record::extend;
use super::record::sorted;
use super::record::unpacked;
use super::rename::renamed;
use super::unreadable;
use crate::error::StorageError;
use lsm::TAG;
use rustc_hash::FxHashMap;
use std::borrow::Cow;
use std::ops::ControlFlow;
use std::sync::Arc;
use value::Object;
use value::Value;

/// docs/spec/storage/outbox.md, Compact
#[derive(Default)]
pub(crate) enum Compaction {
    #[default]
    Idle,
    Rows(Box<Reread>),
    Region(Box<Region>),
}

impl Compaction {
    /// docs/spec/storage/outbox.md, Compact
    pub(super) fn credit(&mut self, bytes: u64) {
        match self {
            Self::Idle => {}
            Self::Rows(reread) => reread.pace.credit += bytes,
            Self::Region(region) => region.pace.credit += bytes,
        }
    }
}

/// docs/spec/storage/outbox.md, Compact; docs/spec/storage/outbox.md, Index
pub(crate) struct Reread {
    pub(super) index: Index,
    pub(super) reader: Reader,
    pub(super) pace: Pace,
}

/// docs/spec/storage/outbox.md, Compact
#[derive(Clone, Copy)]
pub(super) struct Pace {
    work: u64,
    room: u64,
    credit: u64,
}

impl Pace {
    pub(super) fn new(work: u64, live: u64) -> Self {
        Self {
            work,
            room: live.max(RESERVE as u64),
            credit: 0,
        }
    }

    /// docs/spec/storage/outbox.md, Compact
    fn budget(&mut self) -> u64 {
        let credit = std::mem::take(&mut self.credit);
        let share = u128::from(credit) * u128::from(self.work) / u128::from(self.room);
        credit.saturating_add(u64::try_from(share).unwrap_or(u64::MAX))
    }
}

/// docs/spec/storage/outbox.md, Compact
pub(crate) struct Region {
    kept: Kept,
    /// docs/spec/storage/outbox.md, Kept
    items: Vec<(String, Spot)>,
    shelved: u64,
    unbound: Vec<String>,
    moved: Option<usize>,
    rekept: bool,
    pub(super) held: bool,
    store: Option<[u8; 16]>,
    index: Index,
    pub(super) at: u64,
    /// docs/spec/storage/maintenance.md, Ordered
    pub(super) ordered: u64,
    buffer: Vec<u8>,
    sum: Option<lsm::Accumulator>,
    laid: Vec<bool>,
    /// docs/spec/storage/outbox.md, Base
    newest: FxHashMap<Row, usize>,
    calls: usize,
    stood: usize,
    from: u64,
    zeroed: u64,
    next: Next,
    pace: Pace,
    /// docs/spec/storage/outbox.md, Compact
    late: Count,
}

/// docs/spec/storage/outbox.md, Compact
enum Next {
    Store,
    Batches(u64),
    Calls(usize),
    Bases(usize),
    Newest(usize),
    Renames(usize),
    Items(usize),
    Kept,
    Zeros,
    Tail(Box<Reader>),
}

impl Outbox {
    /// docs/spec/storage/outbox.md, Compact
    pub(crate) fn tidy(&mut self) -> Result<(), StorageError> {
        if self.end == 0 {
            return Ok(());
        }
        match std::mem::take(&mut self.compaction) {
            Compaction::Idle if self.naming.is_some() || !self.compacting() || self.unkept() => {
                Ok(())
            }
            Compaction::Idle => {
                let reread = self.again();
                self.reread_share(reread, 0)
            }
            Compaction::Rows(mut reread) => {
                let budget = reread.pace.budget();
                self.reread_share(reread, budget)
            }
            Compaction::Region(mut region) => {
                let budget = region.pace.budget();
                self.region_share(region, budget)
            }
        }
    }

    /// docs/spec/storage/outbox.md, Compact; docs/spec/storage/maintenance.md, Called
    pub(crate) fn compacts(&self) -> bool {
        if self.end == 0 || self.naming.is_some() || self.draining() {
            return false;
        }
        match &self.compaction {
            Compaction::Idle => self.compacting() && !self.unkept(),
            Compaction::Rows(_) | Compaction::Region(_) => true,
        }
    }

    /// docs/spec/storage/outbox.md, Compact; docs/spec/storage/maintenance.md, Called
    pub(crate) fn share(&mut self, bytes: u64) -> Result<bool, StorageError> {
        if !self.compacts() {
            return Ok(false);
        }
        self.compaction.credit(bytes);
        self.tidy()?;
        Ok(self.compacts())
    }

    /// docs/spec/storage/outbox.md, Compact
    pub(super) fn compacting(&self) -> bool {
        self.index.due(self.end)
            || self.durability.kept()
                && (0..self.retire.len()).any(|file| {
                    self.retire[file] == Shelf::Retired
                        && self.filled[file] > 0
                        && self.behind.names(file)
                })
    }

    /// docs/spec/storage/outbox.md, Compact
    /// docs/spec/storage/outbox.md, Restored
    pub fn compact_held(&mut self) -> Result<(), StorageError> {
        if self.index.live() == 0 {
            return Ok(());
        }
        self.compact()
    }

    pub fn compact(&mut self) -> Result<(), StorageError> {
        self.region_open()?;
        while let Compaction::Region(region) = std::mem::take(&mut self.compaction) {
            self.region_share(region, u64::MAX)?;
        }
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Compact
    fn region_open(&mut self) -> Result<(), StorageError> {
        if let Compaction::Region(region) = std::mem::take(&mut self.compaction) {
            self.forget(&region);
        }
        if self.index.rows.rows().is_none() {
            self.look()?;
        }
        self.region_begin()
    }

    /// docs/spec/storage/outbox.md, Compact
    pub(super) fn region_begin(&mut self) -> Result<(), StorageError> {
        let read = self
            .index
            .rows
            .rows()
            .map_or_default(|rows| rows.read.get());
        let kept = self
            .naming
            .clone()
            .unwrap_or_else(|| self.index.kept.clone());
        let rebound = self.rebind(&kept).map(|rebound| match rebound {
            Some((kept, unbound)) => (kept, unbound, true),
            None => (kept, Vec::new(), false),
        });
        let (kept, unbound, rekept) = match rebound {
            Ok(rebound) => rebound,
            Err(error) => {
                self.index.rows.shed();
                return Err(error);
            }
        };
        let (kept, moved) = self.reclaim(kept);
        self.retire[kept.file] = Shelf::Live;
        let mut items: Vec<(String, Spot)> = self.index.rows.rows().map_or_default(|rows| {
            let mut records = FxHashMap::default();
            for ((identity, _, _), spot) in &rows.items {
                if spot.at < self.end {
                    records
                        .entry((spot.at, spot.from))
                        .or_insert_with(|| (identity.clone(), *spot));
                }
            }
            records.into_values().collect()
        });
        items.sort_unstable_by(|one, two| {
            (&one.0, one.1.at, one.1.from).cmp(&(&two.0, two.1.at, two.1.from))
        });
        let shelved = self.filled[kept.file];
        let rekept = rekept || moved.is_some() || !items.is_empty();
        let held = matches!(self.index.rows, Looked::Held(_));
        let (calls, stood) = self.index.rows.rows_mut().map_or_default(|rows| {
            let saved = Saved {
                below: rows.calls.len(),
                calls: FxHashMap::default(),
                stood: rows.stood.len(),
                bases: FxHashMap::default(),
            };
            rows.saved = Some(saved);
            (rows.calls.len(), rows.stood.len())
        });
        let mut index = Index::sized(calls, stood);
        index.floor = self.index.floor;
        let slots = (calls + 2 * stood + unbound.len()) as u64 * RECORD as u64;
        let pace = Pace::new(slots + self.index.live(), self.index.live());
        let region = Box::new(Region {
            kept,
            items,
            shelved,
            unbound,
            moved,
            rekept,
            held,
            store: self.index.store,
            index,
            at: FRAMES as u64,
            ordered: FRAMES as u64,
            buffer: Vec::new(),
            sum: Some(lsm::Accumulator::new()),
            laid: vec![false; stood],
            newest: FxHashMap::default(),
            calls,
            stood,
            from: self.end,
            zeroed: 0,
            next: Next::Store,
            pace,
            late: Count::default(),
        });
        self.index.rows.hold();
        self.probe.begun(
            self.index
                .rows
                .rows()
                .map_or_default(|rows| rows.read.get())
                - read,
        );
        let file = Arc::clone(&self.files[1 - self.current]);
        if let Err(error) = file.truncate(0) {
            return Err(self.unlaid(&region, io(error)));
        }
        self.region_share(region, 0)
    }

    /// docs/spec/storage/outbox.md, Compact
    fn region_share(&mut self, mut region: Box<Region>, budget: u64) -> Result<(), StorageError> {
        match self.region_step(&mut region, budget) {
            Ok(None) => {
                self.compaction = Compaction::Region(region);
                Ok(())
            }
            Ok(Some(laid)) => {
                self.switch(*region, laid);
                Ok(())
            }
            Err(error) => Err(self.unlaid(&region, error)),
        }
    }

    /// docs/spec/storage/outbox.md, Compact; docs/spec/storage/outbox.md, Base
    fn region_step(
        &self,
        region: &mut Region,
        budget: u64,
    ) -> Result<Option<(u64, u32)>, StorageError> {
        let file = Arc::clone(&self.files[1 - self.current]);
        let epoch = self.next();
        let sealing = self.sealing(Place::Calls(epoch));
        let mut writer = Writer::new(file.as_ref(), region.at, sealing).marked(FRAMES as u64);
        writer.pieces.buffer = std::mem::take(&mut region.buffer);
        writer.sum = region.sum.take();
        let mut spent = 0;
        let ended = loop {
            if spent > 0 && (spent >= budget || matches!(region.next, Next::Zeros)) {
                break false;
            }
            match self.region_piece(region, &mut writer)? {
                ControlFlow::Continue(bytes) => spent += bytes,
                ControlFlow::Break(ended) => break ended,
            }
        };
        if !ended {
            region.at = writer.pieces.at;
            region.buffer = std::mem::take(&mut writer.pieces.buffer);
            region.sum = writer.sum.take();
            return Ok(None);
        }
        writer.flush()?;
        if !region.items.is_empty() {
            self.shelves[region.kept.file].order().map_err(io)?;
        }
        let length = writer.end() - FRAMES as u64;
        let sum = writer.sum.as_ref().map_or_default(lsm::Accumulator::finish);
        let header = Header::new(&self.cipher, self.id, epoch, (length, sum));
        header.whole(file.as_ref()).map_err(io)?;
        Ok(Some((length, sum)))
    }

    /// docs/spec/storage/outbox.md, Compact
    #[expect(
        clippy::too_many_lines,
        reason = "one arm per stage of a compaction, in the order it lays them"
    )]
    fn region_piece(
        &self,
        region: &mut Region,
        writer: &mut Writer<'_>,
    ) -> Result<ControlFlow<bool, u64>, StorageError> {
        let held = self
            .index
            .rows
            .rows()
            .ok_or_else(|| unreadable("a compaction without its rows"))?;
        let here = self.here();
        let mut spent = 0;
        match std::mem::replace(&mut region.next, Next::Kept) {
            Next::Store => {
                if let (Some(store), false) = (region.store, self.index.batches.is_empty()) {
                    let spot = writer.record(STORE, &store)?;
                    region.index.store = Some(store);
                    region.index.dead += spot.weight;
                    spent += spot.weight;
                }
                region.next = Next::Batches(0);
            }
            Next::Batches(sequence) => {
                let at = self
                    .index
                    .batches
                    .partition_point(|batch| batch.sequence < sequence);
                region.next = match self
                    .index
                    .batches
                    .get(at)
                    .filter(|batch| batch.spot.at < region.from)
                {
                    Some(batch) => {
                        let body = Self::read_at(&here, batch.spot)?;
                        let spot = writer.record(BATCH, &body)?;
                        region.index.take_batch(batch.sequence, spot);
                        spent += spot.weight;
                        Next::Batches(batch.sequence + 1)
                    }
                    None => Next::Calls(0),
                };
            }
            Next::Calls(at) => {
                region.next = match held.calls.get(at).filter(|_| at < region.calls) {
                    Some(entry) => {
                        spent += RECORD as u64;
                        let saved = held.saved.as_ref().and_then(|saved| saved.calls.get(&at));
                        if let Some(call) = saved.or(entry.as_ref()) {
                            spent += self.region_call(region, writer, held, &here, call)?;
                        }
                        Next::Calls(at + 1)
                    }
                    None => Next::Bases(0),
                };
            }
            Next::Bases(base) => {
                region.next = match held.began(base) {
                    Some(began) => {
                        spent += RECORD as u64;
                        if began.counted && !region.laid[base] {
                            spent += self.region_base(region, writer, held, &here, base)?;
                        }
                        Next::Bases(base + 1)
                    }
                    None => Next::Newest(0),
                };
            }
            Next::Newest(base) => {
                region.next = match (held.began(base), held.stood.get(base)) {
                    (Some(began), Some(stood)) => {
                        spent += RECORD as u64;
                        if began.newest && region.newest.get(&stood.row) != Some(&base) {
                            spent += self.region_base(region, writer, held, &here, base)?;
                        }
                        Next::Newest(base + 1)
                    }
                    _ => Next::Renames(0),
                };
            }
            Next::Renames(at) => {
                region.next = if at < region.unbound.len() {
                    spent += RECORD as u64 + self.region_renames(region, writer, at)?;
                    Next::Renames(at + 1)
                } else {
                    Next::Items(0)
                };
            }
            Next::Items(at) => {
                region.next = if at < region.items.len() {
                    spent += self.region_item(region, &here, at)?;
                    Next::Items(at + 1)
                } else {
                    Next::Kept
                };
            }
            Next::Kept => {
                if region.kept.any() {
                    let frame = Plain::Kept(Cow::Borrowed(&region.kept));
                    let spot = writer.written(&frame)?;
                    region.index.take(frame, spot);
                    spent += spot.weight;
                } else {
                    region.index.kept.file = region.kept.file;
                }
                region.next = Next::Zeros;
            }
            Next::Zeros => {
                self.region_zeros(region, writer, &here)?;
                return Ok(ControlFlow::Break(false));
            }
            Next::Tail(mut reader) => {
                let copied = self.region_tail(&mut region.index, writer, &mut reader);
                region.next = Next::Tail(reader);
                return copied;
            }
        }
        Ok(ControlFlow::Continue(spent))
    }

    /// docs/spec/storage/outbox.md, Compact
    fn region_tail(
        &self,
        index: &mut Index,
        writer: &mut Writer<'_>,
        reader: &mut Reader,
    ) -> Result<ControlFlow<bool, u64>, StorageError> {
        if reader.at() >= self.end {
            return Ok(ControlFlow::Break(true));
        }
        reader.seek(reader.at(), self.end);
        let Some(frame) = reader.frame()? else {
            return Err(unreadable("a frame does not read back"));
        };
        let records = frame.payload().get(MARK..).unwrap_or_default();
        let laid = writer.laid(records, &[])?;
        index.frame(laid, frame.payload())?;
        Ok(ControlFlow::Continue(laid.1))
    }

    /// docs/spec/storage/outbox.md, Compact; docs/spec/storage/outbox.md, Base
    fn region_call(
        &self,
        region: &mut Region,
        writer: &mut Writer<'_>,
        held: &Rows,
        here: &(Arc<dyn lsm::File>, Seal),
        call: &Call,
    ) -> Result<u64, StorageError> {
        let mut spent = 0;
        for &base in call.stands.iter().flatten() {
            if let Some(stood) = held.stood.get(base).filter(|_| base < region.stood)
                && region.newest.get(&stood.row) != Some(&base)
            {
                spent += self.region_base(region, writer, held, here, base)?;
            }
        }
        region.late.add(u64::from(call.spot.at >= region.from));
        let body = Self::call_body(here, self.index.bound(&call.identity), call)?;
        let spot = writer.record(CODED, &body)?;
        region
            .index
            .take_coded(&call.id, &call.identity, &body, spot)?;
        spent += spot.weight;
        if call.cut {
            let frame = Plain::Cut(Cow::Borrowed(&call.id));
            let spot = writer.written(&frame)?;
            region.index.take(frame, spot);
            spent += spot.weight;
        }
        Ok(spent)
    }

    /// docs/spec/storage/outbox.md, Kept, Compact
    fn region_item(
        &self,
        region: &mut Region,
        here: &(Arc<dyn lsm::File>, Seal),
        at: usize,
    ) -> Result<u64, StorageError> {
        let (identity, spot) = &region.items[at];
        let body = Self::read_at(here, *spot)?;
        let unpacked = unpacked(&body)?;
        let (_, items) = Item::read(&unpacked)?;
        let newest = self.index.rows.rows().map_or_default(|rows| {
            items
                .iter()
                .filter(|item| {
                    rows.items
                        .get(&item.key(identity))
                        .is_some_and(|held| (held.at, held.from) == (spot.at, spot.from))
                })
                .collect::<Vec<_>>()
        });
        let file = region.kept.file;
        let mut kept = Writer::new(
            self.shelves[file].as_ref(),
            region.shelved,
            self.sealing(Place::Kept(Self::kept(file))),
        );
        let from = kept.end();
        for item in newest {
            let mut alone = ItemRecord::new(identity);
            alone.out.raw(item.raw);
            kept.plain(&alone.finish())?;
        }
        kept.flush()?;
        region.shelved = kept.end();
        let identity = identity.clone();
        extend(
            &mut region.kept.runs,
            &identity,
            from,
            region.shelved - from,
        );
        Ok(spot.weight)
    }

    /// docs/spec/storage/outbox.md, Base
    fn region_base(
        &self,
        region: &mut Region,
        writer: &mut Writer<'_>,
        held: &Rows,
        here: &(Arc<dyn lsm::File>, Seal),
        base: usize,
    ) -> Result<u64, StorageError> {
        region.laid[base] = true;
        let (row, body) = Self::based_body(here, held, base, &self.index.bound)?;
        let spot = writer.record(BASED, &body)?;
        region.newest.insert(row.clone(), base);
        region.index.take_based(row, spot);
        Ok(spot.weight)
    }

    /// docs/spec/storage/outbox.md, Renames
    fn region_renames(
        &self,
        region: &mut Region,
        writer: &mut Writer<'_>,
        at: usize,
    ) -> Result<u64, StorageError> {
        let identity = &region.unbound[at];
        let bound = self.index.bound(identity);
        let pairs: Vec<(String, String)> = self
            .index
            .renamed
            .get(identity)
            .into_iter()
            .flatten()
            .filter_map(|from| bound.get(from).map(|to| (from.clone(), to.clone())))
            .collect();
        if pairs.is_empty() {
            return Ok(0);
        }
        let frame = Plain::Bound {
            identity: Cow::Borrowed(identity),
            pairs: Cow::Owned(pairs),
        };
        let spot = writer.written(&frame)?;
        region.index.take(frame, spot);
        Ok(spot.weight)
    }

    /// docs/spec/storage/outbox.md, Compact; docs/spec/storage/outbox.md, Reserve
    fn region_zeros(
        &self,
        region: &mut Region,
        writer: &mut Writer<'_>,
        (file, form): &(Arc<dyn lsm::File>, Seal),
    ) -> Result<(), StorageError> {
        let end = writer.end();
        let other = self.files[1 - self.current].as_ref();
        zero(other, end + RESERVE as u64, RESERVE as u64).map_err(io)?;
        zero(other, end, RESERVE as u64).map_err(io)?;
        region.zeroed = end + 2 * RESERVE as u64;
        if let (Some(store), None) = (region.store, region.index.store) {
            let spot = writer.record(STORE, &store)?;
            region.index.store = Some(store);
            region.index.dead += spot.weight;
        }
        region.next = Next::Tail(Box::new(Reader::new(
            Arc::clone(file),
            form.clone(),
            region.from,
            self.end,
        )));
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Compact
    fn switch(&mut self, region: Region, (length, sum): (u64, u32)) {
        self.probe.late(region.late.get());
        let Region {
            mut index,
            moved,
            held,
            zeroed,
            kept,
            shelved,
            ..
        } = region;
        self.filled[kept.file] = self.filled[kept.file].max(shelved);
        if let Some((store, floor)) = self.index.floor {
            index.retire(store, floor);
        }
        self.behind = Behind::replaced(&self.index.kept);
        self.index = index;
        if held {
            self.index.rows.hold();
        } else {
            self.index.rows.shed();
        }
        self.current = 1 - self.current;
        if self.other.earlier() {
            self.other = Other::Plain;
        }
        self.epoch = self.next();
        self.region = (length, sum);
        self.end = FRAMES as u64 + length;
        (self.started, self.synced) = (self.end, FRAMES as u64);
        self.held = self.end.max(zeroed);
        if let Some(from) = moved {
            self.retire[from] = self.retire[from].unnamed();
        }
        self.named();
        self.durability = Durability::Unsynced { epoch: self.epoch };
    }

    /// docs/spec/storage/outbox.md, Compact
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn unlaid(&mut self, region: &Region, error: StorageError) -> StorageError {
        self.forget(region);
        let file = self.files[1 - self.current].as_ref();
        match file.truncate(0).and_then(|()| file.sync()) {
            Ok(()) => {
                self.behind = Behind::Gone;
                error
            }
            Err(_) => indeterminate(),
        }
    }

    /// docs/spec/storage/outbox.md, Compact
    pub(super) const fn next(&self) -> u64 {
        if self.epoch > self.floor {
            self.epoch + 1
        } else {
            self.floor + 1
        }
    }

    /// docs/spec/storage/outbox.md, Compact
    pub(super) fn abandon(&mut self) {
        match std::mem::take(&mut self.compaction) {
            Compaction::Region(region) if region.rekept => self.forget(&region),
            other => self.compaction = other,
        }
    }

    fn forget(&mut self, region: &Region) {
        if let Some(rows) = self.index.rows.rows_mut() {
            rows.saved = None;
        }
        if !region.held {
            self.index.rows = Looked::Unread;
        }
        if !self.index.kept.names(region.kept.file) {
            self.retire[region.kept.file] = Shelf::Retired;
        }
    }

    pub(super) fn here(&self) -> (Arc<dyn lsm::File>, Seal) {
        (
            Arc::clone(&self.files[self.current]),
            self.sealing(Place::Calls(self.epoch)),
        )
    }

    pub(super) fn read_at(
        (file, form): &(Arc<dyn lsm::File>, Seal),
        spot: Spot,
    ) -> Result<Vec<u8>, StorageError> {
        let (file, form) = (Arc::clone(file), form.clone());
        let (head, tail) = (HEAD, TAG);
        let mut reader = Reader::new(file, form, spot.at, spot.at.saturating_add(spot.length));
        let total = match reader.frame()? {
            Some(frame) if frame.length() == spot.length => frame.bytes.len(),
            _ => return Err(unreadable("a frame does not read back")),
        };
        let from = reader.start - total + head + spot.from;
        let mut bytes = reader.buffer;
        if reader.start - tail < from + spot.size {
            return Err(unreadable("a record lies past its frame"));
        }
        bytes.truncate(from + spot.size);
        bytes.drain(..from);
        Ok(bytes)
    }

    /// docs/spec/storage/outbox.md, Base
    fn based_body(
        source: &(Arc<dyn lsm::File>, Seal),
        rows: &Rows,
        base: usize,
        bound: &FxHashMap<String, FxHashMap<String, String>>,
    ) -> Result<(Row, Vec<u8>), StorageError> {
        let stood = rows.stood.get(base).ok_or_else(unbased)?;
        let mut body = Self::read_at(source, stood.spot)?;
        let bound = bound.get(&stood.row.0);
        let unnamed = Based::head(&body)?.0.is_none();
        if unnamed || bound.is_some() {
            let mut based = Based::decode(&body, &stood.row.0)?;
            if bound.is_some_and(|bound| renamed(&mut based.value, bound)) || unnamed {
                body = based.body();
            }
        }
        Ok((stood.row.clone(), body))
    }

    /// docs/spec/storage/outbox.md, Base
    pub(super) fn stood_whole(
        source: &(Arc<dyn lsm::File>, Seal),
        rows: &Rows,
        call: &Call,
        nth: usize,
    ) -> Result<Option<Object>, StorageError> {
        let Some(stood) = call
            .stands
            .get(nth)
            .copied()
            .flatten()
            .and_then(|base| rows.stood.get(base))
        else {
            return Ok(None);
        };
        match Based::decode(&Self::read_at(source, stood.spot)?, &stood.row.0)?.value {
            Value::Object(fields) => Ok(Some(fields)),
            _ => Err(unbased()),
        }
    }

    /// docs/spec/storage/outbox.md, Coded
    pub(super) fn call_body(
        source: &(Arc<dyn lsm::File>, Seal),
        bound: &FxHashMap<String, String>,
        call: &Call,
    ) -> Result<Vec<u8>, StorageError> {
        let bytes = Self::read_at(source, call.spot)?;
        if bound.is_empty() {
            return Ok(bytes);
        }
        let mut called = Called::decode(&bytes)?;
        Ok(if called.rename(bound) {
            called.body()
        } else {
            bytes
        })
    }

    /// docs/spec/storage/outbox.md, Coded
    pub(super) fn called(
        source: &(Arc<dyn lsm::File>, Seal),
        call: &Call,
    ) -> Result<Called, StorageError> {
        Called::decode(&Self::read_at(source, call.spot)?)
    }

    /// docs/spec/storage/outbox.md, Renames
    fn rebind(&mut self, kept: &Kept) -> Result<Option<(Kept, Vec<String>)>, StorageError> {
        let bound = &self.index.bound;
        let renamed = &self.index.renamed;
        let mut partitions: Vec<&str> = kept
            .runs
            .iter()
            .filter(|run| renamed.contains_key(&run.identity))
            .map(|run| run.identity.as_str())
            .collect();
        if bound.is_empty() || partitions.is_empty() {
            return Ok(None);
        }
        partitions.sort_unstable();
        partitions.dedup();
        if self.still() {
            let unbound = partitions.into_iter().map(str::to_owned).collect();
            return Ok(Some((kept.clone(), unbound)));
        }
        let source = Arc::clone(&self.shelves[kept.file]);
        let mut writer = Writer::new(
            source.as_ref(),
            self.filled[kept.file],
            self.sealing(Place::Kept(Self::kept(kept.file))),
        );
        let mut runs: Vec<Run> = kept
            .runs
            .iter()
            .filter(|run| !renamed.contains_key(&run.identity))
            .cloned()
            .collect();
        let mut unbound = Vec::new();
        for identity in partitions {
            let own = || kept.runs.iter().filter(move |run| run.identity == identity);
            let rewritten = Self::rewritten(
                Items::new(
                    Arc::clone(&source),
                    self.shelf(kept.file),
                    own().map(|run| (run.at, run.length)).collect(),
                    identity,
                ),
                self.index.bound(identity),
                &mut writer,
                &mut runs,
            )?;
            if !rewritten {
                runs.extend(own().cloned());
                unbound.push(identity.to_owned());
            }
        }
        writer.flush()?;
        source.order().map_err(io)?;
        self.filled[kept.file] = writer.end();
        sorted(&mut runs);
        Ok(Some((
            Kept {
                file: kept.file,
                runs,
            },
            unbound,
        )))
    }
}
