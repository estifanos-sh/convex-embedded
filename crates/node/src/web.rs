//! The browser module: the call table as the module's own exports, no N-API between. The worker
//! that instantiates it owns every store it opens: their files are reachable only from that
//! worker, so each store call answers there, inline, and a replication call the actor answers
//! returns a pending token the host queue settles.

#[cfg(feature = "heap")]
pub mod heap;
pub mod host;
pub mod memory;
pub(crate) mod resident;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use binding::{Failure, Message, Mode, Reader, Refusal, RemoteCall, Reply};
use futures_util::FutureExt;
use storage::EmbeddedStore;

use crate::web::host::Queue;
use crate::web::resident::Web;

/// Every store this module has open, by handle (its index plus one).
static STORES: Mutex<Vec<Option<Arc<Web>>>> = Mutex::new(Vec::new());

fn stores() -> MutexGuard<'static, Vec<Option<Arc<Web>>>> {
    STORES.lock().unwrap_or_else(PoisonError::into_inner)
}

fn store(handle: u32) -> Result<Arc<Web>, Failure> {
    usize::try_from(handle)
        .ok()
        .and_then(|handle| handle.checked_sub(1))
        .and_then(|index| stores().get(index).cloned().flatten())
        .ok_or_else(|| Failure("Store is closed".to_owned()))
}

#[cold]
#[inline(never)]
fn storage(error: storage::StorageError) -> Failure {
    Failure::from(error)
}

/// A call answered off the owner: pending under a token until the host queue settles it.
fn pending<R: Into<Message>>(
    reply: impl std::future::Future<Output = R> + Send + 'static,
) -> *mut u8 {
    let token = Queue::token();
    remote::executor::spawn(
        async move {
            Queue::settled(token, reply.await.into());
        }
        .boxed(),
    );
    memory::reply(Reply::pending(token))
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

/// Opens the store a request names (its path, then its selector and default identity keys),
/// answering its handle.
///
/// # Safety
///
/// `request` and `len` must name a block `binding_alloc` returned, handed over once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn store_open(request: *mut u8, len: usize) -> *mut u8 {
    // SAFETY: the caller hands over a block `binding_alloc` returned.
    let request = unsafe { memory::request(request, len) };
    memory::reply(match open(&request) {
        Ok(handle) => {
            let mut out = Reply::ok(5);
            out.u32(handle);
            out.finish()
        }
        Err(failure) => Reply::failed(failure),
    })
}

fn open(request: &[u8]) -> Result<u32, Failure> {
    let mut input = Reader::new(request);
    let path = input.str()?;
    let selector_key = input.option(&mut |input| input.str())?.unwrap_or_default();
    let default_identity_key = input
        .option(&mut |input| input.str())?
        .unwrap_or_else(|| selector_key.clone());
    input.finish()?;
    let store =
        EmbeddedStore::open(&path, &selector_key, &default_identity_key).map_err(storage)?;
    Queue::owed(&store);
    let web = Arc::new(Web {
        store: Arc::new(store),
        remote: Mutex::new(None),
        _executor: remote::executor::Lease::new(),
    });
    let mut stores = stores();
    // A closed store's slot is reused, so opening and closing never grows the table.
    let index = if let Some(index) = stores.iter().position(Option::is_none) {
        stores[index] = Some(web);
        index
    } else {
        stores.push(Some(web));
        stores.len() - 1
    };
    u32::try_from(index + 1).map_err(|_| Failure("too many open stores".to_owned()))
}

/// One call of the table on the store `handle` names.
///
/// # Safety
///
/// `request` and `len` must name a block `binding_alloc` returned, handed over once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn store_call(handle: u32, request: *mut u8, len: usize) -> *mut u8 {
    // SAFETY: the caller hands over a block `binding_alloc` returned.
    let request = unsafe { memory::request(request, len) };
    let web = match store(handle) {
        Ok(web) => web,
        Err(failure) => return memory::reply(Reply::failed(failure)),
    };
    match binding::route(&request) {
        Some(Mode::Lane | Mode::Sync | Mode::Behind) => {
            let reply = binding::run(&web.store, &request);
            Queue::owed(&web.store);
            memory::reply(reply)
        }
        Some(Mode::Remote) => match RemoteCall::decode(&request) {
            Ok(call) => pending(async move { call.answer(&*web).await }),
            Err(refusal) => memory::reply(Reply::refused(refusal)),
        },
        None => memory::reply(Reply::refused(Refusal::operation())),
    }
}

