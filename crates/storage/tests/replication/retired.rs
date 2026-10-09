//! The replicas a store leaves (a clear, or a rotation after a reclaimed replay), kept until the
//! deployment has been asked to remove their pages; and the pages a replica holds by epoch.

use storage::*;

use crate::support::*;

fn open(name: &str) -> EmbeddedStore {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path(name).to_str().unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    store
}

const RECEIPT: &str = "0000000000000000000000000000000000000000000000000000000000000001";

fn sorted(mut ids: Vec<Vec<u8>>) -> Vec<Vec<u8>> {
    ids.sort_unstable();
    ids
}

#[test]
fn a_clear_and_a_rotation_retire_the_replica_they_leave_until_it_is_forgotten() {
    let store = open("retired_replicas.db");
    let first = store.replica().id().unwrap();
    assert_eq!(
        store.remote().retired().list(8).unwrap(),
        Vec::<Vec<u8>>::new()
    );

    store.identity().clear().unwrap();
    let second = store.replica().id().unwrap();
    assert_ne!(second, first);
    assert_eq!(
        store.remote().retired().list(8).unwrap(),
        vec![first.to_vec()]
    );

    let third = store.replica().rotate().unwrap();
    assert_eq!(third, store.replica().id().unwrap());
    assert_ne!(third, second);
    assert_ne!(third, [0; 16]);
    assert_eq!(
        sorted(store.remote().retired().list(8).unwrap()),
        sorted(vec![first.to_vec(), second.to_vec()])
    );
    assert_eq!(store.remote().retired().list(1).unwrap().len(), 1);

    store.remote().retired().delete(&first).unwrap();
    assert_eq!(
        store.remote().retired().list(8).unwrap(),
        vec![second.to_vec()]
    );

    store.identity().clear().unwrap();
    assert_eq!(
        sorted(store.remote().retired().list(8).unwrap()),
        sorted(vec![second.to_vec(), third.to_vec()]),
        "a clear keeps what was retired before it"
    );
}

#[test]
fn a_held_page_keeps_its_record_and_epoch_until_its_subscription_is_deleted() {
    let store = open("held_page_epoch.db");
    let subscription = "page:p1";
    let page = RemotePageWrite {
        subscription: subscription.into(),
        members: Vec::new(),
        projections: Vec::new(),
        merge: Vec::new(),
        blobs: Vec::new(),
        received_time: 1,
        result: None,
    };
    let record = RemoteHeldPage {
        subscription: subscription.into(),
        scope: "entry".into(),
        function: "t:list".into(),
        args: storage::Value::Object(std::collections::BTreeMap::new()),
        position: String::new(),
        result: Some(storage::Value::Object(std::collections::BTreeMap::new())),
        epoch: 7,
        result_key: String::new(),
    };
    store
        .remote()
        .page()
        .attempt()
        .write(subscription, RECEIPT)
        .unwrap();
    store
        .remote()
        .held()
        .write(
            page,
            &RemotePageReceipt {
                page_id: RECEIPT.into(),
            },
            &record,
        )
        .unwrap();
    assert_eq!(store.remote().held().list().unwrap(), vec![record]);
    store
        .remote()
        .subscription()
        .delete(subscription, 2)
        .unwrap();
    assert_eq!(store.remote().held().list().unwrap(), []);
}
