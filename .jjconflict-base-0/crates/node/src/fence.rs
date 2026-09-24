//! The fence receiver: the browser leader's fence token.

use napi::Env;
use napi_derive::napi;

use crate::lane::{Lane, Reply};

#[napi]
pub struct Fence {
    pub(crate) lane: Lane,
}

#[napi]
impl Fence {
    #[napi]
    pub fn write(&self, env: Env) -> napi::Result<Reply<String>> {
        self.lane.run(env, |store| store.fence().write())
    }
}
