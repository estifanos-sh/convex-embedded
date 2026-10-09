//! envelope + pull primitives — the mutation-replay durable push queue (§11 D2), the per-row
//! adoption-version sidecar (§11 D1), and `logical_clock = seq` on a `PullPage` apply. Run with
//! `--features testkit`.

use crate::support;
use storage::*;
use support::*;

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
        row: Some(
            storage::json::parse(&format!(
                r#"{{"_id":"{server_id}","_creationTime":1,"status":"{status}"}}"#
            ))
            .unwrap(),
        ),
        server_document_id: server_id.into(),
        table: "issues".into(),
    }
}

fn pull(projections: Vec<AuthoritativeRow>, received_time: i64) -> RemotePageWrite {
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
        files: Vec::new(),
        received_time,
        result: None,
    }
}

#[test]
fn local_commit_writes_its_push_envelope_atomically() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("envelope_commit.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    let options = terminal_options(
        MutationCall {
            args: storage::json::parse("{}").unwrap(),
            mutation_id: "mutation-1".into(),
            name: "issues:write".into(),
        },
        "null",
        false,
        Some((
            r#"{"mutationId":"mutation-1","commitSeq":0,"merge":[]}"#.into(),
            5,
        )),
    );

    let committed = store
        .doc()
        .commit(
            doc_writes(vec![issue(&store, "first", "first", "open")]),
            &options,
        )
        .unwrap();
    let queued = store.remote().envelope().list(1).unwrap().remove(0);
    assert_eq!(queued.push.commit_seq, committed.commit_seq);
    assert!(store.doc().read("issues", "first").unwrap().is_some());

    let rejected = store.doc().commit(
        doc_writes(vec![issue(&store, "second", "second", "open")]),
        &terminal_options(
            MutationCall {
                args: storage::json::parse("{}").unwrap(),
                mutation_id: "mutation-2".into(),
                name: "issues:write".into(),
            },
            "null",
            false,
            Some((r#"{"mutationId":"mutation-other"}"#.into(), 6)),
        ),
    );
    assert!(rejected.is_err());
    assert!(store.doc().read("issues", "second").unwrap().is_none());
}

#[test]
fn pull_apply_stamps_logical_clock_seq_into_the_read_page_versions_sidecar() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("envelope_sidecar.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();

    store
        .remote()
        .page()
        .write(pull(vec![pull_projection(SERVER_ID, "open", 41.0)], 5))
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
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("envelope_lww.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();

    store
        .remote()
        .page()
        .write(pull(vec![pull_projection(SERVER_ID, "old", 10.0)], 5))
        .unwrap();
    store
        .remote()
        .page()
        .write(pull(vec![pull_projection(SERVER_ID, "new", 20.0)], 6))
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
fn a_complete_membership_exit_removes_the_row() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("envelope_del.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();

    store
        .remote()
        .page()
        .write(pull(vec![pull_projection(SERVER_ID, "open", 10.0)], 5))
        .unwrap();

    store.remote().page().write(pull(Vec::new(), 6)).unwrap();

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

/// A queued envelope written again under its own id replaces itself: the store still owes one
/// push.
#[test]
fn an_envelope_written_again_is_owed_once() {
    let path = storage::testkit::Scratch::path("envelope-rewritten-once.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();
    let envelope = r#"{"mutationId":"queued","commitSeq":1,"merge":[]}"#;
    for now_ms in [1, 2] {
        storage::testkit::envelope_write(&store, "queued", 1, envelope, now_ms).unwrap();
    }
    assert_eq!(store.remote().pending().read().unwrap().mutations, 1);
}
