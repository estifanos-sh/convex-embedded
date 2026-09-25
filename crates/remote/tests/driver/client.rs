use std::sync::Arc;

use remote::NativeStore;
use remote::RemoteClient;

#[test]
fn native_client_owns_its_runtime() {
    let path = storage::testkit::Scratch::path("remote-owned-runtime.db");
    let store = Arc::new(storage::EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap());
    store.setup(&storage::testkit::schema()).unwrap();
    let client = RemoteClient::open(
        super::test_config(),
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
