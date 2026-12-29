//! docs/spec/storage/outbox.md, Order, Synced

use super::Durability;
use super::Handoff;
use super::Other;
use super::Outbox;
use super::Reach;
use super::Survived;
use super::Unsure;
use super::compact::Compaction;
use super::file::Place;
use super::file::Seal;
use super::indeterminate;
use crate::error::StorageError;
use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

type Done = Arc<OnceLock<Result<(), lsm::Error>>>;

/// docs/spec/storage/durability.md, Asked
pub(crate) struct HandedBack {
    pub(crate) number: u64,
    pub(crate) epoch: u64,
    pub(crate) end: u64,
    pub(crate) synced: Result<(), lsm::Error>,
    pub(crate) again: bool,
}

impl Outbox {
    /// docs/spec/storage/durability.md, Asked
    pub(crate) const fn asked(&self) -> bool {
        matches!(self.fencing, Handoff::Asked)
    }

    /// docs/spec/storage/durability.md, Asked
    pub(crate) fn ask(&mut self) {
        match &mut self.fencing {
            Handoff::Idle => self.fencing = Handoff::Asked,
            Handoff::Handed { again, .. } => *again = true,
            Handoff::Asked => {}
        }
    }

    /// docs/spec/storage/durability.md, Asked
    pub(crate) fn hand(&mut self, begun: &AtomicU64) -> Option<(Arc<dyn lsm::File>, Done)> {
        if !self.asked() {
            return None;
        }
        let (file, epoch, end) = self.log();
        let done = Done::default();
        self.fencing = Handoff::Handed {
            number: begun.fetch_add(1, Ordering::AcqRel) + 1,
            epoch,
            end,
            done: Arc::clone(&done),
            again: false,
        };
        Some((file, done))
    }

    /// docs/spec/storage/durability.md, Asked
    pub(crate) fn handed_back(&mut self) -> Option<HandedBack> {
        let Handoff::Handed {
            number,
            epoch,
            end,
            done,
            again,
        } = &self.fencing
        else {
            return None;
        };
        let back = HandedBack {
            number: *number,
            epoch: *epoch,
            end: *end,
            synced: done.get()?.clone(),
            again: *again,
        };
        self.fencing = if back.again {
            Handoff::Asked
        } else {
            Handoff::Idle
        };
        Some(back)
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

    /// docs/spec/storage/outbox.md, Order, Compact
    pub fn sync(&mut self) -> Result<(), StorageError> {
        if self.durability.owes() {
            let file = &self.files[self.current];
            if self.probe.faulted(file.as_ref(), self.synced, self.end) || file.sync().is_err() {
                return Err(self.unsured(self.synced, self.end));
            }
            (self.started, self.synced) = (self.end, self.end);
        }
        self.durability = Durability::Synced;
        self.empty(|file| file.sync());
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Key
    fn empty(&mut self, durable: fn(&dyn lsm::File) -> Result<(), lsm::Error>) {
        if !self.other.earlier() || matches!(self.compaction, Compaction::Region(_)) {
            return;
        }
        let calls = self.files[1 - self.current].as_ref();
        if calls.truncate(0).and_then(|()| durable(calls)).is_ok() {
            self.other = Other::Plain;
        }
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
        if self.other.earlier() {
            written = true;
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
        self.durability.owes() || self.other.earlier()
    }
}
