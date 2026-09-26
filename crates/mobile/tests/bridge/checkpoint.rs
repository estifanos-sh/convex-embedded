use std::{
    path::Path,
    time::{Duration, Instant},
};

use binding::{StoreCall, Value};

use crate::support::{issue, issues, schema, Store};

/// The bytes of the engine's log files beside the store at `path`.
fn log(path: &Path) -> u64 {
    let name = format!(
        "{}.log.",
        path.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
    );
    std::fs::read_dir(path.parent().expect("scratch directory")).map_or(0, |entries| {
        entries
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().starts_with(&name))
            .filter_map(|entry| entry.metadata().ok())
            .map(|meta| meta.len())
            .sum()
    })
}

#[test]
fn the_storage_worker_folds_the_log_after_idle_and_keeps_committed_rows() {
    let path = storage::testkit::Scratch::path("mobile-idle-checkpoint.db");
    let store = Store::idle(&path, Duration::from_millis(100));
    store
        .done(&StoreCall::Setup {
            schema: schema('0', vec![issues()]),
        })
        .expect("setup");
    for index in 0..40 {
        store
            .call(
                &issue(
                    &format!("issues|{index:03}"),
                    &format!("open-{index}"),
                    f64::from(index),
                ),
                &mut |input| binding::CommitResult::decode(input),
            )
            .expect("commit");
    }
    let before = log(&path);
    assert!(before > 0, "the commits should have grown the log");

    // The worker folds on its own once idle; the deadline only bounds a hung worker.
    let deadline = Instant::now() + Duration::from_secs(60);
    while log(&path) >= before {
        assert!(
            Instant::now() < deadline,
            "the idle worker must fold the log ({before} bytes)"
        );
        std::thread::yield_now();
        std::thread::park_timeout(Duration::from_millis(10));
    }

    let read = store
        .call(
            &StoreCall::DocRead {
                table: "issues".to_owned(),
                id: "issues|000".to_owned(),
                merge: None,
            },
            &mut |input| input.option(&mut Value::read),
        )
        .expect("doc.read");
    let Some(Value::Object(fields)) = read else {
        panic!("a committed row must survive the idle checkpoint, read {read:?}");
    };
    assert_eq!(
        fields.get("status"),
        Some(&Value::String("open-0".to_owned()))
    );
    store.close();
}
