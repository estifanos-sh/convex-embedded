//! Reference and ownership laws for collaborative fields at the storage boundary: a dynamic
//! container is created and published exactly once in its creating group, and only within its
//! owning field. Run with `--features testkit`.

use crate::support;
use merge::token::TokenRefusal;
use serde_json::{json, Value};
use storage::*;
use support::history::KINDS;
use support::*;

fn store(name: &str) -> EmbeddedStore {
    open(&storage::testkit::Scratch::path(name))
}

fn open(path: &std::path::Path) -> EmbeddedStore {
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store
        .setup(&StoreSchema {
            hash: "8".repeat(64),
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
                    member: None,
                    shape: None,
                }],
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
                learned: None,
                effect_id: format!("pulled:{row}:{cursor}"),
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

/// A store of `rows` pulled rows, every `every`th deleted, reclaimed in slices of `limit`: the
/// slices it took, the work they spent in all, and the most one spent.
fn reclaimed(case: usize, rows: usize, every: usize, limit: usize) -> (usize, u64, u64) {
    let origin = store(&format!("reference_reclaim_cost_origin_{case}_{rows}.db"));
    let store = store(&format!("reference_reclaim_cost_{case}_{rows}.db"));
    for index in 0..rows {
        let id = format!("list-{index}");
        origin
            .id()
            .write(&IdMapping {
                table: "lists".to_owned(),
                local_id: id.clone(),
                mapping: IdMappingContent::Mapped {
                    convex_id: format!("hosted-{id}"),
                },
                created_time: 1,
                updated_time: 1,
            })
            .unwrap();
        let update = author(&origin, &id, &published("text")).unwrap();
        store
            .remote()
            .page()
            .write(&pulled(&id, &update, &format!("c{index}")))
            .unwrap();
    }
    let held = row_ids(&store);
    assert_eq!(held.len(), rows);
    for id in held.iter().step_by(every) {
        delete(&store, id);
    }
    let (mut slices, mut total, mut widest, mut cleared) = (0, 0, 0, 0);
    let mut after = None;
    loop {
        let before = store.work();
        let slice = store
            .merge()
            .manifest()
            .clear(after.as_ref(), limit)
            .unwrap();
        let spent = store.work() - before;
        (slices, total, widest) = (slices + 1, total + spent, widest.max(spent));
        cleared += slice.cleared;
        if slice.is_done {
            break;
        }
        after = slice.next;
    }
    assert_eq!(cleared, rows.div_ceil(every));
    (slices, total, widest)
}

/// Reclaiming deleted rows' fields costs each slice its limit, and a whole sweep the manifests it
/// visits: ten times the rows takes ten times the slices and work, and no slice spends more.
#[test]
fn reclaiming_deleted_rows_fields_costs_linear_work_at_1x_and_10x_rows() {
    use hegel::{generators as gs, TestCase};
    let cases = std::sync::atomic::AtomicUsize::new(0);
    hegel::Hegel::new(|tc: TestCase| {
        let case = cases.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let every = tc.draw(gs::integers::<usize>().min_value(1).max_value(5));
        let limit = tc.draw(gs::integers::<usize>().min_value(4).max_value(32));
        let one = reclaimed(case, 40, every, limit);
        let ten = reclaimed(case, 400, every, limit);
        eprintln!("RECLAIM every={every} limit={limit} x1={one:?} x10={ten:?}");
        assert!(ten.0 <= 12 * one.0 + 2, "slices {one:?}, then {ten:?}");
        assert!(ten.1 <= 12 * one.1, "work {one:?}, then {ten:?}");
        assert!(
            ten.2 <= one.2 + one.2 / 4 + 8,
            "a slice {one:?}, then {ten:?}"
        );
    })
    .settings(
        hegel::Settings::new()
            .test_cases(4)
            .derandomize(true)
            .database(None),
    )
    .run();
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

/// The forged groups no author writes: a container created and never published, and an
/// operation whose container address names one of its own group's operations that is not a
/// container create.
#[derive(Clone, Copy, Debug)]
enum Forgery {
    Unpublished,
    Reference,
}

/// How a group reaches the store: this store's own writer's commit, a forward of another
/// device's group, or a pull import.
#[derive(Clone, Copy, Debug)]
enum Ingest {
    Commit,
    Forward,
    Pull,
}

/// One operation of `kind` writing into `container`.
fn written(kind: merge::protocol::ContainerKind, container: [u8; 26]) -> merge::AuthoredOperation {
    use merge::protocol::{CanonicalValue, ContainerKind};
    use merge::AuthoredOperation as Op;
    let container = Some(container);
    let value = CanonicalValue::String {
        value: "forged".into(),
    };
    match kind {
        ContainerKind::Cell => Op::CellAssign { container, value },
        ContainerKind::Count => Op::CountAdd {
            container,
            delta: "1".into(),
        },
        ContainerKind::Set => Op::SetAdd { container, value },
        ContainerKind::Map => Op::MapAssign {
            container,
            key: "k".into(),
            value,
        },
        ContainerKind::Sequence => Op::SequenceInsert {
            container,
            after: None,
            value,
        },
        ContainerKind::Text => Op::TextInsert {
            container,
            after: None,
            text: "forged".into(),
        },
        ContainerKind::Tree => Op::TreeInsert {
            container,
            parent: None,
            after: None,
            value,
        },
    }
}

/// `forgery` as the group `actor` writes at `counter` after the frames in `held`, into `row`.
fn forged(
    forgery: Forgery,
    kind: merge::protocol::ContainerKind,
    (actor, counter): ([u8; 16], u64),
    held: &[Vec<u8>],
    row: &str,
) -> Vec<u8> {
    use merge::protocol::CanonicalValue;
    use merge::AuthoredOperation as Op;
    let mut own = [0; 26];
    own[..16].copy_from_slice(&actor);
    own[16..24].copy_from_slice(&counter.to_be_bytes());
    let plain = Op::MapAssign {
        container: None,
        key: "plain".into(),
        value: CanonicalValue::Null,
    };
    let operations = match forgery {
        Forgery::Unpublished => vec![
            plain,
            Op::ContainerCreate {
                kind: u8::try_from(KINDS.iter().position(|each| *each == kind).unwrap()).unwrap(),
            },
        ],
        Forgery::Reference => vec![plain, written(kind, own)],
    };
    frame((actor, counter), held, row, &operations)
}

/// The group `actor` writes at `counter` into `row`'s field, having seen the frames in `held`.
fn frame(
    (actor, counter): ([u8; 16], u64),
    held: &[Vec<u8>],
    row: &str,
    operations: &[merge::AuthoredOperation],
) -> Vec<u8> {
    use merge::protocol::{Container, ContainerKind};
    let lineage = storage::testkit::final_lineage("lists", &format!("hosted-{row}"), "body");
    let mut engine = merge::Engine::new(
        "0",
        &[Container {
            id: String::new(),
            kind: ContainerKind::Map,
        }],
    )
    .unwrap()
    .scoped(lineage);
    for frame in held {
        engine
            .deliver(&merge::decode_group(frame).unwrap())
            .unwrap();
    }
    merge::encode_group(
        &merge::GroupHeader {
            actor,
            counter,
            epoch: 0,
            context_root: engine.context_root().unwrap(),
            lineage,
            witness: engine.context_witness(&actor).unwrap_or_default(),
        },
        operations,
    )
    .unwrap()
}

fn ingest(store: &EmbeddedStore, path: Ingest, frame: &[u8]) -> Result<(), StorageError> {
    match path {
        Ingest::Commit | Ingest::Forward => {
            apply(store, "list-1", frame.to_vec(), "forged").map(drop)
        }
        Ingest::Pull => store
            .remote()
            .page()
            .write(&pulled("list-1", frame, "forged"))
            .map(drop),
    }
}

/// An unpublished container is `ownerNotUnique`, and an operation addressing a non-create
/// operation as its container `referenceKindMismatch`, for any drawn container kind, on every
/// device ingest path: this store's own writer's commit, a forward of another device's group,
/// and a pull. The refusal lands nothing, and the field takes its next group afterwards.
#[test]
fn an_unpublished_container_or_a_wrong_kind_reference_is_refused_on_every_ingest_path() {
    use hegel::{generators as gs, TestCase};
    let cases = std::sync::atomic::AtomicUsize::new(0);
    hegel::Hegel::new(|tc: TestCase| {
        let case = cases.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let store = store(&format!("reference_ingest_{case}.db"));
        let forgery = [Forgery::Unpublished, Forgery::Reference]
            [tc.draw(gs::integers::<usize>().max_value(1))];
        let kind = support::history::kind(&tc);
        let path = [Ingest::Commit, Ingest::Forward, Ingest::Pull]
            [tc.draw(gs::integers::<usize>().max_value(2))];
        let own = author(&store, "list-1", &published("text")).unwrap();
        apply(&store, "list-1", own.clone(), "own").unwrap();
        let writer: [u8; 16] = own[4..20].try_into().unwrap();
        let (author_at, held) = match path {
            Ingest::Commit => ((writer, 1), vec![own]),
            Ingest::Forward | Ingest::Pull => (([0x44; 16], 0), Vec::new()),
        };
        let frame = forged(forgery, kind, author_at, &held, "list-1");
        let before = body(&store, "list-1");
        let expected = match forgery {
            Forgery::Unpublished => "ownerNotUnique",
            Forgery::Reference => "referenceKindMismatch",
        };
        match ingest(&store, path, &frame) {
            Err(StorageError::Inadmissible(refusal)) => {
                assert_eq!(refusal.code(), expected, "{path:?} {forgery:?} {kind:?}");
            }
            other => panic!("{path:?} {forgery:?} {kind:?}: answered {other:?}"),
        }
        assert_eq!(
            body(&store, "list-1"),
            before,
            "{path:?}: a refused group lands nothing"
        );
        let next = author(&store, "list-1", &published("cell")).unwrap();
        apply(&store, "list-1", next, "next").unwrap();
    })
    .settings(settings(60))
    .run();
}

fn body(store: &EmbeddedStore, row: &str) -> Option<String> {
    store
        .merge()
        .value()
        .read(&FieldAt::new("lists", row, "body"), &[])
        .unwrap()
        .map(MergeProjectedValue::into_json)
}

/// Authors `commands` into `row` and returns the group and what its plan's `result` names.
fn authored(
    store: &EmbeddedStore,
    row: &str,
    commands: &Value,
    result: &Value,
) -> (Vec<u8>, Value) {
    let executed = store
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
                &json!({ "commands": commands, "result": result }).to_string(),
            )
            .unwrap(),
        )
        .unwrap();
    (executed.update, executed.result)
}

