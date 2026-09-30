//! identity — durable identity partition switching. Run with `--features testkit`.

use crate::support;
use storage::*;
use support::*;

#[test]
fn id_mapping_content_rejects_impossible_field_combinations() {
    assert_eq!(
        IdMappingContent::decode("mapped", Some("documents|server".to_owned())),
        Some(IdMappingContent::Mapped {
            convex_id: "documents|server".to_owned(),
        })
    );
    assert_eq!(IdMappingContent::decode("mapped", None), None);
    assert_eq!(
        IdMappingContent::decode("local", Some("documents|server".to_owned())),
        None
    );
    assert_eq!(
        IdMappingContent::decode("deleted", None),
        Some(IdMappingContent::Deleted { convex_id: None })
    );
}

#[test]
fn identity_switch_preserves_and_isolates_each_partition() {
    let path = storage::testkit::Scratch::path("embedded_identity_partitions.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "identity:a").unwrap();
    store.setup(&schema()).unwrap();
    let id = "issues|00000000000000000000000000000001";
    store
        .doc()
        .commit(
            doc_writes(vec![issue(&store, id, "from a", "open")]),
            &envelope_options("mutation:a", "a", 1),
        )
        .unwrap();

    store.identity().write("identity:b", None).unwrap();
    assert!(store.doc().read("issues", id).unwrap().is_none());
    assert_eq!(
        store.remote().envelope().list(1).unwrap(),
        Vec::<String>::new()
    );
    store
        .doc()
        .commit(
            doc_writes(vec![issue(&store, id, "from b", "open")]),
            &envelope_options("mutation:b", "b", 2),
        )
        .unwrap();

    store.identity().write("identity:a", None).unwrap();
    assert!(store
        .doc()
        .read("issues", id)
        .unwrap()
        .map(|doc| storage::testkit::text(&doc.document().unwrap()))
        .unwrap()
        .contains("from a"));
    assert!(store
        .remote()
        .envelope()
        .list(1)
        .unwrap()
        .remove(0)
        .contains("\"a\""));

    store.identity().write("identity:b", None).unwrap();
    assert!(store
        .doc()
        .read("issues", id)
        .unwrap()
        .map(|doc| storage::testkit::text(&doc.document().unwrap()))
        .unwrap()
        .contains("from b"));
    assert!(store
        .remote()
        .envelope()
        .list(1)
        .unwrap()
        .remove(0)
        .contains("\"b\""));
}

fn envelope_options(mutation_id: &str, partition: &str, now_ms: i64) -> CommitOptions {
    terminal_options(
        MutationCall {
            args: "{}".into(),
            mutation_id: mutation_id.into(),
            name: "issues:write".into(),
        },
        "null",
        false,
        Some((
            format!(
                r#"{{"mutationId":"{mutation_id}","commitSeq":0,"merge":[],"partition":"{partition}"}}"#
            ),
            now_ms,
        )),
    )
}

#[test]
fn cached_identity_reopens_the_last_server_accepted_partition() {
    let path = storage::testkit::Scratch::path("embedded_cached_identity.db");
    let selector = "browser-storage";
    let pending_id = "issues|00000000000000000000000000000000";
    let id = "issues|00000000000000000000000000000001";
    {
        let store =
            EmbeddedStore::open(path.to_str().unwrap(), selector, "unauthenticated").unwrap();
        store.setup(&schema()).unwrap();
        commit(
            &store,
            doc_writes(vec![issue(&store, pending_id, "offline", "pending")]),
        );
        store.identity().write("unauthenticated", None).unwrap();
        assert!(store.doc().read("issues", pending_id).unwrap().is_some());
        let accepted = r#"{"issuer":"issuer","subject":"user","tokenIdentifier":"issuer|user"}"#;
        store
            .identity()
            .write("accepted:unauthenticated", Some(accepted))
            .unwrap();
        assert_eq!(
            store.identity().read().unwrap(),
            (
                "accepted:unauthenticated".to_owned(),
                Some(accepted.to_owned())
            )
        );
        commit(
            &store,
            doc_writes(vec![issue(&store, id, "offline", "open")]),
        );
        store.wal().write().unwrap();
    }

    let reopened =
        EmbeddedStore::open(path.to_str().unwrap(), selector, "unauthenticated").unwrap();
    reopened.setup(&schema()).unwrap();
    assert_eq!(
        reopened.identity().read().unwrap().0,
        "accepted:unauthenticated"
    );
    assert!(reopened.identity().read().unwrap().1.is_some());
    assert!(reopened
        .doc()
        .read("issues", id)
        .unwrap()
        .map(|doc| storage::testkit::text(&doc.document().unwrap()))
        .unwrap()
        .contains("offline"));
    assert!(reopened.doc().read("issues", pending_id).unwrap().is_none());

    reopened.identity().write("unauthenticated", None).unwrap();
    assert_eq!(
        reopened.identity().read().unwrap(),
        ("unauthenticated".to_owned(), None)
    );
}

/// Law: clearing an identity sweeps the payloads only its records referenced, and keeps every
/// payload another identity's records still reference.
#[test]
fn clearing_an_identity_sweeps_only_the_payloads_no_other_identity_references() {
    let path = storage::testkit::Scratch::path("identity_clear_payloads.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "identity:a").unwrap();
    store.setup(&schema()).unwrap();
    store.identity().write("identity:b", None).unwrap();
    file_write(&store, "b-0", b"kept by b");
    let kept = payloads(&store);
    store.identity().write("identity:a", None).unwrap();
    for index in 0..3 {
        file_write(
            &store,
            &format!("a-{index}"),
            format!("only a {index}").as_bytes(),
        );
    }
    assert_eq!(payloads(&store), kept + 3);
    store.identity().clear().unwrap();
    assert_eq!(payloads(&store), kept);
    store.identity().write("identity:b", None).unwrap();
    assert!(store.file().read("b-0").unwrap().is_some());
}
