//! The ledger receiver: the commit log's retention.

use napi::Env;
use napi_derive::napi;
use storage::DeleteResult;

use crate::lane::{Lane, Reply};

#[napi(object)]
pub struct JsDeleteResult {
    pub commits_deleted: i64,
    pub mutations_deleted: i64,
}

#[napi]
pub struct Ledger {
    lane: Lane,
}

impl Ledger {
    pub(crate) const fn new(lane: Lane) -> Self {
        Self { lane }
    }
}

#[napi]
impl Ledger {
    #[napi]
    pub fn delete(&self, env: Env, up_to_seq: i64) -> napi::Result<Reply<JsDeleteResult>> {
        self.lane.run(env, move |store| {
            store.ledger().delete(up_to_seq).map(JsDeleteResult::encode)
        })
    }
}

impl JsDeleteResult {
    pub(crate) fn encode(result: DeleteResult) -> Self {
        JsDeleteResult {
            commits_deleted: result.commits_deleted,
            mutations_deleted: result.mutations_deleted,
        }
    }
}
