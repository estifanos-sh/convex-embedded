//! The storage lane: where a database job runs and how its reply reaches JavaScript.
//!
//! A dedicated storage thread owns the store's jobs: a call posts one and hands JavaScript a
//! ticket its reply settles, so calls stay FIFO (a commit is visible to the read awaited after
//! it) and the process-global per-path lock can never park the JS thread. A mutation's run
//! commits on the JS thread and posts the maintenance its commit owes to the storage thread.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use napi::bindgen_prelude::{Either, FnArgs, Uint8Array};
use napi::threadsafe_function::{ThreadsafeFunction, ThreadsafeFunctionCallMode};
use napi::Status;
use storage::{EmbeddedStore, StorageError};

use binding::Resident;

use crate::remote::Host;

pub(crate) type Job = storage::StoreJob;

pub(crate) struct Inner {
    /// Shared so a sync call answers on the JS thread, under the store's lock: a read, a call
    /// that touches no database, or a step of a mutation's run.
    pub(crate) store: Arc<EmbeddedStore>,
    pub(crate) jobs: storage::Jobs,
    pub(crate) remote: Option<Resident>,
    pub(crate) host: Option<Host>,
    pub(crate) settle: Option<Settle>,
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

    /// Posts the call to the storage thread, answering the ticket its reply settles.
    pub(crate) fn run(&self, request: Vec<u8>) -> napi::Result<u32> {
        let inner = self.lock();
        let inner = inner.as_ref().ok_or_else(store_closed)?;
        let settle = inner.settle.clone().ok_or_else(Settle::missing)?;
        let ticket = settle.ticket();
        inner
            .jobs
            .send(Box::new(move |store| {
                settle.reply(ticket, binding::run(store, &request).join());
            }))
            .map_err(|_| napi::Error::from_reason("storage thread terminated"))?;
        Ok(ticket)
    }

    /// Answers a sync call on this thread, under the store's lock, and posts the step its commits
    /// owe, if it committed here.
    pub(crate) fn sync(&self, request: &[u8]) -> napi::Result<Vec<u8>> {
        let reply = binding::run(&*self.store()?, request).join();
        self.lock()
            .as_ref()
            .ok_or_else(store_closed)?
            .jobs
            .owed()
            .map_err(storage_error)?;
        Ok(reply)
    }

    /// Answers the call on this thread when no job is posted or running, as a job posted now
    /// would stand; posts it otherwise, answering its ticket.
    pub(crate) fn behind(&self, request: &[u8]) -> napi::Result<Either<Vec<u8>, u32>> {
        let jobs = self.lock().as_ref().ok_or_else(store_closed)?.jobs.clone();
        let mut reply = Vec::new();
        if jobs.behind(&mut |store| reply = binding::run(store, request).join()) {
            jobs.owed().map_err(storage_error)?;
            return Ok(Either::A(reply));
        }
        Ok(Either::B(self.run(request.to_vec())?))
    }

    /// Where the replies of the store's later calls go.
    pub(crate) fn settle(&self) -> napi::Result<Settle> {
        self.lock()
            .as_ref()
            .ok_or_else(store_closed)?
            .settle
            .clone()
            .ok_or_else(Settle::missing)
    }
}

/// The JavaScript function every later reply reaches, as its ticket and its bytes.
pub type SettleFunction =
    ThreadsafeFunction<FnArgs<(u32, Uint8Array)>, (), FnArgs<(u32, Uint8Array)>, Status, false>;

/// The one threadsafe function a store's later replies reach JavaScript through, for the store's
/// life, each named by the ticket its call answered: a call that settles later costs a message
/// on it, never a threadsafe function of its own.
#[derive(Clone)]
pub(crate) struct Settle {
    function: Arc<SettleFunction>,
    tickets: Arc<AtomicU32>,
}

impl Settle {
    pub(crate) fn new(function: SettleFunction) -> Self {
        Self {
            function: Arc::new(function),
            tickets: Arc::new(AtomicU32::new(0)),
        }
    }

    /// The ticket a later reply names its call by.
    pub(crate) fn ticket(&self) -> u32 {
        self.tickets.fetch_add(1, Ordering::Relaxed)
    }

    /// Hands `reply` to JavaScript, under `ticket`.
    pub(crate) fn reply(&self, ticket: u32, reply: Vec<u8>) {
        self.function.call(
            FnArgs::from((ticket, Uint8Array::from(reply))),
            ThreadsafeFunctionCallMode::NonBlocking,
        );
    }

    #[cold]
    #[inline(never)]
    fn missing() -> napi::Error {
        napi::Error::from_reason("the store has no function to settle its calls through")
    }
}

#[cold]
#[inline(never)]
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
#[cold]
#[inline(never)]
pub(crate) fn storage_error(e: StorageError) -> napi::Error {
    napi::Error::from_reason(format!("[convex-embedded:{}] {e}", e.code()))
}
