//! mutation — migrated from the former inline `src/tests.rs`, reaching private internals only
//! through `storage::testkit`. Run with `--features testkit`.
#![allow(
    clippy::too_many_lines,
    clippy::unreadable_literal,
    clippy::similar_names
)]

mod support;
use storage::*;
use support::*;

#[test]
fn commit_metadata_rejects_partial_and_cross_source_variants() {
    assert!(CommitOptions::decode(
        Some("local"),
        Some("mutation-1".into()),
        Some("issues:send".into()),
        Some("{}".into()),
        Some("null".into()),
        Some("{}".into()),
        None,
        false,
        false,
    )
    .is_none());
    assert!(CommitOptions::decode(
        Some("local"),
        Some("mutation-1".into()),
        Some("issues:send".into()),
        None,
        Some("null".into()),
        None,
        None,
        false,
        false,
    )
    .is_none());
    assert!(CommitOptions::decode(
        Some("remote"),
        Some("mutation-1".into()),
        None,
        None,
        None,
        None,
        None,
        false,
        true,
    )
    .is_none());
    assert!(CommitOptions::decode(
        Some("seed"),
        None,
        None,
        None,
        None,
        None,
        None,
        false,
        true,
    )
    .is_none());
}

#[test]
fn mutation_id_commit_requires_accepted_record() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("rs_unbegun_mutation.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    let err = store.doc().commit(
        doc_writes(vec![issue(&store, "missing", "missing", "open")]),
        &existing_options("mutation-missing", None),
    );

    assert!(matches!(err, Err(StorageError::Unsatisfiable(_))));
    assert!(store.doc().read("issues", "missing").unwrap().is_none());
}

#[test]
fn first_seen_mutation_id_commits_terminal_record() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("rs_terminal_mutation_commit.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    let result = store
        .doc()
        .commit(
            doc_writes(vec![issue(&store, "first-seen", "first", "open")]),
            &terminal_options(
                MutationCall {
                    args: r#"{"body":"first"}"#.into(),
                    mutation_id: "mutation-first-seen".into(),
                    name: "issues:send".into(),
                },
                r#""first-seen""#,
                false,
                None,
            ),
        )
        .unwrap();

    let record = store
        .mutation()
        .cache()
        .read(&MutationCall {
            args: r#"{"body":"first"}"#.into(),
            mutation_id: "mutation-first-seen".into(),
            name: "issues:send".into(),
        })
        .unwrap();
    assert_eq!(record.status, MutationStatus::Committed);
    assert_eq!(record.commit_seq, Some(result.commit_seq));
    assert_eq!(record.result.as_deref(), Some(r#""first-seen""#));
    assert!(store.doc().read("issues", "first-seen").unwrap().is_some());
}

#[test]
fn lookup_absent_mutation_id_commits_terminal_record() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("rs_lookup_terminal_mutation_commit.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    let call = MutationCall {
        args: r#"{"body":"first"}"#.into(),
        mutation_id: "mutation-lookup-first-seen".into(),
        name: "issues:send".into(),
    };
    assert_eq!(
        store.mutation().cache().read(&call).unwrap().status,
        MutationStatus::Accepted
    );

    let result = store
        .doc()
        .commit(
            doc_writes(vec![issue(&store, "lookup-first-seen", "first", "open")]),
            &terminal_options(call.clone(), r#""lookup-first-seen""#, false, None),
        )
        .unwrap();

    let record = store.mutation().cache().read(&call).unwrap();
    assert_eq!(record.status, MutationStatus::Committed);
    assert_eq!(record.commit_seq, Some(result.commit_seq));
    assert_eq!(record.result.as_deref(), Some(r#""lookup-first-seen""#));
    assert!(store
        .doc()
        .read("issues", "lookup-first-seen")
        .unwrap()
        .is_some());
}

#[test]
fn lookup_absent_mutation_id_fails_terminal_record() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("rs_lookup_terminal_mutation_fail.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    let call = MutationCall {
        args: r#"{"body":"fail"}"#.into(),
        mutation_id: "mutation-lookup-failed".into(),
        name: "issues:send".into(),
    };
    assert_eq!(
        store.mutation().cache().read(&call).unwrap().status,
        MutationStatus::Accepted
    );

    store
        .mutation()
        .fail(&call.mutation_id, "handler failed")
        .unwrap();

    let record = store.mutation().cache().read(&call).unwrap();
    assert_eq!(record.status, MutationStatus::Failed);
    assert_eq!(record.error.as_deref(), Some("handler failed"));
    assert_eq!(record.result, None);
    assert_eq!(record.commit_seq, None);

    let err = store.doc().commit(
        doc_writes(vec![issue(&store, "failed-lookup", "failed", "open")]),
        &terminal_options(call, "null", false, None),
    );

    assert!(matches!(err, Err(StorageError::Unsatisfiable(_))));
    assert!(store
        .doc()
        .read("issues", "failed-lookup")
        .unwrap()
        .is_none());
}

#[test]
fn commit_timestamp_resolves_flagged_results_and_push_after_images_only() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("rs_commit_timestamp_push.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    let mutation_id = "timestamp-push";
    let mut options = terminal_options(
        MutationCall {
            args: "{}".into(),
            mutation_id: mutation_id.into(),
            name: "issues:timestamp".into(),
        },
        r#"{"first":{"$commitTs":null},"second":{"$commitTs":null}}"#,
        true,
        Some((r#"{"mutationId":"timestamp-push","afterImages":[{"content":"value","table":"issues","rowId":"i1","value":{"stamp":{"$commitTs":null}}}],"merge":[],"logical":{"$commitTs":null}}"#.into(), 1)),
    );
    options.push.as_mut().expect("push").after_images_commit_ts = true;
    options.commit_ts = true;
    options.mutation_result_commit_ts = true;

    let committed = store.doc().commit(WriteBatch::default(), &options).unwrap();
    let timestamp = committed.commit_ts.expect("timestamp allocated");
    let record = store
        .mutation()
        .cache()
        .read(&MutationCall {
            args: "{}".into(),
            mutation_id: mutation_id.into(),
            name: "issues:timestamp".into(),
        })
        .unwrap();
    let result: serde_json::Value =
        serde_json::from_str(record.result.as_deref().unwrap()).unwrap();
    let encoded = base64::encode(timestamp.to_le_bytes());
    assert_eq!(result["first"]["$integer"], encoded);
    assert_eq!(result["second"]["$integer"], encoded);

    let envelope: serde_json::Value =
        serde_json::from_str(&store.remote().envelope().list(1).unwrap().remove(0)).unwrap();
    assert_eq!(
        envelope["afterImages"][0]["value"]["stamp"]["$integer"],
        encoded
    );
    assert_eq!(envelope["logical"]["$commitTs"], serde_json::Value::Null);
}
