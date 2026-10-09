use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::{Error, File, Io};

type Files = Mutex<BTreeMap<String, Vec<u8>>>;

/// Files in memory, for a store the platform gives no durable storage.
#[derive(Default)]
pub struct MemoryIo {
    files: Arc<Files>,
}

struct MemoryFile {
    name: String,
    files: Arc<Files>,
}

fn lock(files: &Files) -> MutexGuard<'_, BTreeMap<String, Vec<u8>>> {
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
        let at = usize::try_from(at).unwrap_or(usize::MAX);
        if at >= bytes.len() {
            return Ok(0);
        }
        let count = buffer.len().min(bytes.len() - at);
        buffer[..count].copy_from_slice(&bytes[at..at + count]);
        Ok(count)
    }

    fn write(&self, at: u64, written: &[u8]) -> Result<(), Error> {
        let mut files = lock(&self.files);
        let bytes = files.get_mut(&self.name).ok_or_else(|| self.missing())?;
        let at = usize::try_from(at).unwrap_or(usize::MAX);
        let end = at.saturating_add(written.len());
        if bytes.len() < end {
            bytes.resize(end, 0);
        }
        bytes[at..end].copy_from_slice(written);
        Ok(())
    }

    fn sync(&self) -> Result<(), Error> {
        Ok(())
    }

    fn size(&self) -> Result<u64, Error> {
        let files = lock(&self.files);
        let bytes = files.get(&self.name).ok_or_else(|| self.missing())?;
        Ok(bytes.len() as u64)
    }

    fn truncate(&self, size: u64) -> Result<(), Error> {
        let mut files = lock(&self.files);
        let bytes = files.get_mut(&self.name).ok_or_else(|| self.missing())?;
        bytes.resize(usize::try_from(size).unwrap_or(usize::MAX), 0);
        Ok(())
    }
}