/// A position, element, node or scalar token minted by one field, named by an authoring in
/// another field that holds a container of the same kind, is refused `scopeMismatch` and the
/// authoring lands nothing; the same command naming its own field's token is authored.
#[test]
fn a_position_token_from_another_field_is_refused_at_authoring() {
    use hegel::{generators as gs, TestCase};
    let cases = std::sync::atomic::AtomicUsize::new(0);
    hegel::Hegel::new(|tc: TestCase| {
        let case = cases.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let store = store(&format!("reference_position_scope_{case}.db"));
        let (kind, output) = tc.draw(gs::sampled_from(vec![
            ("sequence", "position"),
            ("sequence", "element"),
            ("text", "scalar"),
            ("tree", "node"),
            ("tree", "position"),
        ]));
        let word: String = tc.draw(gs::text().min_size(1).max_size(6));
        let value = json!({"type": "string", "value": word});
        let insert = |slot: u32| match kind {
            "sequence" => json!({"type": "sequenceInsert", "slot": slot,
                                 "target": {"type": "slot", "slot": 0},
                                 "anchor": {"type": "start"}, "value": value}),
            "text" => json!({"type": "textInsert", "slot": slot,
                             "target": {"type": "slot", "slot": 0},
                             "anchor": {"type": "start"}, "text": word}),
            _ => json!({"type": "treeInsert", "slot": slot,
                        "target": {"type": "slot", "slot": 0},
                        "anchor": {"type": "start"}, "value": value}),
        };
        let mut minting = published(kind).as_array().unwrap().clone();
        minting.push(insert(2));
        let minted = if output == "scalar" {
            json!({"type": "slot", "slot": 2, "output": "scalar", "scalarOffset": 0})
        } else {
            json!({"type": "slot", "slot": 2, "output": output})
        };
        let result = json!({"type": "object", "entries": [
            {"key": "container", "value": {"type": "slot", "slot": 0, "output": "container"}},
            {"key": "token", "value": minted},
        ]});
        let mut held = Vec::new();
        for row in ["list-1", "list-2"] {
            let (update, result) = authored(&store, row, &json!(minting), &result);
            apply(&store, row, update, &format!("mint-{row}")).unwrap();
            held.push(result);
        }
        let reference = |token: &Value| json!({"type": "external", "token": token});
        let naming = |token: &Value| {
            let container = reference(&held[1]["container"]);
            match (kind, output) {
                ("sequence", "position") => json!({"type": "sequenceInsert", "slot": 0,
                    "target": container, "anchor": {"type": "after", "ref": reference(token)},
                    "value": value}),
                ("sequence", _) => json!({"type": "sequenceRetract", "slot": 0,
                    "target": container, "element": reference(token)}),
                ("text", _) => json!({"type": "textInsert", "slot": 0, "target": container,
                    "anchor": {"type": "after", "ref": {"type": "externalScalar", "selector": token}},
                    "text": "x"}),
                (_, "node") => json!({"type": "treeInsert", "slot": 0, "target": container,
                    "parent": reference(token), "anchor": {"type": "start"}, "value": value}),
                _ => json!({"type": "treeInsert", "slot": 0, "target": container,
                    "anchor": {"type": "after", "ref": reference(token)}, "value": value}),
            }
        };
        let before = body(&store, "list-2");
        let refused = store.merge().author().execute(
            MergeFieldAuthorRequest {
                table: "lists".to_owned(),
                row_id: "list-2".to_owned(),
                field: "body".to_owned(),
                kind: MergeFieldKind::Doc,
            },
            MergeAuthorPlan::from_json(
                &json!({"commands": [naming(&held[0]["token"])],
                        "result": {"type": "null"}})
                .to_string(),
            )
            .unwrap(),
        );
        assert!(
            matches!(&refused, Err(StorageError::Token(TokenRefusal::ScopeMismatch))),
            "{kind} {output}: answered {:?}",
            refused.map(|_| ())
        );
        assert_eq!(body(&store, "list-2"), before);
        let (own, _) = authored(
            &store,
            "list-2",
            &json!([naming(&held[1]["token"])]),
            &json!({"type": "null"}),
        );
        apply(&store, "list-2", own, "own-token").unwrap();
    })
    .settings(settings(30))
    .run();
}

