//! docs/spec/storage/outbox.md, Order, Synced

use super::Behind;
use super::Copied;
use super::Durability;
#[cfg(feature = "counters")]
use super::FRAMES;
#[cfg(feature = "counters")]
use super::Fault;
use super::Handoff;
use super::Other;
use super::Outbox;
use super::Reach;
use super::Shelf;
use super::Stash;
use super::Survived;
#[cfg(feature = "counters")]
use super::Tally;
use super::Unsure;
#[cfg(feature = "counters")]
use super::anatomy::Anatomy;
#[cfg(feature = "counters")]
use super::anatomy::Changed;
#[cfg(feature = "counters")]
use super::anatomy::Journal;
use super::compact::Compaction;
#[cfg(feature = "counters")]
use super::file::AROUND;
#[cfg(feature = "counters")]
use super::file::HEAD;
use super::file::Place;
#[cfg(feature = "counters")]
use super::file::Reader;
use super::file::Seal;
#[cfg(feature = "counters")]
use super::file::zero;
use super::frame::Frame;
#[cfg(feature = "counters")]
use super::frame::uncoded;
use super::indeterminate;
#[cfg(feature = "counters")]
use super::io;
use super::item::ItemRecord;
#[cfg(feature = "counters")]
use super::record::CODED;
use super::record::Kept;
#[cfg(feature = "counters")]
use super::record::RECORD;
#[cfg(feature = "counters")]
use super::unreadable;
use crate::error::StorageError;
use std::sync::Arc;

impl Outbox {
    /// docs/spec/storage/end.md, Sync
    #[cfg(feature = "counters")]
    pub const fn fail(&mut self, fault: Fault) {
        self.fault = fault;
    }

    /// docs/spec/storage/end.md, Sync
    #[cfg(feature = "counters")]
    pub(crate) const fn fault(&self) -> Fault {
        self.fault
    }

    #[cfg(feature = "counters")]
    fn faulted(&mut self) -> Result<(), StorageError> {
        if !matches!(
            self.fault,
            Fault::Fails | Fault::Loses | Fault::Keeps | Fault::Rots
        ) {
            return Ok(());
        }
        let file = self.files[self.current].as_ref();
        let mut frames = Vec::new();
        let mut at = self.synced;
        while at < self.end {
            frames.push(at);
            let mut head = [0; 4];
            file.read(at, &mut head).map_err(io)?;
            at += u64::from(u32::from_be_bytes(head)) + AROUND as u64;
        }
        let wipe = |at: u64| drop(zero(file, at, self.end.saturating_sub(at)));
        let some = !frames.is_empty();
        let (kept, lost) = match self.fault {
            Fault::Loses => {
                wipe(self.synced);
                (false, some)
            }
            Fault::Keeps => {
                wipe(frames.get(1).copied().unwrap_or(self.end));
                (some, frames.len() > 1)
            }
            Fault::Rots => {
                if let Some(&first) = frames.first() {
                    let mut byte = [0];
                    file.read(first + HEAD as u64, &mut byte).map_err(io)?;
                    drop(file.write(first + HEAD as u64, &[byte[0] ^ 0x40]));
                }
                (frames.len() > 1, some)
            }
            _ => (some, false),
        };
        self.fault = Fault::Met { kept, lost };
        Err(indeterminate())
    }

    /// docs/spec/storage/end.md, Sync
    pub fn reaches(&self, unsure: Unsure) -> Survived {
        let Reach { epoch, end, rots } = &self.scanned;
        let Unsure { from, to, .. } = unsure;
        if *epoch != unsure.epoch {
            return Survived::Mixed;
        }
        let stop = (*end).min(to);
        let rotted: u64 = rots
            .iter()
            .filter(|(at, _)| (from..stop).contains(at))
            .map(|(_, weight)| weight)
            .sum();
        if from >= to || (*end >= to && rotted == 0) {
            Survived::Whole
        } else if stop.saturating_sub(from) <= rotted {
            Survived::Lost
        } else {
            Survived::Mixed
        }
    }

    /// docs/spec/storage/end.md, Sync
    pub const fn unsure(&self) -> Option<Unsure> {
        self.unsure
    }

    /// docs/spec/storage/end.md, Sync
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(super) fn unsured(&mut self, from: u64, to: u64) -> StorageError {
        self.unsure = Some(Unsure {
            epoch: self.epoch,
            from,
            to,
        });
        indeterminate()
    }

    pub fn sealing(&self, place: Place) -> Seal {
        Seal {
            cipher: Arc::clone(&self.cipher),
            id: self.id,
            place,
        }
    }

