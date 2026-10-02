use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::{Error, File, Io};

/// Files in memory, with every operation journaled so a test can rebuild what a power cut at any
/// point leaves: each file's synced bytes plus any subset of its later writes. Deletes and
/// creations are metadata the platform applies at once.
#[derive(Default)]
pub struct MemoryIo {
    inner: Arc<Mutex<Journal>>,
}

#[derive(Default)]
struct Journal {
    files: BTreeMap<String, Vec<u8>>,
    ops: Vec<Op>,
    /// Syncs left before every later sync fails; `None` never fails.
    syncs: Option<usize>,
    /// Writes and truncates left before every later one fails; `None` never fails.
    writes: Option<usize>,
    reads: usize,
    read: usize,
    written: usize,
    synced: usize,
}

#[derive(Clone)]
enum Op {
    Create(String),
    Write {
        file: String,
        at: u64,
        bytes: Vec<u8>,
    },
    Truncate {
        file: String,
        size: u64,
    },
    Sync(String),
    Delete(String),
}

/// Which of a file's unsynced operations a cut keeps, by position among them.
#[derive(Clone, Copy, Debug)]
pub enum Cut {
    None,
    All,
    /// The first `n`.
    Prefix(usize),
    /// All but the `n`th.
    Lost(usize),
    /// Only the `n`th.
    Kept(usize),
    /// The first `n`, and the `n`th torn: only the first half of its bytes reach storage.
    Torn(usize),
}

impl Cut {
    fn keeps(self, index: usize) -> bool {
        match self {
            Self::None => false,
            Self::All => true,
            Self::Prefix(n) => index < n,
            Self::Lost(n) => index != n,
            Self::Kept(n) => index == n,
            Self::Torn(n) => index <= n,
        }
    }

    /// Whether the cut tears the operation at `index`.
    fn tears(self, index: usize) -> bool {
        matches!(self, Self::Torn(n) if n == index)
    }

    /// Every family for a file with `pending` unsynced operations.
    #[must_use]
    pub fn families(pending: usize) -> Vec<Self> {
        let mut out = vec![Self::None, Self::All];
        for n in 0..pending {
            out.extend([Self::Prefix(n), Self::Lost(n), Self::Kept(n), Self::Torn(n)]);
        }
        out
    }
}

struct MemoryFile {
    name: String,
    journal: Arc<Mutex<Journal>>,
}

fn lock(journal: &Mutex<Journal>) -> MutexGuard<'_, Journal> {
    journal.lock().unwrap_or_else(PoisonError::into_inner)
}

impl MemoryIo {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// File operations journaled so far.
    #[must_use]
    pub fn operations(&self) -> usize {
        lock(&self.inner).ops.len()
    }

    /// Reads served so far.
    #[must_use]
    pub fn reads(&self) -> usize {
        lock(&self.inner).reads
    }

    /// Bytes read so far.
    #[must_use]
    pub fn read(&self) -> usize {
        lock(&self.inner).read
    }

    /// Bytes written so far.
    #[must_use]
    pub fn written(&self) -> usize {
        lock(&self.inner).written
    }

    /// Syncs served so far.
    #[must_use]
    pub fn synced(&self) -> usize {
        lock(&self.inner).synced
    }

    /// The names of the files that exist.
    #[must_use]
    pub fn names(&self) -> Vec<String> {
        lock(&self.inner).files.keys().cloned().collect()
    }

    /// Every later `sync` after the next `syncs` fails.
    pub fn fail_syncs_after(&self, syncs: usize) {
        lock(&self.inner).syncs = Some(syncs);
    }

    /// Every later write and truncate after the next `writes` fails, as a full disk refuses them.
    pub fn fail_writes_after(&self, writes: usize) {
        lock(&self.inner).writes = Some(writes);
    }

    /// Writes, truncates and syncs succeed again.
    pub fn heal(&self) {
        let mut journal = lock(&self.inner);
        journal.writes = None;
        journal.syncs = None;
    }

