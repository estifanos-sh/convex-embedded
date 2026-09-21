use std::{collections::BTreeMap, future::Future, pin::Pin, time::Duration};

use convex::Value;
use storage::{PendingUpload, RuntimeWireIdentity};

use crate::{codec, ConvexArgs, RemoteError, RemoteResult};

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

#[cfg(target_arch = "wasm32")]
pub struct UnavailableRemoteUploader;

#[cfg(target_arch = "wasm32")]
impl UnavailableRemoteUploader {
    #[must_use]
    pub const fn new(_operation_timeout: Duration) -> Self {
        Self
    }
}

#[cfg(target_arch = "wasm32")]
impl RemoteUploader for UnavailableRemoteUploader {
    fn upload(&mut self, _request: RemoteUploadRequest) -> RemoteUploadFuture<'_> {
        Box::pin(async {
            Err(RemoteError::InvalidConfig(
                "remote uploads require a native HTTP uploader or browser host fetch bridge"
                    .to_owned(),
            ))
        })
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Debug)]
pub struct HttpRemoteUploader {
    client: Result<reqwest::Client, String>,
}

#[cfg(not(target_arch = "wasm32"))]
impl HttpRemoteUploader {
    /// Build an uploader whose blob POST cannot outlive the upload lease written around it.
    ///
    /// `connect_timeout` only fires while no connection exists, so it can never cut a transfer
    /// short. `read_timeout` resets on every response frame, so a slow-but-progressing receipt
    /// read survives; before the response arrives reqwest holds it as a fixed deadline covering
    /// connect, body send and header wait. That deadline is `operation_timeout` rather than a
    /// separate number because the driver's `upload_lease_write` already expires at that instant,
    /// after which another claimant may take the same blob.
    #[must_use]
    pub fn new(operation_timeout: Duration) -> Self {
        Self {
            client: reqwest::Client::builder()
                .connect_timeout(operation_timeout)
                .read_timeout(operation_timeout)
                .build()
                .map_err(|error| format!("upload client could not be built: {error}")),
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl RemoteUploader for HttpRemoteUploader {
    fn upload(&mut self, request: RemoteUploadRequest) -> RemoteUploadFuture<'_> {
        let client = self.client.clone();
        Box::pin(async move {
            let client = client.map_err(RemoteError::InvalidConfig)?;
            let mut builder = client.post(&request.upload_url).body(request.bytes);
            if let Some(content_type) = request.content_type {
                builder = builder.header(reqwest::header::CONTENT_TYPE, content_type);
            }
            let response = builder
                .send()
                .await
                .map_err(|error| RemoteError::Transport(format!("upload POST failed: {error}")))?;
            let status = response.status();
            let body = response.text().await.map_err(|error| {
                RemoteError::Transport(format!("upload response failed: {error}"))
            })?;
            if !status.is_success() {
                return Err(RemoteError::Transport(format!(
                    "upload POST failed with status {status}: {body}"
                )));
            }
            decode_upload_receipt_text(&body)
        })
    }
}

pub(crate) fn args(
    upload: &PendingUpload,
    runtime: &RuntimeWireIdentity,
) -> RemoteResult<ConvexArgs> {
    const MAX_SAFE_INTEGER: i64 = 9_007_199_254_740_991;
    if !(0..=MAX_SAFE_INTEGER).contains(&upload.size) {
        return Err(RemoteError::Protocol(
            "pending upload size must be a nonnegative safe integer".to_owned(),
        ));
    }
    let mut args = BTreeMap::from([
        (
            "localStorageId".to_owned(),
            Value::String(upload.local_storage_id.clone()),
        ),
        ("sha256".to_owned(), Value::String(upload.sha256.clone())),
        (
            "size".to_owned(),
            Value::Float64(codec::Number::encode(upload.size)),
        ),
    ]);
    if let Some(content_type) = &upload.content_type {
        args.insert(
            "contentType".to_owned(),
            Value::String(content_type.clone()),
        );
    }
    args.insert(
        "runtime".to_owned(),
        Value::Object(BTreeMap::from([
            (
                "schemaHash".to_owned(),
                Value::String(runtime.schema_hash.clone()),
            ),
            (
                "moduleGraphHash".to_owned(),
                Value::String(runtime.module_graph_hash.clone()),
            ),
            (
                "contractId".to_owned(),
                Value::String(runtime.contract_id.clone()),
            ),
        ])),
    );
    Ok(args)
}

pub(crate) fn decode_upload_url(value: Value) -> RemoteResult<String> {
    let Value::Object(mut object) = value else {
        return Err(RemoteError::Protocol(
            "embedded:upload result must be an object".to_owned(),
        ));
    };
    if object.len() != 1 || !object.contains_key("uploadUrl") {
        return Err(RemoteError::Protocol(
            "embedded:upload result contains unknown fields".to_owned(),
        ));
    }
    let Some(Value::String(upload_url)) = object.remove("uploadUrl") else {
        return Err(RemoteError::Protocol(
            "embedded:upload result missing uploadUrl".to_owned(),
        ));
    };
    Ok(upload_url)
}

#[cfg(not(target_arch = "wasm32"))]
fn decode_upload_receipt_text(body: &str) -> RemoteResult<RemoteUploadReceipt> {
    let value = serde_json::from_str(body)
        .map_err(|error| RemoteError::Protocol(format!("upload response was not JSON: {error}")))?;
    decode_upload_receipt(&value)
}

#[cfg(not(target_arch = "wasm32"))]
fn decode_upload_receipt(value: &serde_json::Value) -> RemoteResult<RemoteUploadReceipt> {
    let storage_id = value
        .as_object()
        .and_then(|object| object.get("storageId"))
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| RemoteError::Protocol("upload response missing storageId".to_owned()))?;
    Ok(RemoteUploadReceipt {
        storage_id: storage_id.to_owned(),
    })
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use std::time::Duration;

    use super::{HttpRemoteUploader, RemoteUploadRequest, RemoteUploader};
    use crate::RemoteError;

    #[tokio::test]
    async fn a_silent_upload_endpoint_fails_instead_of_holding_the_driver_thread() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let endpoint = tokio::spawn(async move {
            let accepted = listener.accept().await;
            // Accepting and then never answering is the stall an unbounded POST waits out forever.
            std::future::pending::<()>().await;
            drop(accepted);
        });

        let mut uploader = HttpRemoteUploader::new(Duration::from_millis(250));
        let result = tokio::time::timeout(
            Duration::from_secs(5),
            uploader.upload(RemoteUploadRequest {
                bytes: vec![1, 2, 3],
                content_type: None,
                local_storage_id: "_storage|local".to_owned(),
                sha256: "sha256-of-three-bytes".to_owned(),
                size: 3,
                upload_url: format!("http://127.0.0.1:{port}/upload"),
            }),
        )
        .await;
        endpoint.abort();

        assert!(matches!(
            result.expect("a silent upload endpoint must not hold the driver thread"),
            Err(RemoteError::Transport(_))
        ));
    }
}
