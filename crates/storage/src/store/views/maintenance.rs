use super::scoped;
use crate::driver::FRAME;
use crate::store::StorageError;

scoped! { Maintenance }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MaintenanceStep {
    pub frames: u64,
    pub remaining: u64,
    pub next: u64,
}

impl MaintenanceStep {
    #[must_use]
    pub const fn owes(&self) -> bool {
        self.next > 0 || self.remaining > 0
    }
}

impl Maintenance<'_> {
    /// docs/spec/storage/maintenance.md, Called
    pub fn hidden(&self) -> Result<(), StorageError> {
        self.store.read(|txn| txn.driver.hidden())
    }

    #[cfg(feature = "counters")]
    pub fn tally(&self) -> Result<Vec<(String, u64, u64, u64)>, StorageError> {
        let entries = self
            .store
            .read(|txn| txn.driver.keys(&mut |keys| keys.entries()))?;
        let mut tally: std::collections::BTreeMap<String, (u64, u64, u64)> =
            std::collections::BTreeMap::new();
        for (label, key, value) in entries {
            let held = tally.entry(label).or_default();
            held.0 += 1;
            held.1 += key.len() as u64;
            held.2 += value.len() as u64;
        }
        Ok(tally
            .into_iter()
            .map(|(label, (entries, keys, values))| (label, entries, keys, values))
            .collect())
    }

    #[cfg(feature = "counters")]
    pub fn steps(&self) -> u64 {
        self.store.driver.steps()
    }

    /// docs/spec/storage/outbox.md, Compact
    #[cfg(feature = "counters")]
    pub fn outbox_span(&self) -> (u64, u64) {
        self.store.driver.outbox_read(&mut |outbox| outbox.span())
    }

    /// docs/spec/storage/outbox.md, Frame, Records, Coded
    #[cfg(feature = "counters")]
    pub fn outbox_anatomy(&self) -> Result<crate::outbox::Anatomy, StorageError> {
        self.store
            .driver
            .outbox_read(&mut crate::outbox::Outbox::anatomy)
    }

    /// docs/spec/mutations/revisions.yaml, Called
    #[cfg(feature = "counters")]
    pub fn called_in(
        &self,
        identity: &str,
        mutation_id: &str,
        path: &str,
    ) -> Result<Option<value::Value>, StorageError> {
        self.store.read(|txn| {
            let standing = txn.identity_key.read();
            txn.identity_key.write(identity.into());
            let held = txn.rev_called_args(mutation_id, path);
            txn.identity_key.write(standing);
            held
        })
    }

    /// docs/spec/mutations/revisions.yaml, Refused
    #[cfg(feature = "counters")]
    pub fn refused_all(&self) -> Result<Vec<value::Value>, StorageError> {
        self.store.read(crate::store::revision::refused_all)
    }

    /// docs/spec/mutations/revisions.yaml, Refused
    #[cfg(feature = "counters")]
    pub fn captured(&self) -> Result<usize, StorageError> {
        self.store.read(crate::store::origin::captured)
    }

    /// docs/spec/storage/outbox.md, Live, Coded
    #[cfg(feature = "counters")]
    pub fn outbox_calls(
        &self,
        visit: &mut dyn FnMut(crate::outbox::Queued),
    ) -> Result<(), StorageError> {
        self.store
            .driver
            .outbox_read(&mut |outbox| outbox.calls(visit))
    }

    /// docs/spec/storage/outbox.md, Live
    #[cfg(feature = "counters")]
    pub fn outbox_watch(&self) {
        self.store
            .driver
            .outbox_read(&mut crate::outbox::Outbox::watch);
    }

    /// docs/spec/storage/outbox.md, Live
    #[cfg(feature = "counters")]
    pub fn outbox_drained(&self) -> Option<crate::outbox::Changed> {
        self.store
            .driver
            .outbox_read(&mut crate::outbox::Outbox::drained)
    }

    /// docs/spec/storage/outbox.md, Live, Renames
    #[cfg(feature = "counters")]
    pub fn outbox_call(&self, id: &str) -> Result<Option<crate::outbox::Queued>, StorageError> {
        self.store.driver.outbox_read(&mut |outbox| outbox.call(id))
    }

    #[cfg(feature = "counters")]
    pub fn refused_begin(&self) -> Result<(bool, Option<f64>, Option<i64>), StorageError> {
        self.store.read(|txn| {
            txn.transaction_begin()?;
            txn.creation_time_note(5.0);
            txn.commit_seq_note(7);
            let refused = txn.transaction_begin().is_err();
            txn.transaction_commit()?;
            Ok((
                refused,
                txn.creation_time_floor_read()?,
                txn.commit_seq_high_read()?,
            ))
        })
    }

    #[cfg(feature = "counters")]
    pub fn spared(&self) -> (u64, u64) {
        self.store.driver.spared()
    }

    #[cfg(feature = "counters")]
    pub fn held(&self) -> Result<std::collections::BTreeMap<String, [u64; 3]>, StorageError> {
        let driver = &self.store.driver;
        let rows = driver
            .snapshot()?
            .scan(
                std::ops::Bound::Unbounded,
                std::ops::Bound::Unbounded,
                lsm::Order::Asc,
                usize::MAX,
            )
            .map_err(|error| driver.failed(error))?;
        let mut out = std::collections::BTreeMap::<String, [u64; 3]>::new();
        for (key, value) in rows {
            let label =
                crate::keyspace::table::label(&key).unwrap_or_else(|_| "unlabelled".to_owned());
            let held = out.entry(label).or_default();
            held[0] += 1;
            held[1] += key.len() as u64;
            held[2] += value.len() as u64;
        }
        Ok(out)
    }

    /// docs/spec/sync/peers.yaml, Walked, Ranked
    #[cfg(feature = "counters")]
    pub fn stood(&self) -> Result<usize, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver
                .keys(&mut |keys| keys.count_read(&identity, crate::keyspace::counts::Count::Stood))
        })
    }

    #[cfg(feature = "counters")]
    pub fn commits(&self) -> Result<u64, StorageError> {
        self.store.driver.commits()
    }

    #[cfg(feature = "counters")]
    pub fn resident(&self) -> Result<[u64; 2], StorageError> {
        self.store
            .driver
            .tally()
            .map_err(|error| self.store.driver.failed(error))
    }

    /// docs/spec/storage/close.md, Steps
    #[cfg(feature = "counters")]
    pub fn closing(&self) -> Result<[u64; 2], StorageError> {
        self.store
            .driver
            .closing()
            .map_err(|error| self.store.driver.failed(error))
    }

    #[cfg(feature = "counters")]
    pub fn memory(&self) -> Result<[u64; 7], StorageError> {
        self.store
            .driver
            .memory()
            .map_err(|error| self.store.driver.failed(error))
    }

    /// docs/spec/storage/segments.md, Admission
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn close_held(&self) -> usize {
        self.store.driver.close_held()
    }

    /// docs/spec/storage/outbox.md, Batch
    #[cfg(feature = "counters")]
    pub fn batched(&self) -> u64 {
        self.store.driver.batched()
    }

    #[cfg(feature = "counters")]
    pub fn census(&self) -> Result<[u64; 3], StorageError> {
        self.store
            .driver
            .census()
            .map_err(|error| self.store.driver.failed(error))
    }

    /// docs/spec/storage/maintenance.md, Called
    #[cfg(feature = "counters")]
    pub fn logs(&self) -> Result<[u64; 2], StorageError> {
        self.store.driver.logs()
    }

    pub fn counters(&self) -> lsm::Counters {
        self.store.driver.counters()
    }

    pub fn step(&self, frames: u64) -> Result<MaintenanceStep, StorageError> {
        let driver = &self.store.driver;
        let (done, remaining) = driver.step(frames)?;
        let left = frames.saturating_sub(done).saturating_mul(FRAME);
        let (cleaned, cleaning) = self
            .store
            .read(|txn| txn.arenas_step(usize::try_from(left).unwrap_or(usize::MAX)))?;
        driver.owe();
        Ok(MaintenanceStep {
            frames: done + (cleaned as u64).div_ceil(FRAME),
            remaining: remaining + u64::from(cleaning) * frames,
            next: driver.owed(),
        })
    }

    /// docs/spec/storage/maintenance.md, Unit, Called
    pub fn idle(&self) -> Result<bool, StorageError> {
        let driver = &self.store.driver;
        let frames = match driver.due() {
            0 => driver.wake(lsm::Wake::Idle)?.unwrap_or(0),
            due => due,
        };
        if frames == 0 {
            return driver.share();
        }
        let owes = self.step(frames)?.owes();
        Ok(owes || driver.called()?)
    }

    /// docs/spec/storage/maintenance.md, Unit, Called
    #[cfg(feature = "counters")]
    pub fn unpaid(&self) -> Result<bool, StorageError> {
        if self.fenced() {
            return Ok(false);
        }
        self.store.driver.unpaid()
    }

    /// docs/spec/storage/maintenance.md, Fenced
    #[must_use]
    pub fn fenced(&self) -> bool {
        self.store.driver.fence_out()
    }

    #[must_use]
    pub fn due(&self) -> u64 {
        self.store.driver.due()
    }
}
