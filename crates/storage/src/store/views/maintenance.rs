use super::scoped;
use crate::driver::FRAME;
use crate::store::StorageError;

scoped! { Maintenance }

/// Why a host wakes the store's maintenance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaintenanceWake {
    /// A commit landed.
    Commit,
    /// The host's queue of store jobs drained.
    Idle,
}

/// What one maintenance step did: the frames of work it did, the frames of work still under way
/// or called for, and the budget in frames of the next step the machine asks for, or 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MaintenanceStep {
    pub frames: u64,
    pub remaining: u64,
    pub next: u64,
}

impl Maintenance<'_> {
    /// Every entry the store holds, by keyspace or table: how many, and their keys' and values'
    /// bytes, for a report of where a store's bytes go. It reads the whole store.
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

    /// Entries the engine's scans stepped onto so far, deletions included: what a queue read from
    /// its prefix rather than its front would multiply, counted for the store's gates.
    pub fn steps(&self) -> u64 {
        self.store.driver.steps()
    }

    /// The field pages the store decoded so far: of order trees, and of the rest. Counted for
    /// the store's gates, which hold a read off the order tree and an open to its top.
    pub fn pages(&self) -> (u64, u64) {
        self.store.driver.pages()
    }

    /// Bytes the engine holds in memory, each within its budget: its memtables and its block
    /// cache. What the store holds beside them is what grows with the work it holds.
    pub fn held(&self) -> Result<u64, StorageError> {
        self.store.driver.held()
    }

    /// What reads cost the engine so far: lookups and scans, entries stepped, blocks cached or decoded.
    pub fn counters(&self) -> lsm::Counters {
        self.store.driver.counters()
    }

    /// Asks the engine's maintenance machine for a step: the budget in frames of one step the
    /// host queues at the tail of its store jobs, or 0. A commit's wake hands out at most one
    /// step at a time; an idle host has no step queued, so its wake may always take one.
    pub fn wake(&self, wake: MaintenanceWake) -> Result<u64, StorageError> {
        let wake = match wake {
            MaintenanceWake::Commit => lsm::Wake::Commit,
            MaintenanceWake::Idle => lsm::Wake::Idle,
        };
        Ok(self.store.driver.wake(wake)?.unwrap_or(0))
    }

    /// One bounded step of about `frames` frames of fold and merge work, or of the engine's debt
    /// when that is more, each its own store job so queued author work runs between steps. It takes the engine's own locks and
    /// not the store's, so a commit or a read beside it waits on the step's publish at most. What
    /// the step leaves of its budget cleans the file arenas, under the store's lock.
    pub fn step(&self, frames: u64) -> Result<MaintenanceStep, StorageError> {
        let driver = &self.store.driver;
        let (done, remaining) = driver.step(frames)?;
        let left = frames.saturating_sub(done).saturating_mul(FRAME);
        let (cleaned, cleaning) = self
            .store
            .read(|txn| txn.arenas_step(usize::try_from(left).unwrap_or(usize::MAX)))?;
        Ok(MaintenanceStep {
            frames: done + (cleaned as u64).div_ceil(FRAME),
            remaining: remaining + u64::from(cleaning) * frames,
            next: driver.wake(lsm::Wake::Commit)?.unwrap_or(0),
        })
    }

    /// What a host runs when it has no other work: one step when the machine asks for one.
    /// Answers whether it ran, so the host asks again before the next.
    pub fn idle(&self) -> Result<bool, StorageError> {
        let frames = self.wake(MaintenanceWake::Idle)?;
        if frames == 0 {
            return Ok(false);
        }
        self.step(frames)?;
        Ok(true)
    }

    /// The step the last commits' wakes handed out, taken once and lock-free: its budget in
    /// frames, or 0. Every commit wakes the machine, whatever made it (an open, a pulled page, the
    /// store's own bookkeeping), so a host that takes it pays each commit's debt in a step
    /// behind it.
    #[must_use]
    pub fn due(&self) -> u64 {
        self.store.driver.due()
    }
}
