use super::*;

/// A hosted fold is history, not a better spelling of history already held: a replica holding
/// the field is brought up to date by its tail, whatever the fold covers, while a
/// field it has never held starts from the fold.
#[test]
fn a_hosted_checkpoint_is_installed_only_for_a_field_this_replica_has_never_held() {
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
        checkpoint: Some(pull::PullCheckpoint {
            id: "blob".to_owned(),
            through_cursor: Some("cursor-7".to_owned()),
            bytes: 512,
            hash: "b".repeat(64),
        }),
        latest_cursor: Some("cursor-9".to_owned()),
        recent: None,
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
    assert!(
        held.checkpoint.is_none(),
        "a held field is brought up to date by its tail, not by re-installing a fold"
    );
    assert_eq!(held.cursor.as_deref(), Some("cursor-5"));

    storage::testkit::manifest_write(&store, &manifest(2, None)).unwrap();
    let MergePlan::Fetch(fresh) = plan(&driver, &hosted).unwrap() else {
        panic!("a field never held fetches");
    };
    assert_eq!(
        fresh
            .checkpoint
            .as_ref()
            .map(|checkpoint| checkpoint.hash.as_str()),
        Some("b".repeat(64).as_str()),
        "a field never held starts from the fold"
    );
    assert!(fresh.cursor.is_none());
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
        checkpoint: None,
        latest_cursor: None,
        recent: None,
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
        checkpoint: None,
        latest_cursor: None,
        recent: None,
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

/// A field held only through a lazy manifest has observed nothing; the subscription that
/// discloses it brings the whole history: the window when it starts at the first effect, else a
/// fetch from the start.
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
    let effect = |cursor: &str, byte: u8| pull::PullEffect {
        learned: None,
        effect_id: format!("effect-{cursor}"),
        cursor: cursor.to_owned(),
        bytes: vec![byte],
        hash: remote::codec::sha256_hex(&[byte]),
    };
    let hosted = |after: Option<&str>| pull::PullMerge {
        table: "documents".to_owned(),
        id: "srv1".to_owned(),
        field: "body".to_owned(),
        kind: storage::MergeFieldKind::Text,
        lineage: canonical("srv1"),
        lazy: false,
        checkpoint: None,
        latest_cursor: Some("cursor-9".to_owned()),
        recent: Some(pull::PullRecent {
            after: after.map(str::to_owned),
            effects: vec![effect("cursor-8", 8), effect("cursor-9", 9)],
        }),
    };
    let driver = test_driver(
        Arc::clone(&store),
        TraceTransport {
            trace: Arc::new(Mutex::new(TransportTrace::default())),
        },
    );

    let MergePlan::Inline(inline) = plan(&driver, &hosted(None)).unwrap() else {
        panic!("a window starting at the first effect is the whole history");
    };
    let change = inline;
    assert_eq!(change.effects.len(), 2);
    assert_eq!(change.accepted_cursor.as_deref(), Some("cursor-9"));

    let MergePlan::Fetch(fetch) = plan(&driver, &hosted(Some("cursor-7"))).unwrap() else {
        panic!("a trimmed window leaves history to fetch");
    };
    assert!(fetch.cursor.is_none() && fetch.checkpoint.is_none());
}

/// A causal tail that overruns one page is a replica far behind; when a fold is offered, the
/// fetch switches to it instead of paging the rest of the tail.
#[test]
fn a_causal_fetch_that_overruns_a_page_switches_to_the_offered_fold() {
    let offered = Some(pull::PullCheckpoint {
        id: "blob".to_owned(),
        through_cursor: Some("cursor-900".to_owned()),
        bytes: 4096,
        hash: "b".repeat(64),
    });
    let mut fetch = MergeFetch {
        accepted_matches_latest: false,
        checkpoint: None,
        cursor: Some("cursor-5".to_owned()),
        bytes: Vec::new(),
        ordinal: 0,
        effects: Vec::new(),
        effect_ids: std::collections::BTreeSet::new(),
    };
    let page = Value::try_from(serde_json::json!({
        "effects": [{ "effectId": "e6", "cursor": "cursor-6", "bytes": { "$bytes": "AQ==" },
                      "hash": remote::codec::sha256_hex(&[1]) }],
        "continueCursor": "cursor-6",
        "isDone": false,
    }))
    .unwrap();
    assert!(
        !apply_merge_history_page(&mut fetch, offered.as_ref(), FunctionResult::Value(page))
            .unwrap()
    );
    assert_eq!(
        fetch
            .checkpoint
            .as_ref()
            .map(|checkpoint| checkpoint.hash.as_str()),
        Some("b".repeat(64).as_str())
    );
    assert!(fetch.cursor.is_none() && fetch.effects.is_empty());
}

