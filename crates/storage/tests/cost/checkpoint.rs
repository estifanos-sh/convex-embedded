#![cfg(feature = "testkit")]

use crate::support;

use std::{
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    time::Instant,
};

use storage::{ColValue, CommitOptions, DocWrite, EmbeddedStore, WriteBatch};
use support::vals_schema;

use crate::HEAP;

fn batch(store: &EmbeddedStore, id: &str, data: &str, value: i64) -> WriteBatch {
    WriteBatch {
        doc_writes: vec![DocWrite {
            table: "vals".into(),
            id: id.into(),
            data: storage::testkit::data(data),
            cols: vec![("v".into(), ColValue::Integer(value))],
            creation_time: store.clock().read().unwrap(),
        }],
        ..WriteBatch::default()
    }
}

fn frames(path: &std::path::Path) -> u64 {
    let wal = path.with_extension("db-wal");
    let mut file = File::open(&wal).unwrap();
    file.seek(SeekFrom::Start(8)).unwrap();
    let mut page_size = [0; 4];
    file.read_exact(&mut page_size).unwrap();
    let page_size = u32::from_be_bytes(page_size);
    let page_size = if page_size == 0 { 65_536 } else { page_size };
    (fs::metadata(wal).unwrap().len() - 32) / (24 + u64::from(page_size))
}

#[test]
#[ignore = "release-only opt-in WAL depth and checkpoint cost gate"]
fn checkpoint_cost_at_wal_depth() {
    let target: u64 = std::env::var("EMBEDDED_WAL_TARGET_FRAMES")
        .unwrap_or_else(|_| "4096".into())
        .parse()
        .unwrap();
    let path = storage::testkit::Scratch::path("checkpoint-cost.db");
    let p = path.to_str().unwrap();
    let store = EmbeddedStore::open(p, "", "").unwrap();
    store.setup(&vals_schema()).unwrap();
    let payload = "a".repeat(768 * 1024);
    let mut rounds = 0;
    while frames(&path) < target {
        rounds += 1;
        let data = format!(r#"{{"v":1,"payload":"{payload}","round":{rounds}}}"#);
        store
            .doc()
            .commit(batch(&store, "seed", &data, 1), &CommitOptions::default())
            .unwrap();
    }
    let frame_count = frames(&path);
    let wal_bytes = fs::metadata(path.with_extension("db-wal")).unwrap().len();
    let mut commits = Vec::new();
    let mut commit_allocations = Vec::new();
    let mut commit_bytes = Vec::new();
    for i in 0..20 {
        let write = batch(&store, "hot", &format!(r#"{{"v":{i}}}"#), i);
        let allocations = HEAP.process().blocks;
        let bytes = HEAP.process().allocated;
        let start = Instant::now();
        store
            .doc()
            .commit(write, &CommitOptions::default())
            .unwrap();
        commits.push(start.elapsed().as_micros());
        commit_allocations.push(HEAP.process().blocks - allocations);
        commit_bytes.push(HEAP.process().allocated - bytes);
    }
    let checkpoint_allocations = HEAP.process().blocks;
    let checkpoint_bytes = HEAP.process().allocated;
    let start = Instant::now();
    store.wal().write().unwrap();
    let checkpoint_us = start.elapsed().as_micros();
    let checkpoint_allocations = HEAP.process().blocks - checkpoint_allocations;
    let checkpoint_bytes = HEAP.process().allocated - checkpoint_bytes;
    drop(store);
    let start = Instant::now();
    let reopened = EmbeddedStore::open(p, "", "").unwrap();
    reopened.setup(&vals_schema()).unwrap();
    let reopen_us = start.elapsed().as_micros();
    let value = reopened.doc().read("vals", "hot").unwrap().unwrap();
    assert!(storage::testkit::text(&value).contains("\"v\":19"));
    println!(
        "target={target} frames={frame_count} wal_bytes={wal_bytes} seed_rounds={rounds} commit_us={commits:?} commit_allocations={commit_allocations:?} commit_allocated_bytes={commit_bytes:?} checkpoint_us={checkpoint_us} checkpoint_allocations={checkpoint_allocations} checkpoint_allocated_bytes={checkpoint_bytes} reopen_us={reopen_us}"
    );
}
