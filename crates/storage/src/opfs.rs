//! docs/spec/storage/layout.md, Pool, Beside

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

const SAFE: u64 = (1 << 53) - 1;

/// docs/spec/errors/codes.yaml, Storage
const FULL: i32 = -2;

#[cold]
#[optimize(size)]
#[inline(never)]
fn failed(what: &str) -> lsm::Error {
    lsm::Error::Io {
        file: "OPFS pool file".to_owned(),
        detail: format!("OPFS {what} failed"),
    }
}

/// docs/spec/errors/codes.yaml, Storage
#[cold]
#[optimize(size)]
#[inline(never)]
fn refused(what: &str, answer: i32) -> lsm::Error {
    if answer != FULL {
        return failed(what);
    }
    lsm::Error::Full {
        file: "OPFS pool file".to_owned(),
        detail: format!("OPFS {what} exceeded the origin's quota"),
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
        // SAFETY: docs/spec/storage/opfs.md, Written
        let read = unsafe { opfs_read(self.0, buffer.as_mut_ptr(), buffer.len(), at) };
        usize::try_from(read).map_err(|_| failed("read"))
    }

    fn write(&self, at: u64, bytes: &[u8]) -> Result<(), lsm::Error> {
        offset(at + bytes.len() as u64)?;
        // SAFETY: docs/spec/storage/opfs.md, Written
        let written = unsafe { opfs_write(self.0, bytes.as_ptr(), bytes.len(), offset(at)?) };
        if usize::try_from(written).ok() != Some(bytes.len()) {
            return Err(refused("write", written));
        }
        Ok(())
    }

    /// docs/spec/storage/durability.md, Commit
    fn sync(&self) -> Result<(), lsm::Error> {
        // SAFETY: docs/spec/storage/opfs.md, Written
        let synced = unsafe { opfs_sync(self.0) };
        if synced < 0 {
            return Err(refused("sync", synced));
        }
        Ok(())
    }

    fn size(&self) -> Result<u64, lsm::Error> {
        // SAFETY: docs/spec/storage/opfs.md, Written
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
        // SAFETY: docs/spec/storage/opfs.md, Written
        let truncated = unsafe { opfs_truncate(self.0, size) };
        if truncated < 0 {
            return Err(refused("truncate", truncated));
        }
        Ok(())
    }
}

pub(crate) fn pool(path: &str) -> Result<Arc<dyn lsm::Io>, StorageError> {
    let slots = crate::driver::Driver::slots(path)
        .map(|name| file(&name))
        .collect::<Result<Vec<_>, _>>()?;
    let pool = lsm::PoolIo::open(slots).map_err(|error| match error {
        lsm::Error::Corrupt { .. } => StorageError::Layout(error.to_string()),
        other => StorageError::Engine(other),
    })?;
    Ok(Arc::new(pool))
}

pub(crate) fn file(name: &str) -> Result<Arc<dyn lsm::File>, StorageError> {
    // SAFETY: docs/spec/storage/opfs.md, Written
    let handle = unsafe { opfs_get_file(name.as_ptr(), name.len()) };
    if handle < 0 {
        return Err(StorageError::Invariant(format!(
            "the worker registered no OPFS file {name}"
        )));
    }
    Ok(Arc::new(Handle(handle)))
}

/// docs/spec/storage/opfs.md, Reset
pub(crate) fn empty(files: impl Iterator<Item = String>) -> Result<(), StorageError> {
    for name in files {
        lsm::File::truncate(file(&name)?.as_ref(), 0).map_err(StorageError::Engine)?;
    }
    Ok(())
}

pub struct Folder;

impl Folder {
    fn handle(file: &str) -> Result<Handle, pack::Error> {
        // SAFETY: docs/spec/storage/opfs.md, Written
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
