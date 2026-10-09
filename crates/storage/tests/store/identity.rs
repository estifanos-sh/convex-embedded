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
        Vec::<storage::QueuedPush>::new()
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
        .push
        .function_name
        .eq("a"));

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
        .push
        .function_name
        .eq("b"));
}

fn envelope_options(mutation_id: &str, partition: &str, now_ms: i64) -> CommitOptions {
    terminal_options(
        MutationCall {
            args: storage::json::parse("{}").unwrap(),
            mutation_id: mutation_id.into(),
            name: "issues:write".into(),
        },
        "null",
        false,
        Some((
            format!(
                r#"{{"mutationId":"{mutation_id}","commitSeq":0,"merge":[],"functionName":"{partition}"}}"#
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
        let accepted = storage::json::parse(
            r#"{"issuer":"issuer","subject":"user","tokenIdentifier":"issuer|user"}"#,
        )
        .unwrap();
        store
            .identity()
            .write("accepted:unauthenticated", Some(&accepted))
            .unwrap();
        assert_eq!(
            store.identity().read().unwrap(),
            ("accepted:unauthenticated".to_owned(), Some(accepted))
        );
        commit(
            &store,
            doc_writes(vec![issue(&store, id, "offline", "open")]),
        );
        store.maintenance().drain().unwrap();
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

/// A local delete never erases the hosted id a settlement mapped its row to. The runtime reads a
/// row's mapping when the deleting mutation runs, and a settlement can map the row before that
/// mutation commits; the delete then carries no hosted id, and the store keeps the one it holds,
/// so a later replay naming the row still binds to it.
#[test]
fn a_local_delete_keeps_the_hosted_id_a_settlement_mapped_its_row_to() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let rows = tc.draw(
            hegel::generators::integers::<usize>()
                .min_value(1)
                .max_value(4),
        );
        let stale = tc.draw(hegel::generators::booleans());
        let path = storage::testkit::Scratch::path("embedded_delete_keeps_hosted.db");
        let store = EmbeddedStore::open(path.to_str().unwrap(), "", "identity:a").unwrap();
        store.setup(&schema()).unwrap();
        let ids = (1..=rows)
            .map(|row| format!("issues|{row:032}"))
            .collect::<Vec<_>>();
        let mapping = |id: &str, mapping: IdMappingContent| IdMapping {
            table: "issues".into(),
            local_id: id.into(),
            mapping,
            created_time: 1,
            updated_time: 1,
        };
        let mut inserted = doc_writes(
            ids.iter()
                .map(|id| issue(&store, id, "t", "open"))
                .collect(),
        );
        inserted.id_mappings = ids
            .iter()
            .map(|id| mapping(id, IdMappingContent::Local))
            .collect();
        store
            .doc()
            .commit(inserted, &envelope_options("mutation:insert", "a", 1))
            .unwrap();
        let hosted = |id: &str| format!("hosted-{}", &id[id.len() - 4..]);
        let mut settled = doc_writes(Vec::new());
        settled.id_mappings = ids
            .iter()
            .map(|id| {
                mapping(
                    id,
                    IdMappingContent::Mapped {
                        convex_id: hosted(id),
                    },
                )
            })
            .collect();
        store.doc().commit(settled, &remote_options()).unwrap();
        let mut deleted = doc_writes(Vec::new());
        deleted.deletes = ids
            .iter()
            .map(|id| DeleteIn {
                id: id.clone(),
                table: "issues".into(),
            })
            .collect();
        deleted.id_mappings = ids
            .iter()
            .map(|id| {
                mapping(
                    id,
                    IdMappingContent::Deleted {
                        convex_id: (!stale).then(|| hosted(id)),
                    },
                )
            })
            .collect();
        store
            .doc()
            .commit(deleted, &envelope_options("mutation:delete", "a", 2))
            .unwrap();
        for id in &ids {
            assert_eq!(
                store
                    .id()
                    .read("issues", id)
                    .unwrap()
                    .map(|kept| kept.mapping),
                Some(IdMappingContent::Deleted {
                    convex_id: Some(hosted(id))
                }),
                "stale={stale}: {id} keeps its hosted id"
            );
        }
        drop(store);
        EmbeddedStore::delete(path.to_str().unwrap()).unwrap();
    })
    .settings(support::settings(20))
    .run();
}
