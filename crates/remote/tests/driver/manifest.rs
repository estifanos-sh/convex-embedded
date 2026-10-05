use super::*;

/// A hosted fold is history, not a better spelling of history already held: a replica holding
/// the field is brought up to date by its tail from the cursor it accepted through, a field it
/// has never held reads the log from its start, and one that accepted through the field's latest
/// cursor is converged without a round trip.
#[test]
fn a_field_is_fetched_from_the_cursor_this_replica_accepted_through() {
    let store = documents_merge_store("remote-merge-checkpoint-covered.db");
    store
        .remote()
        .page()
        .write(&documents_page_write("srv1"))
        .unwrap();
    let local_id = storage::testkit::parse_docs(
        &store
            .doc()
            .page()
            .read(&storage::ReadSpec {
                table: "documents".to_owned(),
                ..storage::ReadSpec::default()
            })
            .unwrap(),
    )[0]["_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let manifest = |version: i64, accepted: Option<&str>| storage::MergeFieldManifest {
        table: "documents".to_owned(),
        row_id: local_id.clone(),
        field: "body".to_owned(),
        kind: storage::MergeFieldKind::Text,
        version,
        frontier: Vec::new(),
        accepted_frontier: Vec::new(),
        accepted_cursor: accepted.map(str::to_owned),
        checkpoint: None,
        held: true,
    };
    let hosted = pull::PullMerge {
        table: "documents".to_owned(),
        id: "srv1".to_owned(),
        field: "body".to_owned(),
        kind: storage::MergeFieldKind::Text,
        lineage: canonical("srv1"),
        lazy: false,
        latest_cursor: Some("cursor-9".to_owned()),
    };
    let driver = test_driver(
        Arc::clone(&store),
        TraceTransport {
            trace: Arc::new(Mutex::new(TransportTrace::default())),
        },
    );

    storage::testkit::manifest_write(&store, &manifest(1, Some("cursor-5"))).unwrap();
    let MergePlan::Fetch(held) = plan(&driver, &hosted).unwrap() else {
        panic!("a field behind the latest cursor fetches its tail");
    };
    assert!(held.checkpoint.is_none());
    assert_eq!(held.cursor.as_deref(), Some("cursor-5"));

    storage::testkit::manifest_write(&store, &manifest(2, None)).unwrap();
    let MergePlan::Fetch(fresh) = plan(&driver, &hosted).unwrap() else {
        panic!("a field never held fetches");
    };
    assert!(fresh.checkpoint.is_none() && fresh.cursor.is_none());

    storage::testkit::manifest_write(&store, &manifest(3, Some("cursor-9"))).unwrap();
    assert!(matches!(
        plan(&driver, &hosted).unwrap(),
        MergePlan::Converged
    ));
}

/// A lazy manifest lets a replica hold a field it has never seen and never fetches history: a
/// field already held is left to the subscription that discloses it.
#[test]
fn a_lazy_manifest_installs_an_unheld_field_and_leaves_a_held_one_alone() {
    let store = documents_merge_store("remote-merge-lazy-manifest.db");
    store
        .remote()
        .page()
        .write(&documents_page_write("srv1"))
        .unwrap();
    let local_id = storage::testkit::parse_docs(
        &store
            .doc()
            .page()
            .read(&storage::ReadSpec {
                table: "documents".to_owned(),
                ..storage::ReadSpec::default()
            })
            .unwrap(),
    )[0]["_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let hosted = pull::PullMerge {
        table: "documents".to_owned(),
        id: "srv1".to_owned(),
        field: "body".to_owned(),
        kind: storage::MergeFieldKind::Text,
        lineage: canonical("srv1"),
        lazy: true,
        latest_cursor: None,
    };
    let driver = test_driver(
        Arc::clone(&store),
        TraceTransport {
            trace: Arc::new(Mutex::new(TransportTrace::default())),
        },
    );

    let MergePlan::Inline(unheld) = plan(&driver, &hosted).unwrap() else {
        panic!("a field never held takes the lazy manifest inline");
    };
    let change = unheld;
    assert!(change.checkpoint.is_none());
    assert_eq!(change.effects, []);
    assert!(change.accepted_cursor.is_none());

    storage::testkit::manifest_write(
        &store,
        &storage::MergeFieldManifest {
            table: "documents".to_owned(),
            row_id: local_id,
            field: "body".to_owned(),
            kind: storage::MergeFieldKind::Text,
            version: 1,
            frontier: Vec::new(),
            accepted_frontier: Vec::new(),
            accepted_cursor: Some("cursor-5".to_owned()),
            checkpoint: None,
            held: true,
        },
    )
    .unwrap();
    assert!(
        matches!(plan(&driver, &hosted).unwrap(), MergePlan::Converged),
        "a held field, even behind the hosted history, is left to the disclosing subscription"
    );
}

