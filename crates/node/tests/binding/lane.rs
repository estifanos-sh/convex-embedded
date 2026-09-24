use node::testkit::binding::{lane_store, Job};
use storage::EmbeddedStore;

#[tokio::test]
async fn native_remote_store_counts_only_successful_write_jobs() {
    use remote::{RemoteStore, StoreJob};

    let path = storage::testkit::Scratch::path("node_remote_store_write_count.db");
    let thread_path = path.clone();
    let (jobs, work) = std::sync::mpsc::channel::<Job>();
    let thread = std::thread::spawn(move || {
        let store = EmbeddedStore::open(
            thread_path.to_str().expect("temporary path is UTF-8"),
            "",
            "",
        )
        .expect("test store should open");
        while let Ok(job) = work.recv() {
            job(&store);
        }
    });
    let remote: Box<dyn RemoteStore + Send> = lane_store(jobs);

    let job = |write: bool, ok: bool| StoreJob {
        write,
        run: Box::new(move |_| ok),
    };
    remote.run(job(false, true)).unwrap();
    assert_eq!(remote.jobs().writes, 0);
    remote.run(job(true, true)).unwrap();
    assert_eq!(remote.jobs().writes, 1);
    remote.run(job(true, false)).unwrap();
    assert_eq!(remote.jobs().writes, 1);
    remote.queue(job(true, true)).await.unwrap();
    assert_eq!(remote.jobs().writes, 2);
    remote.queue(job(true, false)).await.unwrap();
    assert_eq!(remote.jobs().writes, 2);
    assert_eq!(remote.jobs().count, 5);

    drop(remote);
    thread.join().expect("storage thread should stop");
    std::fs::remove_file(path).ok();
}

#[test]
fn native_remote_store_reads_a_merge_manifest_from_storage() {
    use remote::{RemoteStore, StoreJob};

    let path = storage::testkit::Scratch::path("node_remote_merge_manifest.db");
    let thread_path = path.clone();
    let (jobs, work) = std::sync::mpsc::channel::<Job>();
    let thread = std::thread::spawn(move || {
        let store = EmbeddedStore::open(
            thread_path.to_str().expect("temporary path is UTF-8"),
            "",
            "",
        )
        .expect("test store should open");
        while let Ok(job) = work.recv() {
            job(&store);
        }
    });
    let remote: Box<dyn RemoteStore + Send> = lane_store(jobs);
    remote
        .run(StoreJob {
            write: true,
            run: Box::new(|store| {
                store
                    .setup(&storage::testkit::schema())
                    .expect("test schema should install");
                storage::testkit::intent_apply(
                    store,
                    &storage::MergeRepositoryIntent {
                        effect_id: "seed".to_owned(),
                        actor_id: storage::SEED_ACTOR_ID.to_owned(),
                        table: "issues".to_owned(),
                        row_id: "row-1".to_owned(),
                        field: "body".to_owned(),
                        kind: storage::MergeFieldKind::Text,
                        intent: storage::MergeRepositoryIntentKind::Initializer {
                            value: serde_json::json!("hello"),
                        },
                        created_time: 1,
                    },
                )
                .is_ok()
            }),
        })
        .expect("test field repository should initialize");

    let manifest = remote
        .read(|store| {
            Ok(store
                .merge()
                .manifest()
                .read(&storage::FieldAt::new("issues", "row-1", "body"))?)
        })
        .expect("native remote store should read merge manifests")
        .expect("the seeded field has a manifest");

    assert_eq!(manifest.kind, storage::MergeFieldKind::Text);

    drop(remote);
    thread.join().expect("storage thread should stop");
    std::fs::remove_file(path).ok();
}
