//! The C ABI and JNI the iOS and Android libraries call the core through.
//!
//! The shims sit over the host loop (`crates/host`), which owns the serial thread each store's core
//! runs on. A platform names its store by the handle its open answered; the caller never enters the
//! store, and a wait for a reply keeps no lock the core needs.
//!
//! Architecture: `docs/content/architecture/crates/mobile/+page.md`.

#[cfg(any(target_os = "android", feature = "abi"))]
mod android;
mod ffi;
#[cfg(any(target_os = "android", feature = "abi"))]
/// cbindgen:ignore
mod jni;
mod performer;
mod place;
pub mod rows;

#[cfg(any(target_os = "android", feature = "abi"))]
pub use android::*;
pub use ffi::{
    cem_bridge_contract_id, cem_buffer_free, cem_call, cem_close, cem_delete_path, cem_export_file,
    cem_frame, cem_give, cem_json_read, cem_json_write, cem_open_path, cem_place, cem_rows_walk,
    cem_storage_binding_contract_id, cem_transfer_append, cem_transfer_chunk, cem_wire_contract_id,
    CemBuffer, CemFile, CemOpened, CemPlaced, CemPlacement, CemRowSink, CemSettle, CemSlice,
};
pub use performer::*;

use binding::{CoreInput, Failure};
use host::{Answer, Host, Performer, Settled};
use thiserror::Error;

type BridgeResult<T> = Result<T, BridgeError>;

#[derive(Debug, Error)]
enum BridgeError {
    #[error("{0}")]
    Protocol(String),
    #[error("{}", .0.message)]
    Encoded(binding::Failure),
}

impl BridgeError {
    fn failure(&self) -> binding::Failure {
        match self {
            Self::Encoded(failure) => failure.clone(),
            Self::Protocol(message) => {
                binding::Failure::coded("EMBEDDED_INVARIANT", message.clone())
            }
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

/// The store `handle` names, which answers closed once its store has.
const fn store(handle: u64) -> Host {
    Host::find(handle)
}

pub(crate) fn open_path_with(
    path: String,
    selector_key: Option<String>,
    default_identity_key: Option<String>,
    performer: Box<dyn Performer>,
    opened: Settled<u64>,
) {
    let selector_key = selector_key.unwrap_or_default();
    let identity_key = default_identity_key.unwrap_or_else(|| selector_key.clone());
    Host::open(
        path,
        selector_key,
        identity_key,
        performer,
        Settled::new(
            Box::new(move |result: Result<Host, Failure>| {
                opened.send(result.map(Host::handle));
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

/// Places the application's pack `origin` holds in the directory `dir` on a thread of its own.
pub(crate) fn place_with(
    origin: Box<dyn pack::Origin + Send>,
    dir: String,
    placed: Settled<host::Placed>,
) {
    host::place(origin, dir, placed);
}

pub(crate) fn delete_path_with(path: String, deleted: Settled<()>) {
    host::delete(path, deleted);
}

pub(crate) fn export_file(handle: u64, op: u32, size: u64, path: &str) -> BridgeResult<bool> {
    Ok(store(handle).export(op, size, path)?)
}

pub(crate) fn transfer_chunk(
    handle: u64,
    op: u32,
    index: u32,
    out: &mut Vec<u8>,
) -> BridgeResult<bool> {
    Ok(store(handle).chunk(op, index, out)?)
}

pub(crate) fn frame(handle: u64, socket: u32, message: String) -> BridgeResult<bool> {
    Ok(store(handle).frame(socket, message)?)
}

/// Queues `input` for the core of the store `handle` names.
fn give(handle: u64, input: CoreInput<'static>) -> BridgeResult<()> {
    Ok(store(handle).give(vec![input])?)
}

/// Queues the inputs `bytes` encodes, each a `CoreInput` in turn, for the core of the store
/// `handle` names.
pub(crate) fn give_encoded(handle: u64, bytes: &[u8]) -> BridgeResult<()> {
    Ok(store(handle).give_encoded(bytes)?)
}

pub(crate) fn transfer_append(handle: u64, op: u32, piece: &[u8]) -> BridgeResult<()> {
    Ok(store(handle).append(op, piece)?)
}

pub(crate) fn close_handle_with(handle: u64, stopped: Settled<()>) {
    store(handle).close(stopped);
}

/// The value encoding of the Convex value the Convex JSON `text` spells: how a native SDK's
/// arguments, JSON text as Convex's own clients hand them over, reach a call.
pub(crate) fn json_read(text: &str) -> BridgeResult<Vec<u8>> {
    Ok(storage::json::value(text).map_err(Failure::from)?.encode())
}

/// The Convex JSON of the value `bytes` encodes: how a native SDK hands an answer to the
/// application's decoder, as Convex's own clients do.
pub(crate) fn json_write(bytes: &[u8]) -> BridgeResult<String> {
    let value = value::Value::decode(bytes).map_err(Failure::from)?;
    let mut out = String::new();
    storage::json::write(&value, &mut out);
    Ok(out)
}

/// Answers the call `bytes` encodes through `answer`.
pub(crate) fn post_bytes(handle: u64, bytes: &[u8], answer: Answer) {
    store(handle).call(bytes, answer);
}
