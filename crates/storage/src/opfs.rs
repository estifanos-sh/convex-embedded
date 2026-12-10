//! The engine's files in the browser: a pool over the OPFS files the worker opened for the store
//! before instantiating the module. The worker opens every name its file list holds
//! (`packages/embedded/src/browser/opfs.ts`), `path` then `path-1`, `path-2`, …, and the pool takes
//! each one the worker registered. The imports below are the worker's whole file surface.

use std::sync::Arc;

use crate::error::StorageError;

unsafe extern "C" {
    fn opfs_get_file(path: *const u8, path_len: usize) -> i32;
    fn opfs_read(handle: i32, buffer: *mut u8, buffer_len: usize, offset: f64) -> i32;
    fn opfs_write(handle: i32, buffer: *const u8, buffer_len: usize, offset: f64) -> i32;
    fn opfs_sync(handle: i32) -> i32;
    fn opfs_truncate(handle: i32, length: usize) -> i32;
    fn opfs_size(handle: i32) -> f64;
}

struct Handle(i32);

/// The largest integer a JavaScript number holds exactly; offsets and sizes cross as numbers.
const SAFE: u64 = (1 << 53) - 1;

#[cold]
#[optimize(size)]
#[inline(never)]
fn failed(what: &str) -> lsm::Error {
    lsm::Error::Io {
        file: "OPFS pool file".to_owned(),
        detail: format!("OPFS {what} failed"),
    }
}

fn offset(at: u64) -> Result<f64, lsm::Error> {
    if at > SAFE {
        return Err(failed("offset"));
    }
    #[expect(clippy::cast_precision_loss, reason = "bounded by 2^53 above")]
    Ok(at as f64)
}

impl lsm::File for Handle {
    fn read(&self, at: u64, buffer: &mut [u8]) -> Result<usize, lsm::Error> {
        let at = offset(at)?;
        // SAFETY: the worker's import copies into this live slice synchronously.
        let read = unsafe { opfs_read(self.0, buffer.as_mut_ptr(), buffer.len(), at) };
        usize::try_from(read).map_err(|_| failed("read"))
    }

    fn write(&self, at: u64, bytes: &[u8]) -> Result<(), lsm::Error> {
        offset(at + bytes.len() as u64)?;
        // SAFETY: the worker's import copies from this live slice synchronously.
        let written = unsafe { opfs_write(self.0, bytes.as_ptr(), bytes.len(), offset(at)?) };
        if usize::try_from(written).ok() != Some(bytes.len()) {
            return Err(failed("write"));
        }
        Ok(())
    }

    /// `FileSystemSyncAccessHandle.flush()` (docs/spec/storage/durability.md, Commit).
    fn sync(&self) -> Result<(), lsm::Error> {
        // SAFETY: the import takes no pointer; the handle came from `opfs_get_file`.
        if unsafe { opfs_sync(self.0) } < 0 {
            return Err(failed("sync"));
        }
        Ok(())
    }

    fn size(&self) -> Result<u64, lsm::Error> {
        // SAFETY: the import takes no pointer; the handle came from `opfs_get_file`.
        let size = unsafe { opfs_size(self.0) };
        if !(0.0..=9_007_199_254_740_991.0).contains(&size) {
            return Err(failed("size"));
        }
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a non-negative number of at most 2^53"
        )]
        Ok(size as u64)
    }

    fn truncate(&self, size: u64) -> Result<(), lsm::Error> {
        let size = usize::try_from(size).map_err(|_| failed("truncate"))?;
        // SAFETY: the import takes no pointer; the handle came from `opfs_get_file`.
        if unsafe { opfs_truncate(self.0, size) } < 0 {
            return Err(failed("truncate"));
        }
        Ok(())
    }
}