/// `row`'s field as the deployment holds it at `epoch`: the checkpoint `bytes`, no tail.
fn installed(row: &str, epoch: i64, bytes: &[u8], cursor: &str) -> RemotePageWrite {
    use sha2::{Digest, Sha256};
    let mut page = pulled(row, &[], cursor);
    let change = &mut page.merge[0];
    change.epoch = epoch;
    change.effects.clear();
    change.accepted_cursor = None;
    change.checkpoint = Some(RemoteMergeCheckpoint {
        hash: hex(&Sha256::digest(bytes)),
        bytes: bytes.to_vec(),
        through_cursor: None,
    });
    page
}

/// One write of `kind`'s own verb into the container `target` names.
fn edit(kind: &str, target: &Value) -> Value {
    let value = json!({"type": "string", "value": "after"});
    match kind {
        "cell" => json!({"type": "cellAssign", "slot": 0, "target": target, "value": value}),
        "count" => json!({"type": "countAdd", "slot": 0, "target": target, "delta": "1"}),
        "set" => json!({"type": "setAdd", "slot": 0, "target": target, "value": value}),
        "map" => json!({"type": "mapAssign", "slot": 0, "target": target, "key": "k",
                        "value": value}),
        "sequence" => json!({"type": "sequenceInsert", "slot": 0, "target": target,
                             "anchor": {"type": "start"}, "value": value}),
        "text" => json!({"type": "textInsert", "slot": 0, "target": target,
                         "anchor": {"type": "start"}, "text": "after"}),
        _ => json!({"type": "treeInsert", "slot": 0, "target": target,
                    "anchor": {"type": "start"}, "value": value}),
    }
}

