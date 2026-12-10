//! A file's bytes, kept outside the engine in two append-only arenas of the store's pool,
//! `{name}.blob.0` and `{name}.blob.1`, so no byte of a file passes through the log, a memtable
//! or a merge. An arena holds records `[nonce 12][payload][tag 16]`, each payload one chunk of a
//! content, [`CHUNK`] bytes but a content's last, sealed under the store's key with its arena and
//! offset its additional data (docs/spec/storage/cipher.md, Units); the engine holds what names them (its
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

use lsm::{Cipher, Data, Kind, NONCE, TAG};

use crate::guarded::Guarded;

/// The bytes a chunk holds, but a content's last. A read makes one host call a chunk and a write
/// one append, and each holds one chunk while it moves: at 1 MiB a 50 MiB file read in Node in
/// less than half the time it took at 256 KiB, and a cleaning step copies at least one.
pub(crate) const CHUNK: usize = 1024 * 1024;
/// A record's nonce, before its payload.
pub(crate) const ROOM: usize = NONCE;
/// The bytes a record spans beside its payload: its nonce and its tag.
const SEALED: usize = NONCE + TAG;
/// The bytes a whole chunk's record spans.
const STRIDE: u64 = (SEALED + CHUNK) as u64;
/// The bytes an append seals and writes at once, so it holds no copy of a chunk.
const PIECE: usize = 64 * 1024;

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
        if let (Some((start, count)), Some(end)) = (self.runs.last_mut(), self.ends.last_mut())
            && *start + u64::from(*count) * STRIDE == at
        {
            *count += 1;
            *end += 1;
            return;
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
        let before = run.checked_sub(1).map_or_default(|run| self.ends[run]);
        Some(start + u64::from(index - before) * STRIDE)
    }
}

/// Records cleaning is copying out of the sealed arena: a content's (its id and the body it had)
/// or an open stage's (its handle, and its records as a body of whole chunks), and the records
/// copied so far.
pub(crate) struct Relocation {
    pub(crate) stage: Option<u64>,
    pub(crate) content: u64,
    pub(crate) body: crate::keyspace::content::Body,
    pub(crate) runs: Runs,
}

/// Where cleaning stands.
pub(crate) enum Phase {
    /// The sealed arena is empty.
    Rest,
    /// The sealed arena still holds bytes: cleaning copies each content it holds past `after`,
    /// then the records of each stage still appending to it.
    Sealed {
        after: u64,
        moving: Option<Relocation>,
    },
}

/// docs/spec/storage/maintenance.md, Machine
enum Hand {
    Rest(Phase),
    Handed(Phase),
    /// A step runs and holds the phase, so no commit it makes wakes the machine into it.
    Taken,
}

/// Cleaning's state machine, and what wakes it.
pub(crate) struct Cleaner {
    /// Whether the active arena may have dead bytes to weigh: something was let go or dropped
    /// since the last look.
    pub(crate) check: bool,
    hand: Hand,
}

impl Cleaner {
    /// docs/spec/storage/maintenance.md, Machine
    pub(crate) fn hand(&mut self, wake: lsm::Wake) -> bool {
        let check = self.check;
        let due = |phase: &Phase| check || matches!(phase, Phase::Sealed { .. });
        match &mut self.hand {
            Hand::Rest(phase) if due(phase) => {
                let phase = std::mem::replace(phase, Phase::Rest);
                self.hand = Hand::Handed(phase);
                true
            }
            Hand::Handed(phase) => wake == lsm::Wake::Idle && due(phase),
            Hand::Rest(_) | Hand::Taken => false,
        }
    }

    /// The phase, taken by the step that runs it, or nothing while another step holds it.
    pub(crate) fn take(&mut self) -> Option<Phase> {
        match std::mem::replace(&mut self.hand, Hand::Taken) {
            Hand::Rest(phase) | Hand::Handed(phase) => Some(phase),
            Hand::Taken => None,
        }
    }

    pub(crate) fn ran(&mut self, phase: Phase) {
        self.hand = Hand::Rest(phase);
    }
}

/// The two arenas, the offset each one's next record goes at, the buffer a read opens a record
/// in, and the one an append seals a piece in.
pub(crate) struct Arenas {
    files: [Arc<dyn lsm::File>; 2],
    ends: Guarded<[u64; 2]>,
    scratch: Guarded<Vec<u8>>,
    piece: Guarded<Vec<u8>>,
    cipher: Arc<Cipher>,
    pub(crate) cleaning: Guarded<Cleaner>,
}

impl Arenas {
    /// The arenas of the store `name` in `io`. Each takes its next record at its end, past any
    /// torn record a crash left, which is dead bytes like any other; the first look weighs them.
    pub(crate) fn open(
        io: &dyn lsm::Io,
        name: &str,
        cipher: &Arc<Cipher>,
    ) -> Result<Self, lsm::Error> {
        let files = [
            io.open(&format!("{name}.blob.0"))?,
            io.open(&format!("{name}.blob.1"))?,
        ];
        let ends = [files[0].size()?, files[1].size()?];
        Ok(Self {
            files,
            ends: Guarded::new(ends),
            scratch: Guarded::new(Vec::new()),
            piece: Guarded::new(Vec::new()),
            cipher: Arc::clone(cipher),
            cleaning: Guarded::new(Cleaner {
                check: true,
                hand: Hand::Rest(Phase::Rest),
            }),
        })
    }

