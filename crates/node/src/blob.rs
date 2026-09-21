//! The blob receiver: opaque bytes by key.

use napi::bindgen_prelude::Uint8Array;
use napi::Env;
use napi_derive::napi;

use crate::lane::{Lane, Reply};

#[napi]
pub struct Blob {
    lane: Lane,
}

impl Blob {
    pub(crate) const fn new(lane: Lane) -> Self {
        Self { lane }
    }
}

#[napi]
impl Blob {
    #[napi]
    pub fn read(&self, env: Env, key: String) -> napi::Result<Reply<Option<Uint8Array>>> {
        self.lane.run(env, move |store| {
            store
                .blob()
                .read(&key)
                .map(|bytes| bytes.map(Uint8Array::from))
        })
    }

    #[napi]
    pub fn write(&self, env: Env, key: String, bytes: Uint8Array) -> napi::Result<Reply<()>> {
        // Copied here, on the JS thread: the array's drop glue may not run on the storage thread.
        let owned = bytes.to_vec();
        drop(bytes);
        self.lane
            .run(env, move |store| store.blob().write(&key, owned))
    }

    #[napi]
    pub fn delete(&self, env: Env, key: String) -> napi::Result<Reply<()>> {
        self.lane.run(env, move |store| store.blob().delete(&key))
    }
}
