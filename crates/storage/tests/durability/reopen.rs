//! What a field renders, and what it holds inert, is a function of the groups it holds: a store
//! closed and reopened reads both back exactly.

use crate::disposition::open_merge;
use crate::support;
use hegel::{generators as gs, TestCase};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::sync::Mutex;
use storage::*;

/// A pull delivering `frames` in order into `list-1`, as the deployment's accepted tail.
fn pull(frames: &[Vec<u8>]) -> RemotePageWrite {
    let hosted = "hosted-list-1".to_owned();
    RemotePageWrite {
        subscription: "lists:list-1".into(),
        members: vec![RemoteMember {
            table: "lists".into(),
            server_document_id: hosted.clone(),
        }],
        projections: vec![AuthoritativeRow {
            table: "lists".into(),
            local_document_id: Some("list-1".into()),
            server_document_id: hosted.clone(),
            plain_hash: "plain".into(),
            projection_hash: "projection".into(),
            current_root_id: None,
            current_node_id: None,
            row: Some(format!(
                r#"{{"_id":"{hosted}","_creationTime":1,"body":null}}"#
            )),
            logical_clock: Some(1.0),
            received_time: 10,
        }],
        merge: vec![RemoteMergeChange {
            table: "lists".into(),
            document_id: hosted.clone(),
            field: "body".into(),
            kind: MergeFieldKind::Doc,
            epoch: 0,
            lineage: storage::testkit::final_lineage("lists", &hosted, "body"),
            checkpoint: None,
            effects: frames
                .iter()
                .enumerate()
                .map(|(at, frame)| RemoteMergeEffect {
                    effect_id: format!("pulled:{at}"),
                    cursor: format!("c{at:04}"),
                    payload: frame.clone(),
                    hash: merge::bytes::hex(&Sha256::digest(frame)),
                })
                .collect(),
            accepted_cursor: Some(format!("c{:04}", frames.len().saturating_sub(1))),
            lazy: false,
        }],
        blobs: Vec::new(),
        received_time: 10,
        result: None,
    }
}

/// Every operation the field holds inert, with its reason, a page at a time.
fn inert(store: &EmbeddedStore, at: &FieldAt<'_>) -> Vec<Value> {
    let mut entries = Vec::new();
    let mut cursor = Value::Null;
    loop {
        let result = store
            .merge()
            .materialized()
            .read(
                at,
                MergeMaterializedReadRequest::from_json(
                    &json!({"address": {"kind": "map"}, "method": "inert.list",
                            "args": {"paginationOpts": {"numItems": 64, "cursor": cursor}}})
                    .to_string(),
                )
                .unwrap(),
            )
            .unwrap();
        let page: Value = serde_json::from_str(&result.into_json()).unwrap();
        entries.extend(page["page"].as_array().unwrap().iter().cloned());
        if page["isDone"] == true {
            return entries;
        }
        cursor = page["continueCursor"].clone();
    }
}

/// The field's rendered value, its full observation (every live container's state, element and
/// node order, so every resolved anchor and cycle placement), and its inert operations.
fn state(store: &EmbeddedStore) -> (Option<String>, Value, Vec<Value>) {
    let page = store
        .doc()
        .page()
        .read(&ReadSpec {
            table: "lists".into(),
            ..ReadSpec::default()
        })
        .unwrap();
    let rows: Vec<Value> = storage::testkit::parse_docs(&page);
    let row = rows[0]["_id"].as_str().unwrap().to_owned();
    let at = FieldAt::new("lists", &row, "body");
    (
        store
            .merge()
            .value()
            .read(&at, &[])
            .unwrap()
            .map(MergeProjectedValue::into_json),
        store
            .merge()
            .observation()
            .read(&at)
            .unwrap()
            .unwrap()
            .observation
            .clone(),
        inert(store, &at),
    )
}

/// Any drawn document history whose groups publish and edit containers of one drawn kind, held
/// inert and anchored as concurrency leaves it and opening with a concurrent tree cycle or not,
/// reads back after a close and reopen (clean, or the handle dropped unclosed) with the same
/// value, observation and inert operations it read before. Every kind's history holds an inert
/// edit in at least one case.
#[test]
fn inert_anchor_and_cycle_state_survive_a_reopen_for_every_kind() {
    let seen = Mutex::new(std::collections::BTreeSet::new());
    let cases = std::sync::atomic::AtomicUsize::new(0);
    hegel::Hegel::new(|tc: TestCase| {
        let case = cases.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let kind = support::history::kind(&tc);
        let lineage = storage::testkit::final_lineage("lists", "hosted-list-1", "body");
        let frames = support::history::frames(&tc, kind, lineage);
        let dir = storage::testkit::Scratch::path(&format!("reopen_state_{case}"));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        let store = open_merge(&dir);
        store.remote().page().write(&pull(&frames)).unwrap();
        let before = state(&store);
        if !before.2.is_empty() {
            seen.lock().unwrap().insert(format!("{kind:?}"));
        }
        if tc.draw(gs::booleans()) {
            store.close().unwrap();
        }
        drop(store);
        let store = open_merge(&dir);
        assert_eq!(state(&store), before, "{kind:?}: the reopened field");
        drop(store);
        std::fs::remove_dir_all(&dir).ok();
    })
    .settings(support::settings(70))
    .run();
    let seen = seen.into_inner().unwrap();
    assert_eq!(
        seen.len(),
        support::history::KINDS.len(),
        "kinds whose drawn history held an inert edit: {seen:?}"
    );
}
