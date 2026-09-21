//! ledger — migrated from the former inline `src/tests.rs`, reaching private internals only
//! through `storage::testkit`. Run with `--features testkit`.
#![cfg(feature = "testkit")]
#![allow(
    clippy::too_many_lines,
    clippy::unreadable_literal,
    clippy::similar_names
)]

use storage::testkit::*;
use storage::*;

#[test]
fn ledger_delete_keeps_local_dirty_commit_sequence() {
    let store = EmbeddedStore::open(tmp_path("rs_prune.db").to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();
    for i in 0..3 {
        commit(
            &store,
            doc_writes(vec![issue(&store, &format!("i{i}"), "t", "open")]),
        );
    }

    let deleted = store.ledger().delete(i64::MAX).unwrap();
    assert_eq!(deleted.commits_deleted, 0);

    let next = commit(&store, doc_writes(vec![issue(&store, "i3", "t", "open")]));
    assert_eq!(next.commit_seq, 4);

    assert_eq!(store.ledger().delete(0).unwrap().commits_deleted, 0);
}

#[test]
fn ledger_delete_removes_committed_mutations_only() {
    let store = EmbeddedStore::open(tmp_path("rs_prune_mut.db").to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();
    store
        .mutation()
        .write(&MutationCall {
            args: "{}".into(),
            mutation_id: "committed".into(),
            name: "issues:send".into(),
        })
        .unwrap();
    store
        .doc()
        .commit(
            doc_writes(vec![issue(&store, "i0", "t", "open")]),
            &CommitOptions::existing("committed", None),
        )
        .unwrap();
    store
        .mutation()
        .write(&MutationCall {
            args: "{}".into(),
            mutation_id: "accepted".into(),
            name: "issues:send".into(),
        })
        .unwrap();
    commit(&store, doc_writes(vec![issue(&store, "i1", "t", "open")]));

    let deleted = store.ledger().delete(i64::MAX).unwrap();
    assert_eq!(deleted.commits_deleted, 0);
    assert_eq!(deleted.mutations_deleted, 1);

    let deleted = store.ledger().delete(i64::MAX).unwrap();
    assert_eq!(deleted.commits_deleted, 0);
    assert_eq!(deleted.mutations_deleted, 0);
    let record = store
        .mutation()
        .write(&MutationCall {
            args: "{}".into(),
            mutation_id: "accepted".into(),
            name: "issues:send".into(),
        })
        .unwrap();
    assert_eq!(record.mutation_id, "accepted");
}

#[test]
fn ledger_delete_uses_the_public_consumer_watermark() {
    let store =
        EmbeddedStore::open(tmp_path("rs_prune_watermark.db").to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();
    for i in 0..3 {
        commit(
            &store,
            doc_writes(vec![issue(&store, &format!("i{i}"), "t", "open")]),
        );
    }

    let deleted = store.ledger().delete(1).unwrap();
    assert_eq!(deleted.commits_deleted, 0);
}

#[test]
fn remote_cursor_round_trips_and_clears_by_identity() {
    let path = tmp_path("rs_remote_cursor.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "a").unwrap();
    store.setup(&schema()).unwrap();

    assert_eq!(store.remote().cursor().read("issues:list").unwrap(), None);
    assert!(!store.remote().progress().has().unwrap());
    store
        .remote()
        .cursor()
        .write("issues:list", Some("c:1:1"), 100)
        .unwrap();
    assert_eq!(
        store.remote().cursor().read("issues:list").unwrap(),
        Some("c:1:1".into())
    );
    assert!(store.remote().progress().has().unwrap());
    store.identity().write("b", None).unwrap();
    assert_eq!(store.remote().cursor().read("issues:list").unwrap(), None);
    assert!(!store.remote().progress().has().unwrap());

    store.identity().write("a", None).unwrap();
    store.identity().clear().unwrap();
    assert_eq!(store.remote().cursor().read("issues:list").unwrap(), None);
    assert!(!store.remote().progress().has().unwrap());
}

#[test]
fn clear_removes_docs_ledger_and_blobs_for_the_identity() {
    let store = EmbeddedStore::open(tmp_path("rs_clear_all.db").to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();
    store
        .mutation()
        .write(&MutationCall {
            args: "{}".into(),
            mutation_id: "m1".into(),
            name: "issues:send".into(),
        })
        .unwrap();
    store.blob().write("frame", vec![1, 2, 3]).unwrap();
    store
        .doc()
        .commit(
            doc_writes(vec![issue(&store, "i1", "t", "open")]),
            &CommitOptions::existing("m1", Some("\"ok\"".into())),
        )
        .unwrap();

    store.identity().clear().unwrap();

    assert!(read_doc(&store, "issues", "i1").is_none());
    assert!(store.blob().read("frame").unwrap().is_none());
    let replay = store
        .mutation()
        .write(&MutationCall {
            args: "{}".into(),
            mutation_id: "m1".into(),
            name: "issues:send".into(),
        })
        .unwrap();
    assert_eq!(replay.status, MutationStatus::Accepted);
    let next = commit(&store, doc_writes(vec![issue(&store, "i2", "t", "open")]));
    assert_eq!(next.commit_seq, 1);
}

#[test]
fn service_metadata_tables_round_trip_and_clear_by_identity() {
    let path = tmp_path("embedded_service_metadata.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "user_a").unwrap();
    store.setup(&schema()).unwrap();

    store
        .id()
        .write(&IdMapping {
            table: "issues".into(),
            local_id: "issues|local".into(),
            mapping: IdMappingContent::Local,
            created_time: 10,
            updated_time: 10,
        })
        .unwrap();
    store
        .id()
        .write(&IdMapping {
            table: "issues".into(),
            local_id: "issues|local".into(),
            mapping: IdMappingContent::Mapped {
                convex_id: "issues|server".into(),
            },
            created_time: 10,
            updated_time: 20,
        })
        .unwrap();
    let mapping = store.id().read("issues", "issues|local").unwrap().unwrap();
    assert_eq!(mapping.convex_id(), Some("issues|server"));
    assert!(matches!(mapping.mapping, IdMappingContent::Mapped { .. }));
    assert_eq!(store.id().list("issues").unwrap().len(), 1);

    store.blob().write("_storage|local", vec![1, 2, 3]).unwrap();
    store
        .file()
        .meta()
        .write(&FileMetadata {
            storage_id: "_storage|local".into(),
            sha256: "039058c6f2c0cb492c533b0a4d14ef77cc0f78abccced5287d84a1a2011cfb81".into(),
            size: 3,
            content_type: Some("text/plain".into()),
            source: Some("generateUploadUrl".into()),
            created_time: 30,
            updated_time: 30,
        })
        .unwrap();
    assert_eq!(
        store
            .file()
            .read("_storage|local")
            .unwrap()
            .unwrap()
            .content_type
            .as_deref(),
        Some("text/plain")
    );

    store
        .upload()
        .write(&PendingUpload {
            local_storage_id: "_storage|local".into(),
            sha256: "039058c6f2c0cb492c533b0a4d14ef77cc0f78abccced5287d84a1a2011cfb81".into(),
            size: 3,
            content_type: Some("text/plain".into()),
            lease: UploadLease::Pending,
            created_time: 40,
            updated_time: 40,
        })
        .unwrap();
    assert!(store.upload().has_pending().unwrap());
    let claimed = store
        .upload()
        .lease()
        .write(UploadLeaseWrite::Claimed {
            local_storage_id: None,
            owner: "worker".into(),
            now_ms: 50,
            lease_until: 150,
        })
        .unwrap()
        .unwrap();
    assert_eq!(
        claimed.lease,
        UploadLease::Claimed {
            owner: "worker".into(),
            lease_until: 150,
        }
    );
    assert!(store
        .upload()
        .lease()
        .write(UploadLeaseWrite::Claimed {
            local_storage_id: Some("_storage|local".into()),
            owner: "worker".into(),
            now_ms: 60,
            lease_until: 160,
        })
        .unwrap()
        .is_some());
    assert!(store
        .upload()
        .lease()
        .write(UploadLeaseWrite::Pending {
            local_storage_id: "_storage|local".into(),
            owner: "worker".into(),
            now_ms: 70,
        })
        .unwrap()
        .is_none());
    store.upload().delete("_storage|local").unwrap();
    assert!(!store.upload().has_pending().unwrap());

    store
        .schedule()
        .write(&ScheduledJob {
            job_id: "job:1".into(),
            kind: ScheduledFunctionKind::Mutation,
            name: "tasks:run".into(),
            args: "{}".into(),
            due_time: 100,
            state: ScheduledState::Pending,
            created_time: 80,
            updated_time: 80,
        })
        .unwrap();
    assert_eq!(store.schedule().lease().read(99).unwrap(), Vec::new());
    assert_eq!(store.schedule().lease().read(100).unwrap().len(), 1);
    assert_eq!(
        store
            .schedule()
            .cancel("job:1", 101)
            .unwrap()
            .unwrap()
            .state,
        ScheduledState::Canceled
    );
    assert_eq!(store.schedule().lease().read(200).unwrap(), Vec::new());

    store.identity().clear().unwrap();
    assert!(store.id().read("issues", "issues|local").unwrap().is_none());
    assert!(store.file().read("_storage|local").unwrap().is_none());
    assert!(store.upload().list().unwrap().is_empty());
    assert!(store.schedule().lease().read(1_000).unwrap().is_empty());
    assert!(store.blob().read("_storage|local").unwrap().is_none());
}

// The durable commit-sequence mark. `EmbeddedStore` persists its high-water mark instead of
// recovering it with the four-way `MAX(commit_seq)` union, because the `embedded_mutations` term
// takes the aggregate of a payload column — that table's key is `(identity_key, mutation_id)`, so
// no index leads with `commit_seq` (see `tests/explain.rs`) and the aggregate walked every mutation
// in the partition on every open. These pin the properties that make the persisted value safe.
//
// The direction matters and is not symmetric with the creation-time floor's: an understated mark
// would let a later commit claim a sequence an earlier one already holds, so every assertion below
// is written as a floor, never as an equality the mark is free to exceed.

fn opened_ledger(path: &std::path::Path) -> EmbeddedStore {
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();
    store
}

fn accept_mutation(store: &EmbeddedStore, mutation_id: &str) {
    store
        .mutation()
        .write(&MutationCall {
            args: "{}".into(),
            mutation_id: mutation_id.into(),
            name: "issues:send".into(),
        })
        .unwrap();
}

#[test]
fn commit_seq_mark_matches_the_aggregate_it_replaced() {
    let store = opened_ledger(&tmp_path("seq_oracle.db"));
    accept_mutation(&store, "m0");
    let committed = store
        .doc()
        .commit(
            doc_writes(vec![issue(&store, "i0", "t", "open")]),
            &CommitOptions::existing("m0", None),
        )
        .unwrap();

    assert_eq!(
        store.probe().commit_seq().read().unwrap(),
        Some(committed.commit_seq)
    );
    assert_eq!(
        store.probe().commit_seq().scan().unwrap(),
        committed.commit_seq,
        "the persisted mark must be the exact sequence the aggregate would have returned"
    );
}

#[test]
fn commit_seq_mark_recovers_a_store_written_before_it_existed() {
    let path = tmp_path("seq_recover.db");
    let highest = {
        let store = opened_ledger(&path);
        accept_mutation(&store, "m0");
        let committed = store
            .doc()
            .commit(
                doc_writes(vec![issue(&store, "i0", "t", "open")]),
                &CommitOptions::existing("m0", None),
            )
            .unwrap();
        store.probe().commit_seq().delete().unwrap();
        committed.commit_seq
    };

    let store = opened_ledger(&path);
    assert_eq!(
        store.probe().commit_seq().read().unwrap(),
        Some(highest),
        "a store with no mark must recover it by aggregating once, and persist the result so no \
         later open repeats the walk"
    );
    assert!(
        commit(&store, doc_writes(vec![issue(&store, "i1", "t", "open")])).commit_seq > highest,
        "the recovered mark must still floor the next sequence"
    );
}

#[test]
fn a_rolled_back_batch_never_raises_the_commit_seq_mark() {
    let store = opened_ledger(&tmp_path("seq_rollback.db"));
    accept_mutation(&store, "m0");
    let settled = store
        .doc()
        .commit(
            doc_writes(vec![issue(&store, "i0", "t", "open")]),
            &CommitOptions::existing("m0", None),
        )
        .unwrap();

    fail_next_commit();
    assert!(store
        .doc()
        .commit(
            doc_writes(vec![issue(&store, "i1", "t", "open")]),
            &CommitOptions::default(),
        )
        .is_err());

    assert_eq!(
        store.probe().commit_seq().read().unwrap(),
        Some(settled.commit_seq),
        "a rejected batch must not pin the mark above the rows the store actually holds"
    );
}

#[test]
fn clearing_the_store_retires_the_commit_seq_mark() {
    let path = tmp_path("seq_clear.db");
    {
        let store = opened_ledger(&path);
        accept_mutation(&store, "m0");
        store
            .doc()
            .commit(
                doc_writes(vec![issue(&store, "i0", "t", "open")]),
                &CommitOptions::existing("m0", None),
            )
            .unwrap();
        store.identity().clear().unwrap();
        assert_eq!(
            store.probe().commit_seq().read().unwrap(),
            None,
            "clear deletes every row the mark stood for, in the same transaction"
        );
    }

    let store = opened_ledger(&path);
    assert_eq!(
        commit(&store, doc_writes(vec![issue(&store, "i0", "t", "open")])).commit_seq,
        1,
        "a cleared store restarts its sequence, exactly as the aggregate it replaced did"
    );
}

#[test]
fn a_reopened_store_never_reissues_a_commit_sequence() {
    let path = tmp_path("seq_no_reuse.db");
    let mut issued = Vec::new();
    for round in 0..4 {
        let store = opened_ledger(&path);
        for index in 0..3 {
            issued.push(
                commit(
                    &store,
                    doc_writes(vec![issue(
                        &store,
                        &format!("i{round}_{index}"),
                        "t",
                        "open",
                    )]),
                )
                .commit_seq,
            );
        }
    }
    let mut sorted = issued.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(
        sorted.len(),
        issued.len(),
        "a sequence was reissued: {issued:?}"
    );
    assert!(issued.windows(2).all(|pair| pair[0] < pair[1]));
}

/// The defect the mark exists to fix: the open path ran the four-way `MAX(commit_seq)` union, and
/// the `embedded_mutations` term of it has no leading index, so open cost grew with every mutation
/// the device had ever accepted — 15.8 ms at forty thousand against 0.3 ms at zero, measured on
/// this test's own shape. Asserted on the statements the open path issued rather than on how long
/// it took, so the guard holds on any machine.
#[test]
fn opening_an_unchanged_store_never_aggregates_the_mutation_table() {
    let path = tmp_path("seq_open_statements.db");
    let highest = {
        let store = opened_ledger(&path);
        for index in 0..200 {
            accept_mutation(&store, &format!("m{index}"));
        }
        commit(&store, doc_writes(vec![issue(&store, "i0", "t", "open")])).commit_seq
    };

    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    storage::testkit::prepare_migration(&store, &schema()).unwrap();

    assert_eq!(
        store.probe().commit_seq().read().unwrap(),
        Some(highest),
        "the open path must seed the sequence from the durable mark it read"
    );
    let issued = store.probe().statements();
    assert!(
        issued
            .iter()
            .any(|sql| sql.contains("__embedded_bootstrap") && sql.starts_with("SELECT")),
        "the open path must read the mark out of the bootstrap plane: {issued:#?}"
    );
    let aggregates: Vec<&String> = issued
        .iter()
        .filter(|sql| sql.contains("MAX") && sql.contains("commit_seq"))
        .collect();
    assert!(
        aggregates.is_empty(),
        "opening an unchanged store walked the mutation partition again: {aggregates:#?}"
    );
}

#[test]
fn clear_removes_a_cleared_rev() {
    let store =
        EmbeddedStore::open(tmp_path("rs_clear_rev_log.db").to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();
    let key = RevKey {
        row: RowKey {
            table: "issues".into(),
            document_id: "i1".into(),
        },
        rev_id: "archive:i1".into(),
    };
    store
        .rev()
        .write(&RevState {
            key: key.clone(),
            frontier: vec![1],
            snapshot: vec![2],
            lifecycle: RevLifecycle::Archived(ArchivedRev {
                parent: "main".into(),
                server_rev_id: None,
                server_root_id: None,
                server_node_id: None,
                base_root_id: None,
                base_node_id: None,
            }),
            updated_time: 1,
        })
        .unwrap();
    assert_eq!(
        store.rev().read(&key.row).unwrap().len(),
        1,
        "setup did not retain the rev record"
    );
    store.identity().clear().unwrap();

    assert!(
        store.rev().read(&key.row).unwrap().is_empty(),
        "clear left the rev record behind"
    );
}

/// Drive the candidate through the phases a caller-less test has to satisfy by hand: the queue
/// policy has no thresholds to collect, and `schema()` carries no setup hash, so setup is skipped.
fn commit_candidate(store: &EmbeddedStore, schema: &StoreSchema, generation: i64) {
    let mut request = r#"{"collectComplete":true,"thresholds":[]}"#.to_owned();
    while !store
        .migration()
        .policy()
        .write(generation, &request)
        .unwrap()
    {
        r#"{"collectComplete":true,"thresholds":[]}"#.clone_into(&mut request);
    }
    storage::testkit::cutover_migration(store, schema, generation).unwrap();
}

fn delete_generation(store: &EmbeddedStore, generation: i64) {
    while !store.migration().delete().step(generation).unwrap().done {}
}

#[test]
fn clear_leaves_no_origin_for_a_later_migration_to_rebuild() {
    let store =
        EmbeddedStore::open(tmp_path("rs_clear_origin.db").to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();
    let key = RevKey {
        row: RowKey {
            table: "issues".into(),
            document_id: "i1".into(),
        },
        rev_id: "archive:i1".into(),
    };
    store
        .rev()
        .write(&RevState {
            key: key.clone(),
            frontier: vec![1],
            snapshot: vec![2],
            lifecycle: RevLifecycle::Archived(ArchivedRev {
                parent: "main".into(),
                server_rev_id: None,
                server_root_id: None,
                server_node_id: None,
                base_root_id: None,
                base_node_id: None,
            }),
            updated_time: 1,
        })
        .unwrap();
    assert_eq!(
        store.rev().read(&key.row).unwrap().len(),
        1,
        "setup did not retain the rev record"
    );

    store.identity().clear().unwrap();

    let mut target = schema();
    target.hash = "9".repeat(64);
    let candidate = storage::testkit::prepare_migration(&store, &target).unwrap();
    commit_candidate(&store, &target, candidate.candidate_generation);
    delete_generation(&store, candidate.active_generation);

    assert!(
        store.rev().read(&key.row).unwrap().is_empty(),
        "a migration rebuilt a revision the user cleared"
    );
    assert!(
        store
            .origin()
            .page()
            .read(candidate.candidate_generation, None, 1_000)
            .unwrap()
            .records
            .is_empty(),
        "the new generation carries origin records for data the user cleared"
    );
    assert_eq!(
        store.origin().payload().count().unwrap(),
        0,
        "the migration carried the cleared records' payloads into the new generation"
    );
}

#[test]
fn clear_reclaims_the_payloads_of_the_records_it_cleared() {
    let store =
        EmbeddedStore::open(tmp_path("rs_clear_payloads.db").to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();
    store
        .file()
        .write(&FileStore {
            bytes: vec![9, 9, 9],
            metadata: FileMetadata {
                storage_id: "keep".into(),
                sha256: "sha256:keep".into(),
                size: 3,
                content_type: None,
                source: None,
                created_time: 1,
                updated_time: 1,
            },
        })
        .unwrap();
    assert!(
        store.origin().payload().count().unwrap() > 0,
        "setup did not write any content-addressed payload to reclaim"
    );

    store.identity().clear().unwrap();

    assert_eq!(
        store.origin().payload().count().unwrap(),
        0,
        "clear left the bytes of the records it cleared readable in the payload table"
    );
}

#[test]
fn clear_is_refused_while_a_candidate_generation_is_bound() {
    let store =
        EmbeddedStore::open(tmp_path("rs_clear_bound.db").to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();
    let key = RevKey {
        row: RowKey {
            table: "issues".into(),
            document_id: "i1".into(),
        },
        rev_id: "archive:i1".into(),
    };
    store
        .rev()
        .write(&RevState {
            key: key.clone(),
            frontier: vec![1],
            snapshot: vec![2],
            lifecycle: RevLifecycle::Archived(ArchivedRev {
                parent: "main".into(),
                server_rev_id: None,
                server_root_id: None,
                server_node_id: None,
                base_root_id: None,
                base_node_id: None,
            }),
            updated_time: 1,
        })
        .unwrap();
    let mut target = schema();
    target.hash = "9".repeat(64);
    target.setup_hash = "setup:bound".to_owned();
    let candidate = storage::testkit::prepare_migration(&store, &target).unwrap();
    storage::testkit::bind_migration(&store, &target, candidate.candidate_generation).unwrap();

    let error = store.identity().clear().err().unwrap();
    assert!(
        error
            .to_string()
            .contains("cannot clear while a candidate generation is bound"),
        "clear under a bound candidate reported {error}"
    );

    store.migration().unbind().unwrap();
    assert_eq!(
        store
            .origin()
            .page()
            .read(1, None, 1_000)
            .unwrap()
            .records
            .len(),
        1,
        "the refused clear still took the published generation's replay source"
    );
    assert_eq!(
        store.rev().read(&key.row).unwrap().len(),
        1,
        "the refused clear still emptied the published generation"
    );
}

#[test]
fn tombstoning_a_document_removes_the_rev_it_dropped() {
    let store = EmbeddedStore::open(
        tmp_path("rs_tombstone_rev_log.db").to_str().unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    let local_id = "issues|44444444444444444444444444444444";
    let server_id = "k575pnjjhzf95ze91djp5v26b188xreb";
    store
        .remote()
        .page()
        .write(&RemotePageWrite {
            subscription: "issues:tombstone".to_owned(),
            members: vec![RemoteMember {
                table: "issues".to_owned(),
                server_document_id: server_id.to_owned(),
            }],
            projections: vec![AuthoritativeRow {
                table: "issues".to_owned(),
                local_document_id: Some(local_id.to_owned()),
                server_document_id: server_id.to_owned(),
                plain_hash: "plain:tombstone".to_owned(),
                projection_hash: "projection:tombstone".to_owned(),
                current_root_id: None,
                current_node_id: None,
                row: Some(format!(r#"{{"_id":"{server_id}","_creationTime":1}}"#)),
                logical_clock: Some(1.0),
                received_time: 10,
            }],
            merge: Vec::new(),
            blobs: Vec::new(),
            cursor: Some("cursor:tombstone".to_owned()),
            received_time: 10,
            result: None,
        })
        .unwrap();
    let key = RevKey {
        row: RowKey {
            table: "issues".into(),
            document_id: local_id.into(),
        },
        rev_id: "main".into(),
    };
    store
        .rev()
        .write(&RevState {
            key: key.clone(),
            frontier: vec![1],
            snapshot: vec![2],
            lifecycle: RevLifecycle::Current,
            updated_time: 10,
        })
        .unwrap();
    store
        .remote()
        .subscription()
        .delete("issues:tombstone", 20)
        .unwrap();

    assert!(
        store.rev().read(&key.row).unwrap().is_empty(),
        "the tombstone left the current rev record behind"
    );
}
