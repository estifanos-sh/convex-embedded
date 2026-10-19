//! The browser module: the device's core as the module's own exports, no N-API between. The worker
//! that instantiates it owns every core it opens, on its one thread: their files are reachable
//! only from that worker, so every call and every exchange answers there, inline.

#[cfg(feature = "heap")]
pub mod heap;
pub mod memory;

use std::sync::{Mutex, MutexGuard, PoisonError};

use binding::{Failure, Message, Reader, Reply};
use device::{Core, Time};

/// Every core this module has open, by handle (its index plus one).
static CORES: Mutex<Vec<Option<Core>>> = Mutex::new(Vec::new());

fn cores() -> MutexGuard<'static, Vec<Option<Core>>> {
    CORES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The reply `work` answers on the core `handle` names, or that it is closed.
fn with(
    handle: u32,
    mono_ms: f64,
    wall_ms: f64,
    work: &mut dyn FnMut(&mut Core, Time) -> Message,
) -> *mut u8 {
    let now = match time(mono_ms, wall_ms) {
        Ok(now) => now,
        Err(failure) => return memory::reply(Reply::failed(&failure)),
    };
    let mut cores = cores();
    let core = usize::try_from(handle)
        .ok()
        .and_then(|handle| handle.checked_sub(1))
        .and_then(|index| cores.get_mut(index))
        .and_then(Option::as_mut);
    memory::reply(match core {
        Some(core) => work(core, now),
        None => Reply::failed(&storage(storage::StorageError::Ended)).into(),
    })
}

#[cold]
#[inline(never)]
fn storage(error: storage::StorageError) -> Failure {
    Failure::from(error)
}

fn time(mono_ms: f64, wall_ms: f64) -> Result<Time, Failure> {
    Time::decode(mono_ms, wall_ms).ok_or_else(|| storage(storage::StorageError::Clock))
}

fn text(reply: &str) -> *mut u8 {
    let mut out = Reply::ok(10 + reply.len());
    out.str(reply);
    memory::reply(out.message())
}

#[unsafe(no_mangle)]
pub extern "C" fn binding_contract_id() -> *mut u8 {
    text(storage::CURRENT_STORAGE_BINDING_CONTRACT_ID)
}

#[unsafe(no_mangle)]
pub extern "C" fn contract_id() -> *mut u8 {
    text(storage::CURRENT_WIRE_CONTRACT_ID)
}

/// Opens the core a request names (its store's path, then its selector and default identity
/// keys), answering its handle.
///
/// # Safety
///
/// `request` and `len` must name a block `binding_alloc` returned, handed over once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn core_open(
    request: *mut u8,
    len: usize,
    mono_ms: f64,
    wall_ms: f64,
) -> *mut u8 {
    // SAFETY: the caller hands over a block `binding_alloc` returned.
    let request = unsafe { memory::request(request, len) };
    memory::reply(
        match time(mono_ms, wall_ms).and_then(|now| open(&request, now)) {
            Ok(handle) => {
                let mut out = Reply::ok(5);
                out.u32(handle);
                out.finish()
            }
            Err(failure) => Reply::failed(&failure),
        },
    )
}

fn open(request: &[u8], now: Time) -> Result<u32, Failure> {
    let mut input = Reader::new(request);
    let path = input.str()?;
    let selector_key = input.option(&mut |input| input.str())?.unwrap_or_default();
    let default_identity_key = input
        .option(&mut |input| input.str())?
        .unwrap_or_else(|| selector_key.clone());
    let entropy = input.bytes()?.try_into().map_err(|_| {
        storage(storage::StorageError::InvalidArgument(
            "open requires 32 bytes of host entropy".to_owned(),
        ))
    })?;
    input.finish()?;
    let core =
        Core::open(&path, &selector_key, &default_identity_key, entropy, now).map_err(storage)?;
    let mut cores = cores();
    // A closed core's slot is reused, so opening and closing never grows the table.
    let index = if let Some(index) = cores.iter().position(Option::is_none) {
        cores[index] = Some(core);
        index
    } else {
        cores.push(Some(core));
        cores.len() - 1
    };
    u32::try_from(index + 1)
        .map_err(|_| Failure::coded("EMBEDDED_INVARIANT", "too many open stores"))
}

/// One call of the table on the core `handle` names, answered now.
///
/// # Safety
///
/// `request` and `len` must name a block `binding_alloc` returned, handed over once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn core_call(
    handle: u32,
    request: *mut u8,
    len: usize,
    mono_ms: f64,
    wall_ms: f64,
) -> *mut u8 {
    // SAFETY: the caller hands over a block `binding_alloc` returned.
    let request = unsafe { memory::request(request, len) };
    with(handle, mono_ms, wall_ms, &mut |core, now| {
        core.call(now, &request)
    })
}

/// One exchange with the core `handle` names: the turn's inputs in, its step and effects out.
///
/// # Safety
///
/// `inputs` and `len` must name a block `binding_alloc` returned, handed over once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn core_exchange(
    handle: u32,
    inputs: *mut u8,
    len: usize,
    mono_ms: f64,
    wall_ms: f64,
) -> *mut u8 {
    // SAFETY: the caller hands over a block `binding_alloc` returned.
    let inputs = unsafe { memory::request(inputs, len) };
    with(handle, mono_ms, wall_ms, &mut |core, now| {
        core.exchange(now, &inputs).into()
    })
}

/// Verifies the placed file whose name the block holds against the digest in it, once, when the
/// host has placed it (`docs/laws/engine.md`, "Pack"); the file stays trusted by its name.
///
/// # Safety
///
/// `file` and `len` must name a block `binding_alloc` returned, handed over once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pack_verify(file: *mut u8, len: usize) -> *mut u8 {
    // SAFETY: the caller hands over a block `binding_alloc` returned.
    let file = unsafe { memory::request(file, len) };
    let verified = std::str::from_utf8(&file)
        .map_err(|_| Failure::coded("EMBEDDED_INVARIANT", "a placed file's name is not text"))
        .and_then(|file| {
            pack::verify(&storage::opfs::Folder, file)
                .map_err(|error| Failure::coded(error.code(), error.to_string()))
        });
    memory::reply(Reply::done(verified))
}

/// Closes the core `handle` names and frees its slot.
#[unsafe(no_mangle)]
pub extern "C" fn core_close(handle: u32, mono_ms: f64, wall_ms: f64) -> *mut u8 {
    let now = match time(mono_ms, wall_ms) {
        Ok(now) => now,
        Err(failure) => return memory::reply(Reply::failed(&failure)),
    };
    let core = usize::try_from(handle)
        .ok()
        .and_then(|handle| handle.checked_sub(1))
        .and_then(|index| cores().get_mut(index).and_then(Option::take));
    memory::reply(Reply::done(match core {
        Some(mut core) => core.close(now).map_err(storage),
        None => Ok(()),
    }))
}
