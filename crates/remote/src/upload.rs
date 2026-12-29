use storage::{Epoch, PendingUpload};

use crate::{
    RemoteError, RemoteResult,
    envelope::PushRequest,
    fields::Spans,
    push::{ReplicaId, RuntimeWireIdentity, epoch},
};

/// docs/spec/files/upload.yaml, Reserve, Bind
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteUploadRequest {
    pub size: i64,
    pub content_type: Option<String>,
    pub upload_url: String,
}

/// docs/spec/files/upload.yaml, Reserve, Answer
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteUploadReply {
    pub status: u32,
    pub body: String,
}

/// docs/spec/files/upload.yaml, Bind, Receipt
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RemoteUploadReceipt {
    pub(crate) storage_id: String,
}

impl RemoteUploadReceipt {
    /// docs/spec/files/upload.yaml, Twice
    pub(crate) fn decode((status, body): (u32, &str)) -> RemoteResult<Self> {
        if !(200..300).contains(&status) {
            let message = format!("upload POST failed with status {status}: {body}");
            let waits = matches!(status, 408 | 425 | 429 | 503) || !Self::authored(body);
            return Err(if waits {
                RemoteError::Transport(message)
            } else {
                RemoteError::Protocol(message)
            });
        }
        let stored = storage::json::encode(body)
            .ok()
            .and_then(|bytes| {
                Spans::open(&bytes, "upload response")
                    .ok()?
                    .string("storageId")
                    .ok()
            })
            .filter(|storage_id| !storage_id.is_empty());
        stored.map(|storage_id| Self { storage_id }).ok_or_else(|| {
            RemoteError::Transport("upload POST answered 2xx naming no file".to_owned())
        })
    }

    fn authored(body: &str) -> bool {
        let Ok(bytes) = storage::json::encode(body) else {
            return false;
        };
        let Ok(fields) = Spans::open(&bytes, "upload refusal") else {
            return false;
        };
        ["code", "message"]
            .iter()
            .all(|name| fields.present(name).and_then(<[u8]>::first) == Some(&::value::Tag::STRING))
    }
}

/// docs/spec/files/upload.yaml, Reserve, Bind; docs/spec/patterns.yaml, Subject
pub(crate) struct Upload<'a> {
    pub(crate) replica: &'a ReplicaId,
    pub(crate) partition: &'a str,
    pub(crate) pending: &'a PendingUpload,
    pub(crate) runtime: &'a RuntimeWireIdentity,
    pub(crate) epoch: &'a Epoch,
}

impl Upload<'_> {
    /// docs/spec/fields/sealed.yaml, Stated
    pub(crate) fn reserve(&self, handle: Option<&str>) -> RemoteResult<crate::ConvexArgs> {
        const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;
        let size = u64::try_from(self.pending.size)
            .ok()
            .filter(|size| *size <= MAX_SAFE_INTEGER)
            .ok_or_else(|| {
                RemoteError::protocol("pending upload size must be a nonnegative safe integer")
            })?;
        Ok(PushRequest::Upload {
            replica_id: self.replica.as_str(),
            local_storage_id: &self.pending.local_storage_id,
            partition: self.partition,
            sha256: &self.pending.sha256,
            size,
            sealed: handle,
            contract: &self.runtime.contract_id,
            epoch: epoch(self.epoch),
        }
        .args())
    }

    pub(crate) fn bind(&self, storage_id: &str) -> crate::ConvexArgs {
        PushRequest::Uploaded {
            replica_id: self.replica.as_str(),
            local_storage_id: &self.pending.local_storage_id,
            partition: self.partition,
            storage_id,
            contract: &self.runtime.contract_id,
            epoch: epoch(self.epoch),
        }
        .args()
    }
}