/// The token this device reads for the container published at the root's `child` key.
fn child(store: &EmbeddedStore, row: &str) -> Value {
    let result = store
        .merge()
        .materialized()
        .read(
            &FieldAt::new("lists", row, "body"),
            MergeMaterializedReadRequest::from_json(
                &json!({"address": {"kind": "map"}, "method": "get", "args": {"key": "child"}})
                    .to_string(),
            )
            .unwrap(),
        )
        .unwrap();
    let entry: Value = serde_json::from_str(&result.into_json()).unwrap();
    entry["value"]["id"].clone()
}

/// A container token a device read before the deployment restored its field into a later epoch
/// is refused `foreignEpoch` once the device installs that epoch, for every container kind and any
/// drawn number of restores, and the authoring lands nothing; the token read again at the restored
/// epoch authors.
#[test]
fn a_token_held_across_a_restore_is_refused_as_a_foreign_epoch() {
    use hegel::{generators as gs, TestCase};
    let cases = std::sync::atomic::AtomicUsize::new(0);
    hegel::Hegel::new(|tc: TestCase| {
        let case = cases.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let kind = tc.draw(gs::sampled_from(vec![
            "cell", "count", "set", "map", "sequence", "text", "tree",
        ]));
        let restores = tc.draw(gs::integers::<i64>().min_value(1).max_value(3));
        let origin = store(&format!("reference_restore_origin_{case}.db"));
        let update = author(&origin, "list-1", &published(kind)).unwrap();
        apply(&origin, "list-1", update, "origin").unwrap();
        let saved = origin
            .merge()
            .materialization()
            .read("lists", "list-1", &[])
            .unwrap()
            .remove(0)
            .bytes;
        let device = store(&format!("reference_restore_device_{case}.db"));
        device
            .remote()
            .page()
            .write(&installed("list-1", 0, &saved, "c0"))
            .unwrap();
        let row = row_ids(&device).remove(0);
        let row = row.as_str();
        let held = child(&device, row);
        for epoch in 1..=restores {
            let rekeyed = merge::checkpoint::Checkpoint::decode(&saved)
                .unwrap()
                .rekey(u64::try_from(epoch).unwrap())
                .unwrap();
            device
                .remote()
                .page()
                .write(&installed("list-1", epoch, &rekeyed, &format!("c{epoch}")))
                .unwrap();
        }
        let before = body(&device, row);
        let refused = author(
            &device,
            row,
            &json!([edit(kind, &json!({"type": "external", "token": held}))]),
        );
        assert!(
            matches!(
                &refused,
                Err(StorageError::Token(TokenRefusal::ForeignEpoch))
            ),
            "{kind} after {restores} restores: answered {:?}",
            refused.map(|_| ())
        );
        assert_eq!(body(&device, row), before);
        let fresh = child(&device, row);
        let update = author(
            &device,
            row,
            &json!([edit(kind, &json!({"type": "external", "token": fresh}))]),
        )
        .unwrap();
        apply(&device, row, update, "fresh").unwrap();
    })
    .settings(settings(28))
    .run();
}

