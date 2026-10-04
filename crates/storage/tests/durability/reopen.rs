//! What a field renders, and what it holds inert, is a function of the groups it holds: a store
//! closed and reopened reads both back exactly.

use crate::disposition::open_merge;
use crate::support;
use hegel::{generators as gs, TestCase};
use serde_json::Value;
use sha2::{Digest, Sha256};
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
                    learned: None,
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

/// The field's rendered value, its full observation (every live container's state, element and
/// node order, so every resolved anchor and cycle placement).
fn state(store: &EmbeddedStore) -> (Option<String>, Value) {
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
    )
}

/// Any drawn document history whose groups publish and edit containers of one drawn kind, held
/// inert and anchored as concurrency leaves it and opening with a concurrent tree cycle or not,
/// reads back after a close and reopen (clean, or the handle dropped unclosed) with the same
/// value, observation and inert operations it read before. Every kind's history holds an inert
/// edit in at least one case.
#[test]
fn inert_anchor_and_cycle_state_survive_a_reopen_for_every_kind() {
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
}
