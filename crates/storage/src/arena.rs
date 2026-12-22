//! docs/spec/storage/cipher.md, Units
//! docs/spec/storage/arenas.md, Clean, Bounded, Truncate

use std::sync::Arc;

use lsm::{Cipher, Data, Kind, NONCE, TAG};

use crate::guarded::Guarded;

pub(crate) const CHUNK: usize = 1024 * 1024;
pub(crate) const ROOM: usize = NONCE;
const SEALED: usize = NONCE + TAG;
const STRIDE: u64 = (SEALED + CHUNK) as u64;
const PIECE: usize = 64 * 1024;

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

    pub(crate) fn count(&self) -> u32 {
        self.ends.last().copied().unwrap_or(0)
    }

    pub(crate) fn at(&self, index: u32) -> Option<u64> {
        let run = self.ends.partition_point(|&end| end <= index);
        let &(start, _) = self.runs.get(run)?;
        let before = run.checked_sub(1).map_or_default(|run| self.ends[run]);
        Some(start + u64::from(index - before) * STRIDE)
    }
}

pub(crate) struct Relocation {
    pub(crate) stage: Option<u64>,
    pub(crate) content: u64,
    pub(crate) body: crate::keyspace::content::Body,
    pub(crate) runs: Runs,
}

pub(crate) enum Phase {
    Rest,
    Sealed {
        after: u64,
        moving: Option<Relocation>,
    },
}

/// docs/spec/storage/maintenance.md, Machine
enum Hand {
    Rest(Phase),
    Handed(Phase),
    Taken,
}

pub(crate) struct Cleaner {
    /// docs/spec/storage/arenas.md, Untimed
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
            Hand::Handed(phase) => wake != lsm::Wake::Commit && due(phase),
            Hand::Rest(_) | Hand::Taken => false,
        }
    }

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

pub(crate) struct Arenas {
    files: [Arc<dyn lsm::File>; 2],
    ends: Guarded<[u64; 2]>,
    scratch: Guarded<Vec<u8>>,
    piece: Guarded<Vec<u8>>,
    cipher: Arc<Cipher>,
    pub(crate) cleaning: Guarded<Cleaner>,
}

impl Arenas {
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

    pub(crate) const fn bytes(size: u64) -> u64 {
        size + size.div_ceil(CHUNK as u64) * SEALED as u64
    }

    pub(crate) fn chunk(size: u64, index: u32) -> u64 {
        size.saturating_sub(u64::from(index) * CHUNK as u64)
            .min(CHUNK as u64)
    }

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

    pub(crate) fn order(&self, arena: u8) -> Result<(), lsm::Error> {
        self.files[usize::from(arena)]
            .order()
            .map_err(|_| lsm::Error::Indeterminate)
    }

    pub(crate) fn truncate(&self, arena: u8) -> Result<(), lsm::Error> {
        let mut ends = self.ends.lock();
        self.files[usize::from(arena)].truncate(0)?;
        ends[usize::from(arena)] = 0;
        Ok(())
    }
}
