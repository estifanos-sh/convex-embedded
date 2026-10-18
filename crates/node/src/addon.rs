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

use crate::lane::{store_closed, Inner, Job, Lane, Settle, SettleFunction};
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
    /// Keeps the executor thread that settles this store's pending remote calls.
    _executor: remote::executor::Lease,
}

#[napi]
impl Store {
    /// One call of the table, answered by its encoded reply when it settles on this thread, else
    /// by the ticket its reply reaches the function `settle` installed under: a store job on the
    /// storage lane, or the replication client's call once it settles.
    ///
    /// A call whose last argument is bytes hands them apart as `tail`, which follows `request`.
    #[napi(
        ts_args_type = "request: Uint8Array, tail?: Uint8Array",
        ts_return_type = "Uint8Array | number"
    )]
    pub fn call(&self, request: Uint8Array, tail: Option<Uint8Array>) -> napi::Result<Answer> {
        let joined = tail.map(|tail| [&*request, &*tail].concat());
        let bytes = joined.as_deref().unwrap_or(&request);
        match binding::route(bytes) {
            Some(Mode::Lane) => Ok(Either::B(
                self.lane.run(joined.unwrap_or_else(|| request.to_vec()))?,
            )),
            Some(Mode::Sync) => Ok(Either::A(Uint8Array::from(self.lane.sync(bytes)?))),
            Some(Mode::Behind) => Ok(match self.lane.behind(bytes)? {
                Either::A(answered) => Either::A(Uint8Array::from(answered)),
                Either::B(ticket) => Either::B(ticket),
            }),
            Some(Mode::Remote) => self.remote_call(bytes),
            None => Ok(reply(Reply::refused(binding::Refusal::operation()))),
        }
    }

    /// The function every reply a call answered by ticket reaches, as its ticket and its bytes.
    #[napi(ts_args_type = "settle: (ticket: number, reply: Uint8Array) => void")]
    pub fn settle(&self, settle: SettleFunction) -> napi::Result<()> {
        self.lane.lock().as_mut().ok_or_else(store_closed)?.settle = Some(Settle::new(settle));
        Ok(())
    }

    /// The function the store calls its host through: an encoded host call in, the encoded reply
    /// out.
    #[napi]
    pub fn host(&self, handler: HostFunction) -> napi::Result<()> {
        let host = Host::new(handler);
        self.lane.lock().as_mut().ok_or_else(store_closed)?.host = Some(host);
        Ok(())
    }

    /// A remote call's reply: on this thread when it settles at once, as a frame handed to the
    /// actor does; otherwise a ticket the executor settles.
    fn remote_call(&self, request: &[u8]) -> napi::Result<Answer> {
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
        let settle = self.lane.settle()?;
        let ticket = settle.ticket();
        remote::executor::spawn(
            async move {
                settle.reply(ticket, answer.await.join());
            }
            .boxed(),
        );
        Ok(Either::B(ticket))
    }
}

/// A call's reply: its bytes when it settled on this thread, else the ticket that names it.
pub type Answer = Either<Uint8Array, u32>;

/// The reply itself, answered on this thread as a `Uint8Array` (the browser's N-API has no
/// `Buffer`).
fn reply(reply: impl Into<binding::Message>) -> Answer {
    Either::A(Uint8Array::from(reply.into().join()))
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
                            _executor: remote::executor::Lease::new(),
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
    let Inner { jobs, thread, .. } = inner;
    binding::close(jobs, thread).map_err(crate::lane::storage_error)?;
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
            ready_tx.send(Ok(Arc::clone(&store))).ok();
            store.maintenance().serve(&jobs_rx);
        })
        .map_err(|e| napi::Error::from_reason(format!("failed to spawn storage thread: {e}")))?;
    let store = ready_rx
        .recv()
        .map_err(|_| napi::Error::from_reason("storage thread terminated during open"))?
        .map_err(crate::lane::storage_error)?;
    Ok(Inner {
        jobs: storage::Jobs::new(jobs_tx, Arc::clone(&store)),
        store,
        remote: None,
        host: None,
        settle: None,
        thread,
    })
}