    /// The files a power cut after the first `at` operations leaves, keeping each file's
    /// unsynced operations as `cut` chooses for it, with the number it had.
    #[must_use]
    pub fn image(&self, at: usize, cut: impl Fn(&str, usize) -> Cut) -> Self {
        self.image_before(at, usize::MAX, cut)
    }

    /// Syncs journaled in the first `at` operations.
    #[must_use]
    pub fn syncs(&self, at: usize) -> usize {
        let journal = lock(&self.inner);
        journal.ops[..at.min(journal.ops.len())]
            .iter()
            .filter(|op| matches!(op, Op::Sync(_)))
            .count()
    }

    /// The files a power cut after the first `at` operations leaves when only the first `syncs`
    /// syncs reached storage: every write after them is unsynced, and `cut` keeps what it
    /// chooses of each file's. This is storage that loses whole recent flushes, in order or
    /// not, as a drive cache the OS does not empty on `fsync` can.
    #[must_use]
    pub fn image_before(&self, at: usize, syncs: usize, cut: impl Fn(&str, usize) -> Cut) -> Self {
        let journal = lock(&self.inner);
        let mut synced: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        let mut pending: BTreeMap<String, Vec<Op>> = BTreeMap::new();
        let mut kept = 0;
        for op in &journal.ops[..at.min(journal.ops.len())] {
            if matches!(op, Op::Sync(_)) {
                if kept >= syncs {
                    continue;
                }
                kept += 1;
            }
            match op {
                Op::Create(file) => {
                    synced.entry(file.clone()).or_default();
                }
                Op::Write { file, .. } | Op::Truncate { file, .. } => {
                    pending.entry(file.clone()).or_default().push(op.clone());
                }
                Op::Sync(file) => {
                    let bytes = synced.entry(file.clone()).or_default();
                    for op in pending.remove(file).unwrap_or_default() {
                        apply(bytes, &op);
                    }
                }
                Op::Delete(file) => {
                    synced.remove(file);
                    pending.remove(file);
                }
            }
        }
        for (file, ops) in pending {
            let choice = cut(&file, ops.len());
            let bytes = synced.entry(file).or_default();
            for (index, op) in ops.iter().enumerate() {
                if choice.tears(index) {
                    if let Op::Write {
                        file,
                        at,
                        bytes: written,
                    } = op
                    {
                        let half = Op::Write {
                            file: file.clone(),
                            at: *at,
                            bytes: written[..written.len() / 2].to_vec(),
                        };
                        apply(bytes, &half);
                        continue;
                    }
                }
                if choice.keeps(index) {
                    apply(bytes, op);
                }
            }
        }
        Self {
            inner: Arc::new(Mutex::new(Journal {
                files: synced,
                ops: Vec::new(),
                syncs: None,
                writes: None,
                reads: 0,
                read: 0,
                written: 0,
                synced: 0,
            })),
        }
    }

    /// Unsynced operations per file after the first `at` operations.
    #[must_use]
    pub fn pending(&self, at: usize) -> BTreeMap<String, usize> {
        let journal = lock(&self.inner);
        let mut pending: BTreeMap<String, usize> = BTreeMap::new();
        for op in &journal.ops[..at.min(journal.ops.len())] {
            match op {
                Op::Write { file, .. } | Op::Truncate { file, .. } => {
                    *pending.entry(file.clone()).or_default() += 1;
                }
                Op::Sync(file) | Op::Delete(file) => {
                    pending.remove(file);
                }
                Op::Create(_) => {}
            }
        }
        pending
    }
}

fn apply(bytes: &mut Vec<u8>, op: &Op) {
    match op {
        Op::Write {
            at, bytes: written, ..
        } => {
            let at = usize::try_from(*at).unwrap_or(usize::MAX);
            let end = at.saturating_add(written.len());
            if bytes.len() < end {
                bytes.resize(end, 0);
            }
            bytes[at..end].copy_from_slice(written);
        }
        Op::Truncate { size, .. } => {
            bytes.resize(usize::try_from(*size).unwrap_or(usize::MAX), 0);
        }
        Op::Create(_) | Op::Sync(_) | Op::Delete(_) => {}
    }
}

