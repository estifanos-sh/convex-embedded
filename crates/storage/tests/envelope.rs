//! envelope + pull primitives — the mutation-replay durable push queue (§11 D2), the per-row
//! adoption-version sidecar (§11 D1), and `logical_clock = seq` on a `PullPage` apply. Run with
//! `--features testkit`.
#![cfg(feature = "testkit")]

use storage::testkit::*;
use storage::*;

const SERVER_ID: &str = "j575pnjjhzf95ze91djp5v26b188xreb";

fn pull_projection(server_id: &str, status: &str, seq: f64) -> AuthoritativeRow {
    AuthoritativeRow {
        current_node_id: None,
        current_root_id: None,
        local_document_id: None,
        plain_hash: format!("plain:{server_id}:{seq}"),
        projection_hash: format!("sha256:{server_id}:{seq}"),
        logical_clock: Some(seq),
        received_time: 5,
        row: Some(format!(
            r#"{{"_id":"{server_id}","_creationTime":1,"status":"{status}"}}"#
        )),
        server_document_id: server_id.into(),
        table: "issues".into(),
    }
}

fn pull(
    projections: Vec<AuthoritativeRow>,
    cursor: Option<&str>,
    received_time: i64,
) -> RemotePageWrite {
    let members = projections
        .iter()
        .filter(|projection| projection.row.is_some())
        .map(|projection| RemoteMember {
            table: projection.table.clone(),
            server_document_id: projection.server_document_id.clone(),
        })
        .collect();
    RemotePageWrite {
        subscription: "issues:list:{}".into(),
        members,
        projections,
        merge: Vec::new(),
        blobs: Vec::new(),
        cursor: cursor.map(str::to_owned),
        received_time,
        result: None,
    }
}

