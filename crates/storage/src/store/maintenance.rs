use crate::driver::FRAME;
use crate::store::StorageError;
use crate::store::receivers::{Lifecycle, Stepped, scoped};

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
    pub fn census(&self) -> Result<[u64; 3], StorageError> {
        self.store
            .driver
            .census()
            .map_err(|error| self.store.driver.failed(error))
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

impl Lifecycle<'_, Stepped> {
    /// docs/spec/storage/maintenance.md, Called
    pub fn hidden(&self) -> Result<(), StorageError> {
        self.store.read(|txn| txn.driver.hidden())
    }

    pub fn counters(&self) -> lsm::Counters {
        self.store.driver.counters()
    }

    /// docs/spec/storage/maintenance.md, Unit, Called
    #[cfg(feature = "counters")]
    pub fn unpaid(&self) -> Result<bool, StorageError> {
        if self.store.driver.fence_out() {
            return Ok(false);
        }
        self.store.driver.unpaid()
    }
}
