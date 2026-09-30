//! Reference and ownership laws for collaborative fields at the storage boundary: a dynamic
//! container is created and published exactly once in its creating group, and only within its
//! owning field. Run with `--features testkit`.

use crate::support;
use serde_json::{json, Value};
use storage::*;
use support::*;

fn store(name: &str) -> EmbeddedStore {
    open(&storage::testkit::Scratch::path(name))
}

fn open(path: &std::path::Path) -> EmbeddedStore {
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store
        .setup(&StoreSchema {
            hash: "8".repeat(64),
            setup_hash: String::new(),
            tables: vec![TableDef {
                search_indexes: Vec::new(),
                name: "lists".to_owned(),
                placement: TablePlacement::Replicated,
                columns: Vec::new(),
                merge_fields: vec![MergeFieldDef {
                    field: "body".to_owned(),
                    kind: MergeFieldKind::Doc,
                    optional: false,
                    projection: None,
                    paged: false,
                    member: None,
                }],
                local_fields: Vec::new(),
                document: None,
                indexes: Vec::new(),
            }],
        })
        .unwrap();
    for row in ["list-1", "list-2"] {
        store
            .id()
            .write(&IdMapping {
                table: "lists".to_owned(),
                local_id: row.to_owned(),
                mapping: IdMappingContent::Mapped {
                    convex_id: format!("hosted-{row}"),
                },
                created_time: 1,
                updated_time: 1,
            })
            .unwrap();
    }
    store
}

fn author(store: &EmbeddedStore, row: &str, commands: &Value) -> Result<Vec<u8>, StorageError> {
    Ok(store
        .merge()
        .author()
        .execute(
            MergeFieldAuthorRequest {
                table: "lists".to_owned(),
                row_id: row.to_owned(),
                field: "body".to_owned(),
                kind: MergeFieldKind::Doc,
            },
            MergeAuthorPlan::from_json(
                &json!({ "commands": commands, "result": {"type": "null"} }).to_string(),
            )?,
        )?
        .update)
}

fn apply(
    store: &EmbeddedStore,
    row: &str,
    update: Vec<u8>,
    mutation: &str,
) -> Result<CommitResult, StorageError> {
    store.doc().commit(
        WriteBatch {
            merge_ops: vec![MergeOp {
                row: RowKey {
                    table: "lists".to_owned(),
                    document_id: row.to_owned(),
                },
                field: "body".to_owned(),
                seed: None,
                operation: MergeOperation::FieldMerge { update },
            }],
            ..WriteBatch::default()
        },
        &terminal_options(
            MutationCall {
                args: "{}".to_owned(),
                mutation_id: mutation.to_owned(),
                name: "lists:apply".to_owned(),
            },
            "null",
            true,
            None,
        ),
    )
}

fn published(kind: &str) -> Value {
    json!([
        {"type": "containerCreate", "slot": 0, "kind": kind},
        {"type": "mapAssign", "slot": 1, "target": {"type": "root"}, "key": "child",
         "value": {"type": "container", "kind": kind,
                   "ref": {"type": "slot", "slot": 0, "output": "container"}}},
    ])
}

#[test]
fn a_container_created_but_never_published_is_refused_at_authoring() {
    let store = store("reference_unpublished.db");
    assert!(author(
        &store,
        "list-1",
        &json!([{"type": "containerCreate", "slot": 0, "kind": "text"}]),
    )
    .is_err());
}

#[test]
fn a_container_published_twice_in_its_group_is_refused_at_authoring() {
    let store = store("reference_twice.db");
    let mut commands = published("text").as_array().unwrap().clone();
    commands.push(json!({
        "type": "mapAssign", "slot": 2, "target": {"type": "root"}, "key": "copy",
        "value": {"type": "container", "kind": "text",
                  "ref": {"type": "slot", "slot": 0, "output": "container"}},
    }));
    assert!(author(&store, "list-1", &json!(commands)).is_err());
}

#[test]
fn a_container_published_under_the_wrong_kind_is_refused_at_authoring() {
    let store = store("reference_kind.db");
    let mut commands = published("text");
    commands[1]["value"]["kind"] = json!("sequence");
    assert!(author(&store, "list-1", &commands).is_err());
}

#[test]
fn a_group_authored_for_one_field_is_refused_by_another() {
    let store = store("reference_cross_field.db");
    let update = author(&store, "list-1", &published("text")).unwrap();
    assert!(
        matches!(
            apply(&store, "list-2", update.clone(), "cross"),
            Err(StorageError::Inadmissible(refusal)) if refusal.code() == "foreignField"
        ),
        "a group authored for list-1 was admitted into list-2",
    );
    apply(&store, "list-1", update, "own").unwrap();
}

#[test]
fn a_committed_group_stays_bound_to_its_field_across_reopen() {
    let path = storage::testkit::Scratch::path("reference_cross_field_reopen.db");
    let update = {
        let store = open(&path);
        let update = author(&store, "list-1", &published("text")).unwrap();
        apply(&store, "list-1", update.clone(), "own").unwrap();
        update
    };
    let store = open(&path);
    assert!(matches!(
        apply(&store, "list-2", update, "cross"),
        Err(StorageError::Inadmissible(refusal)) if refusal.code() == "foreignField"
    ));
}

