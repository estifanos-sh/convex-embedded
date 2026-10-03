//! The Node and Bun addon: one N-API class answering the call table, and the one function it calls
//! its host back through.
#![expect(
    clippy::needless_pass_by_value,
    reason = "a #[napi] export receives each argument as an owned value converted from JS, and \
              an expect on the function itself goes unfulfilled in the code napi generates for it"
)]

use std::sync::Arc;
use std::task::{Context, Poll};

use binding::{Mode, Reply};
use futures_util::task::noop_waker_ref;
use futures_util::FutureExt;
use napi::bindgen_prelude::{Either, Object, Uint8Array};
use napi::Env;
use napi_derive::napi;
use storage::EmbeddedStore;

use crate::jobs::Job;
use crate::lane::{store_closed, Inner, Lane};
use crate::remote::{Host, HostFunction};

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

#[napi]
pub struct Store {
    pub(crate) lane: Lane,
}

#[napi]
impl Store {
    /// One call of the table, answered by its encoded reply: a store job on the storage lane, a
    /// sync call on this thread, or the replication client's once it settles.
    #[napi(ts_return_type = "Promise<Uint8Array> | Uint8Array")]
    pub fn call<'env>(&self, env: &'env Env, request: Uint8Array) -> napi::Result<Answer<'env>> {
        match binding::route(&request) {
            Some(Mode::Lane) => Ok(Either::B(self.lane.run(env, request.to_vec())?)),
            Some(Mode::Sync) => Ok(reply(binding::answer(&*self.lane.store()?, &request))),
            Some(Mode::Remote) => self.remote_call(env, &request),
            None => Ok(reply(Reply::refused(binding::Refusal::operation()))),
        }
    }

    /// A sync call, answered on this thread.
    #[napi]
    pub fn call_sync(&self, request: Uint8Array) -> napi::Result<Uint8Array> {
        Ok(Uint8Array::from(binding::answer(
            &*self.lane.store()?,
            &request,
        )))
    }

    /// The function the store calls its host through: an encoded host call in, the encoded reply
    /// (or nothing, for a posted one) out.
    #[napi]
    pub fn host(&self, handler: HostFunction) -> napi::Result<()> {
        let host = Host::new(handler);
        self.lane.lock().as_mut().ok_or_else(store_closed)?.host = Some(host);
        Ok(())
    }

    /// A remote call's reply: on this thread when it settles at once, as a frame handed to the
    /// actor does; otherwise a promise the executor settles.
    fn remote_call<'env>(&self, env: &'env Env, request: &[u8]) -> napi::Result<Answer<'env>> {
        let call = match binding::RemoteCall::decode(request) {
            Ok(call) => call,
            Err(refusal) => return Ok(reply(Reply::refused(refusal))),
        };
        let lane = Lane::clone(&self.lane);
        let mut answer = async move { call.answer(&lane).await }.boxed();
        if let Poll::Ready(answer) = answer
            .as_mut()
            .poll(&mut Context::from_waker(noop_waker_ref()))
        {
            return Ok(reply(answer));
        }
        let (deferred, promise) = env.create_deferred::<Uint8Array, _>()?;
        remote::executor::spawn(
            async move {
                let answer = answer.await;
                deferred.resolve(move |_| Ok(Uint8Array::from(answer)));
            }
            .boxed(),
        );
        Ok(Either::B(promise))
    }
}

/// A call's reply: its bytes when it settled on this thread, else the promise that settles it.
pub type Answer<'env> = Either<Uint8Array, Object<'env>>;

/// The reply itself, answered on this thread as a `Uint8Array` (the browser's N-API has no
/// `Buffer`).
fn reply<'env>(reply: Vec<u8>) -> Answer<'env> {
    Either::A(Uint8Array::from(reply))
}

