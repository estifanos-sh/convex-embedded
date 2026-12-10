//! The browser module: the device's core as the module's own exports, no N-API between. The worker
//! that instantiates it owns every core it opens, on its one thread: their files are reachable
//! only from that worker, so every call and every exchange answers there, inline.

pub mod endpoint;
#[cfg(feature = "heap")]
pub mod heap;
pub mod memory;

use std::cell::RefCell;
use std::sync::{Mutex, MutexGuard, PoisonError};

use binding::{Failure, Message, Reader, Reply};
use kernel::{Core, Time};

thread_local! {
    /// Every core this module has open, by handle (its index plus one), on the worker's one
    /// thread: a core holds its held fields by `Rc` (`storage::held`), so it never leaves it.
    static CORES: RefCell<Vec<Option<Core>>> = const { RefCell::new(Vec::new()) };
}

fn cores<T>(work: impl FnOnce(&mut Vec<Option<Core>>) -> T) -> T {
    CORES.with_borrow_mut(work)
}

/// The reply `work` answers on the core `handle` names, or that it is closed.
fn with(
    handle: u32,
    mono_ms: f64,
    wall_ms: f64,
    work: &mut dyn FnMut(&mut Core, Time) -> Message,
) -> *mut u8 {
    handed(handle, mono_ms, wall_ms, &mut |core, now| {
        memory::reply(work(core, now))
    })
}

/// The reply `work` leaves in linear memory for the core `handle` names, or that it is closed.
fn handed(
    handle: u32,
    mono_ms: f64,
    wall_ms: f64,
    work: &mut dyn FnMut(&mut Core, Time) -> *mut u8,
) -> *mut u8 {
    let now = match time(mono_ms, wall_ms) {
        Ok(now) => now,
        Err(failure) => return memory::reply(Reply::failed(&failure)),
    };
    cores(|cores| {
        let core = usize::try_from(handle)
            .ok()
            .and_then(|handle| handle.checked_sub(1))
            .and_then(|index| cores.get_mut(index))
            .and_then(Option::as_mut);
        match core {
            Some(core) => work(core, now),
            None => memory::reply(Reply::failed(&storage(storage::StorageError::Closed))),
        }
    })
}

/// What `work` makes of the device key the secret slot of the store `handle` names holds for the
/// partition it stands in (docs/spec/sync/keys.yaml, Slot), lent where it lies; none before the
/// slot answered.
fn seeded<T>(handle: u32, work: impl FnOnce(&[u8; 32]) -> T) -> Option<T> {
    cores(|cores| {
        let index = usize::try_from(handle).ok()?.checked_sub(1)?;
        Some(work(cores.get(index)?.as_ref()?.seed()?.bytes()))
    })
}

#[cold]
#[optimize(size)]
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

/// docs/spec/sync/driver.yaml, Early: a request names the deployment's URL, then its header if one.
///
/// # Safety
///
/// `request` and `len` must name a block `binding_alloc` returned, handed over once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dial(request: *mut u8, len: usize) -> *mut u8 {
    // SAFETY: the caller hands over a block `binding_alloc` returned.
    let request = unsafe { memory::request(request, len) };
    let mut input = Reader::new(&request);
    let dialed = input.str().ok().and_then(|deployment| {
        let header = input.option(&mut Reader::str).ok()?;
        kernel::dial(&deployment, header)
    });
    let mut out = Reply::ok(
        16 + dialed
            .as_ref()
            .map_or_default(|(url, header)| url.len() + header.len()),
    );
    out.bool(dialed.is_some());
    if let Some((url, header)) = &dialed {
        out.str(url);
        out.str(header);
    }
    memory::reply(out.message())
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
    let mut request = unsafe { memory::request(request, len) };
    let opened = time(mono_ms, wall_ms).and_then(|now| open(&request, now));
    // The request carries the store's key (docs/spec/storage/cipher.md, Key).
    zeroize::Zeroize::zeroize(&mut *request);
    memory::reply(match opened {
        Ok(handle) => {
            let mut out = Reply::ok(5);
            out.u32(handle);
            out.finish()
        }
        Err(failure) => Reply::failed(&failure),
    })
}

// docs/spec/storage/opfs.md, Reset
/// # Safety
///
/// docs/spec/sync/contracts.yaml, Handed
#[unsafe(no_mangle)]
pub unsafe extern "C" fn store_delete(request: *mut u8, len: usize) -> *mut u8 {
    // SAFETY: docs/spec/sync/contracts.yaml, Handed
    let request = unsafe { memory::request(request, len) };
    memory::reply(Reply::done(delete(&request)))
}