/// Another device's group forwarded into this store binds its actor to the field it landed in, so
/// the same group forwarded into another field is refused: the store never minted that actor.
#[test]
fn a_forwarded_group_is_refused_by_another_field_after_it_landed_in_its_own() {
    let origin = store("reference_forward_origin.db");
    let update = author(&origin, "list-1", &published("text")).unwrap();
    let store = store("reference_forward.db");
    apply(&store, "list-1", update.clone(), "own").unwrap();
    assert!(
        matches!(
            apply(&store, "list-2", update, "cross"),
            Err(StorageError::Inadmissible(refusal)) if refusal.code() == "foreignField"
        ),
        "a forwarded group for list-1 was admitted into list-2",
    );
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    bytes
        .iter()
        .flat_map(|byte| {
            [
                DIGITS[usize::from(byte >> 4)],
                DIGITS[usize::from(byte & 15)],
            ]
        })
        .map(char::from)
        .collect()
}

fn pulled(row: &str, update: &[u8], cursor: &str) -> RemotePageWrite {
    use sha2::{Digest, Sha256};
    let hosted = format!("hosted-{row}");
    let hash = hex(&Sha256::digest(update));
    RemotePageWrite {
        subscription: format!("lists:{row}"),
        members: vec![RemoteMember {
            table: "lists".into(),
            server_document_id: hosted.clone(),
        }],
        projections: vec![AuthoritativeRow {
            table: "lists".into(),
            local_document_id: Some(row.to_owned()),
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
            lineage: merge::checkpoint::FieldLineage::Final {
                table: "lists".into(),
                hosted_row_id: hosted,
                field: "body".into(),
            }
            .key(),
            checkpoint: None,
            effects: vec![RemoteMergeEffect {
                effect_id: format!("pulled:{row}"),
                cursor: cursor.into(),
                payload: update.to_vec(),
                hash,
            }],
            accepted_cursor: Some(cursor.into()),
            lazy: false,
        }],
        blobs: Vec::new(),
        received_time: 10,
        result: None,
    }
}

fn foreign(result: &Result<RemotePageWriteResult, StorageError>) -> bool {
    matches!(result, Err(StorageError::Inadmissible(refusal)) if refusal.code() == "foreignField")
}

/// A pull imports only groups whose actor this store has not bound to another field: its own
/// writer's, or one it already received elsewhere.
#[test]
fn a_pull_refuses_a_group_this_store_bound_to_another_field() {
    let store = store("reference_pull_own.db");
    let update = author(&store, "list-1", &published("text")).unwrap();
    apply(&store, "list-1", update.clone(), "own").unwrap();
    assert!(
        foreign(
            &store
                .remote()
                .page()
                .write(&pulled("list-2", &update, "c1"))
        ),
        "a pull imported this store's list-1 group into list-2",
    );

    let origin = store_named("reference_pull_origin.db");
    let received = author(&origin, "list-1", &published("text")).unwrap();
    let other = store_named("reference_pull_received.db");
    other
        .remote()
        .page()
        .write(&pulled("list-1", &received, "c1"))
        .unwrap();
    assert!(
        foreign(
            &other
                .remote()
                .page()
                .write(&pulled("list-2", &received, "c2"))
        ),
        "a pull imported a group received for list-1 into list-2",
    );
}

/// A group names its field's canonical lineage, so a store that has never seen its actor refuses
/// it in any other field, by forward and by pull alike, and still admits it in its own afterwards.
#[test]
fn a_group_delivered_to_another_field_before_its_own_is_refused() {
    let origin = store("reference_first_origin.db");
    let update = author(&origin, "list-1", &published("text")).unwrap();

    let forwarded = store("reference_first_forward.db");
    assert!(
        matches!(
            apply(&forwarded, "list-2", update.clone(), "cross"),
            Err(StorageError::Inadmissible(refusal)) if refusal.code() == "foreignField"
        ),
        "a group for list-1 forwarded first into list-2 was admitted",
    );
    apply(&forwarded, "list-1", update.clone(), "own").unwrap();

    let pulled_first = store("reference_first_pull.db");
    assert!(
        foreign(
            &pulled_first
                .remote()
                .page()
                .write(&pulled("list-2", &update, "c1"))
        ),
        "a group for list-1 pulled first into list-2 was admitted",
    );
    pulled_first
        .remote()
        .page()
        .write(&pulled("list-1", &update, "c2"))
        .unwrap();
}

fn store_named(name: &str) -> EmbeddedStore {
    store(name)
}

