use std::{path::Path, time::Duration};

use binding::{StoreCall, Value};

use crate::support::{issue, issues, schema, Store};

/// The log bytes past which an idle store folds: an eighth of the engine's 8 MiB backlog.
const FLOOR: u64 = 1024 * 1024;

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

/// The storage thread runs the store's maintenance between jobs: once its queue drains, a log
/// past the idle fold's floor (an eighth of the backlog) folds in bounded steps, with no timer,
/// and every committed row survives.
#[test]
fn the_storage_thread_folds_the_log_once_idle_and_keeps_committed_rows() {
    let path = storage::testkit::Scratch::path("mobile-idle-checkpoint.db");
    let store = Store::open(&path);
    store
        .done(&StoreCall::Setup {
            schema: schema('0', vec![issues()]),
        })
        .expect("setup");
    // Eight kibibytes a row, so the 160 commits append past the floor.
    let status = |index: u32| format!("open-{index}-{}", "x".repeat(8 * 1024));
    for index in 0..160 {
        store
            .call(
                &issue(
                    &format!("issues|{index:03}"),
                    &status(index),
                    f64::from(index),
                ),
                &mut |input| binding::CommitResult::decode(input),
            )
            .expect("commit");
    }
    // The commits appended past the floor; the thread folds between them and once its queue
    // drains, so the log ends below the floor. nextest's slow-timeout ends a hung thread.
    while log(&path) >= FLOOR {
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
            &mut |input| input.option(&mut binding::Row::decode),
        )
        .expect("doc.read")
        .map(|row| {
            storage::Row {
                shape: row.shape,
                row: row.row,
            }
            .document()
            .expect("a stored row")
        });
    let Some(Value::Object(fields)) = read else {
        panic!("a committed row must survive the idle checkpoint, read {read:?}");
    };
    assert_eq!(fields.get("status"), Some(&Value::String(status(0))));
    store.close();
}
