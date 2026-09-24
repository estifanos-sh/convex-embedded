use std::sync::Arc;

use remote::RemoteClient;
use remote::{config::RemoteConfig, NativeStore};

#[test]
fn native_client_owns_its_runtime() {
    let path = storage::testkit::Scratch::path("remote-owned-runtime.db");
    let store = Arc::new(storage::EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap());
    store.setup(&storage::testkit::schema()).unwrap();
    let client = RemoteClient::open(
        RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
        NativeStore::new(store),
        |_| {},
        |_| {},
    )
    .unwrap();

    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(client.close())
        .unwrap();
}
