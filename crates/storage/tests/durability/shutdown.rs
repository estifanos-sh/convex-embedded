//! Store close fences deferred sync and reports a failed sync or shutdown checkpoint as a typed
//! error instead of swallowing it in a destructor. Run with `--features testkit`.

use crate::support;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use storage::*;
use support::*;
use turso_core::io::{FileId, FileSyncType};
use turso_core::{
    Buffer, Clock, Completion, CompletionError, File, MonotonicInstant, OpenFlags, PlatformIO,
    Result, WallClockInstant, IO,
};

#[derive(Default)]
struct Faults {
    fail_sync: AtomicBool,
    fail_db_write: AtomicBool,
    syncs: AtomicUsize,
}

struct FaultIo {
    inner: PlatformIO,
    faults: Arc<Faults>,
}

impl Clock for FaultIo {
    fn current_time_monotonic(&self) -> MonotonicInstant {
        self.inner.current_time_monotonic()
    }

    fn current_time_wall_clock(&self) -> WallClockInstant {
        self.inner.current_time_wall_clock()
    }
}

impl IO for FaultIo {
    fn open_file(&self, path: &str, flags: OpenFlags, direct: bool) -> Result<Arc<dyn File>> {
        Ok(Arc::new(FaultFile {
            inner: self.inner.open_file(path, flags, direct)?,
            database: !path.ends_with("-wal"),
            faults: self.faults.clone(),
        }))
    }

    fn remove_file(&self, path: &str) -> Result<()> {
        self.inner.remove_file(path)
    }

    fn file_id(&self, path: &str) -> Result<FileId> {
        self.inner.file_id(path)
    }

    fn step(&self) -> Result<()> {
        self.inner.step()
    }
}

struct FaultFile {
    inner: Arc<dyn File>,
    database: bool,
    faults: Arc<Faults>,
}

impl File for FaultFile {
    fn lock_file(&self, exclusive: bool) -> Result<()> {
        self.inner.lock_file(exclusive)
    }

    fn unlock_file(&self) -> Result<()> {
        self.inner.unlock_file()
    }

    fn pread(&self, pos: u64, completion: Completion) -> Result<Completion> {
        self.inner.pread(pos, completion)
    }

    fn pwrite(&self, pos: u64, buffer: Arc<Buffer>, completion: Completion) -> Result<Completion> {
        if self.database && self.faults.fail_db_write.load(Ordering::SeqCst) {
            return Err(CompletionError::IOError(
                std::io::ErrorKind::Other,
                "shutdown checkpoint write",
            )
            .into());
        }
        self.inner.pwrite(pos, buffer, completion)
    }

    fn sync(&self, completion: Completion, kind: FileSyncType) -> Result<Completion> {
        if self.faults.fail_sync.load(Ordering::SeqCst) {
            return Err(
                CompletionError::IOError(std::io::ErrorKind::Other, "deferred sync").into(),
            );
        }
        self.faults.syncs.fetch_add(1, Ordering::SeqCst);
        self.inner.sync(completion, kind)
    }

    fn size(&self) -> Result<u64> {
        self.inner.size()
    }

    fn truncate(&self, len: u64, completion: Completion) -> Result<Completion> {
        self.inner.truncate(len, completion)
    }
}

fn open(name: &str) -> (EmbeddedStore, Arc<Faults>, std::path::PathBuf) {
    let path = storage::testkit::Scratch::path(name);
    let faults = Arc::new(Faults::default());
    let io = Arc::new(FaultIo {
        inner: PlatformIO::new().unwrap(),
        faults: faults.clone(),
    });
    let store = testkit::open_on(io, path.to_str().unwrap()).unwrap();
    store.setup(&schema()).unwrap();
    commit(
        &store,
        doc_writes(vec![issue(&store, "kept", "kept", "open")]),
    );
    (store, faults, path)
}

#[test]
fn close_fences_the_deferred_sync_before_it_resolves() {
    let (store, faults, path) = open("shutdown_sync_fence.db");
    let before = faults.syncs.load(Ordering::SeqCst);
    store.close().unwrap();
    assert!(
        faults.syncs.load(Ordering::SeqCst) > before,
        "close resolved without syncing the deferred commit",
    );
    store.close().unwrap();
    assert!(
        store.doc().read("issues", "kept").is_err(),
        "close is terminal for the handle",
    );
    drop(store);
    let reopened = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    reopened.setup(&schema()).unwrap();
    assert!(reopened.doc().read("issues", "kept").unwrap().is_some());
}

#[test]
fn close_reports_a_failed_deferred_sync() {
    let (store, faults, _) = open("shutdown_sync_fail.db");
    faults.fail_sync.store(true, Ordering::SeqCst);
    let error = store.close().unwrap_err();
    assert!(
        error.to_string().contains("deferred sync"),
        "sync failure was replaced: {error}",
    );
}

#[test]
fn close_reports_a_failed_shutdown_checkpoint() {
    let (store, faults, _) = open("shutdown_checkpoint_fail.db");
    faults.fail_db_write.store(true, Ordering::SeqCst);
    let error = store.close().unwrap_err();
    assert!(
        error.to_string().contains("shutdown checkpoint write"),
        "checkpoint failure was replaced: {error}",
    );
}

/// Close stays terminal on an instance a failed durable sync ended: it attempts no fence or
/// checkpoint, still closes the connection and releases the file lease, and answers the end both
/// times. A reopen on the same path then succeeds while the ended handle is still alive.
#[test]
fn close_ends_an_ended_instance_and_releases_its_lease() {
    let (store, faults, path) = open("shutdown_ended.db");
    faults.fail_sync.store(true, Ordering::SeqCst);
    let failed = store.wal().fence_write().unwrap_err();
    assert_eq!(failed.code(), "EMBEDDED_COMMIT_INDETERMINATE", "{failed}");
    faults.fail_sync.store(false, Ordering::SeqCst);
    let syncs = faults.syncs.load(Ordering::SeqCst);

    let first = store.close().unwrap_err();
    assert_eq!(first.code(), "EMBEDDED_STORE_ENDED", "{first}");
    let second = store.close().unwrap_err();
    assert_eq!(second.code(), "EMBEDDED_STORE_ENDED", "{second}");
    assert_eq!(
        faults.syncs.load(Ordering::SeqCst),
        syncs,
        "close ran durable work on an ended instance",
    );

    let reopened = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    reopened.setup(&schema()).unwrap();
    assert!(reopened.doc().read("issues", "kept").unwrap().is_some());
    reopened.close().unwrap();
    drop(store);
}
