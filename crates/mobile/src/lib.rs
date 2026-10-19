//! Mobile FFI host for the embedded store: the C ABI and JNI shims over the host loop
//! (`crates/host`), which owns the serial thread each store's core runs on. A platform names its
//! store by the handle its open answered; the caller never enters the store, and a wait for a
//! reply keeps no lock the core needs.

mod ffi;
#[cfg(any(target_os = "android", feature = "abi"))]
/// cbindgen:ignore
mod jni;
mod performer;
mod pipe;
mod rows;

pub use ffi::{
    cem_bridge_contract_id, cem_buffer_free, cem_call, cem_close, cem_delete_path, cem_export_file,
    cem_frame, cem_open_path, cem_rows_walk, cem_storage_binding_contract_id, cem_transfer_append,
    cem_transfer_chunk, cem_wire_contract_id, CemBuffer, CemOpened, CemRowSink, CemSettle,
    CemSlice,
};
pub use performer::*;

use binding::{CoreCall, CoreInput, Failure, Mode, Reply};
use host::{Answer, Host, Performer, Settled};
use thiserror::Error;

use crate::pipe::Pipe;

type BridgeResult<T> = Result<T, BridgeError>;

#[derive(Debug, Error)]
enum BridgeError {
    #[error("{0}")]
    Closed(String),
    #[error("{0}")]
    Protocol(String),
    #[error("{}", .0.message)]
    Encoded(binding::Failure),
}

impl BridgeError {
    fn code(&self) -> &'static str {
        match self {
            Self::Closed(_) => "EMBEDDED_STORE_ENDED",
            Self::Encoded(_) => "EMBEDDED_STORAGE",
            Self::Protocol(_) => "EMBEDDED_INVARIANT",
        }
    }

    fn failure(&self) -> binding::Failure {
        match self {
            Self::Encoded(failure) => failure.clone(),
            other => binding::Failure::coded(other.code(), other.to_string()),
        }
    }

    fn marker(&self) -> String {
        self.failure().bridge()
    }
}

impl From<Failure> for BridgeError {
    #[cold]
    #[inline(never)]
    fn from(failure: Failure) -> Self {
        Self::Encoded(failure)
    }
}

/// One open store as the platform names it: its host, and the pipe its effects cross to a
/// platform that reads them by `core.next`. Leaked as its host is, for the same reason.
struct Store {
    host: &'static Host,
    pipe: Pipe,
}

impl Store {
    fn handle(&'static self) -> u64 {
        std::ptr::from_ref(self) as usize as u64
    }
}

/// The store `handle` names.
fn store(handle: u64) -> BridgeResult<&'static Store> {
    let pointer = usize::try_from(handle).unwrap_or(0) as *const Store;
    // SAFETY: every handle the library hands out is a leaked `Store`, never freed; zero names none.
    unsafe { pointer.as_ref() }
        .ok_or_else(|| BridgeError::Closed(format!("unknown store handle {handle}")))
}

pub(crate) fn open_path_with(
    path: String,
    selector_key: Option<String>,
    default_identity_key: Option<String>,
    performer: Option<Box<dyn Performer>>,
    opened: Settled<u64>,
) {
    let selector_key = selector_key.unwrap_or_default();
    let identity_key = default_identity_key.unwrap_or_else(|| selector_key.clone());
    let pipe = Pipe::default();
    let performer = performer.unwrap_or_else(|| Box::new(pipe.performer()));
    Host::open(
        path,
        selector_key,
        identity_key,
        performer,
        Settled::new(
            Box::new(move |result: Result<&'static Host, Failure>| {
                opened.send(result.map(|host| {
                    let store: &'static Store = Box::leak(Box::new(Store { host, pipe }));
                    store.handle()
                }));
            }),
            || {
                Err(Failure::coded(
                    "EMBEDDED_STORE_ENDED",
                    "the store did not open",
                ))
            },
        ),
    );
}

pub(crate) fn delete_path_with(path: String, deleted: Settled<()>) {
    host::delete(path, deleted);
}

pub(crate) fn export_file(handle: u64, op: u32, size: u64, path: &str) -> BridgeResult<bool> {
    Ok(store(handle)?.host.export(op, size, path)?)
}

pub(crate) fn transfer_chunk(
    handle: u64,
    op: u32,
    index: u32,
    out: &mut Vec<u8>,
) -> BridgeResult<bool> {
    Ok(store(handle)?.host.chunk(op, index, out)?)
}

pub(crate) fn frame(handle: u64, socket: u32, message: String) -> BridgeResult<bool> {
    Ok(store(handle)?.host.frame(socket, message)?)
}

/// Queues `input` for the core of the store `handle` names.
fn give(handle: u64, input: CoreInput) -> BridgeResult<()> {
    Ok(store(handle)?.host.give(vec![input])?)
}

/// Queues the inputs `bytes` encodes, each a `CoreInput` in turn, for the core of the store
/// `handle` names.
#[cfg(any(target_os = "android", feature = "abi"))]
pub(crate) fn give_encoded(handle: u64, bytes: &[u8]) -> BridgeResult<()> {
    Ok(store(handle)?.host.give_encoded(bytes)?)
}

pub(crate) fn transfer_append(handle: u64, op: u32, piece: &[u8]) -> BridgeResult<()> {
    Ok(store(handle)?.host.append(op, piece)?)
}

pub(crate) fn close_handle_with(handle: u64, stopped: Settled<()>) {
    match store(handle) {
        Ok(store) => store.host.close(stopped),
        Err(error) => stopped.send(Err(error.failure())),
    }
}

/// Answers the call `bytes` encodes through `answer`.
pub(crate) fn post_bytes(handle: u64, bytes: &[u8], answer: Answer) {
    let store = match store(handle) {
        Ok(store) => store,
        Err(error) => return answer.send(Reply::failed(&error.failure())),
    };
    if binding::route(bytes) != Some(Mode::Core) {
        return store.host.call(bytes, answer);
    }
    match CoreCall::decode(bytes) {
        Ok(call) => call.answer(store, Box::new(move |reply| answer.send(reply.join()))),
        Err(refusal) => answer.send(Reply::refused(refusal)),
    }
}
