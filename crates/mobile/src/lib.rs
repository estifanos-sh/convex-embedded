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
    cem_bridge_contract_id, cem_buffer_free, cem_call, cem_clock_read_value, cem_close,
    cem_delete_path, cem_export_file, cem_file_append, cem_frame, cem_open_path, cem_request,
    cem_rows_walk, cem_storage_binding_contract_id, cem_transfer_append, cem_transfer_chunk,
    cem_wire_contract_id, CemBuffer, CemRowSink, CemSettle,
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

pub(crate) fn open_path(
    path: String,
    selector_key: Option<String>,
    default_identity_key: Option<String>,
) -> BridgeResult<u64> {
    host::open(path, selector_key, default_identity_key)
}

pub(crate) fn delete_path(path: &str) -> BridgeResult<()> {
    Ok(storage::EmbeddedStore::delete(path)?)
}

pub(crate) fn clock_read(handle: u64) -> BridgeResult<f64> {
    host::read(handle)?.clock_read()
}

pub(crate) fn export_file(handle: u64, key: &str, path: &str) -> BridgeResult<bool> {
    host::read(handle)?.export(key, path)
}

#[cfg(any(target_os = "android", feature = "abi"))]
pub(crate) fn file_body(handle: u64, key: &str) -> BridgeResult<Option<host::Body>> {
    host::read(handle)?.body(key)
}

#[cfg(any(target_os = "android", feature = "abi"))]
pub(crate) fn file_chunks(
    handle: u64,
    body: host::Body,
    visit: &mut dyn FnMut(&[u8]),
) -> BridgeResult<bool> {
    host::read(handle)?.chunks(body, visit)
}

pub(crate) fn transfer_chunk(
    handle: u64,
    op: u32,
    index: u32,
    out: &mut Vec<u8>,
) -> BridgeResult<bool> {
    host::read(handle)?.chunk(host::Source::Transfer(op), index, out)
}

pub(crate) fn frame(handle: u64, socket: u32, message: String) -> BridgeResult<bool> {
    host::read(handle)?.frame(socket, message)
}

pub(crate) fn file_append(handle: u64, stage: i64, piece: &[u8]) -> BridgeResult<()> {
    host::read(handle)?.append(content_id(stage)?, piece)
}

pub(crate) fn transfer_append(handle: u64, op: u32, piece: &[u8]) -> BridgeResult<()> {
    host::read(handle)?.transfer(op, piece)
}

/// A stage or content id as the bridge carries it, a signed 64-bit integer on both platforms.
fn content_id(id: i64) -> BridgeResult<u64> {
    u64::try_from(id).map_err(|_| BridgeError::Protocol(format!("{id} names no file content")))
}

pub(crate) fn close_handle(handle: u64) -> BridgeResult<()> {
    host::close(handle)
}

pub(crate) fn request_bytes(handle: u64, bytes: &[u8]) -> Vec<u8> {
    match host::read(handle) {
        Ok(host) => host.call(bytes),
        Err(error) => binding::Reply::failed(binding::Failure(error.marker())),
    }
}

/// Answers the call `bytes` encodes through `answer` (`StoreHost::post`).
pub(crate) fn post_bytes(handle: u64, bytes: &[u8], answer: host::Answer) {
    match host::read(handle) {
        Ok(host) => host.post(bytes, answer),
        Err(error) => answer.send(binding::Reply::failed(binding::Failure(error.marker()))),
    }
}
