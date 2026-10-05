//! Law (Store cost): storing a file and reading it back each allocate a fixed number of copies of
//! its bytes, so the allocation grows with the file and nothing else, counted by the thread's
//! `testkit::Heap`.

use storage::{EmbeddedStore, FileMetadata, FileStore};
use testkit::{Dimension, Scaling, Shape, Work};

use crate::support;
use crate::HEAP;

/// What a store write allocates per stored byte: the origin payload a migration replays, and the
/// commit frame that holds it beside the blob value. The caller's buffer moves into the store.
const WRITE_COPIES: u64 = 3;
/// A read copies the value out of the log once and hands that buffer back once.
const READ_COPIES: u64 = 2;
/// Allocation a write or read makes whatever the file's size: keys, metadata, the id mapping.
const SLACK: u64 = 64 * 1024;

fn stored(shape: &Shape) -> Work {
    let size = shape.count("bytes");
    let path = storage::testkit::Scratch::path("embedded_file_cost.db");
    let store = EmbeddedStore::open(path.to_str().expect("utf-8 path"), "", "").expect("open");
    store.setup(&support::schema()).expect("setup");
    let bytes: Vec<u8> = (0..size)
        .map(|at| u8::try_from(at % 251).expect("byte"))
        .collect();
    let input = FileStore {
        bytes,
        metadata: FileMetadata {
            storage_id: "_storage|0".to_owned(),
            sha256: "0".repeat(64),
            size: i64::try_from(size).expect("size"),
            content_type: None,
            source: None,
            created_time: 1,
            updated_time: 1,
        },
    };
    let (written, ()) = HEAP.measure(|| store.file().write(input).expect("write"));
    let (read, held) = HEAP.measure(|| store.blob().read("_storage|0").expect("read"));
    assert_eq!(held.map(|bytes| bytes.len()), Some(size));
    let bytes = shape.get("bytes");
    assert!(
        written.allocated <= WRITE_COPIES * bytes + SLACK,
        "storing {size} bytes allocated {}",
        written.allocated
    );
    assert!(
        read.allocated <= READ_COPIES * bytes + SLACK,
        "reading {size} bytes allocated {}",
        read.allocated
    );
    Work::new()
        .with("written", written.allocated)
        .with("read", read.allocated)
}

#[test]
fn storing_and_reading_a_file_copies_its_bytes_a_fixed_number_of_times_as_it_scales() {
    Scaling::new(&[Dimension::linear("bytes", 16 * 1024, 256 * 1024)])
        .slack("written", SLACK)
        .slack("read", SLACK)
        .run(support::settings(8), stored);
}
