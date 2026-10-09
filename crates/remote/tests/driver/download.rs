//! A download whose transfer keeps failing is asked again on a wake the actor arms for it, each
//! wait twice the last up to 30 s, so a query waiting on the file never waits on an event that
//! does not come.

use std::sync::{Arc, Mutex};

use futures_util::{future::BoxFuture, FutureExt};
use remote::download::{RemoteDownloadFuture, RemoteDownloader};
use remote::driver::{downloads::Downloads, session::Session};
use remote::sync::ClientMessage;
use remote::{ConnectRequest, NativeStore, RemoteResult, RemoteTransport, TransportEvent};
use std::time::Duration;

use crate::StepClock;

/// Records the wakes the actor arms, in order.
#[derive(Clone, Default)]
struct Wakes(Arc<Mutex<Vec<u64>>>);

impl RemoteTransport for Wakes {
    fn connect(&mut self, _request: ConnectRequest) -> BoxFuture<'_, RemoteResult<()>> {
        async { Ok(()) }.boxed()
    }

    fn send(&mut self, _message: ClientMessage) -> BoxFuture<'_, RemoteResult<()>> {
        async { Ok(()) }.boxed()
    }

    fn receive(&mut self, _timeout: Duration) -> BoxFuture<'_, RemoteResult<TransportEvent>> {
        async { Ok(TransportEvent::Timeout) }.boxed()
    }

    fn receive_wait(&mut self) -> BoxFuture<'_, RemoteResult<TransportEvent>> {
        futures_util::future::pending().boxed()
    }

    fn arm_wake(&mut self, delay: Duration) {
        self.0
            .lock()
            .unwrap()
            .push(u64::try_from(delay.as_millis()).unwrap());
    }

    fn close(&mut self) -> BoxFuture<'_, RemoteResult<()>> {
        async { Ok(()) }.boxed()
    }
}

/// A host whose every transfer fails, counting them.
#[derive(Clone, Default)]
struct Failing(Arc<Mutex<usize>>);

impl RemoteDownloader for Failing {
    fn download(&mut self, _url: String) -> RemoteDownloadFuture<'_> {
        *self.0.lock().unwrap() += 1;
        Box::pin(std::future::ready(Err(remote::RemoteError::Transport(
            "the file is unreachable".to_owned(),
        ))))
    }
}

#[test]
fn a_failing_download_is_retried_on_a_doubling_wake() {
    let path = storage::testkit::Scratch::path("download_retry.db");
    let store = Arc::new(storage::EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap());
    store.setup(&storage::testkit::schema()).unwrap();
    let written = store
        .remote()
        .page()
        .write(storage::RemotePageWrite {
            subscription: "issues:list".to_owned(),
            members: Vec::new(),
            projections: Vec::new(),
            merge: Vec::new(),
            files: vec![storage::RemoteFile {
                storage_id: "kg2a7m9q4x1b8c3d6e5f0h2j4k6m8n0p".to_owned(),
                file: Some(storage::HostedFile {
                    sha256: "00".repeat(32),
                    size: 1,
                    content_type: None,
                    created_time: 1,
                    url: "https://files/hosted".to_owned(),
                }),
            }],
            received_time: 1,
            result: None,
        })
        .unwrap();
    assert!(written.downloads);

    let wakes = Wakes::default();
    let clock = StepClock::default();
    let transfers = Failing::default();
    let mut session = Session::new(
        crate::test_config(),
        Box::new(NativeStore::new(store)),
        Box::new(wakes.clone()),
        Box::new(clock.clone()),
    );
    let mut downloads = Downloads::new(Box::new(transfers.clone()));
    crate::task::block_on(async {
        for turn in 0..10 {
            downloads.drain(&mut session).await.unwrap();
            assert_eq!(*transfers.0.lock().unwrap(), turn + 1);
            let armed = *wakes.0.lock().unwrap().last().expect("a retry wake");
            clock.advance(armed - 1);
            downloads.drain(&mut session).await.unwrap();
            assert_eq!(*transfers.0.lock().unwrap(), turn + 1, "retried before due");
            clock.advance(1);
        }
    });
    assert_eq!(
        *wakes.0.lock().unwrap(),
        [250, 500, 1_000, 2_000, 4_000, 8_000, 16_000, 30_000, 30_000, 30_000]
    );
}
