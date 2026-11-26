//! The bench's C ABI over one engine on a pool of OPFS sync access handles the worker
//! opened before instantiating the module. Results land in one buffer the worker reads through
//! `lsm_result`; every call answers 0 or a negative code.

use std::ops::{Bound, ControlFlow};
use std::sync::{Arc, Mutex, PoisonError};

use lsm::{Engine, Error, File, Next, Options, Order, PoolIo, Wake};

#[link(wasm_import_module = "env")]
unsafe extern "C" {
    fn opfs_read(handle: u32, buffer: *mut u8, length: usize, at: f64) -> i32;
    fn opfs_write(handle: u32, buffer: *const u8, length: usize, at: f64) -> i32;
    fn opfs_sync(handle: u32) -> i32;
    fn opfs_size(handle: u32) -> f64;
    fn opfs_truncate(handle: u32, size: f64) -> i32;
}

struct Handle(u32);

/// The largest integer a JavaScript number holds exactly; OPFS offsets and sizes cross as numbers.
const SAFE: u64 = (1 << 53) - 1;

fn number(value: u64) -> Result<f64, Error> {
    if value > SAFE {
        return Err(failed("offset"));
    }
    #[expect(clippy::cast_precision_loss, reason = "bounded by 2^53 above")]
    Ok(value as f64)
}

fn integer(value: f64) -> Result<u64, Error> {
    if !(0.0..=9_007_199_254_740_991.0).contains(&value) {
        return Err(failed("size"));
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a non-negative number of at most 2^53"
    )]
    Ok(value as u64)
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn failed(what: &str) -> Error {
    Error::Io {
        file: "pool slot".to_owned(),
        detail: format!("OPFS {what} failed"),
    }
}

impl File for Handle {
    fn read(&self, at: u64, buffer: &mut [u8]) -> Result<usize, Error> {
        let at = number(at)?;
        // SAFETY: the worker's import copies into this live slice synchronously.
        let read = unsafe { opfs_read(self.0, buffer.as_mut_ptr(), buffer.len(), at) };
        usize::try_from(read).map_err(|_| failed("read"))
    }

    fn write(&self, at: u64, bytes: &[u8]) -> Result<(), Error> {
        let at = number(at)?;
        // SAFETY: the worker's import copies from this live slice synchronously.
        let written = unsafe { opfs_write(self.0, bytes.as_ptr(), bytes.len(), at) };
        if usize::try_from(written).ok() == Some(bytes.len()) {
            Ok(())
        } else {
            Err(failed("write"))
        }
    }

    fn sync(&self) -> Result<(), Error> {
        // SAFETY: takes no pointer.
        if unsafe { opfs_sync(self.0) } < 0 {
            Err(failed("flush"))
        } else {
            Ok(())
        }
    }

    fn size(&self) -> Result<u64, Error> {
        // SAFETY: takes no pointer.
        integer(unsafe { opfs_size(self.0) })
    }

    fn truncate(&self, size: u64) -> Result<(), Error> {
        let size = number(size)?;
        // SAFETY: takes no pointer.
        if unsafe { opfs_truncate(self.0, size) } < 0 {
            Err(failed("truncate"))
        } else {
            Ok(())
        }
    }
}

struct Entry {
    engine: Option<Arc<Engine>>,
    result: Vec<u8>,
}

static ENTRY: Mutex<Entry> = Mutex::new(Entry {
    engine: None,
    result: Vec::new(),
});

fn code(error: &Error) -> i32 {
    match error {
        Error::Io { .. } => -1,
        Error::Corrupt { .. } => -2,
        Error::Indeterminate => -3,
        Error::Ended | Error::Closing => -4,
        Error::Withdrawn => -6,
        Error::Limit { .. } => -7,
    }
}

type Work<'a> = dyn FnMut(&Arc<Engine>, &mut Vec<u8>) -> Result<(), Error> + 'a;