    /// The bytes the records of a content of `size` bytes span.
    pub(crate) const fn bytes(size: u64) -> u64 {
        size + size.div_ceil(CHUNK as u64) * SEALED as u64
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

    fn data(&self, arena: u8, at: u64) -> Data {
        Data::new(
            Kind::Arena,
            self.cipher.store(),
            &[&[arena], &at.to_le_bytes()],
        )
    }

    /// Appends `payload` to `arena` as one record, sealed a piece at a time; answers its offset.
    pub(crate) fn append(&self, arena: u8, payload: &[u8]) -> Result<u64, lsm::Error> {
        let mut ends = self.ends.lock();
        let at = ends[usize::from(arena)];
        let file = &self.files[usize::from(arena)];
        let nonce = self.cipher.nonce();
        let mut stream = self.cipher.stream(&self.data(arena, at), &nonce);
        file.write(at, &nonce)?;
        let mut piece = self.piece.lock();
        let mut written = at + ROOM as u64;
        for part in payload.chunks(PIECE) {
            piece.clear();
            piece.extend_from_slice(part);
            stream.seal(&self.cipher, &mut piece);
            file.write(written, &piece)?;
            written += part.len() as u64;
        }
        file.write(written, &stream.finish())?;
        ends[usize::from(arena)] = written + TAG as u64;
        Ok(at)
    }

    /// Hands the `len` bytes of the record at `at` of `arena` to `visit`, once its tag holds.
    pub(crate) fn read(
        &self,
        arena: u8,
        at: u64,
        len: u64,
        visit: &mut dyn FnMut(&[u8]),
    ) -> Result<(), lsm::Error> {
        let mut scratch = self.scratch.lock();
        let len = usize::try_from(len).map_err(|_| Self::long())?;
        scratch.resize(len + SEALED, 0);
        let read = self.files[usize::from(arena)].read(at, &mut scratch)?;
        if !self.holds(arena, at, &mut scratch, read) {
            return Err(Self::corrupt(at));
        }
        visit(&scratch[ROOM..ROOM + len]);
        Ok(())
    }

    /// Appends the `len` bytes of the record at `at` of `arena` to `out`, once its tag holds,
    /// opened in place: the nonce lands in the [`ROOM`] bytes `out` ends with, which are held
    /// aside meanwhile, and the tag past its end, so the payload is never copied. An `out` shorter
    /// than that lends what it ends with and the payload opens past its end, then moves down
    /// within `out`: the outbox reads a kept file's chunks behind an 8-byte frame, and a second
    /// buffer of a chunk would double what a keep holds.
    pub(crate) fn read_into(
        &self,
        arena: u8,
        at: u64,
        len: u64,
        out: &mut Vec<u8>,
    ) -> Result<(), lsm::Error> {
        let start = out.len();
        let len = usize::try_from(len).map_err(|_| Self::long())?;
        let lent = start.min(ROOM);
        let past = ROOM - lent;
        let mut held = [0; ROOM];
        held[..lent].copy_from_slice(&out[start - lent..start]);
        out.resize(start + past + len + TAG, 0);
        let record = &mut out[start - lent..];
        let read = self.files[usize::from(arena)].read(at, record)?;
        let holds = self.holds(arena, at, record, read);
        record[..lent].copy_from_slice(&held[..lent]);
        if holds && past > 0 {
            out.copy_within(start + past..start + past + len, start);
        }
        out.truncate(start + if holds { len } else { 0 });
        if !holds {
            return Err(Self::corrupt(at));
        }
        Ok(())
    }

    /// Whether `record`, `read` bytes of which the file gave, is whole and opens, opened in place.
    fn holds(&self, arena: u8, at: u64, record: &mut [u8], read: usize) -> bool {
        let whole = read == record.len();
        let Some((nonce, rest)) = record.split_first_chunk_mut::<NONCE>() else {
            return false;
        };
        let Some((payload, tag)) = rest.split_at_mut_checked(rest.len().saturating_sub(TAG)) else {
            return false;
        };
        whole && self.cipher.open(&self.data(arena, at), nonce, payload, tag)
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn long() -> lsm::Error {
        lsm::Error::Corrupt {
            what: "a file record",
            detail: "it is longer than memory".to_owned(),
        }
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn corrupt(at: u64) -> lsm::Error {
        lsm::Error::Corrupt {
            what: "a file record",
            detail: format!("its tag at {at} does not hold"),
        }
    }

    /// Orders every record appended to `arena` before every later write, on any file: a commit
    /// that names them follows it.
    pub(crate) fn order(&self, arena: u8) -> Result<(), lsm::Error> {
        self.files[usize::from(arena)]
            .order()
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
