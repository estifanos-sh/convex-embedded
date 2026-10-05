//! A store job that panics ends the instance: the job answers `Invariant` naming the panic, every
//! later job answers `Ended` without running, and the path reopens. A native host's store thread
//! serves on past a panicking job, so no caller waits on a dead thread.

use std::sync::mpsc;
use std::sync::Arc;

use storage::{EmbeddedStore, StorageError, StoreJob};

use crate::support::schema;

fn open(name: &str) -> (String, EmbeddedStore) {
    let path = storage::testkit::Scratch::path(name)
        .to_str()
        .expect("a scratch path")
        .to_owned();
    let store = EmbeddedStore::open(&path, "", "").expect("a store opens");
    store.setup(&schema()).expect("the schema sets up");
    (path, store)
}

#[test]
fn a_panicking_job_ends_the_instance_and_the_path_reopens() {
    let (path, store) = open("panic-job.db");
    let mut ran = 0;
    store.job(&mut |_| ran += 1).expect("a job runs");
    assert_eq!(ran, 1);
    storage::testkit::panic(&path);
    let panicked = store.job(&mut |_| ran += 1);
    assert!(
        matches!(&panicked, Err(StorageError::Invariant(message)) if message.contains("a store job panicked")),
        "{panicked:?}"
    );
    let ended = store.job(&mut |_| ran += 1);
    assert!(matches!(ended, Err(StorageError::Ended)), "{ended:?}");
    assert_eq!(ran, 1, "a job ran on an ended instance");
    let message = store.job(&mut |_| ()).err();
    assert!(matches!(message, Some(StorageError::Ended)));
    drop(store);
    let reopened = EmbeddedStore::open(&path, "", "").expect("the path reopens");
    reopened.job(&mut |_| ran += 1).expect("a job runs again");
    assert_eq!(ran, 2);
}

#[test]
fn a_store_thread_serves_on_past_a_panicking_job() {
    let (_, store) = open("panic-serve.db");
    let store = Arc::new(store);
    let (jobs, queue) = mpsc::channel::<StoreJob>();
    let serving = Arc::clone(&store);
    let thread = std::thread::spawn(move || serving.maintenance().serve(&queue));
    let (answers, answered) = mpsc::channel();
    let first = answers.clone();
    jobs.send(Box::new(move |store: &EmbeddedStore| {
        first.send(store.job(&mut |_| ()).is_ok()).ok();
    }))
    .expect("the thread serves");
    assert_eq!(answered.recv(), Ok(true));
    jobs.send(Box::new(|_: &EmbeddedStore| panic!("an engine bug")))
        .expect("the thread serves");
    jobs.send(Box::new(move |store: &EmbeddedStore| {
        answers
            .send(matches!(store.job(&mut |_| ()), Err(StorageError::Ended)))
            .ok();
    }))
    .expect("the thread serves on");
    assert_eq!(
        answered.recv(),
        Ok(true),
        "a job after the panic answers Ended"
    );
    drop(jobs);
    thread
        .join()
        .expect("the store thread returns once its senders are gone");
}
