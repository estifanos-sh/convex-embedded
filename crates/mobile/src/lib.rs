//! Mobile FFI host for the embedded store.
//!
//! The foreign-language layer owns opaque integer handles. A process registry resolves those
//! handles to hosts. Each host owns the serial thread its core runs on: calls, frames and file
//! transfers reach that thread through its input queue. The caller never enters the store, and
//! a wait for a reply keeps no lock the core needs.

mod answer;
mod clock;
mod ffi;
mod host;
#[cfg(any(target_os = "android", feature = "abi"))]
/// cbindgen:ignore
mod jni;
mod once;
mod rows;
mod runner;

pub use ffi::{
    cem_bridge_contract_id, cem_buffer_free, cem_call, cem_close, cem_delete_path, cem_export_file,
    cem_frame, cem_open_path, cem_rows_walk, cem_storage_binding_contract_id, cem_transfer_append,
    cem_transfer_chunk, cem_wire_contract_id, CemBuffer, CemOpened, CemRowSink, CemSettle,
};

use thiserror::Error;

type BridgeResult<T> = Result<T, BridgeError>;

#[derive(Debug, Error)]
enum BridgeError {
    #[error("{0}")]
    Closed(String),
    #[error("{0}")]
    Host(String),
    #[error("{0}")]
    Protocol(String),
    #[error("{0}")]
    Encoded(String),
    #[error("{0}")]
    Storage(storage::StorageError),
}

impl BridgeError {
    fn code(&self) -> &'static str {
        match self {
            Self::Closed(_) => "EMBEDDED_STORE_ENDED",
            Self::Host(_) | Self::Encoded(_) => "EMBEDDED_STORAGE",
            Self::Protocol(_) => "EMBEDDED_INVARIANT",
            Self::Storage(error) => error.code(),
        }
    }

    fn marker(&self) -> String {
        if let Self::Encoded(message) = self {
            return message.clone();
        }
        format!("[convex-embedded:{}] {self}", self.code())
    }
}

impl From<storage::StorageError> for BridgeError {
    fn from(error: storage::StorageError) -> Self {
        Self::Storage(error)
    }
}

#[cfg(any(target_os = "android", feature = "abi"))]
pub(crate) fn open_path(
    path: String,
    selector_key: Option<String>,
    default_identity_key: Option<String>,
) -> BridgeResult<u64> {
    host::open(path, selector_key, default_identity_key)
}

pub(crate) fn open_path_with(
    path: String,
    selector_key: Option<String>,
    default_identity_key: Option<String>,
    opened: runner::Settled<u64>,
) {
    host::open_with(path, selector_key, default_identity_key, opened);
}

pub(crate) fn delete_path(path: &str) -> BridgeResult<()> {
    Ok(storage::EmbeddedStore::delete(path)?)
}

/// Deletes on a thread of its own, since removing a store's files blocks; `deleted` settles from it.
pub(crate) fn delete_path_with(path: String, deleted: runner::Settled<()>) {
    std::thread::Builder::new()
        .name("convex-embedded-mobile-delete".to_owned())
        .spawn(move || {
            deleted.send(delete_path(&path).map_err(|error| binding::Failure(error.marker())));
        })
        .ok();
}

pub(crate) fn export_file(handle: u64, op: u32, size: u64, path: &str) -> BridgeResult<bool> {
    host::read(handle)?.export(op, size, path)
}

pub(crate) fn transfer_chunk(
    handle: u64,
    op: u32,
    index: u32,
    out: &mut Vec<u8>,
) -> BridgeResult<bool> {
    host::read(handle)?.chunk(op, index, out)
}

pub(crate) fn frame(handle: u64, socket: u32, message: String) -> BridgeResult<bool> {
    host::read(handle)?.frame(socket, message)
}

pub(crate) fn transfer_append(handle: u64, op: u32, piece: &[u8]) -> BridgeResult<()> {
    host::read(handle)?.transfer(op, piece)
}

#[cfg(any(target_os = "android", feature = "abi"))]
pub(crate) fn close_handle(handle: u64) -> BridgeResult<()> {
    host::close(handle)
}

pub(crate) fn close_handle_with(handle: u64, stopped: runner::Settled<()>) {
    host::close_with(handle, stopped);
}

/// Answers the call `bytes` encodes through `answer` (`StoreHost::post`).
pub(crate) fn post_bytes(handle: u64, bytes: &[u8], answer: host::Answer) {
    match host::read(handle) {
        Ok(host) => host.post(bytes, answer),
        Err(error) => answer.send(binding::Reply::failed(binding::Failure(error.marker()))),
    }
}