#[test]
fn push_envelope_queue_reads_in_ordinal_order_and_drains_on_complete() {
    let store =
        EmbeddedStore::open(tmp_path("envelope_order.db").to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();

    assert!(store.remote().envelope().list(1).unwrap().is_empty());
    let mut commit_seqs = Vec::new();
    for (ordinal, op_id) in ["op-a", "op-b"].into_iter().enumerate() {
        let committed = store
            .doc()
            .commit(
                doc_writes(vec![issue(
                    &store,
                    &format!("row-{ordinal}"),
                    op_id,
                    "open",
                )]),
                &CommitOptions::terminal(
                    MutationCall {
                        args: "{}".into(),
                        mutation_id: op_id.into(),
                        name: "issues:write".into(),
                    },
                    "null",
                    false,
                    Some(CommitPush {
                        mutation_id: op_id.into(),
                        json: format!(r#"{{"mutationId":"{op_id}","commitSeq":0,"merge":[]}}"#),
                        now_ms: 5,
                        after_images_commit_ts: false,
                    }),
                ),
            )
            .unwrap();
        commit_seqs.push(committed.commit_seq);
    }
    assert_eq!(
        store.remote().pending().read().unwrap(),
        RemotePending {
            mutations: 2,
            settlements: 0,
            uploads: 0,
        }
    );

    let first = store.remote().envelope().list(1).unwrap().remove(0);
    assert!(first.contains(r#""mutationId":"op-a""#));

    store
        .remote()
        .settlement()
        .write(&RemoteSettlementWrite {
            mutation_id: "op-a".to_owned(),
            expected_commit_seq: commit_seqs[0],
            now_ms: 6,
            outcome: RemoteSettlementOutcome::Applied {
                ids: Vec::new(),
                schedules: Vec::new(),
                projections: Vec::new(),
                merge: Vec::new(),
            },
        })
        .unwrap();
    assert_eq!(store.remote().pending().read().unwrap().mutations, 1);
    let second = store.remote().envelope().list(1).unwrap().remove(0);
    assert!(second.contains(r#""mutationId":"op-b""#));

    store
        .remote()
        .settlement()
        .write(&RemoteSettlementWrite {
            mutation_id: "op-b".to_owned(),
            expected_commit_seq: commit_seqs[1],
            now_ms: 7,
            outcome: RemoteSettlementOutcome::Applied {
                ids: Vec::new(),
                schedules: Vec::new(),
                projections: Vec::new(),
                merge: Vec::new(),
            },
        })
        .unwrap();
    assert!(store.remote().envelope().list(1).unwrap().is_empty());
    assert_eq!(
        store.remote().pending().read().unwrap(),
        RemotePending::default()
    );
}

#[test]
fn reopen_seeds_commit_sequence_after_the_durable_push_tail() {
    let path = tmp_path("envelope_reopen_commit_sequence.db");
    {
        let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
        store.setup(&schema()).unwrap();
        store
            .remote()
            .envelope()
            .write(
                "retained",
                50,
                r#"{"mutationId":"retained","commitSeq":50,"merge":[]}"#,
                5,
            )
            .unwrap();
    }

    let reopened = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    reopened.setup(&schema()).unwrap();
    let committed = reopened
        .doc()
        .commit(
            doc_writes(vec![issue(&reopened, "after-reopen", "after", "open")]),
            &CommitOptions::terminal(
                MutationCall {
                    args: "{}".into(),
                    mutation_id: "after-reopen".into(),
                    name: "issues:write".into(),
                },
                "null",
                false,
                Some(CommitPush {
                    mutation_id: "after-reopen".into(),
                    json: r#"{"mutationId":"after-reopen","commitSeq":0,"merge":[]}"#.into(),
                    now_ms: 6,
                    after_images_commit_ts: false,
                }),
            ),
        )
        .unwrap();

    assert_eq!(committed.commit_seq, 51);
    let queued = reopened.remote().envelope().list(10).unwrap();
    assert_eq!(queued.len(), 2);
    assert!(queued[0].contains(r#""mutationId":"retained""#));
    assert!(queued[1].contains(r#""mutationId":"after-reopen""#));
}

#[test]
fn replay_id_rotation_rolls_back_on_commit_failure() {
    let store = EmbeddedStore::open(
        tmp_path("envelope_replay_rotation.db").to_str().unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    let original = r#"{"mutationId":"rotate","commitSeq":7,"replayId":"attempt-1","merge":[]}"#;
    store
        .remote()
        .envelope()
        .write("rotate", 7, original, 1)
        .unwrap();
    let before = store.remote().envelope().list(1).unwrap();

    fail_next_commit();
    assert!(store
        .remote()
        .replay()
        .write("rotate", 7, "attempt-1", "attempt-2", 2)
        .is_err());
    assert_eq!(store.remote().envelope().list(1).unwrap(), before);
}

#[test]
fn consumed_watermark_advances_across_gaps_and_an_empty_queue() {
    let store = EmbeddedStore::open(
        tmp_path("envelope_consumed_watermark.db").to_str().unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    store
        .remote()
        .envelope()
        .write(
            "gap",
            7,
            r#"{"mutationId":"gap","commitSeq":7,"merge":[]}"#,
            1,
        )
        .unwrap();

    assert_eq!(store.remote().consumed_seq().unwrap(), 6);

    store
        .remote()
        .settlement()
        .write(&RemoteSettlementWrite {
            mutation_id: "gap".to_owned(),
            expected_commit_seq: 7,
            now_ms: 2,
            outcome: RemoteSettlementOutcome::Applied {
                ids: Vec::new(),
                schedules: Vec::new(),
                projections: Vec::new(),
                merge: Vec::new(),
            },
        })
        .unwrap();

    assert_eq!(store.remote().consumed_seq().unwrap(), 7);
}

#[test]
fn local_commit_writes_its_push_envelope_atomically() {
    let store =
        EmbeddedStore::open(tmp_path("envelope_commit.db").to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();
    let options = CommitOptions::terminal(
        MutationCall {
            args: "{}".into(),
            mutation_id: "mutation-1".into(),
            name: "issues:write".into(),
        },
        "null",
        false,
        Some(CommitPush {
            mutation_id: "mutation-1".into(),
            json: r#"{"mutationId":"mutation-1","commitSeq":0,"merge":[]}"#.into(),
            now_ms: 5,
            after_images_commit_ts: false,
        }),
    );

    let committed = store
        .doc()
        .commit(
            doc_writes(vec![issue(&store, "first", "first", "open")]),
            &options,
        )
        .unwrap();
    let envelope: serde_json::Value =
        serde_json::from_str(&store.remote().envelope().list(1).unwrap().remove(0)).unwrap();
    assert_eq!(envelope["commitSeq"], committed.commit_seq);
    assert!(store.doc().read("issues", "first").unwrap().is_some());

    let rejected = store.doc().commit(
        doc_writes(vec![issue(&store, "second", "second", "open")]),
        &CommitOptions::terminal(
            MutationCall {
                args: "{}".into(),
                mutation_id: "mutation-2".into(),
                name: "issues:write".into(),
            },
            "null",
            false,
            Some(CommitPush {
                mutation_id: "mutation-2".into(),
                json: r#"{"mutationId":"mutation-2"}"#.into(),
                now_ms: 6,
                after_images_commit_ts: false,
            }),
        ),
    );
    assert!(rejected.is_err());
    assert!(store.doc().read("issues", "second").unwrap().is_none());
}

#[test]
fn push_only_commit_does_not_create_a_local_retry_record() {
    let store =
        EmbeddedStore::open(tmp_path("envelope_push_only.db").to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();
    let options = CommitOptions::decode(
        Some("local"),
        Some("mutation-push-only".into()),
        None,
        None,
        None,
        Some(r#"{"mutationId":"mutation-push-only","commitSeq":0,"merge":[]}"#.into()),
        Some(5),
        false,
        false,
    )
    .expect("push-only commit metadata must decode");

    store
        .doc()
        .commit(
            doc_writes(vec![issue(&store, "push-only", "push-only", "open")]),
            &options,
        )
        .unwrap();

    assert!(store.doc().read("issues", "push-only").unwrap().is_some());
    assert_eq!(store.remote().envelope().list(1).unwrap().len(), 1);
    assert_eq!(
        store
            .mutation()
            .write(&MutationCall {
                args: "{}".into(),
                mutation_id: "mutation-push-only".into(),
                name: "issues:write".into(),
            })
            .unwrap()
            .status,
        MutationStatus::Accepted,
    );
}

#[test]
fn pull_apply_stamps_logical_clock_seq_into_the_read_page_versions_sidecar() {
    let store =
        EmbeddedStore::open(tmp_path("envelope_sidecar.db").to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();

    store
        .remote()
        .page()
        .write(&pull(
            vec![pull_projection(SERVER_ID, "open", 41.0)],
            Some("c:1:41"),
            5,
        ))
        .unwrap();

    let page = store
        .doc()
        .page()
        .read(&ReadSpec {
            table: "issues".into(),
            ..ReadSpec::default()
        })
        .unwrap();
    let docs = parse_docs(&page);
    assert_eq!(docs.len(), 1);
    let local_id = docs[0]["_id"].as_str().unwrap();
    assert_ne!(
        local_id, SERVER_ID,
        "a pulled server id is mapped to a device-local document id",
    );
    assert_eq!(
        store
            .id()
            .read("issues", local_id)
            .unwrap()
            .and_then(|mapping| mapping.convex_id().map(str::to_owned)),
        Some(SERVER_ID.to_owned()),
        "the server id remains in the durable id mapping, not the materialized document",
    );
    assert_eq!(
        page.versions.get(local_id),
        Some(&41),
        "the sidecar carries the pull seq the row was adopted at"
    );
}

#[test]
fn a_higher_seq_pull_change_wins_over_a_lower_one() {
    let store = EmbeddedStore::open(tmp_path("envelope_lww.db").to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();

    store
        .remote()
        .page()
        .write(&pull(
            vec![pull_projection(SERVER_ID, "old", 10.0)],
            Some("c:1:10"),
            5,
        ))
        .unwrap();
    store
        .remote()
        .page()
        .write(&pull(
            vec![pull_projection(SERVER_ID, "new", 20.0)],
            Some("c:1:20"),
            6,
        ))
        .unwrap();

    let page = store
        .doc()
        .page()
        .read(&ReadSpec {
            table: "issues".into(),
            ..ReadSpec::default()
        })
        .unwrap();
    let docs = parse_docs(&page);
    assert_eq!(docs[0]["status"], "new");
    let local_id = docs[0]["_id"].as_str().unwrap();
    assert_eq!(page.versions.get(local_id), Some(&20));
}

#[test]
fn accepted_older_local_write_advances_server_base_without_overwriting_newer_edit() {
    let store =
        EmbeddedStore::open(tmp_path("envelope_chain.db").to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();
    store
        .remote()
        .page()
        .write(&pull(
            vec![pull_projection(SERVER_ID, "seed", 1.0)],
            None,
            1,
        ))
        .unwrap();
    let page = store
        .doc()
        .page()
        .read(&ReadSpec {
            table: "issues".into(),
            ..ReadSpec::default()
        })
        .unwrap();
    let local_id = parse_docs(&page)[0]["_id"].as_str().unwrap().to_owned();
    let first = commit(
        &store,
        doc_writes(vec![issue(&store, &local_id, "first", "first")]),
    );
    commit(
        &store,
        doc_writes(vec![issue(&store, &local_id, "second", "second")]),
    );
    let original_projection_hash = store
        .remote()
        .doc()
        .read("issues", &local_id)
        .unwrap()
        .unwrap()
        .projection_hash;
    let mut confirmed = pull_projection(SERVER_ID, "first", 2.0);
    confirmed.local_document_id = Some(local_id.clone());
    confirmed.plain_hash = "plain:first".into();
    confirmed.projection_hash = "wire:first".into();
    store
        .remote()
        .envelope()
        .write("older-write", first.commit_seq, "{}", 5)
        .unwrap();

    store
        .remote()
        .settlement()
        .write(&RemoteSettlementWrite {
            mutation_id: "older-write".to_owned(),
            expected_commit_seq: first.commit_seq,
            now_ms: 6,
            outcome: RemoteSettlementOutcome::Applied {
                ids: Vec::new(),
                schedules: Vec::new(),
                projections: vec![confirmed],
                merge: Vec::new(),
            },
        })
        .unwrap();

    assert_eq!(
        read_doc(&store, "issues", &local_id).unwrap()["title"],
        "second"
    );
    let projection = store
        .remote()
        .doc()
        .read("issues", &local_id)
        .unwrap()
        .unwrap();
    assert_eq!(projection.server_base.as_deref(), Some("plain:first"));
    assert!((projection.logical_clock - 2.0).abs() < f64::EPSILON);
    assert_eq!(projection.projection_hash, original_projection_hash);
}

#[test]
fn a_complete_membership_exit_removes_the_row() {
    let store = EmbeddedStore::open(tmp_path("envelope_del.db").to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();

    store
        .remote()
        .page()
        .write(&pull(
            vec![pull_projection(SERVER_ID, "open", 10.0)],
            Some("c:1:10"),
            5,
        ))
        .unwrap();

    store
        .remote()
        .page()
        .write(&pull(Vec::new(), Some("c:1:20"), 6))
        .unwrap();

    let page = store
        .doc()
        .page()
        .read(&ReadSpec {
            table: "issues".into(),
            ..ReadSpec::default()
        })
        .unwrap();
    assert_eq!(parse_docs(&page).len(), 0);
}

fn seed_dirty_row(store: &EmbeddedStore) -> (String, CommitResult) {
    store.setup(&schema()).unwrap();
    store
        .remote()
        .page()
        .write(&pull(
            vec![pull_projection(SERVER_ID, "seed", 1.0)],
            Some("c:1:1"),
            1,
        ))
        .unwrap();
    let local_id = parse_docs(
        &store
            .doc()
            .page()
            .read(&ReadSpec {
                table: "issues".into(),
                ..ReadSpec::default()
            })
            .unwrap(),
    )[0]["_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let edit = commit(
        store,
        doc_writes(vec![issue(store, &local_id, "local-dirty", "dirty")]),
    );
    store
        .remote()
        .envelope()
        .write("dirty-edit", edit.commit_seq, "{}", 2)
        .unwrap();
    (local_id, edit)
}

/// `materialize_dirty_heads` probes the dirty-head set with an unlimited identity-scoped `SELECT 1`
/// that its caller breaks out of after the first row, then — inside the transaction that follows —
/// reads each head's row back through the `INDEXED BY ix__issues__by_id` point read `read_doc`
/// pins. Several heads make the probe's neighbour run repeatedly with different bindings, so a
/// probe that disturbed the statement after it would materialize the wrong row or fail the STRICT
/// write outright. Guards the `LIMIT`-free shape of `DIRTY_HEADS_HAS`.
#[test]
fn a_dirty_head_probe_leaves_the_pinned_doc_read_that_follows_it_bound_correctly() {
    let store = EmbeddedStore::open(
        tmp_path("envelope_dirty_head_probe.db").to_str().unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    let server_ids = [
        SERVER_ID,
        "j575pnjjhzf95ze91djp5v26b188xrec",
        "j575pnjjhzf95ze91djp5v26b188xred",
    ];
    store
        .remote()
        .page()
        .write(&pull(
            server_ids
                .iter()
                .map(|id| pull_projection(id, "seed", 1.0))
                .collect(),
            Some("c:1:1"),
            1,
        ))
        .unwrap();

    let local_ids: Vec<String> = parse_docs(
        &store
            .doc()
            .page()
            .read(&ReadSpec {
                table: "issues".into(),
                ..ReadSpec::default()
            })
            .unwrap(),
    )
    .iter()
    .map(|doc| doc["_id"].as_str().unwrap().to_owned())
    .collect();
    assert_eq!(local_ids.len(), server_ids.len());

    for (n, local_id) in local_ids.iter().enumerate() {
        commit(
            &store,
            doc_writes(vec![issue(
                &store,
                local_id,
                &format!("dirty-{n}"),
                "dirty",
            )]),
        );
    }
    assert_eq!(store.probe().dirty_heads().unwrap().len(), local_ids.len());

    for (n, local_id) in local_ids.iter().enumerate() {
        let revs = store
            .rev()
            .read(&RowKey {
                table: "issues".into(),
                document_id: local_id.clone(),
            })
            .unwrap();
        let main = revs
            .iter()
            .find(|rev| rev.key.rev_id == "main")
            .unwrap_or_else(|| panic!("{local_id} materialized a main rev"));
        let projected = rev_doc_read(main, local_id)
            .unwrap()
            .unwrap_or_else(|| panic!("{local_id} projects a document"));
        assert!(
            projected.contains(&format!("dirty-{n}")),
            "{local_id} materialized {projected}",
        );
    }
}

fn archived_revs(store: &EmbeddedStore, local_id: &str) -> usize {
    store
        .rev()
        .read(&RowKey {
            table: "issues".into(),
            document_id: local_id.into(),
        })
        .unwrap()
        .iter()
        .filter(|revision| matches!(revision.lifecycle, RevLifecycle::Archived(_)))
        .count()
}

#[test]
fn rejected_equal_after_image_settles_without_archiving_a_conflict() {
    let store = EmbeddedStore::open(
        tmp_path("envelope_equal_rejection.db").to_str().unwrap(),
        "",
        "",
    )
    .unwrap();
    let (local_id, edit) = seed_dirty_row(&store);
    let mut authoritative = pull_projection(SERVER_ID, "dirty", 2.0);
    authoritative.local_document_id = Some(local_id.clone());
    authoritative.row = Some(format!(
        r#"{{"_id":"{SERVER_ID}","_creationTime":1,"status":"dirty","title":"local-dirty"}}"#
    ));

    let result = store
        .remote()
        .settlement()
        .write(&RemoteSettlementWrite {
            mutation_id: "dirty-edit".into(),
            expected_commit_seq: edit.commit_seq,
            now_ms: 3,
            outcome: RemoteSettlementOutcome::Rejected {
                schedules: Vec::new(),
                targets: vec![RemoteRowTarget {
                    table: "issues".into(),
                    local_document_id: local_id.clone(),
                    server_rev_id: None,
                    retain: false,
                }],
                projections: vec![authoritative],
            },
        })
        .unwrap();

    assert!(result.projection.reroots.is_empty());
    assert_eq!(archived_revs(&store, &local_id), 0);
    assert_eq!(
        read_doc(&store, "issues", &local_id).unwrap()["title"],
        "local-dirty"
    );
    assert!(store.probe().dirty_heads().unwrap().is_empty());
}

#[test]
fn pull_over_a_dirty_row_retains_the_displaced_edit_and_adopts_the_authoritative_row() {
    let store = EmbeddedStore::open(
        tmp_path("envelope_pull_over_dirty.db").to_str().unwrap(),
        "",
        "",
    )
    .unwrap();
    let (local_id, _edit) = seed_dirty_row(&store);

    let result = store
        .remote()
        .page()
        .write(&pull(
            vec![pull_projection(SERVER_ID, "hosted", 2.0)],
            Some("c:1:2"),
            3,
        ))
        .unwrap();

    assert_eq!(result.projection.reroots.len(), 1);
    assert_eq!(
        read_doc(&store, "issues", &local_id).unwrap()["status"],
        "hosted"
    );
    assert_eq!(archived_revs(&store, &local_id), 1);
    assert!(store.probe().dirty_heads().unwrap().is_empty());
    assert_eq!(
        store.remote().envelope().list(10).unwrap().len(),
        1,
        "the displaced operation's push envelope stays durable to settle later"
    );
}

#[test]
fn a_fault_while_adopting_over_a_dirty_row_leaves_no_mixed_state() {
    let path = tmp_path("envelope_pull_over_dirty_fault.db");
    let local_id;
    {
        let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
        (local_id, _) = seed_dirty_row(&store);
        fail_next_commit();
        assert!(matches!(
            store.remote().page().write(&pull(
                vec![pull_projection(SERVER_ID, "hosted", 2.0)],
                Some("c:1:2"),
                3,
            )),
            Err(StorageError::Turso(_))
        ));
        assert_eq!(
            read_doc(&store, "issues", &local_id).unwrap()["title"],
            "local-dirty"
        );
        assert_eq!(archived_revs(&store, &local_id), 0);
        assert_eq!(store.probe().dirty_heads().unwrap().len(), 1);
    }

    let reopened = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    reopened.setup(&schema()).unwrap();
    assert_eq!(
        read_doc(&reopened, "issues", &local_id).unwrap()["title"],
        "local-dirty"
    );
    assert_eq!(archived_revs(&reopened, &local_id), 0);
    assert_eq!(reopened.probe().dirty_heads().unwrap().len(), 1);
}

#[test]
fn a_pull_echoing_the_accepted_base_leaves_a_newer_dirty_edit_current() {
    let store =
        EmbeddedStore::open(tmp_path("envelope_pull_echo.db").to_str().unwrap(), "", "").unwrap();
    let (local_id, _edit) = seed_dirty_row(&store);

    let result = store
        .remote()
        .page()
        .write(&pull(
            vec![pull_projection(SERVER_ID, "seed", 1.0)],
            Some("c:1:1b"),
            4,
        ))
        .unwrap();

    assert!(result.projection.reroots.is_empty());
    assert_eq!(
        read_doc(&store, "issues", &local_id).unwrap()["title"],
        "local-dirty"
    );
    assert_eq!(archived_revs(&store, &local_id), 0);
    assert_eq!(store.probe().dirty_heads().unwrap().len(), 1);
    assert_eq!(store.remote().envelope().list(10).unwrap().len(), 1);
}

#[test]
fn a_higher_clock_echo_of_the_dirty_base_still_leaves_the_dirty_edit_current() {
    let store = EmbeddedStore::open(
        tmp_path("envelope_pull_echo_higher.db").to_str().unwrap(),
        "",
        "",
    )
    .unwrap();
    let (local_id, _edit) = seed_dirty_row(&store);

    let mut echo = pull_projection(SERVER_ID, "hosted-newer", 3.0);
    echo.plain_hash = format!("plain:{SERVER_ID}:1");

    let result = store
        .remote()
        .page()
        .write(&pull(vec![echo], Some("c:1:3echo"), 5))
        .unwrap();

    assert!(
        result.projection.reroots.is_empty(),
        "an echo of the accepted base never reroots, even at a higher clock"
    );
    assert_eq!(
        read_doc(&store, "issues", &local_id).unwrap()["title"],
        "local-dirty",
        "the own-echo guard keeps the dirty optimistic value current despite the higher clock"
    );
    assert_eq!(
        archived_revs(&store, &local_id),
        0,
        "the dirty edit must not be archived by an echo of its own accepted base"
    );
    assert_eq!(store.probe().dirty_heads().unwrap().len(), 1);
    assert_eq!(
        store.remote().envelope().list(10).unwrap().len(),
        1,
        "the displaced operation's push envelope stays durable to settle later"
    );
}
