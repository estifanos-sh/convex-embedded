//! A file's bytes, kept outside the engine in two append-only arenas of the store's pool,
//! `{name}.blob.0` and `{name}.blob.1`, so no byte of a file passes through the log, a memtable
//! or a merge. An arena holds records `[checksum u32][payload]`, each payload one chunk of a
//! content, [`CHUNK`] bytes but a content's last; the engine holds what names them (its
//! [`crate::keyspace::content::Body`]). A record is written before anything names it and ordered
//! before the commit that does, so a power cut leaves every named record whole, and bytes no
//! entry names (a stage that ended, a torn append, a content let go) are dead until the arena
//! they lie in is cleaned.
//!
//! One arena is active and takes every append. Once the active one's dead bytes weigh as much as
//! its live bytes, it is sealed and the other made active; cleaning then copies each content the
//! sealed one still holds into the active one, a step's bytes at a time, and once none is left
//! and a fence made every copy and release durable, truncates it. So cleaning never copies more
//! than it frees, and the arenas hold at most about twice the live bytes.

use std::sync::Arc;

use crate::guarded::Guarded;

/// The bytes a chunk holds, but a content's last. A read makes one host call a chunk and a write
/// one append, and each holds one chunk while it moves: at 1 MiB a 50 MiB file read in Node in
/// less than half the time it took at 256 KiB, and a cleaning step copies at least one.
pub(crate) const CHUNK: usize = 1024 * 1024;
/// A record's checksum, before its payload.
pub(crate) const SUM: usize = 4;
const HEADER: u64 = SUM as u64;
/// The bytes a whole chunk's record spans.
const STRIDE: u64 = HEADER + CHUNK as u64;

/// Where a content's records lie in its arena: runs of records one after another, each its
/// first record's offset and how many there are, and how many records the runs up to and with
/// each hold, which finds the run of a chunk by search.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Runs {
    runs: Vec<(u64, u32)>,
    ends: Vec<u32>,
}

impl Runs {
    pub(crate) fn new(runs: Vec<(u64, u32)>) -> Self {
        let ends = runs
            .iter()
            .scan(0u32, |held, (_, count)| {
                *held += count;
                Some(*held)
            })
            .collect();
        Self { runs, ends }
    }

    pub(crate) fn runs(&self) -> &[(u64, u32)] {
        &self.runs
    }

    /// Adds the record at `at`, after every one already held.
    pub(crate) fn push(&mut self, at: u64) {
        if let (Some((start, count)), Some(end)) = (self.runs.last_mut(), self.ends.last_mut()) {
            if *start + u64::from(*count) * STRIDE == at {
                *count += 1;
                *end += 1;
                return;
            }
        }
        let held = self.count();
        self.runs.push((at, 1));
        self.ends.push(held + 1);
    }

    /// How many records it holds.
    pub(crate) fn count(&self) -> u32 {
        self.ends.last().copied().unwrap_or(0)
    }

    /// The offset of the record of chunk `index`.
    pub(crate) fn at(&self, index: u32) -> Option<u64> {
        let run = self.ends.partition_point(|&end| end <= index);
        let &(start, _) = self.runs.get(run)?;
        let before = run.checked_sub(1).map_or(0, |run| self.ends[run]);
        Some(start + u64::from(index - before) * STRIDE)
    }
}

/// Records cleaning is copying out of the sealed arena: a content's (its id and the body it had)
/// or an open stage's (its handle, and its records as a body of whole chunks), and the records
/// copied so far.
pub(crate) struct Moving {
    pub(crate) stage: Option<u64>,
    pub(crate) content: u64,
    pub(crate) body: crate::keyspace::content::Body,
    pub(crate) runs: Runs,
}

/// Where cleaning stands.
#[derive(Default)]
pub(crate) enum Phase {
    /// The sealed arena is empty.
    #[default]
    Rest,
    /// The sealed arena still holds bytes: cleaning copies each content it holds past `after`,
    /// then the records of each stage still appending to it.
    Sealed { after: u64, moving: Option<Moving> },
}

/// Cleaning's state machine, and what wakes it.
#[derive(Default)]
pub(crate) struct Cleaning {
    /// Whether the active arena may have dead bytes to weigh: something was let go or dropped
    /// since the last look.
    pub(crate) check: bool,
    /// Whether a step was handed out and has not run: at most one is outstanding.
    pub(crate) stepping: bool,
    pub(crate) phase: Phase,
}

impl Cleaning {
    /// Whether a step has work: a look to take, or cleaning under way.
    pub(crate) const fn due(&self) -> bool {
        self.check || matches!(self.phase, Phase::Sealed { .. })
    }
}

/// The two arenas, the offset each one's next record goes at, and the buffer a read checks a
/// record in.
pub(crate) struct Arenas {
    files: [Arc<dyn lsm::File>; 2],
    ends: Guarded<[u64; 2]>,
    scratch: Guarded<Vec<u8>>,
    pub(crate) cleaning: Guarded<Cleaning>,
}