/// A device opening a field it has never held is sent the field's whole tail when nothing was
/// folded yet: a window that starts at the first effect is the history, and the page is prepared
/// from the result without a causal fetch. A window that follows a cursor, or a checkpoint the
/// device would have to install, still fetches.
#[test]
fn a_never_held_field_whose_window_starts_at_the_beginning_is_admitted_inline() {
    let store = documents_merge_store("remote-merge-never-held-window.db");
    store
        .remote()
        .page()
        .write(&documents_page_write("srv1"))
        .unwrap();
    let effect = |cursor: &str, byte: u8| pull::PullEffect {
        learned: None,
        effect_id: format!("effect-{cursor}"),
        cursor: cursor.to_owned(),
        bytes: vec![byte],
        hash: remote::codec::sha256_hex(&[byte]),
    };
    let hosted = |after: Option<&str>| pull::PullMerge {
        table: "documents".to_owned(),
        id: "srv1".to_owned(),
        field: "body".to_owned(),
        kind: storage::MergeFieldKind::Text,
        lineage: canonical("srv1"),
        lazy: false,
        checkpoint: None,
        latest_cursor: Some("cursor-2".to_owned()),
        recent: Some(pull::PullRecent {
            after: after.map(str::to_owned),
            effects: vec![effect("cursor-1", 1), effect("cursor-2", 2)],
        }),
    };
    let driver = test_driver(
        Arc::clone(&store),
        TraceTransport {
            trace: Arc::new(Mutex::new(TransportTrace::default())),
        },
    );

    let MergePlan::Inline(change) = plan(&driver, &hosted(None)).unwrap() else {
        panic!("the whole history on the result needs no fetch");
    };
    assert_eq!(change.effects.len(), 2);
    assert_eq!(change.accepted_cursor.as_deref(), Some("cursor-2"));
    assert!(!change.lazy);

    assert!(
        matches!(
            plan(&driver, &hosted(Some("cursor-0"))).unwrap(),
            MergePlan::Fetch(_)
        ),
        "a window that follows a cursor this device never reached is fetched from the start"
    );
}

/// The newest effects ride on the pull result. A replica whose observation reaches the cursor the
/// window follows prepares its page from the result alone; one further behind still fetches.
#[test]
fn a_replica_within_the_recent_window_prepares_its_page_without_a_fetch() {
    let store = documents_merge_store("remote-merge-recent-window.db");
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
    let manifest = |version: i64, accepted: &str| storage::MergeFieldManifest {
        table: "documents".to_owned(),
        row_id: local_id.clone(),
        field: "body".to_owned(),
        kind: storage::MergeFieldKind::Text,
        version,
        frontier: Vec::new(),
        accepted_frontier: Vec::new(),
        accepted_cursor: Some(accepted.to_owned()),
        checkpoint: None,
        held: true,
    };
    let effect = |cursor: &str, byte: u8| pull::PullEffect {
        learned: None,
        effect_id: format!("effect-{cursor}"),
        cursor: cursor.to_owned(),
        bytes: vec![byte],
        hash: remote::codec::sha256_hex(&[byte]),
    };
    let hosted = pull::PullMerge {
        table: "documents".to_owned(),
        id: "srv1".to_owned(),
        field: "body".to_owned(),
        kind: storage::MergeFieldKind::Text,
        lineage: canonical("srv1"),
        lazy: false,
        checkpoint: None,
        latest_cursor: Some("cursor-9".to_owned()),
        recent: Some(pull::PullRecent {
            after: Some("cursor-7".to_owned()),
            effects: vec![effect("cursor-8", 8), effect("cursor-9", 9)],
        }),
    };
    let driver = test_driver(
        Arc::clone(&store),
        TraceTransport {
            trace: Arc::new(Mutex::new(TransportTrace::default())),
        },
    );

    storage::testkit::manifest_write(&store, &manifest(1, "cursor-8")).unwrap();
    let MergePlan::Inline(inline) = plan(&driver, &hosted).unwrap() else {
        panic!("a replica one effect behind reads that effect off the result");
    };
    let change = inline;
    assert_eq!(
        change
            .effects
            .iter()
            .map(|effect| effect.cursor.as_str())
            .collect::<Vec<_>>(),
        ["cursor-9"]
    );
    assert_eq!(change.accepted_cursor.as_deref(), Some("cursor-9"));

    storage::testkit::manifest_write(&store, &manifest(2, "cursor-5")).unwrap();
    assert!(
        matches!(plan(&driver, &hosted).unwrap(), MergePlan::Fetch(_)),
        "a replica behind the window still fetches its history"
    );
}

/// A fetch is planned as matching the field's latest cursor only for a replica that holds the
/// field at exactly that cursor: a disclosed manifest, or one behind, fetches as any other.
#[test]
fn a_fetch_matches_the_latest_cursor_only_for_a_field_held_there() {
    let merge = pull::PullMerge {
        table: "documents".to_owned(),
        id: "srv1".to_owned(),
        field: "body".to_owned(),
        kind: storage::MergeFieldKind::Text,
        lineage: canonical("srv1"),
        lazy: false,
        checkpoint: None,
        latest_cursor: Some("cursor-2".to_owned()),
        recent: None,
    };
    for (held, accepted, matches) in [
        (false, "cursor-2", false),
        (true, "cursor-1", false),
        (false, "cursor-1", false),
    ] {
        let local = storage::MergeFieldManifest {
            table: "documents".to_owned(),
            row_id: "local".to_owned(),
            field: "body".to_owned(),
            kind: storage::MergeFieldKind::Text,
            version: 1,
            frontier: Vec::new(),
            accepted_frontier: Vec::new(),
            accepted_cursor: Some(accepted.to_owned()),
            checkpoint: None,
            held,
        };
        let Ok(MergePlan::Fetch(fetch)) = remote::driver::history::plan(&merge, Some(&local))
        else {
            panic!("a field held at {accepted} (held: {held}) fetches");
        };
        assert_eq!(
            fetch.accepted_matches_latest, matches,
            "{held} at {accepted}"
        );
    }
}
