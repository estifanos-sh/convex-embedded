//! docs/spec/storage/lsm.yaml, Counted: the bench's opens and readings of an engine, part of
//! `crates/lsm` only under its `counters` feature.

use std::sync::Arc;

use super::{Batch, Engine, Options, STEP, Transaction};
use crate::log::{Journal, Log};
use crate::{Error, Io};

impl Batch {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl Transaction {
    /// docs/spec/storage/segments.md, Staged
    #[must_use]
    pub const fn staged_bytes(&self) -> usize {
        self.overlay.staged_bytes()
    }
}

impl Engine {
    /// docs/spec/storage/lsm.yaml, Opened, Journaled
    pub fn open(io: Arc<dyn Io>, name: &str) -> Result<Self, Error> {
        Self::spooled(io, name, Options::default())
    }

    /// docs/spec/storage/lsm.yaml, Opened, Journaled
    pub fn spooled(io: Arc<dyn Io>, name: &str, options: Options) -> Result<Self, Error> {
        let journal: Arc<dyn Journal> = Arc::new(crate::spool::Spool::open(
            io.as_ref(),
            &format!("{name}.log.spool"),
        )?);
        let options = Options {
            reserved: options.reserved + 1,
            ..options
        };
        Self::open_with(io, name, options, &crate::cipher::bench(), &journal)
    }

    /// docs/spec/storage/lsm.yaml, Counted
    pub fn tally(&self) -> Result<[u64; 2], Error> {
        let state = self.state()?;
        let mut tally = [0; 2];
        for mem in std::iter::once(&state.live).chain(state.frozen.as_ref().map(|held| &held.mem)) {
            let made = mem.memtables().fold([0, 0], |[a, b], memtable| {
                let [c, d] = memtable.tally();
                [a + c, b + d]
            });
            let sorted = mem
                .sorted
                .as_deref()
                .map_or_default(|sorted| sorted.held() as u64);
            tally[0] += made[0] + sorted;
            tally[1] += made[1] + sorted;
        }
        Ok(tally)
    }

    /// docs/spec/storage/close.md, Steps; docs/spec/storage/maintenance.md, Owed
    pub fn closing(&self) -> Result<[u64; 2], Error> {
        let state = self.state()?;
        let held = state.live.work() + Self::folding(&state);
        let owed = state.merges.iter().map(|run| run.left).sum();
        Ok([held, owed])
    }

    /// docs/spec/storage/lsm.yaml, Counted
    pub fn census(&self) -> Result<[u64; 2], Error> {
        let state = self.state()?;
        let mut census = [0; 2];
        for mem in std::iter::once(&state.live).chain(state.frozen.as_ref().map(|held| &held.mem)) {
            let [keys, versions] = mem.memtables().fold([0, 0], |[a, b], memtable| {
                let [c, d, _] = memtable.census();
                [a + c, b + d]
            });
            let sorted = mem
                .sorted
                .as_deref()
                .map_or_default(|sorted| sorted.len() as u64);
            census[0] += keys + sorted;
            census[1] += versions + sorted;
        }
        Ok(census)
    }

    /// docs/spec/storage/lsm.yaml, Counted
    pub fn resident(&self) -> Result<[u64; 7], Error> {
        let [made, memtables] = self.tally()?;
        let version = self.pin()?;
        let (mut values, mut sorted_held) = (0, 0);
        for mem in version.mems() {
            values += mem
                .memtables()
                .map(|memtable| memtable.census()[2])
                .sum::<u64>();
            if let Some(sorted) = &mem.sorted {
                values += sorted.values()?;
                sorted_held += sorted.held() as u64;
            }
        }
        let tables = version
            .segments
            .iter()
            .map(|segment| segment.table_bytes() as u64)
            .sum();
        Ok([
            memtables,
            self.cache.bytes() as u64,
            tables,
            version.segments.len() as u64,
            values,
            sorted_held,
            made,
        ])
    }

    /// docs/spec/storage/lsm.yaml, Bounded
    pub fn files(&self) -> Result<[usize; 3], Error> {
        let state = self.state()?;
        Ok([
            state.segments.len() + state.merges.len() + state.retired.len(),
            Self::levels(&state),
            self.bound(),
        ])
    }

    pub fn logs(&self) -> Result<[u64; 2], Error> {
        let state = self.state()?;
        let frozen = state
            .frozen
            .as_ref()
            .and_then(|frozen| frozen.log.as_ref())
            .map_or_default(Log::size);
        Ok([state.log.size(), frozen])
    }

    /// docs/spec/storage/close.md, Target, Steps
    pub fn close(&self) -> Result<(), Error> {
        let maintenance = self.maintenance();
        maintenance.close()?;
        while maintenance.read()?.phase != crate::maintenance::Phase::Closed {
            maintenance.step(STEP)?;
        }
        Ok(())
    }
}
