use std::time::Duration;

use remote::upload::{HttpRemoteUploader, RemoteUploadRequest, RemoteUploader};
use remote::RemoteError;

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
