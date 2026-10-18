//! The replication client behind the call table's remote operations, and the host it calls back:
//! the driver's performer on a thread of its own, its socket, clocks and transfers the host
//! JavaScript's.

use std::sync::{Arc, Mutex, PoisonError};

use binding::{Delivery, Failure, HostReply, RemoteOptions, Reply, Resident, Settle, Tick};
use napi::bindgen_prelude::{CallbackContext, PromiseRaw, Uint8Array, Unknown};
use napi::threadsafe_function::{ThreadsafeFunction, ThreadsafeFunctionCallMode};
use napi::Status;
use remote::{RemoteConfig, RemoteScope};

use crate::lane::{store_closed, Inner, Lane};

/// The host's one function: an encoded host call in, the promise of its encoded reply out.
pub type HostFunction =
    ThreadsafeFunction<Uint8Array, PromiseRaw<'static, Uint8Array>, Uint8Array, Status, false>;

/// The host's one function, as the performer pushes its calls through it.
#[derive(Clone)]
pub(crate) struct Host {
    function: Arc<HostFunction>,
}

/// Where one host call's reply goes, sent exactly once: a call the host never answers (its
/// function released, its promise collected unsettled) answers as failed when the last holder of
/// it drops.
#[derive(Clone)]
struct Pending(Arc<Mutex<Option<HostReply>>>);

impl Pending {
    fn send(&self, reply: Vec<u8>) {
        let send = self.0.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(send) = send {
            send(reply);
        }
    }

    fn fail(&self, message: String) {
        self.send(Reply::failed(Failure(message)));
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        if Arc::strong_count(&self.0) == 1 {
            self.fail("the host dropped a call".to_owned());
        }
    }
}

impl Host {
    pub(crate) fn new(function: HostFunction) -> Self {
        Self {
            function: Arc::new(function),
        }
    }

    /// Queues the call to the JavaScript thread; its reply reaches `reply` once the host's
    /// promise settles, never waited for here.
    fn push(&self, request: Vec<u8>, reply: HostReply) {
        let pending = Pending(Arc::new(Mutex::new(Some(reply))));
        let held = pending.clone();
        let status = self.function.call_with_return_value(
            Uint8Array::from(request),
            ThreadsafeFunctionCallMode::NonBlocking,
            move |returned, _| {
                let promise = match returned {
                    Ok(promise) => promise,
                    Err(error) => {
                        held.fail(error.reason);
                        return Ok(());
                    }
                };
                let rejected = held.clone();
                promise
                    .then(move |answered: CallbackContext<Uint8Array>| {
                        held.send(answered.value.to_vec());
                        Ok(())
                    })?
                    .catch(move |_: CallbackContext<Unknown>| {
                        rejected.fail("the host rejected a call".to_owned());
                        Ok(())
                    })?;
                Ok(())
            },
        );
        if status != Status::Ok {
            pending.fail(format!("the host refused a call: {status}"));
        }
    }
}

/// Closes the client, waiting on this thread for the driver to end: called on a thread that
/// serves nothing else.
pub(crate) fn close(remote: &Resident) -> napi::Result<()> {
    let (closed, answer) = std::sync::mpsc::sync_channel(1);
    remote.close(Box::new(move |result| {
        closed.send(result).ok();
    }));
    answer
        .recv()
        .unwrap_or(Ok(()))
        .map_err(|Failure(message)| napi::Error::from_reason(message))
}

impl binding::Remote for Lane {
    fn remote_start(&self, options: RemoteOptions, settle: Settle<()>) {
        settle(self.start(options));
    }

    /// The client stays reachable while it closes: its last effects go through it.
    fn remote_close(&self, settle: Settle<()>) {
        let Ok(remote) = self.resident() else {
            return settle(Ok(()));
        };
        let lane = self.clone();
        remote.close(Box::new(move |closed| {
            if let Some(inner) = lane.lock().as_mut() {
                inner.remote.take();
            }
            settle(closed);
        }));
    }

    fn remote_pull(&self, local_progress: bool, settle: Settle<Tick>) {
        match self.resident() {
            Ok(remote) => remote.pull(local_progress, settle),
            Err(failure) => settle(Err(failure)),
        }
    }

    fn remote_identity(&self, settle: Settle<binding::RemoteIdentity>) {
        match self.resident() {
            Ok(remote) => remote.identity(settle),
            Err(failure) => settle(Err(failure)),
        }
    }

    fn remote_scope_write(&self, scope: binding::Scope, settle: Settle<()>) {
        match self.resident() {
            Ok(remote) => remote.scope_write(RemoteScope::from(scope), settle),
            Err(failure) => settle(Err(failure)),
        }
    }

    fn remote_next(&self, settle: Settle<Vec<binding::HostRequest>>) {
        settle(Err(Self::pushed()));
    }

    fn remote_answer(&self, _id: u32, _reply: Vec<u8>, settle: Settle<()>) {
        settle(Err(Self::pushed()));
    }

    fn remote_frame(&self, socket: u32, message: String, settle: Settle<bool>) {
        match self.resident() {
            Ok(remote) => remote.frame(socket, message, Box::new(move |taken| settle(Ok(taken)))),
            Err(failure) => settle(Err(failure)),
        }
    }

    fn remote_closed(&self, socket: u32, reason: String, settle: Settle<()>) {
        settle(self.resident().map(|remote| remote.closed(socket, reason)));
    }

    fn remote_retry(&self, settle: Settle<()>) {
        settle(self.resident().map(|remote| remote.retry()));
    }

    fn remote_network(&self, online: bool, settle: Settle<()>) {
        settle(self.resident().map(|remote| remote.network(online)));
    }
}

impl Lane {
    #[cold]
    #[inline(never)]
    fn pushed() -> Failure {
        Failure("the addon pushes its host's calls; nothing polls for them".to_owned())
    }

    fn resident(&self) -> Result<Resident, Failure> {
        self.lock()
            .as_ref()
            .and_then(|inner| inner.remote.clone())
            .ok_or_else(|| Failure("remote client is not started".to_owned()))
    }

    fn start(&self, options: RemoteOptions) -> Result<(), Failure> {
        let mut inner = self.lock();
        let inner = inner
            .as_mut()
            .ok_or_else(|| Failure(store_closed().reason))?;
        if inner.remote.is_some() {
            return Err(Failure("remote client is already started".to_owned()));
        }
        inner.remote = Some(Self::open(inner, options)?);
        Ok(())
    }

    fn open(inner: &Inner, options: RemoteOptions) -> Result<Resident, Failure> {
        let config = RemoteConfig::try_from(options)?;
        let host = inner
            .host
            .clone()
            .ok_or_else(|| Failure("the remote client requires a host".to_owned()))?;
        let delivery = Delivery::Push(Box::new(move |request, reply| host.push(request, reply)));
        let (resident, performer) = Resident::open(
            config,
            binding::LaneStore::from(inner.jobs.clone()),
            delivery,
        );
        std::thread::Builder::new()
            .name("convex-embedded-remote".to_owned())
            .spawn(move || performer.serve())
            .map_err(|error| {
                Failure(format!(
                    "[convex-embedded:EMBEDDED_RUNTIME] failed to spawn the remote thread: {error}"
                ))
            })?;
        Ok(resident)
    }
}