/// The 25 identity bytes of a decoded operation id, `actor:counter:ordinal`.
fn identity(text: &str) -> [u8; 26] {
    let mut parts = text.split(':');
    let actor = parts.next().unwrap();
    let mut out = [0; 26];
    for (at, byte) in out.iter_mut().take(16).enumerate() {
        *byte = u8::from_str_radix(&actor[at * 2..at * 2 + 2], 16).unwrap();
    }
    let counter: u64 = parts.next().unwrap().parse().unwrap();
    out[16..24].copy_from_slice(&counter.to_be_bytes());
    let ordinal: u16 = parts.next().unwrap().parse().unwrap();
    out[24..].copy_from_slice(&ordinal.to_be_bytes());
    out
}

/// What makes a group inadmissible after a valid run of cell and set writes.
#[derive(Clone, Copy, Debug)]
enum Poison {
    Context,
    Dangling,
    Unpublished,
}

/// A group publishing a cell at `list-1`'s `child` and a set at its `members`, authored by
/// `store` and not committed, and the two containers' identities.
fn cell_and_set(store: &EmbeddedStore) -> (Vec<u8>, [u8; 26], [u8; 26]) {
    use merge::protocol::{ContainerKind, Operation};
    let mut setup = published("cell").as_array().unwrap().clone();
    setup.push(json!({"type": "containerCreate", "slot": 2, "kind": "set"}));
    setup.push(
        json!({"type": "mapAssign", "slot": 3, "target": {"type": "root"},
        "key": "members", "value": {"type": "container", "kind": "set",
        "ref": {"type": "slot", "slot": 2, "output": "container"}}}),
    );
    let base = author(store, "list-1", &json!(setup)).unwrap();
    let group = merge::decode_group(&base).unwrap();
    let created = |wanted: ContainerKind| {
        group
            .operations
            .iter()
            .find_map(|operation| match operation {
                Operation::ContainerCreate { id, kind, .. } if *kind == wanted => {
                    Some(identity(id))
                }
                _ => None,
            })
            .unwrap()
    };
    let (cell, set) = (created(ContainerKind::Cell), created(ContainerKind::Set));
    (base, cell, set)
}

