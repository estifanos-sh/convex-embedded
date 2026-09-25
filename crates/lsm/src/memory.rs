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
    reads: usize,
    written: usize,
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
}

impl Cut {
    fn keeps(self, index: usize) -> bool {
        match self {
            Self::None => false,
            Self::All => true,
            Self::Prefix(n) => index < n,
            Self::Lost(n) => index != n,
            Self::Kept(n) => index == n,
        }
    }

    /// Every family for a file with `pending` unsynced operations.
    #[must_use]
    pub fn families(pending: usize) -> Vec<Self> {
        let mut out = vec![Self::None, Self::All];
        for n in 0..pending {
            out.extend([Self::Prefix(n), Self::Lost(n), Self::Kept(n)]);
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

    /// Bytes written so far.
    #[must_use]
    pub fn written(&self) -> usize {
        lock(&self.inner).written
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

    /// The files a power cut after the first `at` operations leaves, keeping each file's
    /// unsynced operations as `cut` chooses for it, with the number it had.
    #[must_use]
    pub fn image(&self, at: usize, cut: impl Fn(&str, usize) -> Cut) -> Self {
        let journal = lock(&self.inner);
        let mut synced: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        let mut pending: BTreeMap<String, Vec<Op>> = BTreeMap::new();
        for op in &journal.ops[..at.min(journal.ops.len())] {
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
                reads: 0,
                written: 0,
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