fn with(work: &mut Work<'_>) -> i32 {
    let mut entry = ENTRY.lock().unwrap_or_else(PoisonError::into_inner);
    let Entry { engine, result } = &mut *entry;
    let Some(engine) = engine.as_ref() else {
        return -5;
    };
    result.clear();
    match work(engine, result) {
        Ok(()) => 0,
        Err(error) => {
            *result = error.to_string().into_bytes();
            code(&error)
        }
    }
}

/// # Safety
/// `pointer` is valid for `length` bytes.
unsafe fn bytes<'a>(pointer: *const u8, length: usize) -> &'a [u8] {
    if length == 0 {
        &[]
    } else {
        // SAFETY: the caller's contract.
        unsafe { std::slice::from_raw_parts(pointer, length) }
    }
}

#[unsafe(no_mangle)]
pub(crate) extern "C" fn lsm_alloc(length: usize) -> *mut u8 {
    Box::into_raw(vec![0u8; length.max(1)].into_boxed_slice()).cast::<u8>()
}

/// # Safety
/// `pointer` came from `lsm_alloc(length)` and is freed once.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn lsm_free(pointer: *mut u8, length: usize) {
    // SAFETY: the caller's contract.
    drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(pointer, length.max(1))) });
}

#[unsafe(no_mangle)]
pub(crate) extern "C" fn lsm_result() -> *const u8 {
    ENTRY
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .result
        .as_ptr()
}

#[unsafe(no_mangle)]
pub(crate) extern "C" fn lsm_result_length() -> usize {
    ENTRY
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .result
        .len()
}

/// Opens the engine over the pool's `slots` handles, numbered from 0, with `backlog` bytes of
/// log before a fold and `cache` bytes of cached blocks: the caller provisions it as the store it
/// is compared against.
#[unsafe(no_mangle)]
pub(crate) extern "C" fn lsm_open(slots: u32, backlog: f64, cache: f64) -> i32 {
    let files = (0..slots)
        .map(|handle| Arc::new(Handle(handle)) as Arc<dyn File>)
        .collect();
    let options = integer(backlog).and_then(|backlog| {
        let cache = usize::try_from(integer(cache)?).map_err(|_| failed("cache"))?;
        Ok(Options {
            backlog,
            cache,
            ..Options::default()
        })
    });
    let opened = options.and_then(|options| {
        PoolIo::open(files).and_then(|io| {
            Engine::open_with(Arc::new(io), "store", options, &lsm::bench_key(), None)
        })
    });
    let mut entry = ENTRY.lock().unwrap_or_else(PoisonError::into_inner);
    match opened {
        Ok(engine) => {
            entry.engine = Some(Arc::new(engine));
            0
        }
        Err(error) => {
            entry.result = error.to_string().into_bytes();
            code(&error)
        }
    }
}

/// The benchmark request carries operations as `[kind u8][key length u32][key]` and, for a
/// write, `[value length u32][value]`; lengths are little endian, not the engine's log encoding.
///
/// # Safety
/// `pointer` is valid for `length` bytes.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn lsm_commit(pointer: *const u8, length: usize, durable: u32) -> i32 {
    // SAFETY: the caller's contract.
    let mut payload = unsafe { bytes(pointer, length) };
    with(&mut |engine, _| {
        let mut transaction = engine.transaction();
        while let Some((&kind, rest)) = payload.split_first() {
            let (key, rest) = take(rest)?;
            if kind == 1 {
                let (value, rest) = take(rest)?;
                transaction.write(key, value);
                payload = rest;
            } else {
                transaction.delete(key);
                payload = rest;
            }
        }
        transaction.commit(durable != 0)?;
        let maintenance = engine.maintenance();
        if let Next::Step { budget } = maintenance.wake(Wake::Commit)? {
            maintenance.step(budget)?;
        }
        Ok(())
    })
}

