//! The engine's files in the browser: a pool over the OPFS files the worker opened for the store
//! before instantiating the module. The worker opens every name the artifact's metadata lists,
//! `path` then `path-1`, `path-2`, …, and the pool takes each one the worker registered.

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
        return Err(StorageError::Unsatisfiable(format!(
            "the worker registered no OPFS file for {path}"
        )));
    }
    let pool = lsm::PoolIo::open(slots).map_err(|error| match error {
        lsm::Error::Corrupt { .. } => {
            StorageError::Layout(format!("{error}; the store was preserved"))
        }
        other => StorageError::Engine(other),
    })?;
    Ok(Arc::new(pool))
}

/// The `length` bytes at `offset` of the ICU data file the worker registered under `name`, read by
/// range from its handle.
pub fn data(name: &str, offset: u64, length: u64) -> Result<Data, pack::Error> {
    // SAFETY: the name is valid for its length for this call; the import copies it.
    let handle = unsafe { opfs_get_file(name.as_ptr(), name.len()) };
    if handle < 0 {
        return Err(pack::Error::Malformed(name.to_owned()));
    }
    let data = Data {
        handle: Handle(handle),
        offset,
        length,
    };
    let held = lsm::File::size(&data.handle).ok();
    if held.is_none_or(|held| offset.checked_add(length).is_none_or(|end| held < end)) {
        return Err(pack::Error::Malformed(name.to_owned()));
    }
    Ok(data)
}

pub struct Data {
    handle: Handle,
    offset: u64,
    length: u64,
}

impl pack::Source for Data {
    fn size(&self) -> Result<u64, pack::Error> {
        Ok(self.length)
    }

    fn lease(&self, at: u64, length: usize) -> Result<pack::Lease, pack::Error> {
        let past = || pack::Error::Malformed("a range past the ICU data file".to_owned());
        u64::try_from(length)
            .ok()
            .and_then(|length| at.checked_add(length))
            .filter(|end| *end <= self.length)
            .ok_or_else(past)?;
        pack::Lease::filled(length, |bytes| {
            match lsm::File::read(&self.handle, self.offset + at, bytes) {
                Ok(read) if read == bytes.len() => Ok(()),
                _ => Err(pack::Error::Malformed("the ICU data file".to_owned())),
            }
        })
    }
}