/// Drawn cell assignments and set additions and retractions, with what a model of them renders:
/// the cell's last value, and the members added and not retracted after.
fn cell_and_set_writes(
    tc: &hegel::TestCase,
    (cell, set): ([u8; 26], [u8; 26]),
) -> (
    Vec<merge::AuthoredOperation>,
    Value,
    std::collections::BTreeSet<String>,
) {
    use hegel::{generators as gs, tuples};
    use merge::protocol::CanonicalValue;
    use merge::AuthoredOperation as Op;
    let writes = tc.draw(
        gs::vecs(tuples!(
            gs::integers::<u8>().max_value(2),
            gs::integers::<u8>().max_value(3)
        ))
        .min_size(1)
        .max_size(6),
    );
    let mut operations = Vec::new();
    let mut rendered = Value::Null;
    let mut members = std::collections::BTreeSet::new();
    for (verb, byte) in writes {
        let text = format!("v{byte}");
        let value = CanonicalValue::String {
            value: text.clone(),
        };
        operations.push(match verb {
            0 => {
                rendered = Value::from(text);
                Op::CellAssign {
                    container: Some(cell),
                    value,
                }
            }
            1 => {
                members.insert(text);
                Op::SetAdd {
                    container: Some(set),
                    value,
                }
            }
            _ => {
                members.remove(&text);
                Op::SetRetract {
                    container: Some(set),
                    value,
                }
            }
        });
    }
    (operations, rendered, members)
}

