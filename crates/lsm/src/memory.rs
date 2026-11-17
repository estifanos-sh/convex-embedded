use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::{Error, File, Io};

type Files = Mutex<BTreeMap<String, Bytes>>;

/// Bytes a file's pages hold each.
const PAGE: usize = 64 * 1024;

/// A file's bytes in fixed-size pages: a write allocates only the pages it reaches and never moves
/// what the file holds, and a truncate frees the pages past its end. Every byte past `len` is
/// zero, so a write past the end reads zeros in the gap.
#[derive(Default)]
struct Bytes {
    pages: Vec<Box<[u8]>>,
    len: usize,
}

impl Bytes {
    fn read(&self, at: usize, buffer: &mut [u8]) -> usize {
        if at >= self.len {
            return 0;
        }
        let count = buffer.len().min(self.len - at);
        let mut done = 0;
        while done < count {
            let (page, from) = ((at + done) / PAGE, (at + done) % PAGE);
            let step = (PAGE - from).min(count - done);
            buffer[done..done + step].copy_from_slice(&self.pages[page][from..from + step]);
            done += step;
        }
        count
    }

    fn write(&mut self, at: usize, written: &[u8]) {
        let end = at.saturating_add(written.len());
        self.reach(end);
        let mut done = 0;
        while done < written.len() {
            let (page, from) = ((at + done) / PAGE, (at + done) % PAGE);
            let step = (PAGE - from).min(written.len() - done);
            self.pages[page][from..from + step].copy_from_slice(&written[done..done + step]);
            done += step;
        }
        self.len = self.len.max(end);
    }

    /// Allocates the pages up to `end`.
    fn reach(&mut self, end: usize) {
        while self.pages.len() * PAGE < end {
            self.pages.push(vec![0; PAGE].into_boxed_slice());
        }
    }

    fn truncate(&mut self, size: usize) {
        if size < self.len {
            self.pages.truncate(size.div_ceil(PAGE));
            if let Some(page) = self.pages.last_mut() {
                let from = size % PAGE;
                if from > 0 {
                    page[from..].fill(0);
                }
            }
        } else {
            self.reach(size);
        }
        self.len = size;
    }
}

/// Files in memory, for a store the platform gives no durable storage.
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
        let files = lock(&self.files);
        let bytes = files.get(&self.name).ok_or_else(|| self.missing())?;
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
