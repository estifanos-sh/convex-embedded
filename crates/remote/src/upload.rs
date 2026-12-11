use storage::{Epoch, PendingUpload};

use crate::{
    RemoteError, RemoteResult,
    codec::Object,
    fields::Spans,
    push::{ReplicaId, RuntimeWireIdentity, epoch},
    sync::Returned,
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
    pub(crate) fn decode(reply: &RemoteUploadReply) -> RemoteResult<Self> {
        if !(200..300).contains(&reply.status) {
            let message = format!(
                "upload POST failed with status {}: {}",
                reply.status, reply.body
            );
            let waits =
                matches!(reply.status, 408 | 425 | 429 | 503) || !Self::authored(&reply.body);
            return Err(if waits {
                RemoteError::Transport(message)
            } else {
                RemoteError::Protocol(message)
            });
        }
        let stored = storage::json::encode(&reply.body)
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

/// docs/spec/files/upload.yaml, Reserve, Bind
pub(crate) struct Upload<'a> {
    pub(crate) replica: &'a ReplicaId,
    pub(crate) pending: &'a PendingUpload,
    pub(crate) runtime: &'a RuntimeWireIdentity,
    pub(crate) epoch: &'a Epoch,
}

impl Upload<'_> {
    pub(crate) fn reserve(&self) -> RemoteResult<crate::ConvexArgs> {
        const MAX_SAFE_INTEGER: i64 = 9_007_199_254_740_991;
        if !(0..=MAX_SAFE_INTEGER).contains(&self.pending.size) {
            return Err(RemoteError::protocol(
                "pending upload size must be a nonnegative safe integer",
            ));
        }
        Ok(self
            .object("upload")
            .text("sha256", &self.pending.sha256)
            .number("size", self.pending.size)
            .request())
    }

    pub(crate) fn bind(&self, storage_id: &str) -> crate::ConvexArgs {
        self.object("uploaded")
            .text("storageId", storage_id)
            .request()
    }

    fn object(&self, kind: &str) -> Object {
        Object::default()
            .text("kind", kind)
            .text("replicaId", self.replica.as_str())
            .text("localStorageId", &self.pending.local_storage_id)
            .text("contract", &self.runtime.contract_id)
            .value("epoch", epoch(self.epoch))
    }
}

/// docs/spec/files/upload.yaml, Reserve, Answer
pub(crate) enum Reservation {
    Url(String),
    Bound(String),
}

impl Reservation {
    pub(crate) fn decode(value: &Returned) -> RemoteResult<Self> {
        let fields = Spans::exact(
            value.bytes(),
            "upload reservation",
            &["uploadUrl", "storageId"],
        )?;
        match (
            fields.present_string("uploadUrl")?,
            fields.present_string("storageId")?,
        ) {
            (Some(url), None) => Ok(Self::Url(url)),
            (None, Some(storage_id)) => Ok(Self::Bound(storage_id)),
            _ => Err(RemoteError::protocol(
                "upload reservation must answer one of uploadUrl or storageId",
            )),
        }
    }

    /// docs/spec/files/upload.yaml, Bind, Receipt
    pub(crate) fn bound(value: &Returned) -> RemoteResult<String> {
        Spans::exact(value.bytes(), "upload binding", &["storageId"])?.string("storageId")
    }
}
