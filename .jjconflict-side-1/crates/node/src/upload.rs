//! The upload receiver: pending file uploads and their leases.

use napi::Env;
use napi_derive::napi;
use storage::PendingUpload;

use crate::lane::{Lane, Reply};

#[napi(object)]
pub struct JsPendingUpload {
    pub local_storage_id: String,
    pub sha256: String,
    pub size: i64,
    pub content_type: Option<String>,
    pub state: String,
    pub owner: Option<String>,
    pub lease_until: Option<i64>,
    pub created_time: i64,
    pub updated_time: i64,
}

#[napi]
pub struct Upload {
    pub(crate) lane: Lane,
}

#[napi]
impl Upload {
    #[napi]
    pub fn list(&self, env: Env) -> napi::Result<Reply<Vec<JsPendingUpload>>> {
        self.lane.run(env, |store| {
            store
                .upload()
                .list()
                .map(|rows| rows.into_iter().map(JsPendingUpload::encode).collect())
        })
    }
}

impl JsPendingUpload {
    pub(crate) fn encode(upload: PendingUpload) -> Self {
        let state = upload.lease.as_str().to_owned();
        let owner = upload.lease.owner().map(str::to_owned);
        let lease_until = upload.lease.lease_until();
        JsPendingUpload {
            local_storage_id: upload.local_storage_id,
            sha256: upload.sha256,
            size: upload.size,
            content_type: upload.content_type,
            state,
            owner,
            lease_until,
            created_time: upload.created_time,
            updated_time: upload.updated_time,
        }
    }
}
