//! The upload receiver: pending file uploads and their leases.

use napi::Env;
use napi_derive::napi;
use storage::{PendingUpload, UploadLease, UploadLeaseWrite};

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

#[napi(object)]
pub struct JsUploadLeaseWrite {
    pub lease: String,
    pub local_storage_id: Option<String>,
    pub owner: String,
    pub now_ms: i64,
    pub lease_until: Option<i64>,
}

#[napi]
pub struct Upload {
    lane: Lane,
}

impl Upload {
    pub(crate) const fn new(lane: Lane) -> Self {
        Self { lane }
    }
}

#[napi]
impl Upload {
    #[napi]
    pub fn write(&self, env: Env, upload: JsPendingUpload) -> napi::Result<Reply<()>> {
        let upload = upload.decode()?;
        self.lane
            .run(env, move |store| store.upload().write(&upload))
    }

    #[napi]
    pub fn list(&self, env: Env) -> napi::Result<Reply<Vec<JsPendingUpload>>> {
        self.lane.run(env, |store| {
            store
                .upload()
                .list()
                .map(|rows| rows.into_iter().map(JsPendingUpload::encode).collect())
        })
    }

    #[napi]
    pub fn lease_write(
        &self,
        env: Env,
        args: JsUploadLeaseWrite,
    ) -> napi::Result<Reply<Option<JsPendingUpload>>> {
        let args = args.decode()?;
        self.lane.run(env, move |store| {
            store
                .upload()
                .lease()
                .write(args)
                .map(|row| row.map(JsPendingUpload::encode))
        })
    }

    #[napi]
    pub fn complete(
        &self,
        env: Env,
        local_storage_id: String,
        owner: String,
        convex_id: String,
        now_ms: i64,
    ) -> napi::Result<Reply<bool>> {
        self.lane.run(env, move |store| {
            store
                .upload()
                .complete(&local_storage_id, &owner, &convex_id, now_ms)
        })
    }

    #[napi]
    pub fn delete(&self, env: Env, local_storage_id: String) -> napi::Result<Reply<()>> {
        self.lane
            .run(env, move |store| store.upload().delete(&local_storage_id))
    }
}

impl JsPendingUpload {
    pub(crate) fn decode(self) -> napi::Result<PendingUpload> {
        let lease =
            UploadLease::decode(&self.state, self.owner, self.lease_until).ok_or_else(|| {
                napi::Error::from_reason(format!("invalid upload lease for state {}", self.state))
            })?;
        Ok(PendingUpload {
            local_storage_id: self.local_storage_id,
            sha256: self.sha256,
            size: self.size,
            content_type: self.content_type,
            lease,
            created_time: self.created_time,
            updated_time: self.updated_time,
        })
    }
}

impl JsUploadLeaseWrite {
    pub(crate) fn decode(self) -> napi::Result<UploadLeaseWrite> {
        match (self.lease.as_str(), self.local_storage_id, self.lease_until) {
            ("claimed", local_storage_id, Some(lease_until)) => Ok(UploadLeaseWrite::Claimed {
                local_storage_id,
                owner: self.owner,
                now_ms: self.now_ms,
                lease_until,
            }),
            ("pending", Some(local_storage_id), None) => Ok(UploadLeaseWrite::Pending {
                local_storage_id,
                owner: self.owner,
                now_ms: self.now_ms,
            }),
            _ => Err(napi::Error::from_reason(format!(
                "invalid upload lease {} command payload",
                self.lease
            ))),
        }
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