impl Arenas {
    /// The arenas of the store `name` in `io`. Each takes its next record at its end, past any
    /// torn record a crash left, which is dead bytes like any other; the first look weighs them.
    pub(crate) fn open(io: &dyn lsm::Io, name: &str) -> Result<Self, lsm::Error> {
        let files = [
            io.open(&format!("{name}.blob.0"))?,
            io.open(&format!("{name}.blob.1"))?,
        ];
        let ends = [files[0].size()?, files[1].size()?];
        Ok(Self {
            files,
            ends: Guarded::new(ends),
            scratch: Guarded::new(Vec::new()),
            cleaning: Guarded::new(Cleaning {
                check: true,
                ..Cleaning::default()
            }),
        })
    }

    /// The bytes the records of a content of `size` bytes span.
    pub(crate) const fn bytes(size: u64) -> u64 {
        size + size.div_ceil(CHUNK as u64) * HEADER
    }

    /// The bytes chunk `index` of a content of `size` bytes holds.
    pub(crate) fn chunk(size: u64, index: u32) -> u64 {
        size.saturating_sub(u64::from(index) * CHUNK as u64)
            .min(CHUNK as u64)
    }

    /// Where `arena`'s next record goes.
    pub(crate) fn end(&self, arena: u8) -> u64 {
        self.ends.lock()[usize::from(arena)]
    }

    /// Appends `payload` to `arena` as one record; answers its offset.
    pub(crate) fn append(&self, arena: u8, payload: &[u8]) -> Result<u64, lsm::Error> {
        let mut ends = self.ends.lock();
        let at = ends[usize::from(arena)];
        let file = &self.files[usize::from(arena)];
        file.write(at, &lsm::checksum(payload).to_le_bytes())?;
        file.write(at + HEADER, payload)?;
        ends[usize::from(arena)] = at + HEADER + payload.len() as u64;
        Ok(at)
    }

    /// Hands the `len` bytes of the record at `at` of `arena` to `visit`, once its checksum holds.
    pub(crate) fn read(
        &self,
        arena: u8,
        at: u64,
        len: u64,
        visit: &mut dyn FnMut(&[u8]),
    ) -> Result<(), lsm::Error> {
        let mut scratch = self.scratch.lock();
        let len = usize::try_from(len + HEADER).map_err(|_| lsm::Error::Corrupt {
            what: "a file record",
            detail: "it is longer than memory".to_owned(),
        })?;
        scratch.resize(len, 0);
        let read = self.files[usize::from(arena)].read(at, &mut scratch)?;
        if !Self::holds(&scratch, read) {
            return Err(Self::corrupt(at));
        }
        visit(&scratch[SUM..]);
        Ok(())
    }

    /// Appends the `len` bytes of the record at `at` of `arena` to `out`, once its checksum
    /// holds, read in place: the checksum lands in the four bytes `out` ends with, which are held
    /// aside meanwhile, so the payload is never copied. An `out` shorter than that is read
    /// through the scratch buffer.
    pub(crate) fn read_into(
        &self,
        arena: u8,
        at: u64,
        len: u64,
        out: &mut Vec<u8>,
    ) -> Result<(), lsm::Error> {
        let start = out.len();
        if start < SUM {
            return self.read(arena, at, len, &mut |payload| {
                out.extend_from_slice(payload);
            });
        }
        let len = usize::try_from(len).map_err(|_| lsm::Error::Corrupt {
            what: "a file record",
            detail: "it is longer than memory".to_owned(),
        })?;
        let mut held = [0; SUM];
        held.copy_from_slice(&out[start - SUM..start]);
        out.resize(start + len, 0);
        let record = &mut out[start - SUM..];
        let read = self.files[usize::from(arena)].read(at, record)?;
        let holds = Self::holds(record, read);
        record[..SUM].copy_from_slice(&held);
        if !holds {
            out.truncate(start);
            return Err(Self::corrupt(at));
        }
        Ok(())
    }

    /// Whether `record`, `read` bytes of which the file gave, is whole and its checksum holds.
    fn holds(record: &[u8], read: usize) -> bool {
        let (sum, payload) = record.split_at(SUM);
        let held = <[u8; 4]>::try_from(sum).map(u32::from_le_bytes).ok();
        read == record.len() && held == Some(lsm::checksum(payload))
    }

    #[cold]
    #[inline(never)]
    fn corrupt(at: u64) -> lsm::Error {
        lsm::Error::Corrupt {
            what: "a file record",
            detail: format!("its checksum at {at} does not hold"),
        }
    }

    /// Orders every record appended to `arena` before every later write, on any file: a commit
    /// that names them follows it.
    pub(crate) fn order(&self, arena: u8) -> Result<(), lsm::Error> {
        self.files[usize::from(arena)]
            .order()
            .map_err(|_| lsm::Error::Indeterminate)
    }

    /// Makes every record appended to `arena` durable.
    pub(crate) fn sync(&self, arena: u8) -> Result<(), lsm::Error> {
        self.files[usize::from(arena)]
            .sync()
            .map_err(|_| lsm::Error::Indeterminate)
    }

    /// Empties `arena`, which nothing durable names any more.
    pub(crate) fn truncate(&self, arena: u8) -> Result<(), lsm::Error> {
        let mut ends = self.ends.lock();
        self.files[usize::from(arena)].truncate(0)?;
        ends[usize::from(arena)] = 0;
        Ok(())
    }
}