    pub(super) fn shelf(&self, file: usize) -> Seal {
        self.sealing(Place::Kept(Self::kept(file)))
    }

    /// docs/spec/storage/outbox.md, Kept; docs/spec/sync/auth/partitions.yaml, Clear
    pub(super) fn renaming(&mut self, frames: &[Frame]) -> Option<Kept> {
        let mut kept = None;
        for frame in frames {
            if let Frame::Cleared(identity) = frame {
                kept.get_or_insert_with(|| self.kept_now().clone())
                    .runs
                    .retain(|run| run.identity != *identity);
            }
        }
        if kept.is_some() {
            self.abandon();
        }
        kept.or_else(|| self.naming.clone())
    }

    /// docs/spec/storage/outbox.md, Kept; docs/spec/sync/auth/partitions.yaml, Clear
    pub(crate) fn clear(&mut self, identity: &str) -> Result<Vec<Frame>, StorageError> {
        let mut frames = Vec::with_capacity(2);
        if self.index.itemed > 0 {
            let mut record = ItemRecord::new(identity);
            let mut held = false;
            for (_, table, id) in (self.rows()?.items.keys()).filter(|(of, ..)| of == identity) {
                held = true;
                if table.is_empty() {
                    record.retracted(id);
                } else {
                    record.gone(table, id);
                }
            }
            if held {
                frames.push(self.pack_items(record)?);
            }
        }
        if self
            .kept_now()
            .runs
            .iter()
            .any(|run| run.identity == identity)
        {
            frames.push(Frame::Cleared(identity.to_owned()));
        }
        Ok(frames)
    }

    #[cfg(feature = "counters")]
    pub fn due(&self) -> bool {
        self.end > 0 && self.compacting()
    }

    #[cfg(feature = "counters")]
    pub fn probe(&mut self, frames: &[Frame]) -> Result<u64, StorageError> {
        self.append(frames)
    }

    /// docs/spec/storage/outbox.md, Rot
    #[cfg(feature = "counters")]
    pub(crate) fn rot_base(&mut self) -> Result<bool, StorageError> {
        self.sync()?;
        let Some(at) = self.rows()?.stood.iter().map(|stood| stood.spot.at).min() else {
            return Ok(false);
        };
        let file = &self.files[self.current];
        let at = at + HEAD as u64 + 8;
        let mut byte = [0; 1];
        file.read(at, &mut byte).map_err(io)?;
        byte[0] ^= 0x40;
        file.write(at, &byte).map_err(io)?;
        file.sync().map_err(io)?;
        Ok(true)
    }

    /// docs/spec/storage/outbox.md, Compact
    #[cfg(feature = "counters")]
    pub const fn tally(&self) -> Tally {
        self.tally
    }

    /// docs/spec/storage/outbox.md, Live
    #[cfg(feature = "counters")]
    pub fn counted(&mut self) -> Result<usize, StorageError> {
        Ok(self
            .rows()?
            .stood
            .iter()
            .filter(|stood| stood.counted)
            .count())
    }

    /// docs/spec/storage/outbox.md, Frame, Records, Coded
    #[cfg(feature = "counters")]
    pub(crate) fn anatomy(&mut self) -> Result<Anatomy, StorageError> {
        self.sync()?;
        let mut anatomy = Anatomy {
            file: self.end,
            live: self.index.live(),
            dead: self.index.dead,
            ..Anatomy::default()
        };
        let (file, form) = self.here();
        let mut reader = Reader::new(file, form, FRAMES as u64, self.end);
        while reader.at() < self.end {
            let Some(frame) = reader.frame()? else {
                return Err(unreadable("a frame does not read back"));
            };
            let payload = frame.payload();
            anatomy.frames += 1;
            anatomy.sealing += frame.length() - payload.len() as u64;
            let mut at = 0;
            while let Some(&[kind, a, b, c, d]) = payload.get(at..at + RECORD) {
                let size = u32::from_be_bytes([a, b, c, d]) as usize;
                let body = payload
                    .get(at + RECORD..at + RECORD + size)
                    .ok_or_else(|| unreadable("a record is cut short"))?;
                at += RECORD + size;
                anatomy.heads += RECORD as u64;
                *anatomy.kinds.entry(kind).or_default() += size as u64;
                if kind == CODED {
                    anatomy.calls += 1;
                    anatomy.coded(body).map_err(|_| uncoded())?;
                }
            }
        }
        Ok(anatomy)
    }

    /// docs/spec/storage/outbox.md, Live
    #[cfg(feature = "counters")]
    pub(crate) fn watch(&mut self) {
        self.journal = Journal::On(Changed::default());
    }

