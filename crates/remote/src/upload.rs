use std::{future::Future, pin::Pin};

use serde::Serialize;
use serde_json::Value as JsonValue;
use storage::PendingUpload;

use crate::{
    codec, fields::Fields, push::RuntimeWireIdentity, sync::Value, ConvexArgs, RemoteError,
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
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Upload<'a> {
        local_storage_id: &'a str,
        sha256: &'a str,
        size: i64,
        #[serde(skip_serializing_if = "Option::is_none")]
        content_type: Option<&'a str>,
        runtime: &'a RuntimeWireIdentity,
    }
    const MAX_SAFE_INTEGER: i64 = 9_007_199_254_740_991;
    if !(0..=MAX_SAFE_INTEGER).contains(&upload.size) {
        return Err(RemoteError::protocol(
            "pending upload size must be a nonnegative safe integer",
        ));
    }
    codec::args(&Upload {
        local_storage_id: &upload.local_storage_id,
        sha256: &upload.sha256,
        size: upload.size,
        content_type: upload.content_type.as_deref(),
        runtime,
    })
}

/// The upload URL the deployment answers: `{ uploadUrl }`.
pub(crate) struct UploadUrl;

impl UploadUrl {
    pub(crate) fn decode(value: Value) -> RemoteResult<String> {
        Fields::exact(JsonValue::from(value), "upload url", &["uploadUrl"])?.string("uploadUrl")
    }
}
