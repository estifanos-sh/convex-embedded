//! The ABIs a platform calls its store's core through, each a thin shim over [`Host`]: the C ABI
//! (`abi-c`, the iOS library and React Native's module) and JNI (`abi-jni`, the Android library
//! and React Native Android's platform). A platform names its store by the handle its open
//! answered; the caller never enters the store, and a wait for a reply keeps no lock the core
//! needs.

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
    #[inline(never)]
    fn from(failure: Failure) -> Self {
        Self::Encoded(failure)
    }
}

/// Admits a platform whose generated contracts are `bridge`, `wire` and `storage` only when this
/// library was built from the same package: every platform refuses a mismatch alike,
/// `EMBEDDED_RUNTIME` (docs/spec/sync/contracts.yaml, Admit).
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
#[inline(never)]
fn mismatched(part: &str) -> Failure {
    Failure::coded(
        "EMBEDDED_RUNTIME",
        format!(
            "Convex Embedded native {part} does not match this package. Rebuild the native application."
        ),
    )
}

/// Opens the store at `path`, settling `opened` with the handle its platform names it by.
fn open(
    path: String,
    selector_key: Option<String>,
    identity_key: Option<String>,
    performer: Box<dyn crate::Performer>,
    opened: Settled<u64>,
) {
    Host::open(
        path,
        selector_key,
        identity_key,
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

/// docs/spec/sync/driver.yaml, Early: the URL and header, a NUL between them.
fn dial(deployment: &str, header: String) -> Option<String> {
    kernel::dial(deployment, Some(header)).map(|(url, header)| format!("{url}\0{header}"))
}

/// The value encoding of the Convex value the Convex JSON `text` spells: how a native SDK's
/// arguments, JSON text as Convex's own clients hand them over, reach a call.
fn json_read(text: &str) -> BridgeResult<Vec<u8>> {
    Ok(storage::json::value(text).map_err(Failure::from)?.encode())
}

/// The Convex JSON of the value `bytes` encodes: how a native SDK hands an answer to the
/// application's decoder, as Convex's own clients do.
fn json_write(bytes: &[u8]) -> BridgeResult<String> {
    let value = value::Value::decode(bytes).map_err(Failure::from)?;
    let mut out = String::new();
    storage::json::write(&value, &mut out);
    Ok(out)
}
