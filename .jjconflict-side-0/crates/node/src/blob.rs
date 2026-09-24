//! The blob receiver: opaque bytes by key.

use napi::bindgen_prelude::Uint8Array;
use napi::Env;
use napi_derive::napi;

use crate::lane::{Lane, Reply};

#[napi]
pub struct Blob {
    pub(crate) lane: Lane,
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
}