    /// docs/spec/storage/outbox.md, Live
    #[cfg(feature = "counters")]
    pub(crate) fn drained(&mut self) -> Option<Changed> {
        match &mut self.journal {
            Journal::Off => None,
            Journal::On(changed) => Some(std::mem::take(changed)),
        }
    }

    /// docs/spec/storage/outbox.md, Order, Compact
    pub fn sync(&mut self) -> Result<(), StorageError> {
        if self.durability.owes() {
            let faulted = cfg_select! {
                feature = "counters" => self.faulted().is_err(),
                _ => false,
            };
            if faulted || self.files[self.current].sync().is_err() {
                return Err(self.unsured(self.synced, self.end));
            }
            (self.started, self.synced) = (self.end, self.end);
        }
        self.fenced();
        self.empty(|file| file.sync());
        if let Stash::Ended { .. } = self.stash {
            self.stash = Stash::Idle;
        }
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Key
    fn empty(&mut self, durable: fn(&dyn lsm::File) -> Result<(), lsm::Error>) {
        for file in 0..self.retire.len() {
            if self.emptying(file) && self.shelves[file].truncate(0).is_ok() {
                self.retire[file] = Shelf::Live;
                self.filled[file] = 0;
            }
        }
        if !self.other.earlier() || matches!(self.compaction, Compaction::Region(_)) {
            return;
        }
        let file = 1 - self.current;
        let calls = self.files[file].as_ref();
        let emptied = calls
            .truncate(0)
            .and_then(|()| durable(calls))
            .and_then(|()| {
                self.shelves
                    .iter()
                    .zip(self.filled)
                    .filter(|&(_, filled)| filled == 0)
                    .try_for_each(|(shelf, _)| durable(shelf.as_ref()))
            });
        if emptied.is_ok() {
            self.other = Other::Plain;
            self.behind = Behind::Gone;
        }
    }

    /// docs/spec/storage/outbox.md, Compact
    fn emptying(&self, file: usize) -> bool {
        self.retire[file] == Shelf::Retired && !self.other.left() && !self.behind.names(file)
    }

    pub(super) fn retiring(&self) -> bool {
        self.emptying(0) || self.emptying(1)
    }

    /// docs/spec/storage/outbox.md, Order; docs/spec/storage/durability.md, Barrier
    pub fn order(&mut self) -> Result<bool, StorageError> {
        let mut written = self.durability.owes();
        if written {
            self.files[self.current]
                .order()
                .map_err(|_| indeterminate())?;
            self.started = self.end;
        }
        self.durability = self.durability.ordered();
        self.copied = Copied::fenced(&self.index.kept);
        if self.other.earlier() || self.retiring() {
            written |= self.other.earlier();
            self.empty(|file| file.order());
        }
        Ok(written)
    }

    /// docs/spec/storage/durability.md, Asked
    pub fn log(&self) -> (Arc<dyn lsm::File>, u64, u64) {
        (Arc::clone(&self.files[self.current]), self.epoch, self.end)
    }

    /// docs/spec/storage/durability.md, Asked; docs/spec/storage/outbox.md, Synced
    pub fn fence_kept(&mut self, epoch: u64, end: u64) {
        self.durability = self.durability.fenced(epoch);
        if epoch == self.epoch {
            self.synced = self.synced.max(end);
        }
    }

    /// docs/spec/storage/maintenance.md, Fenced
    pub(crate) fn draining(&self) -> bool {
        matches!(&self.fencing, Handoff::Handed { done, .. } if done.get().is_none())
    }

    /// docs/spec/storage/outbox.md, Synced
    pub(super) fn unkept(&self) -> bool {
        self.index.live() > 0 && !self.durability.kept()
    }

    /// docs/spec/storage/maintenance.md, Ordered
    pub fn piece(&mut self) -> Result<(), StorageError> {
        if let Compaction::Region(region) = &mut self.compaction
            && region.at > region.ordered
        {
            self.files[1 - self.current]
                .order()
                .map_err(|_| indeterminate())?;
            region.ordered = region.at;
        }
        if self.end.saturating_sub(self.started) >= lsm::STEP as u64 {
            self.files[self.current]
                .start(self.started, self.end - self.started)
                .map_err(|_| indeterminate())?;
            self.started = self.end;
        }
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Order
    pub(crate) fn owes(&self) -> bool {
        self.durability.owes() || self.other.earlier() || self.retiring()
    }

    fn fenced(&mut self) {
        self.durability = Durability::Synced;
        self.copied = Copied::fenced(&self.index.kept);
    }
}