/// A group of drawn cell assignments and set additions and retractions, made inadmissible by a
/// drawn poison (a context no clock digests to, a write into a container no group created, or an
/// unpublished container), is refused whole on a forward and on a pull: the cell, the set and
/// every listed effect stand as before. The same writes without the poison land and render as a
/// model of them says.
#[test]
fn a_refused_cell_and_set_group_lands_nothing() {
    use hegel::{generators as gs, TestCase};
    use merge::AuthoredOperation as Op;
    let cases = std::sync::atomic::AtomicUsize::new(0);
    hegel::Hegel::new(|tc: TestCase| {
        let case = cases.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let origin = store(&format!("reference_refused_cell_set_origin_{case}.db"));
        let (base, cell, set) = cell_and_set(&origin);
        let store = store(&format!("reference_refused_cell_set_{case}.db"));
        let (operations, cell_value, members) = cell_and_set_writes(&tc, (cell, set));
        let poison = [Poison::Context, Poison::Dangling, Poison::Unpublished]
            [tc.draw(gs::integers::<usize>().max_value(2))];
        let pull = tc.draw(gs::booleans());
        let held = [base];
        let clean = frame(([0x44; 16], 0), &held, "list-1", &operations);
        let mut poisoned = operations;
        match poison {
            Poison::Dangling => poisoned.push(Op::CountAdd {
                container: Some([0x33; 26]),
                delta: "1".into(),
            }),
            Poison::Unpublished => poisoned.push(Op::ContainerCreate { kind: 0 }),
            Poison::Context => {}
        }
        let mut poisoned = frame(([0x44; 16], 0), &held, "list-1", &poisoned);
        if matches!(poison, Poison::Context) {
            poisoned[merge::Prelude::offset("contextRoot").unwrap()] ^= 0xff;
        }
        let deliver = |update: &[u8], name: &str| -> Result<(), StorageError> {
            if pull {
                store
                    .remote()
                    .page()
                    .write(&pulled("list-1", update, name))
                    .map(drop)
            } else {
                apply(&store, "list-1", update.to_vec(), name).map(drop)
            }
        };
        deliver(&held[0], "c0").unwrap();
        let row = if pull {
            row_ids(&store).remove(0)
        } else {
            "list-1".to_owned()
        };
        let row = row.as_str();
        let at = FieldAt::new("lists", row, "body");
        let effects = || {
            format!(
                "{:?}",
                store
                    .merge()
                    .effect()
                    .list_after(&at, 0, None, 64)
                    .unwrap()
                    .entries
            )
        };
        let before = (body(&store, row), effects());
        assert!(
            matches!(deliver(&poisoned, "c1"), Err(StorageError::Inadmissible(_))),
            "{poison:?} (pull {pull}): the poisoned group was admitted"
        );
        assert_eq!(
            (body(&store, row), effects()),
            before,
            "{poison:?}: a refused group landed"
        );
        deliver(&clean, "c2").unwrap();
        let rendered: Value = serde_json::from_str(&body(&store, row).unwrap()).unwrap();
        assert_eq!(rendered["child"], cell_value, "{rendered}");
        let mut held_members: Vec<String> = rendered["members"]
            .as_array()
            .unwrap()
            .iter()
            .map(|member| member.as_str().unwrap().to_owned())
            .collect();
        held_members.sort();
        assert_eq!(
            held_members,
            members.into_iter().collect::<Vec<_>>(),
            "{rendered}"
        );
    })
    .settings(settings(40))
    .run();
}

/// The partitions of one device store and the deployment's groups for two fields.
struct Partitions {
    store: EmbeddedStore,
    identity: usize,
    /// Each field's groups in the order the deployment appended them.
    hosted: [Vec<Vec<u8>>; 2],
    /// How many of each field's groups each partition has pulled.
    held: [[usize; 2]; 3],
    /// How many times each partition was reset; a reset partition pulls each row under a new
    /// local id, as a device does once its mappings are gone.
    resets: [usize; 3],
}

impl Partitions {
    const IDENTITIES: [&str; 3] = ["unauthenticated", "identity:a", "identity:b"];
    const ROWS: [&str; 2] = ["list-1", "list-2"];

    fn local(&self, row: usize) -> String {
        format!("lists|{:032x}", self.resets[self.identity] * 2 + row + 1)
    }

