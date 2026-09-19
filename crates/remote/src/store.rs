use std::{future::Future, pin::Pin};

use storage::{
    IdMapping, PendingUpload, RemotePageWrite, RemotePageWriteResult, RemoteSettlementWrite,
    RemoteSettlementWriteResult, RowHead, StorageError, UploadLeaseWrite,
};

use crate::RemoteResult;

pub type RemoteStoreFuture<T> =
    Pin<Box<dyn Future<Output = Result<T, StorageError>> + Send + 'static>>;

pub trait RemoteStore {
    /// Storage jobs this host has enqueued since it opened. A host that dispatches store calls
    /// through a queue reports its own counter; a host that calls the store directly has none.
    fn store_job_count(&self) -> usize;

    /// Successful durable store mutators completed since this store opened.
    fn store_write_count(&self) -> usize {
        0
    }

    /// Milliseconds the caller has spent blocked waiting on store jobs since this store opened.
    fn store_wait_ms(&self) -> u64 {
        0
    }

    fn schema_table_names(&self) -> Result<Vec<String>, StorageError>;
    fn identity_write(
        &self,
        _identity_key: &str,
        _identity_json: Option<&str>,
    ) -> Result<(), StorageError> {
        Ok(())
    }
    fn replica_id(&self) -> Result<[u8; 16], StorageError>;
    fn remote_consumed_seq(&self) -> Result<i64, StorageError>;
    fn upload_has_pending(&self) -> Result<bool, StorageError>;
    fn upload_lease_write(
        &self,
        args: UploadLeaseWrite,
    ) -> Result<Option<PendingUpload>, StorageError>;
    fn upload_complete(
        &self,
        local_storage_id: &str,
        owner: &str,
        convex_id: &str,
        now_ms: i64,
    ) -> Result<bool, StorageError>;
    fn blob_read(&self, key: &str) -> Result<Option<Vec<u8>>, StorageError>;
    fn blob_write(&self, key: &str, bytes: Vec<u8>) -> Result<(), StorageError>;
    fn id_read(&self, table: &str, local_id: &str) -> Result<Option<IdMapping>, StorageError>;
    fn id_local_read(
        &self,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<String>, StorageError>;
    fn doc_read(&self, table: &str, local_id: &str) -> Result<Option<String>, StorageError>;
    fn remote_doc_read(&self, table: &str, local_id: &str)
        -> Result<Option<RowHead>, StorageError>;
    fn remote_projection_read(
        &self,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<RowHead>, StorageError>;

    fn remote_cursor_read(&self, subscription: &str) -> Result<Option<String>, StorageError>;
    fn remote_progress_has(&self) -> Result<bool, StorageError>;
    fn remote_subscription_read(&self) -> Result<Vec<String>, StorageError>;
    fn remote_pending_read(&self) -> Result<storage::RemotePending, StorageError>;
    fn remote_push_envelope_read(&self, num_items: usize) -> Result<Vec<String>, StorageError>;
    fn remote_push_replay_write(
        &self,
        _mutation_id: &str,
        _expected_commit_seq: i64,
        _expected_replay_id: &str,
        _replay_id: &str,
        _now_ms: i64,
    ) -> Result<(), StorageError> {
        Err(StorageError::Unsatisfiable(
            "remote store cannot rotate replay ids".to_owned(),
        ))
    }
    fn remote_settlement_write(
        &self,
        settlement: &RemoteSettlementWrite,
    ) -> Result<RemoteSettlementWriteResult, StorageError>;
    fn merge_manifest_read(
        &self,
        table: &str,
        id: &str,
        field: &str,
    ) -> Result<Option<storage::MergeFieldManifest>, StorageError>;
    fn merge_materialize_read(
        &self,
        table: &str,
        id: &str,
    ) -> Result<Vec<storage::MergeMaterialization>, StorageError>;
    fn remote_page_write(&self, pull: RemotePageWrite) -> RemoteStoreFuture<RemotePageWriteResult>;
    fn remote_subscription_delete_queue(
        &self,
        subscription: String,
        now_ms: i64,
    ) -> RemoteStoreFuture<RemotePageWriteResult>;
}

pub trait RemoteClock {
    fn monotonic_ms(&self) -> u64;
    fn now_ms(&self) -> RemoteResult<i64>;
}

#[cfg(target_arch = "wasm32")]
pub(crate) struct UnavailableRemoteClock;

#[cfg(target_arch = "wasm32")]
impl RemoteClock for UnavailableRemoteClock {
    fn monotonic_ms(&self) -> u64 {
        0
    }

    fn now_ms(&self) -> RemoteResult<i64> {
        Err(crate::RemoteError::InvalidConfig(
            "browser remote requires a host clock".to_owned(),
        ))
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct SystemRemoteClock {
    start: std::time::Instant,
}

#[cfg(not(target_arch = "wasm32"))]
impl Default for SystemRemoteClock {
    fn default() -> Self {
        Self {
            start: std::time::Instant::now(),
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl RemoteClock for SystemRemoteClock {
    fn monotonic_ms(&self) -> u64 {
        u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn now_ms(&self) -> RemoteResult<i64> {
        let wall = storage::clock::wall_ms().map_err(crate::RemoteError::Storage)?;
        if !wall.is_finite() || wall < 0.0 || wall > i64::MAX as f64 {
            Err(crate::RemoteError::Protocol(
                "current time is outside i64 milliseconds".to_owned(),
            ))
        } else {
            Ok(wall as i64)
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl RemoteStore for std::sync::Arc<storage::EmbeddedStore> {
    fn store_job_count(&self) -> usize {
        0
    }
    fn store_write_count(&self) -> usize {
        0
    }
    fn schema_table_names(&self) -> Result<Vec<String>, StorageError> {
        Ok(storage::EmbeddedStore::schema_table_names(self))
    }
    fn identity_write(
        &self,
        identity_key: &str,
        identity_json: Option<&str>,
    ) -> Result<(), StorageError> {
        storage::EmbeddedStore::identity_write(self, identity_key, identity_json)
    }
    fn replica_id(&self) -> Result<[u8; 16], StorageError> {
        storage::EmbeddedStore::replica_id(self)
    }
    fn remote_consumed_seq(&self) -> Result<i64, StorageError> {
        storage::EmbeddedStore::remote_consumed_seq(self)
    }
    fn upload_has_pending(&self) -> Result<bool, StorageError> {
        storage::EmbeddedStore::upload_has_pending(self)
    }
    fn upload_lease_write(
        &self,
        args: UploadLeaseWrite,
    ) -> Result<Option<PendingUpload>, StorageError> {
        storage::EmbeddedStore::upload_lease_write(self, args)
    }
    fn upload_complete(
        &self,
        local_storage_id: &str,
        owner: &str,
        convex_id: &str,
        now_ms: i64,
    ) -> Result<bool, StorageError> {
        storage::EmbeddedStore::upload_complete(self, local_storage_id, owner, convex_id, now_ms)
    }
    fn blob_read(&self, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        storage::EmbeddedStore::blob_read(self, key)
    }
    fn blob_write(&self, key: &str, bytes: Vec<u8>) -> Result<(), StorageError> {
        storage::EmbeddedStore::blob_write(self, key, bytes)
    }
    fn id_read(&self, table: &str, local_id: &str) -> Result<Option<IdMapping>, StorageError> {
        storage::EmbeddedStore::id_read(self, table, local_id)
    }
    fn id_local_read(
        &self,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<String>, StorageError> {
        storage::EmbeddedStore::id_local_read(self, table, server_document_id)
    }
    fn doc_read(&self, table: &str, local_id: &str) -> Result<Option<String>, StorageError> {
        storage::EmbeddedStore::doc_read(self, table, local_id)
    }
    fn remote_doc_read(
        &self,
        table: &str,
        local_id: &str,
    ) -> Result<Option<RowHead>, StorageError> {
        storage::EmbeddedStore::remote_doc_read(self, table, local_id)
    }
    fn remote_projection_read(
        &self,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<RowHead>, StorageError> {
        storage::EmbeddedStore::remote_projection_read(self, table, server_document_id)
    }
    fn remote_cursor_read(&self, subscription: &str) -> Result<Option<String>, StorageError> {
        storage::EmbeddedStore::remote_cursor_read(self, subscription)
    }
    fn remote_progress_has(&self) -> Result<bool, StorageError> {
        storage::EmbeddedStore::remote_progress_has(self)
    }
    fn remote_subscription_read(&self) -> Result<Vec<String>, StorageError> {
        storage::EmbeddedStore::remote_subscription_read(self)
    }
    fn remote_pending_read(&self) -> Result<storage::RemotePending, StorageError> {
        storage::EmbeddedStore::remote_pending_read(self)
    }
    fn remote_push_envelope_read(&self, num_items: usize) -> Result<Vec<String>, StorageError> {
        storage::EmbeddedStore::remote_push_envelope_read(self, num_items)
    }
    fn remote_push_replay_write(
        &self,
        mutation_id: &str,
        expected_commit_seq: i64,
        expected_replay_id: &str,
        replay_id: &str,
        now_ms: i64,
    ) -> Result<(), StorageError> {
        storage::EmbeddedStore::remote_push_replay_write(
            self,
            mutation_id,
            expected_commit_seq,
            expected_replay_id,
            replay_id,
            now_ms,
        )
    }
    fn remote_settlement_write(
        &self,
        settlement: &RemoteSettlementWrite,
    ) -> Result<RemoteSettlementWriteResult, StorageError> {
        storage::EmbeddedStore::remote_settlement_write(self, settlement)
    }
    fn merge_manifest_read(
        &self,
        table: &str,
        id: &str,
        field: &str,
    ) -> Result<Option<storage::MergeFieldManifest>, StorageError> {
        storage::EmbeddedStore::merge_manifest_read(self, table, id, field)
    }
    fn merge_materialize_read(
        &self,
        table: &str,
        id: &str,
    ) -> Result<Vec<storage::MergeMaterialization>, StorageError> {
        storage::EmbeddedStore::merge_materialize_read(self, table, id, &[])
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn remote_page_write(&self, pull: RemotePageWrite) -> RemoteStoreFuture<RemotePageWriteResult> {
        let store = std::sync::Arc::clone(self);
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                storage::EmbeddedStore::remote_page_write(&store, &pull)
            })
            .await
            .map_err(|error| {
                StorageError::Unsatisfiable(format!("projection storage task terminated: {error}"))
            })?
        })
    }
    fn remote_subscription_delete_queue(
        &self,
        subscription: String,
        now_ms: i64,
    ) -> RemoteStoreFuture<RemotePageWriteResult> {
        let store = std::sync::Arc::clone(self);
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                store.remote_subscription_delete(&subscription, now_ms)
            })
            .await
            .map_err(|error| {
                StorageError::Unsatisfiable(format!("projection storage task terminated: {error}"))
            })?
        })
    }
}

impl<S: RemoteStore + ?Sized> RemoteStore for Box<S> {
    fn store_job_count(&self) -> usize {
        self.as_ref().store_job_count()
    }
    fn store_write_count(&self) -> usize {
        self.as_ref().store_write_count()
    }
    fn store_wait_ms(&self) -> u64 {
        self.as_ref().store_wait_ms()
    }
    fn schema_table_names(&self) -> Result<Vec<String>, StorageError> {
        self.as_ref().schema_table_names()
    }
    fn identity_write(
        &self,
        identity_key: &str,
        identity_json: Option<&str>,
    ) -> Result<(), StorageError> {
        self.as_ref().identity_write(identity_key, identity_json)
    }
    fn replica_id(&self) -> Result<[u8; 16], StorageError> {
        self.as_ref().replica_id()
    }
    fn remote_consumed_seq(&self) -> Result<i64, StorageError> {
        self.as_ref().remote_consumed_seq()
    }
    fn upload_has_pending(&self) -> Result<bool, StorageError> {
        self.as_ref().upload_has_pending()
    }
    fn upload_lease_write(
        &self,
        args: UploadLeaseWrite,
    ) -> Result<Option<PendingUpload>, StorageError> {
        self.as_ref().upload_lease_write(args)
    }
    fn upload_complete(
        &self,
        local_storage_id: &str,
        owner: &str,
        convex_id: &str,
        now_ms: i64,
    ) -> Result<bool, StorageError> {
        self.as_ref()
            .upload_complete(local_storage_id, owner, convex_id, now_ms)
    }
    fn blob_read(&self, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        self.as_ref().blob_read(key)
    }
    fn blob_write(&self, key: &str, bytes: Vec<u8>) -> Result<(), StorageError> {
        self.as_ref().blob_write(key, bytes)
    }
    fn id_read(&self, table: &str, local_id: &str) -> Result<Option<IdMapping>, StorageError> {
        self.as_ref().id_read(table, local_id)
    }
    fn id_local_read(
        &self,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<String>, StorageError> {
        self.as_ref().id_local_read(table, server_document_id)
    }
    fn doc_read(&self, table: &str, local_id: &str) -> Result<Option<String>, StorageError> {
        self.as_ref().doc_read(table, local_id)
    }
    fn remote_doc_read(
        &self,
        table: &str,
        local_id: &str,
    ) -> Result<Option<RowHead>, StorageError> {
        self.as_ref().remote_doc_read(table, local_id)
    }
    fn remote_projection_read(
        &self,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<RowHead>, StorageError> {
        self.as_ref()
            .remote_projection_read(table, server_document_id)
    }
    fn remote_cursor_read(&self, subscription: &str) -> Result<Option<String>, StorageError> {
        self.as_ref().remote_cursor_read(subscription)
    }
    fn remote_progress_has(&self) -> Result<bool, StorageError> {
        self.as_ref().remote_progress_has()
    }
    fn remote_subscription_read(&self) -> Result<Vec<String>, StorageError> {
        self.as_ref().remote_subscription_read()
    }
    fn remote_pending_read(&self) -> Result<storage::RemotePending, StorageError> {
        self.as_ref().remote_pending_read()
    }
    fn remote_push_envelope_read(&self, num_items: usize) -> Result<Vec<String>, StorageError> {
        self.as_ref().remote_push_envelope_read(num_items)
    }
    fn remote_push_replay_write(
        &self,
        mutation_id: &str,
        expected_commit_seq: i64,
        expected_replay_id: &str,
        replay_id: &str,
        now_ms: i64,
    ) -> Result<(), StorageError> {
        self.as_ref().remote_push_replay_write(
            mutation_id,
            expected_commit_seq,
            expected_replay_id,
            replay_id,
            now_ms,
        )
    }
    fn remote_settlement_write(
        &self,
        settlement: &RemoteSettlementWrite,
    ) -> Result<RemoteSettlementWriteResult, StorageError> {
        self.as_ref().remote_settlement_write(settlement)
    }
    fn merge_manifest_read(
        &self,
        table: &str,
        id: &str,
        field: &str,
    ) -> Result<Option<storage::MergeFieldManifest>, StorageError> {
        self.as_ref().merge_manifest_read(table, id, field)
    }
    fn merge_materialize_read(
        &self,
        table: &str,
        id: &str,
    ) -> Result<Vec<storage::MergeMaterialization>, StorageError> {
        self.as_ref().merge_materialize_read(table, id)
    }
    fn remote_page_write(&self, pull: RemotePageWrite) -> RemoteStoreFuture<RemotePageWriteResult> {
        self.as_ref().remote_page_write(pull)
    }
    fn remote_subscription_delete_queue(
        &self,
        subscription: String,
        now_ms: i64,
    ) -> RemoteStoreFuture<RemotePageWriteResult> {
        self.as_ref()
            .remote_subscription_delete_queue(subscription, now_ms)
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    #[derive(Default)]
    struct RecordingStore {
        calls: Arc<Mutex<Vec<&'static str>>>,
    }

    impl RecordingStore {
        fn record(&self, name: &'static str) {
            self.calls
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(name);
        }

        fn unsatisfiable() -> StorageError {
            StorageError::Unsatisfiable("recording stub".to_owned())
        }
    }

    impl RemoteStore for RecordingStore {
        fn store_job_count(&self) -> usize {
            self.record("store_job_count");
            0
        }
        fn store_write_count(&self) -> usize {
            self.record("store_write_count");
            0
        }
        fn schema_table_names(&self) -> Result<Vec<String>, StorageError> {
            self.record("schema_table_names");
            Ok(Vec::new())
        }
        fn identity_write(
            &self,
            _identity_key: &str,
            _identity_json: Option<&str>,
        ) -> Result<(), StorageError> {
            self.record("identity_write");
            Ok(())
        }
        fn replica_id(&self) -> Result<[u8; 16], StorageError> {
            self.record("replica_id");
            Ok([1; 16])
        }
        fn remote_consumed_seq(&self) -> Result<i64, StorageError> {
            self.record("remote_consumed_seq");
            Ok(0)
        }
        fn upload_has_pending(&self) -> Result<bool, StorageError> {
            self.record("upload_has_pending");
            Ok(false)
        }
        fn upload_lease_write(
            &self,
            _args: UploadLeaseWrite,
        ) -> Result<Option<PendingUpload>, StorageError> {
            self.record("upload_lease_write");
            Ok(None)
        }
        fn upload_complete(
            &self,
            _local_storage_id: &str,
            _owner: &str,
            _convex_id: &str,
            _now_ms: i64,
        ) -> Result<bool, StorageError> {
            self.record("upload_complete");
            Ok(false)
        }
        fn blob_read(&self, _key: &str) -> Result<Option<Vec<u8>>, StorageError> {
            self.record("blob_read");
            Ok(None)
        }
        fn blob_write(&self, _key: &str, _bytes: Vec<u8>) -> Result<(), StorageError> {
            self.record("blob_write");
            Ok(())
        }
        fn id_read(
            &self,
            _table: &str,
            _local_id: &str,
        ) -> Result<Option<IdMapping>, StorageError> {
            self.record("id_read");
            Ok(None)
        }
        fn id_local_read(
            &self,
            _table: &str,
            _server_document_id: &str,
        ) -> Result<Option<String>, StorageError> {
            self.record("id_local_read");
            Ok(None)
        }
        fn doc_read(&self, _table: &str, _local_id: &str) -> Result<Option<String>, StorageError> {
            self.record("doc_read");
            Ok(None)
        }
        fn remote_doc_read(
            &self,
            _table: &str,
            _local_id: &str,
        ) -> Result<Option<RowHead>, StorageError> {
            self.record("remote_doc_read");
            Ok(None)
        }
        fn remote_projection_read(
            &self,
            _table: &str,
            _server_document_id: &str,
        ) -> Result<Option<RowHead>, StorageError> {
            self.record("remote_projection_read");
            Ok(None)
        }
        fn remote_cursor_read(&self, _subscription: &str) -> Result<Option<String>, StorageError> {
            self.record("remote_cursor_read");
            Ok(None)
        }
        fn remote_progress_has(&self) -> Result<bool, StorageError> {
            self.record("remote_progress_has");
            Ok(false)
        }
        fn remote_subscription_read(&self) -> Result<Vec<String>, StorageError> {
            self.record("remote_subscription_read");
            Ok(Vec::new())
        }
        fn remote_pending_read(&self) -> Result<storage::RemotePending, StorageError> {
            self.record("remote_pending_read");
            Ok(storage::RemotePending::default())
        }
        fn remote_push_envelope_read(
            &self,
            _num_items: usize,
        ) -> Result<Vec<String>, StorageError> {
            self.record("remote_push_envelope_read");
            Ok(Vec::new())
        }
        fn remote_push_replay_write(
            &self,
            _mutation_id: &str,
            _expected_commit_seq: i64,
            _expected_replay_id: &str,
            _replay_id: &str,
            _now_ms: i64,
        ) -> Result<(), StorageError> {
            self.record("remote_push_replay_write");
            Ok(())
        }
        fn remote_settlement_write(
            &self,
            _settlement: &RemoteSettlementWrite,
        ) -> Result<RemoteSettlementWriteResult, StorageError> {
            self.record("remote_settlement_write");
            Err(Self::unsatisfiable())
        }
        fn merge_manifest_read(
            &self,
            _table: &str,
            _id: &str,
            _field: &str,
        ) -> Result<Option<storage::MergeFieldManifest>, StorageError> {
            self.record("merge_manifest_read");
            Ok(None)
        }
        fn merge_materialize_read(
            &self,
            _table: &str,
            _id: &str,
        ) -> Result<Vec<storage::MergeMaterialization>, StorageError> {
            self.record("merge_materialize_read");
            Ok(Vec::new())
        }
        fn remote_page_write(
            &self,
            _pull: RemotePageWrite,
        ) -> RemoteStoreFuture<RemotePageWriteResult> {
            self.record("remote_page_write");
            Box::pin(async { Err(Self::unsatisfiable()) })
        }
        fn remote_subscription_delete_queue(
            &self,
            _subscription: String,
            _now_ms: i64,
        ) -> RemoteStoreFuture<RemotePageWriteResult> {
            self.record("remote_subscription_delete_queue");
            Box::pin(async { Err(Self::unsatisfiable()) })
        }
    }

    const EVERY_METHOD: [&str; 26] = [
        "store_job_count",
        "store_write_count",
        "schema_table_names",
        "identity_write",
        "replica_id",
        "remote_consumed_seq",
        "upload_has_pending",
        "upload_lease_write",
        "upload_complete",
        "blob_read",
        "blob_write",
        "id_read",
        "id_local_read",
        "doc_read",
        "remote_doc_read",
        "remote_cursor_read",
        "remote_progress_has",
        "remote_subscription_read",
        "remote_pending_read",
        "remote_push_envelope_read",
        "remote_push_replay_write",
        "remote_settlement_write",
        "merge_manifest_read",
        "merge_materialize_read",
        "remote_page_write",
        "remote_subscription_delete_queue",
    ];

    #[tokio::test]
    #[allow(
        clippy::let_underscore_must_use,
        reason = "the test asserts delegation via the recorder, not the forwarded return values"
    )]
    async fn boxed_store_forwards_every_remote_store_method() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let boxed: Box<dyn RemoteStore> = Box::new(RecordingStore {
            calls: Arc::clone(&calls),
        });

        let _ = boxed.store_job_count();
        let _ = boxed.store_write_count();
        let _ = boxed.schema_table_names();
        let _ = boxed.identity_write("k", None);
        let _ = boxed.replica_id();
        let _ = boxed.remote_consumed_seq();
        let _ = boxed.upload_has_pending();
        let _ = boxed.upload_lease_write(UploadLeaseWrite::Claimed {
            local_storage_id: None,
            owner: String::new(),
            now_ms: 0,
            lease_until: 0,
        });
        let _ = boxed.upload_complete("l", "o", "c", 0);
        let _ = boxed.blob_read("k");
        let _ = boxed.blob_write("k", Vec::new());
        let _ = boxed.id_read("t", "l");
        let _ = boxed.id_local_read("t", "s");
        let _ = boxed.doc_read("t", "l");
        let _ = boxed.remote_doc_read("t", "l");
        let _ = boxed.remote_cursor_read("s");
        let _ = boxed.remote_progress_has();
        let _ = boxed.remote_subscription_read();
        let _ = boxed.remote_pending_read();
        let _ = boxed.remote_push_envelope_read(1);
        let _ = boxed.remote_push_replay_write("m", 1, "m", "replay", 0);
        let _ = boxed.remote_settlement_write(&RemoteSettlementWrite {
            mutation_id: String::new(),
            expected_commit_seq: 0,
            now_ms: 0,
            outcome: storage::RemoteSettlementOutcome::Rejected {
                schedules: Vec::new(),
                targets: Vec::new(),
                projections: Vec::new(),
                merge: None,
            },
        });
        let _ = boxed.merge_manifest_read("t", "i", "f");
        let _ = boxed.merge_materialize_read("t", "i");
        let _ = boxed
            .remote_page_write(RemotePageWrite {
                subscription: String::new(),
                members: Vec::new(),
                projections: Vec::new(),
                merge: Vec::new(),
                blobs: Vec::new(),
                cursor: None,
                received_time: 0,
                result: None,
            })
            .await;
        let _ = boxed
            .remote_subscription_delete_queue(String::new(), 0)
            .await;

        let recorded = calls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        for method in EVERY_METHOD {
            assert!(
                recorded.contains(&method),
                "Box<S> did not forward {method}"
            );
        }
        assert_eq!(recorded.len(), EVERY_METHOD.len());
    }

    fn seed_text_field(store: &storage::EmbeddedStore) {
        let _ = store
            .merge_repository_intent_apply(&storage::MergeRepositoryIntent {
                effect_id: "seed".to_owned(),
                actor_id: storage::field::SEED_ACTOR_ID.to_owned(),
                table: "issues".to_owned(),
                row_id: "row-1".to_owned(),
                field: "body".to_owned(),
                kind: storage::MergeFieldKind::Text,
                intent: storage::MergeRepositoryIntentKind::Initializer {
                    value: serde_json::json!("hello"),
                },
                created_time: 1,
            })
            .expect("test field repository should initialize");
    }

    #[test]
    fn embedded_store_reads_a_real_merge_manifest() {
        let path = storage::testkit::tmp_path("remote_store_merge_manifest.db");
        let store = Arc::new(
            storage::EmbeddedStore::open(path.to_str().expect("temporary path is UTF-8"))
                .expect("test store should open"),
        );
        store
            .setup(&storage::testkit::schema())
            .expect("test schema should install");
        seed_text_field(&store);

        let manifest = RemoteStore::merge_manifest_read(&store, "issues", "row-1", "body")
            .expect("remote store should read merge manifests")
            .expect("the seeded field has a manifest");

        assert_eq!(manifest.kind, storage::MergeFieldKind::Text);
        drop(store);
        std::fs::remove_file(path).ok();
    }
}
