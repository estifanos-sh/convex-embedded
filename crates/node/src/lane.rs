//! The storage lane: where a database job runs and how its result reaches JavaScript.
//!
//! On native targets a dedicated storage thread owns all database work: every method posts a
//! job and hands JavaScript a promise the job settles, so `SQLite` I/O never runs on the JS
//! event loop, calls stay FIFO (a commit is visible to the read awaited after it), and the
//! process-global per-path lock can never park the JS thread. On wasm the OPFS runtime worker
//! that instantiated the module is the dedicated storage thread — its sync-access handles are
//! unreachable from napi's async-work child threads — so every job runs inline on the calling
//! worker and the TS adapter awaits plain values the same as promises.

#[cfg(not(target_arch = "wasm32"))]
use std::marker::PhantomData;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use napi::bindgen_prelude::{ToNapiValue, TypeName, ValueType};
use napi::Env;
#[cfg(not(target_arch = "wasm32"))]
use napi::JsObject;
use storage::{EmbeddedStore, StorageError};

use crate::remote::Resident;

#[cfg(not(target_arch = "wasm32"))]
pub(crate) type Job = Box<dyn FnOnce(&EmbeddedStore) + Send>;

pub(crate) struct Inner {
    /// Shared so `clock.read` (clock-only, no I/O) can stay synchronous on the JS thread.
    /// No database call may run through this handle outside the storage thread.
    pub(crate) store: Arc<EmbeddedStore>,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) jobs: std::sync::mpsc::Sender<Job>,
    pub(crate) remote: Option<Resident>,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) thread: Option<std::thread::JoinHandle<()>>,
}

/// One open store's lane, shared by the store and every receiver it hands out.
#[derive(Clone)]
pub(crate) struct Lane {
    inner: Arc<Mutex<Option<Inner>>>,
}

/// What a lane job hands back to JavaScript: a promise the storage thread settles on native,
/// the value itself on wasm.
#[cfg(not(target_arch = "wasm32"))]
pub struct Reply<T> {
    promise: JsObject,
    value: PhantomData<T>,
}

#[cfg(target_arch = "wasm32")]
pub struct Reply<T>(T);

#[cfg(not(target_arch = "wasm32"))]
impl<T> ToNapiValue for Reply<T> {
    unsafe fn to_napi_value(
        env: napi::sys::napi_env,
        value: Self,
    ) -> napi::Result<napi::sys::napi_value> {
        unsafe { JsObject::to_napi_value(env, value.promise) }
    }
}

#[cfg(target_arch = "wasm32")]
impl<T: ToNapiValue> ToNapiValue for Reply<T> {
    unsafe fn to_napi_value(
        env: napi::sys::napi_env,
        value: Self,
    ) -> napi::Result<napi::sys::napi_value> {
        unsafe { T::to_napi_value(env, value.0) }
    }
}

impl<T> TypeName for Reply<T> {
    fn type_name() -> &'static str {
        "Reply"
    }

    fn value_type() -> ValueType {
        ValueType::Object
    }
}

impl Lane {
    pub(crate) fn new(inner: Inner) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Some(inner))),
        }
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, Option<Inner>> {
        lock(&self.inner)
    }

    pub(crate) fn store(&self) -> napi::Result<Arc<EmbeddedStore>> {
        self.lock()
            .as_ref()
            .map(|inner| Arc::clone(&inner.store))
            .ok_or_else(store_closed)
    }

    /// Post a job to the storage thread and hand JavaScript the promise it settles.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn run<T, F>(&self, env: Env, work: F) -> napi::Result<Reply<T>>
    where
        T: ToNapiValue + Send + 'static,
        F: FnOnce(&EmbeddedStore) -> Result<T, StorageError> + Send + 'static,
    {
        let jobs = self
            .lock()
            .as_ref()
            .map(|inner| inner.jobs.clone())
            .ok_or_else(store_closed)?;
        let (deferred, promise) = env.create_deferred::<T, _>()?;
        jobs.send(Box::new(move |store| match work(store) {
            Ok(value) => deferred.resolve(move |_| Ok(value)),
            Err(error) => deferred.reject(storage_error(error)),
        }))
        .map_err(|_| napi::Error::from_reason("storage thread terminated"))?;
        Ok(Reply {
            promise,
            value: PhantomData,
        })
    }

    /// Run the job inline on the OPFS runtime worker.
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn run<T, F>(&self, _env: Env, work: F) -> napi::Result<Reply<T>>
    where
        T: ToNapiValue + Send + 'static,
        F: FnOnce(&EmbeddedStore) -> Result<T, StorageError> + Send + 'static,
    {
        let store = self.store()?;
        work(&store).map(Reply).map_err(storage_error)
    }
}

pub(crate) fn store_closed() -> napi::Error {
    napi::Error::from_reason("Store is closed")
}

/// The guarded state is an Option swap; a poisoned guard is safe to recover.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "passed as a fn item to Result::map_err, which hands over the error by value"
)]
pub(crate) fn storage_error(e: StorageError) -> napi::Error {
    napi::Error::from_reason(format!("[convex-embedded:{}] {e}", e.code()))
}
