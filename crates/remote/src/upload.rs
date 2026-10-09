use std::{future::Future, pin::Pin};

use storage::PendingUpload;

use crate::{
    codec::Object, fields::Fields, push::RuntimeWireIdentity, sync::Value, ConvexArgs, RemoteError,
    RemoteResult,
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

/// The `embedded:upload` request: the pending blob's identity and size under the current runtime.
pub(crate) fn args(
    upload: &PendingUpload,
    runtime: &RuntimeWireIdentity,
) -> RemoteResult<ConvexArgs> {
    const MAX_SAFE_INTEGER: i64 = 9_007_199_254_740_991;
    if !(0..=MAX_SAFE_INTEGER).contains(&upload.size) {
        return Err(RemoteError::protocol(
            "pending upload size must be a nonnegative safe integer",
        ));
    }
    let object = Object::default()
        .text("localStorageId", &upload.local_storage_id)
        .text("sha256", &upload.sha256)
        .number("size", upload.size)
        .value("runtime", runtime.value());
    Ok(match &upload.content_type {
        Some(content_type) => object.text("contentType", content_type),
        None => object,
    }
    .args())
}

/// The upload URL the deployment answers: `{ uploadUrl }`.
pub(crate) struct UploadUrl;

impl UploadUrl {
    pub(crate) fn decode(value: Value) -> RemoteResult<String> {
        Fields::exact(value, "upload url", &["uploadUrl"])?.string("uploadUrl")
    }
}