/// Reads `key` into the result: its value, or nothing and code 1 when absent.
///
/// # Safety
/// `pointer` is valid for `length` bytes.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn lsm_read(pointer: *const u8, length: usize) -> i32 {
    // SAFETY: the caller's contract.
    let key = unsafe { bytes(pointer, length) };
    let mut absent = false;
    let answered = with(&mut |engine, result| {
        absent = !engine.snapshot()?.read_with(key, &mut |value| {
            result.extend_from_slice(value);
        })?;
        Ok(())
    });
    if answered == 0 && absent { 1 } else { answered }
}

/// Scans `[lower, upper)` (an empty upper is unbounded) into the result as
/// `[key length u32][key][value length u32][value]` entries.
///
/// # Safety
/// Each pointer is valid for its length.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn lsm_scan(
    lower: *const u8,
    lower_length: usize,
    upper: *const u8,
    upper_length: usize,
    descending: u32,
    limit: u32,
) -> i32 {
    // SAFETY: the caller's contract.
    let (lower, upper) = unsafe { (bytes(lower, lower_length), bytes(upper, upper_length)) };
    with(&mut |engine, result| {
        let upper = if upper.is_empty() {
            Bound::Unbounded
        } else {
            Bound::Excluded(upper)
        };
        let order = if descending == 0 {
            Order::Asc
        } else {
            Order::Desc
        };
        let mut oversized = false;
        engine.snapshot()?.visit(
            Bound::Included(lower),
            upper,
            order,
            limit as usize,
            &mut |key, value| {
                let (Ok(key_length), Ok(value_length)) =
                    (u32::try_from(key.len()), u32::try_from(value.len()))
                else {
                    oversized = true;
                    return ControlFlow::Break(());
                };
                result.extend_from_slice(&key_length.to_le_bytes());
                result.extend_from_slice(key);
                result.extend_from_slice(&value_length.to_le_bytes());
                result.extend_from_slice(value);
                ControlFlow::Continue(())
            },
        )?;
        if oversized {
            return Err(Error::Corrupt {
                what: "benchmark result",
                detail: "field longer than u32".to_owned(),
            });
        }
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub(crate) extern "C" fn lsm_flush() -> i32 {
    with(&mut |engine, _| engine.flush(false))
}

/// Runs the one maintenance step the machine asks for after a commit (`idle` 0) or once the host's
/// queue drained (`idle` 1), as the store's hosts run it: answers 1 when it ran a step, 0 when the
/// machine asked for none.
#[unsafe(no_mangle)]
pub(crate) extern "C" fn lsm_step(idle: u32) -> i32 {
    let mut stepped = false;
    let answered = with(&mut |engine, _| {
        let maintenance = engine.maintenance();
        let wake = if idle == 0 { Wake::Commit } else { Wake::Idle };
        if let Next::Step { budget } = maintenance.wake(wake)? {
            maintenance.step(budget)?;
            stepped = true;
        }
        Ok(())
    });
    if answered == 0 {
        i32::from(stepped)
    } else {
        answered
    }
}

#[unsafe(no_mangle)]
pub(crate) extern "C" fn lsm_close() -> i32 {
    let closed = with(&mut |engine, _| engine.close());
    ENTRY.lock().unwrap_or_else(PoisonError::into_inner).engine = None;
    closed
}

fn take(bytes: &[u8]) -> Result<(&[u8], &[u8]), Error> {
    let size = bytes.get(..4).ok_or_else(truncated)?;
    let size = usize::try_from(u32::from_le_bytes(
        size.try_into().map_err(|_| truncated())?,
    ))
    .map_err(|_| truncated())?;
    let end = 4usize.checked_add(size).ok_or_else(truncated)?;
    let field = bytes.get(4..end).ok_or_else(truncated)?;
    Ok((field, &bytes[end..]))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn truncated() -> Error {
    Error::Corrupt {
        what: "benchmark request",
        detail: "truncated field".to_owned(),
    }
}