fn delete(request: &[u8]) -> Result<(), Failure> {
    let mut input = Reader::new(request);
    let path = input.str()?;
    input.finish()?;
    storage::EmbeddedStore::delete(&path).map_err(storage)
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
    let key = input.bytes()?.try_into().map_err(|_| {
        storage(storage::StorageError::InvalidArgument(
            "open requires the store's 32-byte key".to_owned(),
        ))
    })?;
    input.finish()?;
    let core = Core::open(
        &path,
        &selector_key,
        &default_identity_key,
        entropy,
        key,
        now,
    )
    .map_err(storage)?;
    // A closed core's slot is reused, so opening and closing never grows the table.
    let index = cores(|cores| {
        if let Some(index) = cores.iter().position(Option::is_none) {
            cores[index] = Some(core);
            index
        } else {
            cores.push(Some(core));
            cores.len() - 1
        }
    });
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

/// One exchange with the core `handle` names: the turn's inputs in, its step and effects out. The
/// inputs stay the host's: they lie in the block its writer keeps across turns, read in place.
///
/// # Safety
///
/// `inputs` must be null or a block `binding_alloc` or `binding_realloc` returned whose first `len`
/// bytes the host wrote, kept by the host through the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn core_exchange(
    handle: u32,
    inputs: *const u8,
    len: usize,
    mono_ms: f64,
    wall_ms: f64,
) -> *mut u8 {
    // SAFETY: the caller keeps the block, written, through the call.
    let inputs = unsafe { memory::borrowed(inputs, len) };
    handed(handle, mono_ms, wall_ms, &mut |core, now| {
        let reply = core.exchange(now, inputs);
        if core.sealed() {
            memory::sealed(reply)
        } else {
            memory::reply(reply)
        }
    })
}

/// Every pack file the host is placing, its verification by handle (its index plus one).
static VERIFIERS: Mutex<Vec<Option<pack::Verifier>>> = Mutex::new(Vec::new());

fn verifiers() -> MutexGuard<'static, Vec<Option<pack::Verifier>>> {
    VERIFIERS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Starts verifying the file whose name the block holds against the digest in it, answering a
/// handle the host hands each of its bytes to as it places them (docs/spec/runtime/pack/place.yaml,
/// Placed), so the placed file is hashed once and never read back.
///
/// # Safety
///
/// `file` and `len` must name a block `binding_alloc` returned, handed over once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pack_verifier_open(file: *mut u8, len: usize) -> *mut u8 {
    // SAFETY: the caller hands over a block `binding_alloc` returned.
    let file = unsafe { memory::request(file, len) };
    let verifier = std::str::from_utf8(&file)
        .map_err(|_| Failure::coded("EMBEDDED_INVARIANT", "a placed file's name is not text"))
        .and_then(|file| {
            pack::Verifier::new(file)
                .map_err(|error| Failure::coded(error.code(), error.to_string()))
        });
    memory::reply(match verifier {
        Ok(verifier) => {
            let mut verifiers = verifiers();
            // A finished verification's slot is reused, so placing never grows the table.
            let index = if let Some(index) = verifiers.iter().position(Option::is_none) {
                verifiers[index] = Some(verifier);
                index
            } else {
                verifiers.push(Some(verifier));
                verifiers.len() - 1
            };
            match u32::try_from(index + 1) {
                Ok(handle) => {
                    let mut out = Reply::ok(5);
                    out.u32(handle);
                    out.finish()
                }
                Err(_) => Reply::failed(&Failure::coded(
                    "EMBEDDED_INVARIANT",
                    "too many files placing",
                )),
            }
        }
        Err(failure) => Reply::failed(&failure),
    })
}

/// Hands the verification `handle` names the file's next bytes, in order; answers 0, or -1 for a
/// handle that names none.
///
/// # Safety
///
/// `bytes` and `len` must name a block `binding_alloc` returned, handed over once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pack_verifier_update(handle: u32, bytes: *mut u8, len: usize) -> i32 {
    // SAFETY: the caller hands over a block `binding_alloc` returned.
    let bytes = unsafe { memory::request(bytes, len) };
    let mut verifiers = verifiers();
    match slot(&mut verifiers, handle).and_then(Option::as_mut) {
        Some(verifier) => {
            verifier.update(&bytes);
            0
        }
        None => -1,
    }
}

/// Ends the verification `handle` names and frees its slot, answering whether the bytes it was
/// handed are the ones the file's name spells.
#[unsafe(no_mangle)]
pub extern "C" fn pack_verifier_finish(handle: u32) -> *mut u8 {
    let verifier = slot(&mut verifiers(), handle).and_then(Option::take);
    memory::reply(Reply::done(match verifier {
        Some(verifier) => verifier
            .finish()
            .map_err(|error| Failure::coded(error.code(), error.to_string())),
        None => Err(Failure::coded(
            "EMBEDDED_INVARIANT",
            "no placed file is verifying under this handle",
        )),
    }))
}

fn slot(
    verifiers: &mut [Option<pack::Verifier>],
    handle: u32,
) -> Option<&mut Option<pack::Verifier>> {
    usize::try_from(handle)
        .ok()
        .and_then(|handle| handle.checked_sub(1))
        .and_then(|index| verifiers.get_mut(index))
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
        .and_then(|index| cores(|cores| cores.get_mut(index).and_then(Option::take)));
    memory::reply(Reply::done(match core {
        Some(mut core) => core.close(now).map_err(storage),
        None => Ok(()),
    }))
}