/// Takes `web` out of the slot `handle` names, unless the slot already holds another store.
fn release(handle: u32, web: &Arc<Web>) {
    let Some(index) = usize::try_from(handle)
        .ok()
        .and_then(|handle| handle.checked_sub(1))
    else {
        return;
    };
    let mut stores = stores();
    if let Some(slot) = stores.get_mut(index) {
        if slot.as_ref().is_some_and(|held| Arc::ptr_eq(held, web)) {
            *slot = None;
        }
    }
}

/// Closes the store `handle` names. With no replication client it closes here; otherwise the
/// client closes first, and the store's shutdown checkpoint runs back on this worker.
///
/// The store stays in its slot until the client's close ends: that close waits on the
/// deployment's answer to what it pushed, whose frames reach the actor only through the handle.
#[unsafe(no_mangle)]
pub extern "C" fn store_close(handle: u32) -> *mut u8 {
    let Ok(web) = store(handle) else {
        return memory::reply(Reply::done(Ok(())));
    };
    let Ok(remote) = web.resident() else {
        release(handle, &web);
        return memory::reply(Reply::done(web.store.close().map_err(storage)));
    };
    pending(async move {
        let closed = remote.close().await.map_err(Failure::from);
        web.take();
        release(handle, &web);
        let (sender, receiver) = futures_channel::oneshot::channel();
        let store = Arc::clone(&web.store);
        Queue::job(Box::new(move || {
            sender.send(store.close().map_err(storage)).ok();
        }));
        let stored = receiver
            .await
            .unwrap_or_else(|_| Err(Failure("storage worker dropped close".to_owned())));
        Reply::done(closed.and(stored))
    })
}

/// Runs the replication client of the store `handle` names as a resident actor, answering once
/// the actor exits.
#[unsafe(no_mangle)]
pub extern "C" fn remote_run(handle: u32) -> *mut u8 {
    match store(handle).and_then(|web| web.resident()?.run()) {
        Ok(ended) => pending(async move { Reply::done(ended.await.map_err(Failure::from)) }),
        Err(failure) => memory::reply(Reply::failed(failure)),
    }
}

/// Offers one socket frame (UTF-8) to the remote actor, answering, once the actor has taken it,
/// whether it did; `false` is the host's cue to fail its own input.
///
/// The host calls this from the worker the actor's store jobs run on, so it never waits there:
/// the frame is queued at once and the answer is a pending reply the worker awaits.
///
/// # Safety
///
/// `frame` and `len` must name a block `binding_alloc` returned, handed over once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn transport_frame(handle: u32, frame: *mut u8, len: usize) -> *mut u8 {
    // SAFETY: the caller hands over a block `binding_alloc` returned.
    let frame = unsafe { memory::request(frame, len) };
    let Ok(remote) = store(handle).and_then(|web| web.resident()) else {
        return memory::reply(taken(true));
    };
    let Ok(frame) = String::from_utf8(frame.into_vec()) else {
        return memory::reply(taken(false));
    };
    let offered = remote.ingress.frame(frame);
    pending(async move { taken(offered.await) })
}

/// The reply that answers whether the actor took a frame.
fn taken(taken: bool) -> Vec<u8> {
    let mut out = Reply::ok(1);
    out.bool(taken);
    out.finish()
}

/// Tells the remote actor its socket closed, and why (UTF-8).
///
/// # Safety
///
/// `reason` and `len` must name a block `binding_alloc` returned, handed over once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn transport_closed(handle: u32, reason: *mut u8, len: usize) {
    // SAFETY: the caller hands over a block `binding_alloc` returned.
    let reason = unsafe { memory::request(reason, len) };
    if let Ok(remote) = store(handle).and_then(|web| web.resident()) {
        remote
            .ingress
            .closed(String::from_utf8_lossy(&reason).into_owned());
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn transport_wake(handle: u32) {
    if let Ok(remote) = store(handle).and_then(|web| web.resident()) {
        remote.ingress.wake();
    }
}
