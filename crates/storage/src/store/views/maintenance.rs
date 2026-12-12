use super::scoped;
use crate::driver::FRAME;
use crate::store::StorageError;

scoped! { Maintenance }

/// What one maintenance step did: the frames of work it did, the frames of work still under way
/// or called for, and the budget in frames of the next step the machine asks for, or 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MaintenanceStep {
    pub frames: u64,
    pub remaining: u64,
    pub next: u64,
}

impl MaintenanceStep {
    /// Whether the machine asks for another step after this one: one it handed out, or work
    /// still under way or called for, which an idle wake takes.
    #[must_use]
    pub const fn owes(&self) -> bool {
        self.next > 0 || self.remaining > 0
    }
}

impl Maintenance<'_> {
    /// Every entry the store holds, by keyspace or table: how many, and their keys' and values'
    /// bytes, for a report of where a store's bytes go. It reads the whole store.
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

    /// Entries the engine's scans stepped onto so far, deletions included: what a queue read from
    /// its prefix rather than its front would multiply, counted for the store's gates.
    #[cfg(feature = "counters")]
    pub fn steps(&self) -> u64 {
        self.store.driver.steps()
    }

    /// A transaction that notes a creation time and a commit sequence, a second begin refused
    /// beside it, and the transaction's commit: whether the begin was refused, and the creation
    /// time and commit sequence the commit left in the store's marks.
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

    /// The key buffers the store keeps between operations, and the bytes they hold.
    #[cfg(feature = "counters")]
    pub fn spared(&self) -> (u64, u64) {
        self.store.driver.spared()
    }

    /// What the store holds at rest, by the keyspace or table each key lies in: `[entries, key
    /// bytes, value bytes]`.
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

    /// docs/spec/sync/peers.yaml, Released, Ranked
    #[cfg(feature = "counters")]
    pub fn stood(&self) -> Result<usize, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver
                .keys(&mut |keys| keys.count_read(&identity, crate::keyspace::counts::Count::Stood))
        })
    }

    /// The commits the engine attempted since it opened, counted for the gates that hold a path
    /// to the commits it makes.
    #[cfg(feature = "counters")]
    pub fn commits(&self) -> Result<u64, StorageError> {
        self.store.driver.commits()
    }

    /// What the engine keeps resident of the writes not yet folded: the bytes its memtables
    /// hold, as made and as filled.
    #[cfg(feature = "counters")]
    pub fn resident(&self) -> Result<[u64; 2], StorageError> {
        self.store.driver.tally().map_err(crate::keyspace::engine)
    }

    /// docs/spec/storage/close.md, Steps
    #[cfg(feature = "counters")]
    pub fn closing(&self) -> Result<[u64; 2], StorageError> {
        self.store.driver.closing().map_err(crate::keyspace::engine)
    }

    /// Drops every block the engine caches, which a suspended process lets go of
    /// (docs/spec/storage/arenas.md, Returned).
    pub fn uncache(&self) {
        self.store.driver.uncache();
    }

    /// What the engine holds in memory: its memtables as filled, its cached blocks, its
    /// segments' tables, its segments, the values its memtables hold, their sorted runs' share,
    /// and the memtables as made.
    #[cfg(feature = "counters")]
    pub fn memory(&self) -> Result<[u64; 7], StorageError> {
        self.store.driver.memory().map_err(crate::keyspace::engine)
    }

    /// The bytes the outbox's index of the batches no fold has made durable holds, as made: 48
    /// bytes a commit since the engine's last fold, whose retire lets them go, the index's places
    /// kept for the commits after it (docs/spec/storage/outbox.md, Batch).
    #[cfg(feature = "counters")]
    pub fn batched(&self) -> u64 {
        self.store.driver.batched()
    }

    /// The keys and versions the engine's memtables hold, and the bytes its logs hold: the
    /// records the writes not yet folded made, and the bytes they wrote.
    #[cfg(feature = "counters")]
    pub fn census(&self) -> Result<[u64; 3], StorageError> {
        self.store.driver.census().map_err(crate::keyspace::engine)
    }

    /// What reads cost the engine so far: lookups and scans, entries stepped, blocks cached or decoded.
    pub fn counters(&self) -> lsm::Counters {
        self.store.driver.counters()
    }

    /// One bounded step of about `frames` frames of fold and merge work, or of the engine's debt
    /// when that is more, each its own store job so queued author work runs between steps. It takes the engine's own locks and
    /// not the store's, so a commit or a read beside it waits on the step's publish at most. What
    /// the step leaves of its budget cleans the file arenas, under the store's lock. The step the
    /// machine hands out after it is left for [`Self::due`], as a commit's is.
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

    /// What a host runs when it has no other work: one step when the machine asks for one.
    /// Answers whether the machine asks for another after it, so the host comes back only for
    /// work owed (docs/spec/storage/maintenance.md, Unit).
    pub fn idle(&self) -> Result<bool, StorageError> {
        let frames = self.store.driver.wake(lsm::Wake::Idle)?.unwrap_or(0);
        if frames == 0 {
            return Ok(false);
        }
        self.step(frames).map(|step| step.owes())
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