impl Io for MemoryIo {
    fn open(&self, name: &str) -> Result<Arc<dyn File>, Error> {
        let mut journal = lock(&self.inner);
        if !journal.files.contains_key(name) {
            journal.files.insert(name.to_owned(), Vec::new());
            journal.ops.push(Op::Create(name.to_owned()));
        }
        Ok(Arc::new(MemoryFile {
            name: name.to_owned(),
            journal: Arc::clone(&self.inner),
        }))
    }

    fn delete(&self, name: &str) -> Result<(), Error> {
        let mut journal = lock(&self.inner);
        if journal.files.remove(name).is_some() {
            journal.ops.push(Op::Delete(name.to_owned()));
        }
        Ok(())
    }

    fn has(&self, name: &str) -> Result<bool, Error> {
        Ok(lock(&self.inner).files.contains_key(name))
    }

    fn names(&self) -> Result<Vec<String>, Error> {
        Ok(MemoryIo::names(self))
    }
}

impl Journal {
    /// Spends one of the writes left, or refuses the write once none are.
    fn spend(&mut self, file: &str) -> Result<(), Error> {
        match self.writes {
            Some(0) => Err(Error::Io {
                file: file.to_owned(),
                detail: "injected write failure: the disk is full".to_owned(),
            }),
            Some(left) => {
                self.writes = Some(left - 1);
                Ok(())
            }
            None => Ok(()),
        }
    }
}

impl MemoryFile {
    fn missing(&self) -> Error {
        Error::Io {
            file: self.name.clone(),
            detail: "deleted".to_owned(),
        }
    }
}

impl File for MemoryFile {
    fn read(&self, at: u64, buffer: &mut [u8]) -> Result<usize, Error> {
        let mut journal = lock(&self.journal);
        journal.reads += 1;
        journal.read += buffer.len();
        let bytes = journal
            .files
            .get(&self.name)
            .ok_or_else(|| self.missing())?;
        let at = usize::try_from(at).unwrap_or(usize::MAX);
        if at >= bytes.len() {
            return Ok(0);
        }
        let count = buffer.len().min(bytes.len() - at);
        buffer[..count].copy_from_slice(&bytes[at..at + count]);
        Ok(count)
    }

    fn write(&self, at: u64, written: &[u8]) -> Result<(), Error> {
        let mut journal = lock(&self.journal);
        journal.spend(&self.name)?;
        let op = Op::Write {
            file: self.name.clone(),
            at,
            bytes: written.to_vec(),
        };
        let bytes = journal
            .files
            .get_mut(&self.name)
            .ok_or_else(|| self.missing())?;
        apply(bytes, &op);
        journal.written += written.len();
        journal.ops.push(op);
        Ok(())
    }

    fn sync(&self) -> Result<(), Error> {
        let mut journal = lock(&self.journal);
        if let Some(left) = journal.syncs {
            if left == 0 {
                return Err(Error::Io {
                    file: self.name.clone(),
                    detail: "injected sync failure".to_owned(),
                });
            }
            journal.syncs = Some(left - 1);
        }
        journal.synced += 1;
        journal.ops.push(Op::Sync(self.name.clone()));
        Ok(())
    }

    fn size(&self) -> Result<u64, Error> {
        let journal = lock(&self.journal);
        let bytes = journal
            .files
            .get(&self.name)
            .ok_or_else(|| self.missing())?;
        Ok(bytes.len() as u64)
    }

    fn truncate(&self, size: u64) -> Result<(), Error> {
        let mut journal = lock(&self.journal);
        journal.spend(&self.name)?;
        let op = Op::Truncate {
            file: self.name.clone(),
            size,
        };
        let bytes = journal
            .files
            .get_mut(&self.name)
            .ok_or_else(|| self.missing())?;
        apply(bytes, &op);
        journal.ops.push(op);
        Ok(())
    }
}
