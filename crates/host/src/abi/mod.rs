//! docs/spec/runtime/host.yaml, Shim

pub mod c;
#[cfg(feature = "abi-jni")]
pub mod jni;

use binding::Failure;
use thiserror::Error;

use crate::{Host, Settled};

pub(crate) type BridgeResult<T> = Result<T, BridgeError>;

#[derive(Debug, Error)]
pub(crate) enum BridgeError {
    #[error("{0}")]
    Protocol(String),
    #[error("{}", .0.message)]
    Encoded(Failure),
}

impl BridgeError {
    pub(crate) fn failure(&self) -> Failure {
        match self {
            Self::Encoded(failure) => failure.clone(),
            Self::Protocol(message) => Failure::coded("EMBEDDED_INVARIANT", message.clone()),
        }
    }

    pub(crate) fn marker(&self) -> String {
        self.failure().bridge()
    }
}

impl From<Failure> for BridgeError {
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn from(failure: Failure) -> Self {
        Self::Encoded(failure)
    }
}

/// docs/spec/sync/contracts.yaml, Admit; docs/spec/runtime/host.yaml, Shim
fn admit(bridge: &str, wire: &str, storage: &str) -> Result<(), Failure> {
    let parts = [
        ("bridge", bridge, storage::CURRENT_HOST_BRIDGE_CONTRACT_ID),
        ("wire", wire, storage::CURRENT_WIRE_CONTRACT_ID),
        (
            "storage",
            storage,
            storage::CURRENT_STORAGE_BINDING_CONTRACT_ID,
        ),
    ];
    match parts.iter().find(|(_, found, built)| found != built) {
        Some((part, ..)) => Err(mismatched(part)),
        None => Ok(()),
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn mismatched(part: &str) -> Failure {
    Failure::coded(
        "EMBEDDED_RUNTIME",
        format!(
            "Convex Embedded native {part} does not match this package. Rebuild the native application."
        ),
    )
}

/// docs/spec/runtime/host.yaml, Opened
fn open(
    path: String,
    selector_key: Option<String>,
    identity_key: Option<String>,
    key: [u8; 32],
    performer: Box<dyn crate::Performer>,
    opened: Settled<u64>,
) {
    Host::open(
        path,
        selector_key,
        identity_key,
        key,
        performer,
        Settled::new(
            Box::new(move |result: Result<Host, Failure>| opened.send(result.map(Host::handle))),
            || {
                Err(Failure::coded(
                    "EMBEDDED_STORE_ENDED",
                    "the store did not open",
                ))
            },
        ),
    );
}

/// docs/spec/runtime/host.yaml, Shim
fn dial(deployment: &str, header: String) -> Option<String> {
    kernel::dial(deployment, Some(header)).map(|(url, header)| format!("{url}\0{header}"))
}

/// docs/spec/runtime/host.yaml, Shim
fn json_read(text: &str) -> BridgeResult<Vec<u8>> {
    Ok(storage::json::value(text).map_err(Failure::from)?.encode())
}
