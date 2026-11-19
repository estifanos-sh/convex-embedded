//! The Node and Bun addon: one N-API class over the device's core, on the thread that opened it,
//! which every call and exchange reaches synchronously.
#![expect(
    clippy::needless_pass_by_value,
    reason = "a #[napi] export receives each argument as an owned value converted from JS, and \
              an expect on the function itself goes unfulfilled in the code napi generates for it"
)]

use kernel::{Core, Time};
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

/// docs/spec/sync/driver.yaml, Early
#[napi]
#[must_use]
pub fn dial(deployment: String, header: Option<String>) -> Option<Vec<String>> {
    kernel::dial(&deployment, header).map(|(url, header)| vec![url, header])
}

/// One open store's core, until `close` takes it. A store the application drops without `close`
/// closes as `close` would, when its finalizer runs.
#[napi]
pub struct Store {
    core: Option<Core>,
    now: Time,
}

#[napi]
impl Store {
    /// Opens the store at `path` under `key`, the store's key its host read from its secret slot
    /// (docs/spec/storage/cipher.md, Key).
    #[napi(factory)]
    pub fn open(
        path: String,
        entropy: Uint8Array,
        key: Uint8Array,
        mono_ms: f64,
        wall_ms: f64,
        selector_key: Option<String>,
        default_identity_key: Option<String>,
    ) -> napi::Result<Self> {
        let selector_key = selector_key.unwrap_or_default();
        let default_identity_key = default_identity_key.unwrap_or_else(|| selector_key.clone());
        let entropy = entropy.as_ref().try_into().map_err(|_| {
            failed(StorageError::InvalidArgument(
                "open requires 32 bytes of host entropy".to_owned(),
            ))
        })?;
        let key = key.as_ref().try_into().map_err(|_| {
            failed(StorageError::InvalidArgument(
                "open requires the store's 32-byte key".to_owned(),
            ))
        })?;
        let now = time(mono_ms, wall_ms)?;
        let core = Core::open(
            &path,
            &selector_key,
            &default_identity_key,
            entropy,
            key,
            now,
        )
        .map_err(failed)?;
        Ok(Self {
            core: Some(core),
            now,
        })
    }

    /// Deletes the store at `path`, refused while any store holds it open.
    #[napi]
    pub fn delete(path: String) -> napi::Result<()> {
        EmbeddedStore::delete(&path).map_err(failed)
    }

    /// One call of the table, answered now. A call whose last argument is bytes hands them apart
    /// as `tail`, which follows `request`.
    #[napi]
    pub fn call(
        &mut self,
        mono_ms: f64,
        wall_ms: f64,
        request: Uint8Array,
        tail: Option<Uint8Array>,
    ) -> napi::Result<Uint8Array> {
        self.now = time(mono_ms, wall_ms)?;
        let core = self.core.as_mut().ok_or_else(closed)?;
        let reply = match tail {
            Some(tail) => core.call(self.now, &[&*request, &*tail].concat()),
            None => core.call(self.now, &request),
        };
        Ok(Uint8Array::from(reply.join()))
    }

    /// The turn's inputs in, the step and the effects the core released out.
    #[napi]
    pub fn exchange(
        &mut self,
        mono_ms: f64,
        wall_ms: f64,
        inputs: Uint8Array,
    ) -> napi::Result<Uint8Array> {
        self.now = time(mono_ms, wall_ms)?;
        let core = self.core.as_mut().ok_or_else(closed)?;
        Ok(Uint8Array::from(core.exchange(self.now, &inputs)))
    }

    #[napi]
    pub fn close(&mut self, mono_ms: f64, wall_ms: f64) -> napi::Result<()> {
        self.now = time(mono_ms, wall_ms)?;
        self.core
            .take()
            .map_or(Ok(()), |mut core| core.close(self.now).map_err(failed))
    }
}

#[cfg(feature = "heap")]
#[napi]
impl Store {
    #[napi]
    pub fn stall(&self) -> Option<String> {
        self.core.as_ref().and_then(kernel::Core::stall)
    }

    /// The live bytes each part of the core frees, once its pending turns ran, as JSON; closes it.
    #[napi(js_name = "heapParts")]
    pub fn heap_parts(&mut self) -> napi::Result<String> {
        let live = || crate::counted::HEAP.process().live;
        let mut core = self.core.take().ok_or_else(closed)?;
        let mut turns = 0_u64;
        while binding::Reply::decode(&core.exchange(self.now, &[]), &mut |input| {
            let busy = input.bool()?;
            input.take(input.rest().len())?;
            Ok(busy)
        })
        .map_err(|failure| napi::Error::from_reason(failure.bridge()))?
        {
            turns += 1;
        }
        let mut parts = vec![format!("\"live\":{},\"turns\":{turns}", live())];
        for (name, part) in kernel::PARTS {
            let kept = live();
            core.shed(part);
            parts.push(format!("\"{name}\":{}", kept - live()));
        }
        let [memtables, cache, tables, log, frozen] = core.store_parts();
        let kept = live();
        core.close(self.now).map_err(failed)?;
        drop(core);
        let rest = (kept - live())
            .cast_unsigned()
            .saturating_sub(memtables + cache + tables);
        parts.push(format!(
            "\"store memtables\":{memtables},\"store cache\":{cache},\"store tables\":{tables},\"store rest\":{rest},\"log\":{log},\"frozen log\":{frozen}"
        ));
        Ok(format!("{{{}}}", parts.join(",")))
    }
}

impl Store {
    /// The device key the store's secret slot holds for the deployment and partition it stands
    /// in (docs/spec/sync/keys.yaml, Slot), lent to an endpoint's open.
    pub(crate) fn seed(&self) -> Option<&[u8; 32]> {
        Some(self.core.as_ref()?.seed()?.bytes())
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        if let Some(mut core) = self.core.take() {
            #[expect(clippy::unused_result_ok, reason = "a drop has no caller to answer")]
            core.close(self.now).ok();
        }
    }
}

fn time(mono_ms: f64, wall_ms: f64) -> napi::Result<Time> {
    Time::decode(mono_ms, wall_ms).ok_or_else(|| failed(StorageError::Clock))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn closed() -> napi::Error {
    failed(StorageError::Closed)
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn failed(error: StorageError) -> napi::Error {
    napi::Error::from_reason(binding::Failure::from(error).bridge())
}
