//! The storage lane: where a database job runs and how its reply reaches JavaScript.
//!
//! A dedicated storage thread owns all database work: every call posts a job and hands
//! JavaScript a promise the job settles, so `SQLite` I/O never runs on the JS event loop, calls
//! stay FIFO (a commit is visible to the read awaited after it), and the process-global per-path
//! lock can never park the JS thread.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use napi::bindgen_prelude::Object;
use napi::bindgen_prelude::Uint8Array;
use napi::Env;
use storage::{EmbeddedStore, StorageError};

use binding::Resident;

use crate::remote::Host;

pub(crate) type Job = storage::StoreJob;

pub(crate) struct Inner {
    /// Shared so a sync call answers on the JS thread, under the store's lock: a read, or a call
    /// that touches no database. Every write runs on the storage thread.
    pub(crate) store: Arc<EmbeddedStore>,
    pub(crate) jobs: std::sync::mpsc::Sender<Job>,
    pub(crate) remote: Option<Resident>,
    pub(crate) host: Option<Host>,
    pub(crate) thread: std::thread::JoinHandle<()>,
}

impl Inner {
    /// Closes the replication client, then the store as the storage thread's last job.
    pub(crate) fn close(self) -> napi::Result<()> {
        let remote = self.remote.map_or(Ok(()), |remote| {
            remote::executor::block_on(remote.close()).map_err(crate::remote::remote_error)
        });
        binding::close(self.jobs, self.thread).map_err(storage_error)?;
        remote
    }
}

/// What every clone of a lane shares: the open store, until `close` takes it.
struct Shared(Mutex<Option<Inner>>);

impl Drop for Shared {
    /// A store dropped without `close` closes as `close` would, on a thread of its own, since the
    /// finalizer that drops it must not wait: its storage thread ends and its client stops.
    fn drop(&mut self) {
        let Some(inner) = self
            .0
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        else {
            return;
        };
        std::thread::Builder::new()
            .name("convex-embedded-close".to_owned())
            .spawn(move || {
                inner.close().ok();
            })
            .ok();
    }
}

/// One open store's lane, shared by the store and the remote client it runs.
#[derive(Clone)]
pub(crate) struct Lane {
    inner: Arc<Shared>,
}

impl Lane {
    pub(crate) fn new(inner: Inner) -> Self {
        Self {
            inner: Arc::new(Shared(Mutex::new(Some(inner)))),
        }
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, Option<Inner>> {
        lock(&self.inner.0)
    }

    pub(crate) fn store(&self) -> napi::Result<Arc<EmbeddedStore>> {
        self.lock()
            .as_ref()
            .map(|inner| Arc::clone(&inner.store))
            .ok_or_else(store_closed)
    }

    /// Post the call to the storage thread and hand JavaScript the promise its reply settles.
    pub(crate) fn run<'env>(&self, env: &'env Env, request: Vec<u8>) -> napi::Result<Object<'env>> {
        let inner = self.lock();
        let jobs = &inner.as_ref().ok_or_else(store_closed)?.jobs;
        let (deferred, promise) = env.create_deferred::<Uint8Array, _>()?;
        jobs.send(Box::new(move |store| {
            let reply = binding::run(store, &request).join();
            deferred.resolve(move |_| Ok(Uint8Array::from(reply)));
        }))
        .map_err(|_| napi::Error::from_reason("storage thread terminated"))?;
        Ok(promise)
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
