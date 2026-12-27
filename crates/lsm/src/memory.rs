use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::{Error, File, Io};

type Files = Mutex<BTreeMap<String, Bytes>>;

/// docs/spec/storage/lsm.yaml, Filed
const PAGE: usize = 64 * 1024;

/// docs/spec/storage/lsm.yaml, Filed
#[derive(Default)]
struct Bytes {
    pages: Vec<Vec<u8>>,
    len: usize,
}

impl Bytes {
    /// Visits each page's piece of the `count` bytes at `at`, with its range among them.
    fn pieces(&mut self, at: usize, count: usize, visit: &mut dyn FnMut(&mut [u8], Range<usize>)) {
        let first = at / PAGE;
        for (page, held) in (first..).zip(&mut self.pages[first..(at + count).div_ceil(PAGE)]) {
            let start = page * PAGE;
            let (low, high) = (at.max(start), (at + count).min(start + PAGE));
            visit(&mut held[low - start..high - start], low - at..high - at);
        }
    }

    fn read(&mut self, at: usize, buffer: &mut [u8]) -> usize {
        let from = at.min(self.len);
        let count = buffer.len().min(self.len - from);
        self.pieces(from, count, &mut |held, out| {
            buffer[out].copy_from_slice(held);
        });
        count
    }

    fn write(&mut self, at: usize, written: &[u8]) {
        let end = at.saturating_add(written.len());
        self.reach(end);
        self.pieces(at, written.len(), &mut |held, from| {
            held.copy_from_slice(&written[from]);
        });
        self.len = self.len.max(end);
    }

    /// docs/spec/storage/lsm.yaml, Filed
    fn reach(&mut self, end: usize) {
        // Past one page this is a whole page, so every page added after the first is whole.
        let size = end.min(PAGE).next_power_of_two();
        if let Some(first) = self.pages.first_mut() {
            first.resize(first.len().max(size), 0);
        }
        let pages = self.pages.len().max(end.div_ceil(PAGE));
        self.pages.resize_with(pages, || vec![0; size]);
    }

    fn truncate(&mut self, size: usize) {
        self.reach(size);
        self.pages.truncate(size.div_ceil(PAGE));
        let before = self.pages.len().saturating_sub(1) * PAGE;
        // Bytes past the end stay zero, so a later extension reads zeros.
        if let Some(last) = self.pages.last_mut() {
            last[size - before..].fill(0);
        }
        self.len = size;
    }
}

/// docs/spec/storage/lsm.yaml, Filed
#[derive(Default)]
pub struct MemoryIo {
    files: Arc<Files>,
}

struct MemoryFile {
    name: String,
    files: Arc<Files>,
}

fn lock(files: &Files) -> MutexGuard<'_, BTreeMap<String, Bytes>> {
    files.lock().unwrap_or_else(PoisonError::into_inner)
}

impl MemoryIo {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl Io for MemoryIo {
    fn open(&self, name: &str) -> Result<Arc<dyn File>, Error> {
        lock(&self.files).entry(name.to_owned()).or_default();
        Ok(Arc::new(MemoryFile {
            name: name.to_owned(),
            files: Arc::clone(&self.files),
        }))
    }

    fn delete(&self, name: &str) -> Result<(), Error> {
        lock(&self.files).remove(name);
        Ok(())
    }

    fn has(&self, name: &str) -> Result<bool, Error> {
        Ok(lock(&self.files).contains_key(name))
    }

    fn names(&self) -> Result<Vec<String>, Error> {
        Ok(lock(&self.files).keys().cloned().collect())
    }
}

impl MemoryFile {
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn missing(&self) -> Error {
        Error::Io {
            file: self.name.clone(),
            detail: "deleted".to_owned(),
        }
    }
}

impl File for MemoryFile {
    fn read(&self, at: u64, buffer: &mut [u8]) -> Result<usize, Error> {
        let mut files = lock(&self.files);
        let bytes = files.get_mut(&self.name).ok_or_else(|| self.missing())?;
        Ok(bytes.read(usize::try_from(at).unwrap_or(usize::MAX), buffer))
    }

    fn write(&self, at: u64, written: &[u8]) -> Result<(), Error> {
        let mut files = lock(&self.files);
        let bytes = files.get_mut(&self.name).ok_or_else(|| self.missing())?;
        bytes.write(usize::try_from(at).unwrap_or(usize::MAX), written);
        Ok(())
    }

    fn sync(&self) -> Result<(), Error> {
        Ok(())
    }

    fn size(&self) -> Result<u64, Error> {
        let files = lock(&self.files);
        let bytes = files.get(&self.name).ok_or_else(|| self.missing())?;
        Ok(bytes.len as u64)
    }

    fn truncate(&self, size: u64) -> Result<(), Error> {
        let mut files = lock(&self.files);
        let bytes = files.get_mut(&self.name).ok_or_else(|| self.missing())?;
        bytes.truncate(usize::try_from(size).unwrap_or(usize::MAX));
        Ok(())
    }
}
