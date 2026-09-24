//! napi bindings exposing the Rust `EmbeddedStore` to the Node package. Convex function
//! execution stays in JavaScript; this binding provides the storage backend. `_creationTime`
//! crosses the boundary as `f64` (its native type); other integers above 2^53 would lose
//! precision.
//!
//! The surface is the storage port's receiver tree: `Store` hands out one napi class per noun
//! (`store.merge()`, `store.doc()`, …) whose methods are the storage verbs, each running one
//! job on the store's lane.

pub mod batch;
pub mod blob;
pub mod clock;
pub mod doc;
pub mod fence;
pub mod file;
pub mod id;
pub mod identity;
pub mod lane;
pub mod ledger;
pub mod merge;
pub mod migration;
pub mod mutation;
pub mod origin;
pub mod remote;
pub mod result;
pub mod schedule;
pub mod schema;
#[cfg(feature = "testkit")]
pub mod testkit;
#[cfg(test)]
mod tests;
pub mod upload;
pub mod wal;

use std::sync::Arc;

use napi::Env;
#[cfg(target_arch = "wasm32")]
use napi::JsObject;
use napi_derive::napi;
use storage::EmbeddedStore;

use crate::batch::{JsCommitOptions, JsCommitResult, JsWriteBatch};
use crate::blob::Blob;
use crate::clock::Clock;
use crate::doc::Doc;
use crate::fence::Fence;
use crate::file::File;
use crate::id::Id;
use crate::identity::Identity;
#[cfg(not(target_arch = "wasm32"))]
use crate::lane::Job;
use crate::lane::{Inner, Lane, Reply};
use crate::ledger::Ledger;
use crate::merge::Merge;
use crate::migration::Migration;
use crate::mutation::Mutation;
use crate::origin::Origin;
use crate::remote::Remote;
use crate::result::Results;
use crate::schedule::Schedule;
use crate::schema::JsSchema;
use crate::upload::Upload;
use crate::wal::Wal;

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
    lane: Lane,
}

#[napi]
impl Store {
    #[napi]
    pub fn setup(&self, env: Env, schema: JsSchema) -> napi::Result<Reply<()>> {
        let schema = schema.decode()?;
        self.lane.run(env, move |store| store.setup(&schema))
    }

    #[napi]
    pub fn commit(
        &self,
        env: Env,
        batch: JsWriteBatch,
        options: Option<JsCommitOptions>,
    ) -> napi::Result<Reply<JsCommitResult>> {
        let batch = batch.decode()?;
        let include_changes = JsCommitOptions::include_changes(options.as_ref());
        let options = JsCommitOptions::decode(options)?;
        self.lane.run(env, move |store| {
            store
                .doc()
                .commit(batch, &options)
                .map(|result| JsCommitResult::encode(result, include_changes))
        })
    }

    #[napi]
    pub fn clear(&self, env: Env) -> napi::Result<Reply<()>> {
        self.lane.run(env, |store| store.identity().clear())
    }

    #[napi]
    #[must_use]
    pub fn clock(&self) -> Clock {
        Clock {
            lane: Lane::clone(&self.lane),
        }
    }

    #[napi]
    #[must_use]
    pub fn identity(&self) -> Identity {
        Identity {
            lane: Lane::clone(&self.lane),
        }
    }

    #[napi]
    #[must_use]
    pub fn migration(&self) -> Migration {
        Migration {
            lane: Lane::clone(&self.lane),
        }
    }

    #[napi]
    #[must_use]
    pub fn origin(&self) -> Origin {
        Origin {
            lane: Lane::clone(&self.lane),
        }
    }

    #[napi]
    #[must_use]
    pub fn mutation(&self) -> Mutation {
        Mutation {
            lane: Lane::clone(&self.lane),
        }
    }

    #[napi]
    #[must_use]
    pub fn doc(&self) -> Doc {
        Doc {
            lane: Lane::clone(&self.lane),
        }
    }

    #[napi]
    #[must_use]
    pub fn merge(&self) -> Merge {
        Merge {
            lane: Lane::clone(&self.lane),
        }
    }

    #[napi]
    #[must_use]
    pub fn ledger(&self) -> Ledger {
        Ledger {
            lane: Lane::clone(&self.lane),
        }
    }

    #[napi]
    #[must_use]
    pub fn wal(&self) -> Wal {
        Wal {
            lane: Lane::clone(&self.lane),
        }
    }

    #[napi]
    #[must_use]
    pub fn blob(&self) -> Blob {
        Blob {
            lane: Lane::clone(&self.lane),
        }
    }