fn delete(store: &EmbeddedStore, row: &str) {
    store
        .doc()
        .commit(
            WriteBatch {
                deletes: vec![DeleteIn {
                    table: "lists".to_owned(),
                    id: row.to_owned(),
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .unwrap();
}

/// A row this store deleted takes no new group while it is gone: authoring into its field is
/// refused as `targetNotLive` before the writer reservation. A row written again after its delete
/// (a settlement re-rooting it, or a pull) is live and takes groups again, over any drawn run of
/// deletes and writes.
#[test]
fn authoring_follows_whether_the_store_holds_the_row() {
    use hegel::{generators as gs, TestCase};
    let cases = std::sync::atomic::AtomicUsize::new(0);
    hegel::Hegel::new(|tc: TestCase| {
        let case = cases.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let store = store(&format!("reference_deleted_author_{case}.db"));
        row(&store, "list-1");
        let first = author(&store, "list-1", &published("text")).unwrap();
        apply(&store, "list-1", first, "first").unwrap();
        let mut held = true;
        let steps = tc.draw(gs::integers::<usize>().min_value(1).max_value(6));
        for step in 0..steps {
            if held && tc.draw(gs::booleans()) {
                delete(&store, "list-1");
                held = false;
            } else {
                row(&store, "list-1");
                held = true;
            }
            match author(&store, "list-1", &published("text")) {
                Ok(update) if held => {
                    apply(&store, "list-1", update, &format!("step-{step}")).unwrap();
                }
                Err(StorageError::Inadmissible(refusal)) if !held => {
                    assert_eq!(refusal.code(), "targetNotLive");
                }
                other => panic!("held {held}: authoring answered {:?}", other.map(|_| ())),
            }
        }
    })
    .settings(
        hegel::Settings::new()
            .test_cases(40)
            .derandomize(true)
            .database(None),
    )
    .run();
}

fn row(store: &EmbeddedStore, id: &str) {
    store
        .doc()
        .commit(
            WriteBatch {
                doc_writes: vec![DocWrite {
                    table: "lists".to_owned(),
                    id: id.to_owned(),
                    data: storage::testkit::data(r#"{"body":{}}"#),
                    cols: Vec::new(),
                    creation_time: store.clock().read().unwrap(),
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .unwrap();
}

fn manifest(store: &EmbeddedStore, id: &str) -> Option<MergeFieldManifest> {
    store
        .merge()
        .manifest()
        .read(&FieldAt::new("lists", id, "body"))
        .unwrap()
}

fn row_ids(store: &EmbeddedStore) -> Vec<String> {
    let page = store
        .doc()
        .page()
        .read(&ReadSpec {
            table: "lists".into(),
            ..ReadSpec::default()
        })
        .unwrap();
    let rows: Vec<Value> = storage::testkit::parse_docs(&page);
    rows.iter()
        .map(|row| row["_id"].as_str().unwrap().to_owned())
        .collect()
}

/// A deleted row's field is reclaimed a bounded slice at a time through the restore-clear path:
/// its manifest goes, its lineage ends the epoch, a live row's field is untouched, a field still
/// holding an unsettled local group waits, and the reclaimed field takes no new group.
#[test]
fn a_deleted_rows_field_is_reclaimed_in_bounded_resumable_slices() {
    let origin = store("reference_reclaim_origin.db");
    let store = store("reference_reclaim.db");
    let mut ids = Vec::new();
    for (index, id) in ["list-1", "list-2"].into_iter().enumerate() {
        let update = author(&origin, id, &published("text")).unwrap();
        store
            .remote()
            .page()
            .write(&pulled(id, &update, &format!("c{index}")))
            .unwrap();
        let held = row_ids(&store);
        ids.push(held.into_iter().find(|held| !ids.contains(held)).unwrap());
    }
    let (deleted, live) = (ids[0].clone(), ids[1].clone());
    assert!(manifest(&store, &deleted).is_some());
    delete(&store, &deleted);
    let mut cleared = 0;
    let mut slices = 0;
    let mut after = None;
    loop {
        let slice = store.merge().manifest().clear(after.as_ref(), 1).unwrap();
        cleared += slice.cleared;
        slices += 1;
        if slice.is_done {
            break;
        }
        after = slice.next;
    }
    assert_eq!(cleared, 1);
    assert!(slices >= 2, "a one-manifest slice covered two manifests");
    assert!(
        manifest(&store, &deleted).is_none(),
        "the deleted row's field was kept"
    );
    assert!(
        manifest(&store, &live).is_some(),
        "a live row's field was reclaimed"
    );
    assert!(matches!(
        author(&store, &deleted, &published("text")),
        Err(StorageError::Inadmissible(refusal)) if refusal.code() == "targetNotLive"
    ));
    let again = store.merge().manifest().clear(None, 16).unwrap();
    assert_eq!((again.cleared, again.is_done), (0, true));

    // An unsettled local group is a draft the recovery law carries: its field waits.
    let store = self::store("reference_reclaim_draft.db");
    let drafted = "list-1";
    row(&store, drafted);
    let draft = author(&store, drafted, &published("text")).unwrap();
    apply(&store, drafted, draft, "draft").unwrap();
    delete(&store, drafted);
    assert_eq!(store.merge().manifest().clear(None, 16).unwrap().cleared, 0);
    assert!(manifest(&store, drafted).is_some());
}
