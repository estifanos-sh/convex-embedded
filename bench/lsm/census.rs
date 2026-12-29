//! docs/spec/storage/lsm.yaml, Counted: the bench's opens and readings of an engine, part of
//! `crates/lsm` only under its `counters` feature.

use std::sync::Arc;

use super::state::Job;
use super::{Batch, Engine, Kept, Opened, Options, STEP, Transaction};
use crate::log::Journal;
use crate::segment::Segment;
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

/// docs/spec/storage/lsm.yaml, Counted
type Placed = (String, u64, u32, Vec<u8>);

impl Kept {
    /// docs/spec/storage/lsm.yaml, Opened, Journaled, Passed
    pub fn spooled(io: Arc<dyn Io>, name: &str) -> Result<Self, Error> {
        let journal: Arc<dyn Journal> = Arc::new(crate::spool::Spool::open(
            io.as_ref(),
            &format!("{name}.log.spool"),
        )?);
        let options = Options {
            reserved: 1,
            ..Options::default()
        };
        Self::open(io, name, options, &crate::cipher::bench(), &journal)
    }

    #[must_use]
    pub fn cached(&self) -> usize {
        self.engine.cache.bytes()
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

    /// `read` over the running engine, zeros once closed.
    fn counting<T: Default>(&self, read: &dyn Fn(&Opened) -> T) -> Result<T, Error> {
        let mut life = self.life.borrow_mut();
        Ok(life.running()?.map_or_default(|(_, running)| read(running)))
    }

    /// docs/spec/storage/lsm.yaml, Counted
    pub fn tally(&self) -> Result<[u64; 2], Error> {
        self.counting(&|running| {
            let frozen = running.fold.frozen().map(|held| &held.mem);
            let mut tally = [0; 2];
            for mem in std::iter::once(&running.live).chain(frozen) {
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
            tally
        })
    }

    /// docs/spec/storage/close.md, Steps; docs/spec/storage/maintenance.md, Owed
    pub fn closing(&self) -> Result<[u64; 2], Error> {
        self.counting(&|running| {
            let held = running.live.work() + Self::folding(running);
            let owed = running.merges.iter().map(Job::left).sum();
            [held, owed]
        })
    }

    /// docs/spec/storage/lsm.yaml, Counted
    pub fn census(&self) -> Result<[u64; 2], Error> {
        self.counting(&|running| {
            let frozen = running.fold.frozen().map(|held| &held.mem);
            let mut census = [0; 2];
            for mem in std::iter::once(&running.live).chain(frozen) {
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
            census
        })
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
        let bound = self.bound();
        let mut life = self.life.borrow_mut();
        Ok(life.running()?.map_or([0, 1, bound], |(_, running)| {
            let files = &running.files;
            [
                files.segments.len() + running.merges.len() + files.retired.len(),
                Self::levels(running),
                bound,
            ]
        }))
    }

    /// docs/spec/storage/lsm.yaml, Counted
    pub fn blocks(&self) -> Result<Vec<Placed>, Error> {
        let version = self.pin()?;
        version
            .segments
            .iter()
            .flat_map(|segment| (0..segment.blocks()).map(move |number| (segment, number)))
            .map(|(segment, number)| {
                let (at, size, first) = segment.placed(number)?;
                Ok((Segment::name(&self.name, segment.id), at, size, first))
            })
            .collect()
    }

    pub fn logs(&self) -> Result<[u64; 2], Error> {
        self.counting(&|running| {
            let frozen = running.fold.frozen().map_or_default(|held| held.log.size());
            [running.log.size(), frozen]
        })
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
