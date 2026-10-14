use std::{future::Future, pin::Pin};

use storage::PendingUpload;

use crate::{
    codec::Object,
    fields::Fields,
    push::{ReplicaId, RuntimeWireIdentity},
    sync::Value,
    RemoteError, RemoteResult,
};

pub type RemoteUploadFuture<'a> =
    Pin<Box<dyn Future<Output = RemoteResult<RemoteUploadReply>> + Send + 'a>>;

/// A file to POST: the host reads its bytes a chunk at a time from the store's `content`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteUploadRequest {
    pub content: u64,
    pub size: i64,
    pub content_type: Option<String>,
    pub upload_url: String,
}

/// What the upload URL answered: its HTTP status and body text, which the lane reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteUploadReply {
    pub status: u32,
    pub body: String,
}

/// The file Convex's upload URL stored: `{ storageId }`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RemoteUploadReceipt {
    pub(crate) storage_id: String,
}

impl RemoteUploadReceipt {
    /// A successful answer's `{ storageId }`; any other status is a failed transfer, which a
    /// later turn retries.
    pub(crate) fn decode(reply: &RemoteUploadReply) -> RemoteResult<Self> {
        if !(200..300).contains(&reply.status) {
            return Err(RemoteError::Transport(format!(
                "upload POST failed with status {}: {}",
                reply.status, reply.body
            )));
        }
        let value = storage::json::value(&reply.body)
            .map_err(|_| RemoteError::protocol("upload response was not JSON"))?;
        let storage_id = Fields::open(value, "upload response")?.string("storageId")?;
        if storage_id.is_empty() {
            return Err(RemoteError::protocol(
                "upload response returned empty storageId",
            ));
        }
        Ok(Self { storage_id })
    }
}

/// The host's POST of a file's bytes. The future it answers owns what it needs, since the upload
/// lane holds it across the actor's turns while the host moves the bytes.
pub trait RemoteUploader {
    fn upload(&mut self, request: RemoteUploadRequest) -> RemoteUploadFuture<'static>;
}

/// The push requests that move one pending blob to the deployment: `upload` reserves it under
/// this replica by its local id, digest and size, and `uploaded` binds the file its upload URL
/// stored to that reservation.
pub(crate) struct Upload<'a> {
    pub(crate) replica: &'a ReplicaId,
    pub(crate) pending: &'a PendingUpload,
    pub(crate) runtime: &'a RuntimeWireIdentity,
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
            .value("runtime", self.runtime.value())
    }
}

/// The deployment's answer to a reservation: an upload URL for the bytes, or the file an earlier
/// attempt already bound to it.
pub(crate) enum Reservation {
    Url(String),
    Bound(String),
}

impl Reservation {
    pub(crate) fn decode(value: Value) -> RemoteResult<Self> {
        let mut fields = Fields::exact(value, "upload reservation", &["uploadUrl", "storageId"])?;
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

    /// The file a binding answers: `{ storageId }`.
    pub(crate) fn bound(value: Value) -> RemoteResult<String> {
        Fields::exact(value, "upload binding", &["storageId"])?.string("storageId")
    }
}