/// The pool over every file the worker registered for the store at `path`.
pub(crate) fn pool(path: &str) -> Result<Arc<dyn lsm::Io>, StorageError> {
    let mut slots: Vec<Arc<dyn lsm::File>> = Vec::new();
    loop {
        let name = if slots.is_empty() {
            path.to_owned()
        } else {
            format!("{path}-{}", slots.len())
        };
        // SAFETY: the name is valid for its length for this call; the import copies it.
        let handle = unsafe { opfs_get_file(name.as_ptr(), name.len()) };
        if handle < 0 {
            break;
        }
        slots.push(Arc::new(Handle(handle)));
    }
    if slots.is_empty() {
        return Err(StorageError::Invariant(format!(
            "the worker registered no OPFS file for {path}"
        )));
    }
    let pool = lsm::PoolIo::open(slots).map_err(|error| match error {
        lsm::Error::Corrupt { .. } => StorageError::Layout(error.to_string()),
        other => StorageError::Engine(other),
    })?;
    Ok(Arc::new(pool))
}

/// The file the worker registered under `name` beside the store's pool: an outbox file.
pub(crate) fn file(name: &str) -> Result<Arc<dyn lsm::File>, StorageError> {
    // SAFETY: the name is valid for its length for this call; the import copies it.
    let handle = unsafe { opfs_get_file(name.as_ptr(), name.len()) };
    if handle < 0 {
        return Err(StorageError::Invariant(format!(
            "the worker registered no OPFS file {name}"
        )));
    }
    Ok(Arc::new(Handle(handle)))
}

/// Truncates every file of the store's pool at `path` to nothing, so it opens empty whatever
/// format its bytes were in.
pub(crate) fn wipe(path: &str) -> Result<(), StorageError> {
    let mut slot = 0;
    loop {
        let name = if slot == 0 {
            path.to_owned()
        } else {
            format!("{path}-{slot}")
        };
        // SAFETY: the name is valid for its length for this call; the import copies it.
        let handle = unsafe { opfs_get_file(name.as_ptr(), name.len()) };
        if handle < 0 {
            return Ok(());
        }
        lsm::File::truncate(&Handle(handle), 0).map_err(StorageError::Engine)?;
        slot += 1;
    }
}

/// The files the worker placed and registered by name, which an installed pack's root and sections
/// are: each read by range from its handle.
pub struct Folder;

impl Folder {
    fn handle(file: &str) -> Result<Handle, pack::Error> {
        // SAFETY: the name is valid for its length for this call; the import copies it.
        let handle = unsafe { opfs_get_file(file.as_ptr(), file.len()) };
        if handle < 0 {
            return Err(pack::Error::Incomplete(file.to_owned()));
        }
        Ok(Handle(handle))
    }
}

impl pack::Place for Folder {
    fn read(&self, file: &str) -> Result<Vec<u8>, pack::Error> {
        let handle = Self::handle(file)?;
        let size =
            lsm::File::size(&handle).map_err(|_| pack::Error::Incomplete(file.to_owned()))?;
        let mut bytes = vec![0; usize::try_from(size).map_err(|_| unread(file))?];
        match lsm::File::read(&handle, 0, &mut bytes) {
            Ok(read) if read == bytes.len() => Ok(bytes),
            _ => Err(unread(file)),
        }
    }

    fn size(&self, file: &str) -> Result<u64, pack::Error> {
        lsm::File::size(&Self::handle(file)?).map_err(|_| pack::Error::Incomplete(file.to_owned()))
    }

    fn open(&self, file: &str, size: u64) -> Result<Box<dyn pack::Source>, pack::Error> {
        Ok(Box::new(Placed {
            handle: Self::handle(file)?,
            size,
        }))
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unread(file: &str) -> pack::Error {
    pack::Error::Malformed(format!("the placed file {file}"))
}

struct Placed {
    handle: Handle,
    size: u64,
}

impl pack::Source for Placed {
    fn size(&self) -> Result<u64, pack::Error> {
        Ok(self.size)
    }

    fn lease(&self, at: u64, length: usize) -> Result<pack::Lease, pack::Error> {
        let past = || pack::Error::Malformed("a range past a placed file".to_owned());
        u64::try_from(length)
            .ok()
            .and_then(|length| at.checked_add(length))
            .filter(|end| *end <= self.size)
            .ok_or_else(past)?;
        pack::Lease::filled(length, |bytes| {
            match lsm::File::read(&self.handle, at, bytes) {
                Ok(read) if read == bytes.len() => Ok(()),
                _ => Err(pack::Error::Malformed("a placed file".to_owned())),
            }
        })
    }
}