    fn switch(&mut self, identity: usize) {
        self.identity = identity;
        self.store
            .identity()
            .write(Self::IDENTITIES[identity], None)
            .unwrap();
        for (row, hosted) in Self::ROWS.iter().enumerate() {
            self.store
                .id()
                .write(&IdMapping {
                    table: "lists".to_owned(),
                    local_id: self.local(row),
                    mapping: IdMappingContent::Mapped {
                        convex_id: format!("hosted-{hosted}"),
                    },
                    created_time: 1,
                    updated_time: 1,
                })
                .unwrap();
        }
    }

    fn reset(&mut self) {
        self.store.identity().clear().unwrap();
        self.resets[self.identity] += 1;
        self.held[self.identity] = [0, 0];
        self.switch(self.identity);
    }

    fn write(&mut self, row: usize, key: u8, value: &str) {
        let local = self.local(row);
        let update = author(
            &self.store,
            &local,
            &json!([{
                "type": "mapAssign", "slot": 0, "target": {"type": "root"},
                "key": format!("k{key}"), "value": {"type": "string", "value": value},
            }]),
        )
        .unwrap_or_else(|error| self.failed("authoring", row, &error));
        apply(&self.store, &local, update.clone(), value).unwrap();
        self.hosted[row].push(update);
    }

    fn pull(&mut self, row: usize) {
        while self.held[self.identity][row] < self.hosted[row].len() {
            let at = self.held[self.identity][row];
            let mut page = pulled(Self::ROWS[row], &self.hosted[row][at], &format!("c{at:06}"));
            page.projections[0].local_document_id = Some(self.local(row));
            self.store
                .remote()
                .page()
                .write(&page)
                .unwrap_or_else(|error| self.failed("pulling", row, &error));
            self.held[self.identity][row] = at + 1;
        }
    }

    fn render(&self, row: usize) -> Option<String> {
        self.store
            .merge()
            .value()
            .read(&FieldAt::new("lists", &self.local(row), "body"), &[])
            .unwrap()
            .map(MergeProjectedValue::into_json)
    }

    fn failed(&self, what: &str, row: usize, error: &StorageError) -> ! {
        panic!(
            "{} {what} {}: {error:?}",
            Self::IDENTITIES[self.identity],
            Self::ROWS[row]
        )
    }
}

/// A device's identity partitions are separate replicas of the same hosted fields. Over any drawn
/// run of writes, pulls, resets and switches between signed out and two users, every partition
/// keeps pulling every group the deployment holds, whichever partition authored it, and once each
/// has pulled them all every partition renders every field alike.
#[test]
fn every_identity_partition_keeps_replicating_every_field() {
    use hegel::{generators as gs, tuples, TestCase};
    let cases = std::sync::atomic::AtomicUsize::new(0);
    hegel::Hegel::new(|tc: TestCase| {
        let case = cases.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut device = Partitions {
            store: store(&format!("reference_identity_partitions_{case}.db")),
            identity: 0,
            hosted: [Vec::new(), Vec::new()],
            held: [[0; 2]; 3],
            resets: [0; 3],
        };
        device.switch(0);
        let steps = tc.draw(
            gs::vecs(tuples!(
                gs::integers::<u8>(),
                gs::integers::<u8>(),
                gs::integers::<u8>(),
            ))
            .min_size(1)
            .max_size(16),
        );
        for (step, (action, row, value)) in steps.into_iter().enumerate() {
            let row = usize::from(row % 2);
            match action % 7 {
                0 | 1 => device.switch(usize::from(value % 3)),
                2 | 3 => device.write(row, value % 4, &format!("{}:{step}", device.identity)),
                4 => device.reset(),
                _ => device.pull(row),
            }
        }
        for row in 0..Partitions::ROWS.len() {
            let mut rendered = Vec::new();
            for identity in 0..Partitions::IDENTITIES.len() {
                device.switch(identity);
                device.pull(row);
                rendered.push(device.render(row));
            }
            assert!(
                rendered.windows(2).all(|pair| pair[0] == pair[1]),
                "{} renders differently per partition: {rendered:?}",
                Partitions::ROWS[row]
            );
        }
    })
    .settings(
        hegel::Settings::new()
            .test_cases(80)
            .derandomize(true)
            .database(None),
    )
    .run();
}
