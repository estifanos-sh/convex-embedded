//! Mobile FFI host for the embedded store.
//!
//! The foreign-language layer owns opaque integer handles. A process registry resolves those
//! handles to stores, and every database operation is serialized through one FIFO worker. Each
//! request is one encoded call of the storage binding's table (`crates/binding`), and each
//! response its encoded reply.

mod ffi;
mod host;
#[cfg(target_os = "android")]
mod jni;
mod remote;

pub use ffi::{
    cem_bridge_contract_id, cem_buffer_free, cem_clock_read_value, cem_close, cem_delete_path,
    cem_export_file, cem_open_path, cem_request, cem_storage_binding_contract_id,
    cem_wire_contract_id, CemBuffer,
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
    Storage(storage::StorageError),
}

impl BridgeError {
    fn code(&self) -> &'static str {
        match self {
            Self::Closed(_) => "closed",
            Self::Host(_) => "host",
            Self::Protocol(_) => "protocol",
            Self::Storage(error) => error.code(),
        }
    }

    fn marker(&self) -> String {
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

pub(crate) fn export_file(handle: u64, key: String, path: String) -> BridgeResult<bool> {
    host::read(handle)?.export(key, path)
}

pub(crate) fn close_handle(handle: u64) -> BridgeResult<()> {
    host::close(handle)
}

pub(crate) fn request_bytes(handle: u64, bytes: Vec<u8>) -> Vec<u8> {
    match host::read(handle) {
        Ok(host) => host.call(bytes),
        Err(error) => binding::Reply::failed(binding::Failure(error.marker())),
    }
}
