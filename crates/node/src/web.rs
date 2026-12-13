//! docs/spec/runtime/addon.yaml, Module

pub mod endpoint;
#[cfg(feature = "heap")]
pub mod heap;
pub mod memory;

use std::cell::RefCell;
use std::sync::{Mutex, MutexGuard, PoisonError};

use binding::{Failure, Message, Reader, Reply};
use kernel::{Core, Time};

thread_local! {
    /// docs/spec/runtime/addon.yaml, Module
    static CORES: RefCell<Vec<Option<Core>>> = const { RefCell::new(Vec::new()) };
}

fn cores<T>(work: impl FnOnce(&mut Vec<Option<Core>>) -> T) -> T {
    CORES.with_borrow_mut(work)
}

/// docs/spec/runtime/addon.yaml, Module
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

/// docs/spec/runtime/addon.yaml, Module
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

/// docs/spec/runtime/addon.yaml, Keyed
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

/// # Safety
/// docs/spec/sync/driver.yaml, Early; docs/spec/sync/contracts.yaml, Handed
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dial(request: *mut u8, len: usize) -> *mut u8 {
    // SAFETY: docs/spec/sync/contracts.yaml, Handed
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

/// # Safety
/// docs/spec/sync/contracts.yaml, Handed; docs/spec/runtime/addon.yaml, Blocks
#[unsafe(no_mangle)]
pub unsafe extern "C" fn core_open(
    request: *mut u8,
    len: usize,
    mono_ms: f64,
    wall_ms: f64,
) -> *mut u8 {
    // SAFETY: docs/spec/sync/contracts.yaml, Handed
    let mut request = unsafe { memory::request(request, len) };
    let opened = time(mono_ms, wall_ms).and_then(|now| open(&request, now));
    // docs/spec/runtime/addon.yaml, Keyed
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
        std::sync::Arc::new(kernel::Inline),
    )
    .map_err(storage)?;
    // docs/spec/runtime/addon.yaml, Module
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

/// # Safety
/// docs/spec/sync/contracts.yaml, Handed; docs/spec/runtime/addon.yaml, Blocks
#[unsafe(no_mangle)]
pub unsafe extern "C" fn core_call(
    handle: u32,
    request: *mut u8,
    len: usize,
    mono_ms: f64,
    wall_ms: f64,
) -> *mut u8 {
    // SAFETY: docs/spec/sync/contracts.yaml, Handed
    let request = unsafe { memory::request(request, len) };
    with(handle, mono_ms, wall_ms, &mut |core, now| {
        core.call(now, &request)
    })
}

/// # Safety
/// docs/spec/sync/contracts.yaml, Handed; docs/spec/runtime/addon.yaml, Blocks
#[unsafe(no_mangle)]
pub unsafe extern "C" fn core_exchange(
    handle: u32,
    inputs: *const u8,
    len: usize,
    mono_ms: f64,
    wall_ms: f64,
) -> *mut u8 {
    // SAFETY: docs/spec/sync/contracts.yaml, Handed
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

/// docs/spec/runtime/addon.yaml, Verified
static VERIFIERS: Mutex<Vec<Option<pack::Verifier>>> = Mutex::new(Vec::new());

fn verifiers() -> MutexGuard<'static, Vec<Option<pack::Verifier>>> {
    VERIFIERS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// # Safety
/// docs/spec/sync/contracts.yaml, Handed; docs/spec/runtime/addon.yaml, Blocks
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pack_verifier_open(file: *mut u8, len: usize) -> *mut u8 {
    // SAFETY: docs/spec/sync/contracts.yaml, Handed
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
            // docs/spec/runtime/addon.yaml, Module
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

/// # Safety
/// docs/spec/sync/contracts.yaml, Handed; docs/spec/runtime/addon.yaml, Blocks
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pack_verifier_update(handle: u32, bytes: *mut u8, len: usize) -> i32 {
    // SAFETY: docs/spec/sync/contracts.yaml, Handed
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

/// docs/spec/runtime/addon.yaml, Verified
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

/// docs/spec/runtime/addon.yaml, Module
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
