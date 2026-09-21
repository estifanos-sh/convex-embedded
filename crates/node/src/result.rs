//! The result receiver: cached query results by key.

use napi::bindgen_prelude::Uint8Array;
use napi::Env;
use napi_derive::napi;
use storage::ResultEntry;

use crate::lane::{Lane, Reply};

/// One retained authored-result cache entry crossing the FFI (Cut 7 §3). `skeleton`/`paths` are the
/// stored codec bytes the runtime reconstructs from; the scalar fields carry the rest of the row.
#[napi(object)]
pub struct JsResultEntry {
    pub key: String,
    pub function: String,
    pub args: String,
    pub schema_hash: String,
    pub module_hash: String,
    pub skeleton: Uint8Array,
    pub paths: Uint8Array,
    pub skeleton_hash: String,
    pub clock: f64,
}

#[napi]
pub struct Results {
    lane: Lane,
}

impl Results {
    pub(crate) const fn new(lane: Lane) -> Self {
        Self { lane }
    }
}

#[napi]
impl Results {
    #[napi]
    pub fn read(&self, env: Env, key: String) -> napi::Result<Reply<Option<JsResultEntry>>> {
        self.lane.run(env, move |store| {
            store
                .result()
                .read(&key)
                .map(|entry| entry.map(JsResultEntry::encode))
        })
    }

    #[napi]
    pub fn write(&self, env: Env, entry: JsResultEntry) -> napi::Result<Reply<bool>> {
        let entry = entry.decode();
        self.lane
            .run(env, move |store| store.result().write(&entry))
    }

    #[napi]
    pub fn delete(&self, env: Env, key: String) -> napi::Result<Reply<()>> {
        self.lane.run(env, move |store| store.result().delete(&key))
    }
}

impl JsResultEntry {
    pub(crate) fn encode(entry: ResultEntry) -> Self {
        JsResultEntry {
            key: entry.key,
            function: entry.function,
            args: entry.args,
            schema_hash: entry.schema_hash,
            module_hash: entry.module_hash,
            skeleton: Uint8Array::from(entry.skeleton),
            paths: Uint8Array::from(entry.paths),
            skeleton_hash: entry.skeleton_hash,
            clock: entry.clock,
        }
    }

    pub(crate) fn decode(self) -> ResultEntry {
        ResultEntry {
            key: self.key,
            function: self.function,
            args: self.args,
            schema_hash: self.schema_hash,
            module_hash: self.module_hash,
            skeleton: self.skeleton.to_vec(),
            paths: self.paths.to_vec(),
            skeleton_hash: self.skeleton_hash,
            clock: self.clock,
        }
    }
}