/// A field with no hosted history is disclosed only for its canonical lineage: no checkpoint,
/// cursor, or window. There is nothing to fetch, and a causal read of it answers
/// `stale`, so the replica takes the manifest inline, or leaves a field it already holds.
#[test]
fn a_history_less_manifest_is_taken_inline_and_never_fetched() {
    let store = documents_merge_store("remote-merge-history-less-manifest.db");
    store
        .remote()
        .page()
        .write(&documents_page_write("srv1"))
        .unwrap();
    let hosted = pull::PullMerge {
        table: "documents".to_owned(),
        id: "srv1".to_owned(),
        field: "body".to_owned(),
        kind: storage::MergeFieldKind::Text,
        lineage: [0x2d; 32],
        lazy: false,
        latest_cursor: None,
    };
    let driver = test_driver(
        Arc::clone(&store),
        TraceTransport {
            trace: Arc::new(Mutex::new(TransportTrace::default())),
        },
    );

    let MergePlan::Inline(change) = plan(&driver, &hosted).unwrap() else {
        panic!("a history-less field is taken inline, never fetched");
    };
    assert_eq!(change.lineage, [0x2d; 32]);
    assert!(!change.lazy);
    assert!(change.checkpoint.is_none());
    assert_eq!(change.effects, []);
    assert!(change.accepted_cursor.is_none());
}

/// A field held only through a lazy manifest has observed nothing: the subscription that
/// discloses it fetches the whole history from the start.
#[test]
fn a_field_held_lazily_takes_the_disclosing_subscriptions_history() {
    let store = documents_merge_store("remote-merge-lazy-then-disclosed.db");
    store
        .remote()
        .page()
        .write(&documents_page_write("srv1"))
        .unwrap();
    let local_id = storage::testkit::parse_docs(
        &store
            .doc()
            .page()
            .read(&storage::ReadSpec {
                table: "documents".to_owned(),
                ..storage::ReadSpec::default()
            })
            .unwrap(),
    )[0]["_id"]
        .as_str()
        .unwrap()
        .to_owned();
    storage::testkit::manifest_write(
        &store,
        &storage::MergeFieldManifest {
            table: "documents".to_owned(),
            row_id: local_id,
            field: "body".to_owned(),
            kind: storage::MergeFieldKind::Text,
            version: 1,
            frontier: Vec::new(),
            accepted_frontier: Vec::new(),
            accepted_cursor: None,
            checkpoint: None,
            held: true,
        },
    )
    .unwrap();
    let hosted = pull::PullMerge {
        table: "documents".to_owned(),
        id: "srv1".to_owned(),
        field: "body".to_owned(),
        kind: storage::MergeFieldKind::Text,
        lineage: canonical("srv1"),
        lazy: false,
        latest_cursor: Some("cursor-9".to_owned()),
    };
    let driver = test_driver(
        Arc::clone(&store),
        TraceTransport {
            trace: Arc::new(Mutex::new(TransportTrace::default())),
        },
    );
    let MergePlan::Fetch(fetch) = plan(&driver, &hosted).unwrap() else {
        panic!("a field that observed nothing fetches its history");
    };
    assert!(fetch.cursor.is_none() && fetch.checkpoint.is_none());
}

fn fold() -> serde_json::Value {
    serde_json::json!({
        "id": "blob",
        "throughCursor": "cursor-900",
        "bytes": 4096,
        "hash": "b".repeat(64),
    })
}

fn fetch_from(cursor: &str) -> MergeFetch {
    MergeFetch {
        checkpoint: None,
        cursor: Some(cursor.to_owned()),
        bytes: Vec::new(),
        ordinal: 0,
        effects: Vec::new(),
        effect_ids: std::collections::BTreeSet::new(),
    }
}

/// A field this replica never held starts from the state image its first causal answer offers,
/// and one it holds takes a tail that fits one page as it is.
#[test]
fn a_never_held_field_starts_from_the_offered_fold() {
    let page = || {
        Value::try_from(serde_json::json!({
            "effects": [{ "effectId": "e1", "cursor": "cursor-1", "bytes": { "$bytes": "AQ==" },
                          "hash": remote::codec::sha256_hex(&[1]) }],
            "continueCursor": null,
            "isDone": true,
            "checkpoint": fold(),
        }))
        .unwrap()
    };
    let mut fresh = fetch_from("cursor-0");
    fresh.cursor = None;
    assert!(!apply_causal(&mut fresh, page()).unwrap());
    assert!(fresh.checkpoint.is_some() && fresh.effects.is_empty());

    let mut held = fetch_from("cursor-0");
    assert!(apply_causal(&mut held, page()).unwrap());
    assert!(held.checkpoint.is_none());
    assert_eq!(held.effects.len(), 1);
}

/// A field this replica holds pages the tail it lacks, however far behind: an image the answer
/// offers is for a replica that never held the field or one collection left behind.
#[test]
fn a_held_field_pages_its_tail_past_an_offered_fold() {
    let mut fetch = fetch_from("cursor-5");
    let page = Value::try_from(serde_json::json!({
        "effects": [{ "effectId": "e6", "cursor": "cursor-6", "bytes": { "$bytes": "AQ==" },
                      "hash": remote::codec::sha256_hex(&[1]) }],
        "continueCursor": "cursor-6",
        "isDone": false,
        "checkpoint": fold(),
    }))
    .unwrap();
    assert!(!apply_causal(&mut fetch, page).unwrap());
    assert!(fetch.checkpoint.is_none());
    assert_eq!(fetch.cursor.as_deref(), Some("cursor-6"));
    assert_eq!(fetch.effects.len(), 1);
}