    #[napi]
    #[must_use]
    pub fn result(&self) -> Results {
        Results {
            lane: Lane::clone(&self.lane),
        }
    }

    #[napi]
    #[must_use]
    pub fn id(&self) -> Id {
        Id {
            lane: Lane::clone(&self.lane),
        }
    }

    #[napi]
    #[must_use]
    pub fn file(&self) -> File {
        File {
            lane: Lane::clone(&self.lane),
        }
    }

    #[napi]
    #[must_use]
    pub fn upload(&self) -> Upload {
        Upload {
            lane: Lane::clone(&self.lane),
        }
    }

    #[napi]
    #[must_use]
    pub fn schedule(&self) -> Schedule {
        Schedule {
            lane: Lane::clone(&self.lane),
        }
    }

    #[napi]
    #[must_use]
    pub fn remote(&self) -> Remote {
        Remote {
            lane: Lane::clone(&self.lane),
        }
    }

    #[napi]
    #[must_use]
    pub fn fence(&self) -> Fence {
        Fence {
            lane: Lane::clone(&self.lane),
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[napi]
impl Store {
    #[napi]
    pub async fn open(
        path: String,
        selector_key: Option<String>,
        default_identity_key: Option<String>,
    ) -> napi::Result<Store> {
        let selector_key = selector_key.unwrap_or_default();
        let default_identity_key = default_identity_key.unwrap_or_else(|| selector_key.clone());
        let inner = open_inner(path, selector_key, default_identity_key).await?;
        Ok(Store {
            lane: Lane::new(inner),
        })
    }

    /// Close the store. Jobs already posted drain first, then the storage thread is joined.
    #[napi]
    #[allow(
        clippy::unused_async,
        clippy::unused_async_trait_impl,
        reason = "async keeps close() a Promise like every other method, and the body runs (and \
                  joins the storage thread) on the async runtime rather than the JS thread"
    )]
    pub async fn close(&self) -> napi::Result<()> {
        let inner = { self.lane.lock().take() };
        if let Some(mut inner) = inner {
            let remote_result = if let Some(remote) = inner.remote.take() {
                remote.close().await.map_err(crate::remote::remote_error)
            } else {
                Ok(())
            };
            let Inner {
                store,
                jobs,
                thread,
                remote: _,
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
            remote_result?;
        }
        Ok(())
    }
}

#[cfg(target_arch = "wasm32")]
#[napi]
impl Store {
    #[napi]
    pub fn open(
        path: String,
        selector_key: Option<String>,
        default_identity_key: Option<String>,
    ) -> napi::Result<Store> {
        let selector_key = selector_key.unwrap_or_default();
        let default_identity_key = default_identity_key.unwrap_or_else(|| selector_key.clone());
        let store = EmbeddedStore::open(&path, &selector_key, &default_identity_key)
            .map_err(crate::lane::storage_error)?;
        Ok(Store {
            lane: Lane::new(Inner {
                store: Arc::new(store),
                remote: None,
            }),
        })
    }

    #[napi]
    pub fn close(&self, env: Env) -> napi::Result<JsObject> {
        // The future runs on a runtime thread, whose OPFS imports are stubs: a store with no remote
        // to await runs its shutdown checkpoint, and drops its files, here on the worker that
        // owns them.
        let (closed, inner) = match self.lane.lock().take() {
            Some(inner) if inner.remote.is_none() => (
                Some(inner.store.close().map_err(crate::lane::storage_error)),
                None,
            ),
            inner => (None, inner),
        };
        crate::remote::execute_boxed_future(
            env,
            futures_util::FutureExt::boxed(async move {
                if let Some(closed) = closed {
                    return closed;
                }
                if let Some(mut inner) = inner {
                    let close_result = if let Some(remote) = inner.remote.take() {
                        remote.close().await
                    } else {
                        Ok(())
                    };
                    close_result.map_err(crate::remote::remote_error)?;
                    inner.store.close().map_err(crate::lane::storage_error)?;
                }
                Ok(())
            }),
        )
    }
}

#[cfg(not(target_arch = "wasm32"))]
async fn open_inner(
    path: String,
    selector_key: String,
    default_identity_key: String,
) -> napi::Result<Inner> {
    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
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
            while let Ok(job) = jobs_rx.recv() {
                job(&store);
            }
        })
        .map_err(|e| napi::Error::from_reason(format!("failed to spawn storage thread: {e}")))?;
    let store = ready_rx
        .await
        .map_err(|_| napi::Error::from_reason("storage thread terminated during open"))?
        .map_err(crate::lane::storage_error)?;
    Ok(Inner {
        store,
        jobs: jobs_tx,
        remote: None,
        thread: Some(thread),
    })
}
