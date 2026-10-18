//! The Node and Bun addon: one N-API class over the device's core, on the thread that opened it,
//! which every call and exchange reaches synchronously.
#![expect(
    clippy::needless_pass_by_value,
    reason = "a #[napi] export receives each argument as an owned value converted from JS, and \
              an expect on the function itself goes unfulfilled in the code napi generates for it"
)]

use device::Core;
use napi::bindgen_prelude::Uint8Array;
use napi_derive::napi;
use storage::{EmbeddedStore, StorageError};

#[napi(js_name = "bindingContractId")]
#[must_use]
pub fn binding_contract_id() -> String {
    storage::CURRENT_STORAGE_BINDING_CONTRACT_ID.to_owned()
}

#[napi(js_name = "contractId")]
#[must_use]
pub fn contract_id() -> String {
    storage::CURRENT_WIRE_CONTRACT_ID.to_owned()
}

/// One open store's core, until `close` takes it. A store the application drops without `close`
/// closes as `close` would, when its finalizer runs.
#[napi]
pub struct Store {
    core: Option<Core>,
}

#[napi]
impl Store {
    #[napi(factory)]
    pub fn open(
        path: String,
        selector_key: Option<String>,
        default_identity_key: Option<String>,
    ) -> napi::Result<Self> {
        let selector_key = selector_key.unwrap_or_default();
        let default_identity_key = default_identity_key.unwrap_or_else(|| selector_key.clone());
        let core = Core::open(&path, &selector_key, &default_identity_key).map_err(failed)?;
        Ok(Self { core: Some(core) })
    }

    /// Deletes the store at `path`, refused while any store holds it open.
    #[napi]
    pub fn delete(path: String) -> napi::Result<()> {
        EmbeddedStore::delete(&path).map_err(failed)
    }

    /// One call of the table, answered now. A call whose last argument is bytes hands them apart
    /// as `tail`, which follows `request`.
    #[napi(ts_args_type = "request: Uint8Array, tail?: Uint8Array")]
    pub fn call(&self, request: Uint8Array, tail: Option<Uint8Array>) -> napi::Result<Uint8Array> {
        let core = self.core.as_ref().ok_or_else(closed)?;
        let reply = match tail {
            Some(tail) => core.call(&[&*request, &*tail].concat()),
            None => core.call(&request),
        };
        Ok(Uint8Array::from(reply.join()))
    }

    /// The turn's inputs in, the step and the effects the core released out.
    #[napi]
    pub fn exchange(&mut self, inputs: Uint8Array) -> napi::Result<Uint8Array> {
        let core = self.core.as_mut().ok_or_else(closed)?;
        Ok(Uint8Array::from(core.exchange(&inputs)))
    }

    #[napi]
    pub fn close(&mut self) -> napi::Result<()> {
        self.core
            .take()
            .map_or(Ok(()), |mut core| core.close().map_err(failed))
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        if let Some(mut core) = self.core.take() {
            core.close().ok();
        }
    }
}

#[cold]
#[inline(never)]
fn closed() -> napi::Error {
    napi::Error::from_reason("Store is closed")
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "passed as a fn item to Result::map_err, which hands over the error by value"
)]
#[cold]
#[inline(never)]
fn failed(error: StorageError) -> napi::Error {
    napi::Error::from_reason(format!("[convex-embedded:{}] {error}", error.code()))
}
