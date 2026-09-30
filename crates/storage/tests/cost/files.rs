//! Law (Store cost): storing a file and reading it back each allocate a fixed number of copies of
//! its bytes, so the allocation grows with the file and nothing else. Drawn sizes a decade apart
//! allocate within the same copies per byte, counted by the thread's `testkit::Heap`.

use storage::{EmbeddedStore, FileMetadata, FileStore};

use crate::support;
use crate::HEAP;

/// What a store write allocates per stored byte: the origin payload a migration replays, and the
/// commit frame that holds it beside the blob value. The caller's buffer moves into the store.
const WRITE_COPIES: u64 = 3;
/// A read copies the value out of the log once and hands that buffer back once.
const READ_COPIES: u64 = 2;
/// Allocation a write or read makes whatever the file's size: keys, metadata, the id mapping.
const SLACK: u64 = 64 * 1024;

fn stored(size: usize) -> (u64, u64) {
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
    (written.allocated, read.allocated)
}

#[test]
fn storing_and_reading_a_file_copies_its_bytes_a_fixed_number_of_times() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        use hegel::generators as gs;
        let size = tc.draw(
            gs::integers::<usize>()
                .min_value(16 * 1024)
                .max_value(256 * 1024),
        );
        for size in [size, size * 10] {
            let (written, read) = stored(size);
            let bytes = u64::try_from(size).expect("size");
            assert!(
                written <= WRITE_COPIES * bytes + SLACK,
                "storing {size} bytes allocated {written}"
            );
            assert!(
                read <= READ_COPIES * bytes + SLACK,
                "reading {size} bytes allocated {read}"
            );
        }
    })
    .settings(support::settings(8))
    .run();
}
