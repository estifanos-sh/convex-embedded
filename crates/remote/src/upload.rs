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
    Pin<Box<dyn Future<Output = RemoteResult<RemoteUploadReceipt>> + Send + 'a>>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteUploadRequest {
    pub bytes: Vec<u8>,
    pub content_type: Option<String>,
    pub local_storage_id: String,
    pub sha256: String,
    pub size: i64,
    pub upload_url: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteUploadReceipt {
    pub storage_id: String,
}

pub trait RemoteUploader {
    fn upload(&mut self, request: RemoteUploadRequest) -> RemoteUploadFuture<'_>;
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