#[napi]
impl Store {
    /// Opens the store on a thread of its own, answering once it has.
    #[napi(ts_return_type = "Promise<Store>")]
    pub fn open(
        env: &Env,
        path: String,
        selector_key: Option<String>,
        default_identity_key: Option<String>,
    ) -> napi::Result<Object<'_>> {
        let (deferred, promise) = env.create_deferred()?;
        std::thread::Builder::new()
            .name("convex-embedded-open".to_owned())
            .spawn(move || {
                let selector_key = selector_key.unwrap_or_default();
                let default_identity_key =
                    default_identity_key.unwrap_or_else(|| selector_key.clone());
                match open_inner(path, selector_key, default_identity_key) {
                    Ok(inner) => deferred.resolve(move |_| {
                        Ok(Store {
                            lane: Lane::new(inner),
                        })
                    }),
                    Err(error) => deferred.reject(error),
                }
            })
            .map_err(|e| napi::Error::from_reason(format!("failed to spawn open thread: {e}")))?;
        Ok(promise)
    }

    /// Deletes the store at `path` on a thread of its own, refused while any store holds it open.
    #[cfg(not(target_arch = "wasm32"))]
    #[napi(ts_return_type = "Promise<void>")]
    pub fn delete(env: &Env, path: String) -> napi::Result<Object<'_>> {
        let (deferred, promise) = env.create_deferred()?;
        std::thread::Builder::new()
            .name("convex-embedded-delete".to_owned())
            .spawn(move || match EmbeddedStore::delete(&path) {
                Ok(()) => deferred.resolve(|_| Ok(())),
                Err(error) => deferred.reject(crate::lane::storage_error(error)),
            })
            .map_err(|e| napi::Error::from_reason(format!("failed to spawn delete thread: {e}")))?;
        Ok(promise)
    }

    /// Close the store. Jobs already posted drain first, then the storage thread is joined.
    #[napi(ts_return_type = "Promise<void>")]
    pub fn close<'env>(&self, env: &'env Env) -> napi::Result<Object<'env>> {
        let (deferred, promise) = env.create_deferred()?;
        let lane = Lane::clone(&self.lane);
        std::thread::Builder::new()
            .name("convex-embedded-close".to_owned())
            .spawn(move || match close_lane(&lane) {
                Ok(()) => deferred.resolve(|_| Ok(())),
                Err(error) => deferred.reject(error),
            })
            .map_err(|e| napi::Error::from_reason(format!("failed to spawn close thread: {e}")))?;
        Ok(promise)
    }
}

/// Closes the replication client first, while its frames can still reach it, then the store.
fn close_lane(lane: &Lane) -> napi::Result<()> {
    let remote = lane.lock().as_ref().and_then(|inner| inner.remote.clone());
    let remote_result = remote.map_or(Ok(()), |remote| {
        remote::executor::block_on(remote.close()).map_err(crate::remote::remote_error)
    });
    let Some(inner) = lane.lock().take() else {
        return remote_result;
    };
    let Inner {
        store,
        jobs,
        thread,
        remote: _,
        host: _,
    } = inner;
    let (closed, close_result) = std::sync::mpsc::channel();
    let sent = jobs
        .send(Box::new(move |store: &EmbeddedStore| {
            closed.send(store.close()).ok();
        }))
        .is_ok();
    drop(jobs);
    if let Some(thread) = thread {
        thread
            .join()
            .map_err(|_| napi::Error::from_reason("storage thread panicked"))?;
    }
    if !sent {
        return Err(napi::Error::from_reason(
            "storage thread stopped before close",
        ));
    }
    if let Ok(result) = close_result.try_recv() {
        result.map_err(crate::lane::storage_error)?;
    } else {
        store.close().map_err(crate::lane::storage_error)?;
    }
    drop(store);
    remote_result
}

fn open_inner(
    path: String,
    selector_key: String,
    default_identity_key: String,
) -> napi::Result<Inner> {
    let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel(1);
    let (jobs_tx, jobs_rx) = std::sync::mpsc::channel::<Job>();
    let thread = std::thread::Builder::new()
        .name("convex-embedded-storage".to_owned())
        .spawn(move || {
            let store = match EmbeddedStore::open(&path, &selector_key, &default_identity_key) {
                Ok(store) => Arc::new(store),
                Err(error) => {
                    ready_tx.send(Err(error)).ok();
                    return;
                }
            };
            ready_tx.send(Ok(store.clone())).ok();
            // Between jobs the store runs its maintenance one bounded step at a time while the
            // queue is empty, checking the queue again after each, so a job waits behind at most
            // one step; a failed step ends nothing here, and the next job answers its error.
            loop {
                let job = match jobs_rx.try_recv() {
                    Ok(job) => job,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        if store.maintenance().idle().unwrap_or(false) {
                            continue;
                        }
                        match jobs_rx.recv() {
                            Ok(job) => job,
                            Err(_) => break,
                        }
                    }
                };
                job(&store);
            }
        })
        .map_err(|e| napi::Error::from_reason(format!("failed to spawn storage thread: {e}")))?;
    let store = ready_rx
        .recv()
        .map_err(|_| napi::Error::from_reason("storage thread terminated during open"))?
        .map_err(crate::lane::storage_error)?;
    Ok(Inner {
        store,
        jobs: jobs_tx,
        remote: None,
        host: None,
        thread: Some(thread),
    })
}
