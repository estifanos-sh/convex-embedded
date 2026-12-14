//! docs/spec/runtime/addon.yaml, Native
#![expect(
    clippy::needless_pass_by_value,
    reason = "a #[napi] export receives each argument as an owned value converted from JS, and \
              an expect on the function itself goes unfulfilled in the code napi generates for it"
)]

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, OnceLock};

use kernel::{Core, Time};
use napi::Status;
use napi::bindgen_prelude::Uint8Array;
use napi::threadsafe_function::{ThreadsafeFunction, ThreadsafeFunctionCallMode};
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

/// docs/spec/runtime/addon.yaml, Native
#[napi]
pub struct Store {
    state: State,
    now: Time,
    /// docs/spec/runtime/addon.yaml, Synced
    woken: Arc<OnceLock<Woken>>,
}

/// docs/spec/runtime/addon.yaml, Synced
type Woken = ThreadsafeFunction<(), (), (), Status, false, true>;

/// docs/spec/storage/end.md, Unwind
enum State {
    Open(Box<Core>),
    Panicked,
    Closed,
}

#[napi]
impl Store {
    /// docs/spec/runtime/addon.yaml, Keyed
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
        let woken = Arc::new(OnceLock::<Woken>::new());
        let held = Arc::clone(&woken);
        let core = caught(|| {
            let syncer = host::SyncThread::open(move || {
                if let Some(woken) = held.get() {
                    woken.call((), ThreadsafeFunctionCallMode::NonBlocking);
                }
            })
            .map_err(|failure| napi::Error::from_reason(failure.bridge()))?;
            Core::open(
                &path,
                &selector_key,
                &default_identity_key,
                entropy,
                key,
                now,
                std::sync::Arc::new(syncer),
            )
            .map_err(failed)
        })?;
        Ok(Self {
            state: State::Open(Box::new(core)),
            now,
            woken,
        })
    }

    /// docs/spec/runtime/addon.yaml, Synced
    #[napi]
    pub fn synced(&self, woken: Woken) {
        #[expect(
            clippy::unused_result_ok,
            reason = "docs/spec/runtime/addon.yaml, Synced"
        )]
        self.woken.set(woken).ok();
    }

    /// docs/spec/runtime/addon.yaml, Native
    #[napi]
    pub fn delete(path: String) -> napi::Result<()> {
        caught(|| EmbeddedStore::delete(&path).map_err(failed))
    }

    /// docs/spec/runtime/addon.yaml, Native
    #[napi]
    pub fn call(
        &mut self,
        mono_ms: f64,
        wall_ms: f64,
        request: Uint8Array,
        tail: Option<Uint8Array>,
    ) -> napi::Result<Uint8Array> {
        let now = time(mono_ms, wall_ms)?;
        self.served(now, |core| {
            let reply = match &tail {
                Some(tail) => core.call(now, &[&*request, &**tail].concat()),
                None => core.call(now, &request),
            };
            Uint8Array::from(reply.join())
        })
    }

    /// docs/spec/runtime/addon.yaml, Native
    #[napi]
    pub fn exchange(
        &mut self,
        mono_ms: f64,
        wall_ms: f64,
        inputs: Uint8Array,
    ) -> napi::Result<Uint8Array> {
        let now = time(mono_ms, wall_ms)?;
        self.served(now, |core| Uint8Array::from(core.exchange(now, &inputs)))
    }

    #[napi]
    pub fn close(&mut self, mono_ms: f64, wall_ms: f64) -> napi::Result<()> {
        self.now = time(mono_ms, wall_ms)?;
        match std::mem::replace(&mut self.state, State::Closed) {
            State::Open(mut core) => caught(|| core.close(self.now).map_err(failed)),
            State::Panicked | State::Closed => Ok(()),
        }
    }
}

#[cfg(feature = "heap")]
#[napi]
impl Store {
    #[napi]
    pub fn stall(&self) -> Option<String> {
        self.core().and_then(kernel::Core::stall)
    }

    /// docs/spec/storage/end.md, Unwind
    #[napi(js_name = "panicNext")]
    pub fn panic_next(&mut self) {
        if let State::Open(core) = &mut self.state {
            core.panic_next();
        }
    }
}

impl Store {
    /// docs/spec/runtime/addon.yaml, Keyed
    pub(crate) fn seed(&self) -> Option<&[u8; 32]> {
        Some(self.core()?.seed()?.bytes())
    }

    const fn core(&self) -> Option<&Core> {
        match &self.state {
            State::Open(core) => Some(core),
            State::Panicked | State::Closed => None,
        }
    }

    /// docs/spec/storage/end.md, Unwind
    fn served<T>(&mut self, now: Time, work: impl FnOnce(&mut Core) -> T) -> napi::Result<T> {
        self.now = now;
        let core = match &mut self.state {
            State::Open(core) => core,
            State::Panicked => return Err(failed(StorageError::Ended)),
            State::Closed => return Err(closed()),
        };
        catch_unwind(AssertUnwindSafe(|| work(core))).map_err(|_| {
            if let State::Open(core) = std::mem::replace(&mut self.state, State::Panicked) {
                #[expect(
                    clippy::unused_result_ok,
                    reason = "the core already panicked, which the call answers"
                )]
                catch_unwind(AssertUnwindSafe(|| drop(core))).ok();
            }
            panicked()
        })
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        if let State::Open(mut core) = std::mem::replace(&mut self.state, State::Closed) {
            #[expect(clippy::unused_result_ok, reason = "a drop has no caller to answer")]
            catch_unwind(AssertUnwindSafe(|| core.close(self.now))).ok();
        }
    }
}

/// docs/spec/storage/end.md, Unwind
pub(crate) fn caught<T>(work: impl FnOnce() -> napi::Result<T>) -> napi::Result<T> {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|_| Err(panicked()))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn panicked() -> napi::Error {
    napi::Error::from_reason(
        binding::Failure::coded("EMBEDDED_INVARIANT", "the store's core panicked").bridge(),
    )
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
