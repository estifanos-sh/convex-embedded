use crate::support;
use storage::FieldAt;

use storage::{
    ColValue, ColumnDef, CommitOptions, DocWrite, MergeFieldDef, MergeOp, RowKey, TableDef,
    TablePlacement, WriteBatch,
};
use storage::{EmbeddedStore, MergeFieldKind, StoreSchema};

fn document_store(path: &std::path::Path, kind: MergeFieldKind) -> EmbeddedStore {
    document_store_as(path, kind, "")
}

fn document_store_as(
    path: &std::path::Path,
    kind: MergeFieldKind,
    identity: &str,
) -> EmbeddedStore {
    let store = EmbeddedStore::open(
        path.to_str().expect("temporary path is UTF-8"),
        "",
        identity,
    )
    .expect("open document store");
    store
        .setup(&StoreSchema {
            hash: "1".repeat(64),
            tables: vec![TableDef {
                search_indexes: Vec::new(),
                name: "issues".to_owned(),
                placement: TablePlacement::Replicated,
                columns: vec![ColumnDef {
                    name: "title".to_owned(),
                    field: None,
                }],
                merge_fields: vec![MergeFieldDef {
                    field: "body".to_owned(),
                    kind,
                    optional: false,
                    projection: None,
                    member: None,
                    shape: None,
                }],
                document: None,
                indexes: Vec::new(),
            }],
        })
        .expect("setup document schema");
    store
}

fn document_input(kind: MergeFieldKind) -> &'static str {
    match kind {
        MergeFieldKind::Text => r#"{"body":"","title":"draft"}"#,
        MergeFieldKind::Count => r#"{"body":0,"title":"draft"}"#,
        MergeFieldKind::Set => r#"{"body":[],"title":"draft"}"#,
        MergeFieldKind::Doc => r#"{"body":{},"title":"draft"}"#,
    }
}

fn document_body(store: &EmbeddedStore, context: &str) -> serde_json::Value {
    storage::json::encode(
        &store
            .doc()
            .read("issues", "row-1")
            .expect(context)
            .expect(context)
            .document()
            .expect(context),
    )["body"]
        .clone()
}

fn splice_batch(fresh: bool) -> WriteBatch {
    let row = RowKey {
        table: "issues".to_owned(),
        document_id: "row-1".to_owned(),
    };
    WriteBatch {
        doc_writes: vec![DocWrite {
            table: "issues".to_owned(),
            id: "row-1".to_owned(),
            data: storage::testkit::data(r#"{"body":"x","title":"draft"}"#),
            cols: vec![("title".to_owned(), ColValue::Text("draft".to_owned()))],
            creation_time: 1.0,
        }],
        merge_ops: vec![MergeOp {
            row: row.clone(),
            field: "body".to_owned(),
            seed: None,
            operation: support::insert_text("start", "x"),
        }],
        fresh_ids: if fresh { vec![row] } else { Vec::new() },
        ..WriteBatch::default()
    }
}

/// A field neither this replica's insert nor a pull disclosed has no canonical lineage, and a
/// group written there would name no field every deployment admits: the commit refuses it
/// before anything lands.
#[test]
fn a_commit_on_a_field_whose_lineage_is_pending_is_refused_and_lands_nothing() {
    let path = storage::testkit::Scratch::path("merge_lineage_pending.db");
    let store = document_store(&path, MergeFieldKind::Text);
    let refused = store
        .doc()
        .commit(splice_batch(false), &CommitOptions::default());
    assert!(
        matches!(
            &refused,
            Err(error @ storage::StorageError::LineagePending(_))
                if error.code() == "EMBEDDED_LINEAGE_PENDING"
        ),
        "{refused:?}",
    );
    assert_eq!(store.doc().read("issues", "row-1").expect("read"), None);
    assert!(!store
        .merge()
        .field(FieldAt::new("issues", "row-1", "body"))
        .has_pending()
        .expect("read the field"));
}

/// The frames of `committed`'s one merge effect all name `lineage`.
fn names(committed: &storage::CommitResult, lineage: [u8; 32]) -> bool {
    let at = merge::Prelude::offset("fieldLineage").expect("a lineage part");
    let payload = &committed.merge_ops[0].payload;
    merge::Update::decode(payload)
        .expect("an update")
        .frames()
        .iter()
        .all(|frame| frame[at..at + 32] == lineage)
}

/// A replica knows the lineage of every row it inserts itself. An insert its mutation carries is
/// the provisional key the deployment derives from that mutation, and an insert no mutation
/// carries is never pushed, so the replica's own key for it names no field but that one.
#[test]
fn a_replica_writes_the_field_of_a_row_it_inserted_under_that_insert_s_lineage() {
    let path = storage::testkit::Scratch::path("merge_lineage_inserted.db");
    let store = document_store(&path, MergeFieldKind::Text);
    let pushed = store
        .doc()
        .commit(splice_batch(true), &support::inserting("m-1"))
        .expect("an insert its mutation carries");
    let provisional = merge::checkpoint::FieldLineage::from_insert_provenance(
        &merge::checkpoint::unauthenticated_identity_key(),
        "m-1",
        0,
        "issues",
        "body",
    )
    .expect("provenance")
    .key();
    assert!(names(&pushed, provisional));

    let path = storage::testkit::Scratch::path("merge_lineage_local.db");
    let store = document_store(&path, MergeFieldKind::Text);
    let local = store
        .doc()
        .commit(splice_batch(true), &CommitOptions::default())
        .expect("an insert no mutation carries");
    assert!(!names(&local, [0; 32]));
    assert!(!names(&local, provisional));
}

fn document_target(hash: char, kind: MergeFieldKind) -> StoreSchema {
    StoreSchema {
        hash: hash.to_string().repeat(64),
        tables: vec![TableDef {
            search_indexes: Vec::new(),
            name: "issues".to_owned(),
            placement: TablePlacement::Replicated,
            columns: vec![ColumnDef {
                name: "title".to_owned(),
                field: None,
            }],
            merge_fields: vec![MergeFieldDef {
                field: "body".to_owned(),
                kind,
                optional: false,
                projection: None,
                member: None,
                shape: None,
            }],
            document: None,
            indexes: Vec::new(),
        }],
    }
}

fn seed_text_document(store: &EmbeddedStore) {
    let row = RowKey {
        table: "issues".to_owned(),
        document_id: "row-1".to_owned(),
    };
    store
        .doc()
        .commit(
            WriteBatch {
                doc_writes: vec![DocWrite {
                    table: "issues".to_owned(),
                    id: "row-1".to_owned(),
                    data: storage::testkit::data(document_input(MergeFieldKind::Text)),
                    cols: vec![("title".to_owned(), ColValue::Text("draft".to_owned()))],
                    creation_time: 1.0,
                }],
                merge_ops: vec![MergeOp {
                    row: row.clone(),
                    field: "body".to_owned(),
                    seed: None,
                    operation: support::insert_text("start", "history"),
                }],
                fresh_ids: vec![row],
                ..WriteBatch::default()
            },
            &support::inserting("m-seed"),
        )
        .expect("commit seed document");
}

/// The finalize reset deliberately leaves the merge repository standing, so the copy it rewinds
/// replays over rows that already exist. Every copy write must therefore be an idempotent upsert.
#[test]
fn a_rewound_candidate_copy_replays_over_the_repository_the_reset_left_standing() {
    let path = storage::testkit::Scratch::path("merge_replayed_copy.db");
    let store = document_store(&path, MergeFieldKind::Text);
    seed_text_document(&store);
    let source_effects = store
        .merge()
        .effect()
        .list_after(&FieldAt::new("issues", "row-1", "body"), None, 8)
        .map(|page| page.entries)
        .expect("read source effects");
    assert_eq!(source_effects.len(), 1);
    let target = document_target('2', MergeFieldKind::Text);
    let candidate = store
        .migration()
        .prepare(&target)
        .expect("prepare candidate");
    let generation = candidate.candidate_generation;
    while !store
        .migration()
        .copy()
        .step(generation)
        .expect("copy")
        .done
    {}
    store
        .migration()
        .policy()
        .write(
            generation,
            r#"{"collectComplete":true,"thresholds":[],"cursor":null}"#,
        )
        .expect("queue policy");
    store
        .migration()
        .finalize(&target, generation)
        .expect("finalize prepare");

    // A process that dies between finalization and cutover reopens here: the resume path resets the
    // candidate projection again and the driver replays every copy phase from the start.
    let resumed = store
        .migration()
        .prepare(&target)
        .expect("resume candidate");
    assert!(resumed.resumed);
    assert_eq!(resumed.candidate_generation, generation);
    while !store
        .migration()
        .copy()
        .step(generation)
        .expect("replayed copy")
        .done
    {}

    store
        .migration()
        .bind(&target, generation)
        .expect("bind candidate");
    while !store
        .migration()
        .materialize()
        .step(generation)
        .expect("materialize")
        .done
    {}
    let copied = store
        .merge()
        .effect()
        .list_after(&FieldAt::new("issues", "row-1", "body"), None, 8)
        .map(|page| page.entries)
        .expect("read replayed effects");
    store.migration().unbind().expect("unbind candidate");
    assert_eq!(copied, source_effects);
}

/// A merge field's kind is part of its durable identity. The copy refuses the change before anything
/// is published, naming the row and both kinds, instead of carrying state a later read cannot
/// interpret.
#[test]
fn a_merge_kind_change_refuses_the_candidate_copy_and_preserves_the_active_store() {
    let path = storage::testkit::Scratch::path("merge_kind_change.db");
    let store = document_store(&path, MergeFieldKind::Text);
    seed_text_document(&store);
    let target = document_target('3', MergeFieldKind::Doc);
    let candidate = store
        .migration()
        .prepare(&target)
        .expect("prepare candidate");
    let generation = candidate.candidate_generation;
    let error = loop {
        match store.migration().copy().step(generation) {
            Ok(step) => assert!(!step.done, "the copy accepted a merge field kind change"),
            Err(error) => break error.to_string(),
        }
    };

    for expected in [
        "issues.body",
        "row-1",
        "text",
        "doc",
        &format!("generation {generation}"),
        "new field name",
    ] {
        assert!(error.contains(expected), "{error} omits {expected}");
    }
    assert_eq!(document_body(&store, "preserved active body"), "history");
}

/// The row's plain `title` becomes a text field by a migration: it has no history yet.
fn gain_title(store: &EmbeddedStore) {
    let mut target = document_target('4', MergeFieldKind::Text);
    target.tables[0].merge_fields.push(MergeFieldDef {
        field: "title".to_owned(),
        kind: MergeFieldKind::Text,
        optional: false,
        projection: None,
        member: None,
        shape: None,
    });
    let candidate = support::prepare_migration(store, &target).expect("copy candidate");
    let generation = candidate.candidate_generation;
    store
        .migration()
        .policy()
        .write(
            generation,
            r#"{"collectComplete":true,"thresholds":[],"cursor":null}"#,
        )
        .expect("queue policy");
    store
        .migration()
        .finalize(&target, generation)
        .expect("finalize prepare");
    store
        .migration()
        .bind(&target, generation)
        .expect("bind candidate");
    while !store
        .migration()
        .materialize()
        .step(generation)
        .expect("materialize")
        .done
    {}
    store.migration().unbind().expect("unbind candidate");
    store
        .migration()
        .cutover(&target, generation)
        .expect("cut over");
}

/// A field that gains merge status has no causal state to reinterpret, so the copy must carry the
/// migration through rather than treat it as the kind change it superficially resembles.
#[test]
fn a_plain_field_that_becomes_a_merge_field_migrates_without_refusing_the_copy() {
    let path = storage::testkit::Scratch::path("merge_seeded_kind.db");
    let store = document_store(&path, MergeFieldKind::Text);
    seed_text_document(&store);
    let source_effects = store
        .merge()
        .effect()
        .list_after(&FieldAt::new("issues", "row-1", "body"), None, 8)
        .map(|page| page.entries)
        .expect("read source effects");
    assert_eq!(source_effects.len(), 1);
    gain_title(&store);

    // The field that kept its kind kept its history; the field that gained merge status starts with
    // none, which is what lets its first edit seed from the row's stored plain value.
    assert_eq!(
        store
            .merge()
            .effect()
            .list_after(&FieldAt::new("issues", "row-1", "body"), None, 8)
            .map(|page| page.entries)
            .expect("read migrated effects"),
        source_effects
    );
    assert!(store
        .merge()
        .manifest()
        .read(&FieldAt::new("issues", "row-1", "title"))
        .expect("read title manifest")
        .is_none());
}

/// Refusing a kind change is only tolerable because declaring the field under a different name is a
/// migration that goes through. The abandoned field's state is retained, not discarded: it stays
/// dormant in the new generation, so a later release can declare it again and reclaim it.
#[test]
fn a_merge_field_the_target_stops_declaring_migrates_and_keeps_its_state_dormant() {
    let path = storage::testkit::Scratch::path("merge_dormant.db");
    let store = document_store(&path, MergeFieldKind::Text);
    seed_text_document(&store);
    let source_effects = store
        .merge()
        .effect()
        .list_after(&FieldAt::new("issues", "row-1", "body"), None, 8)
        .map(|page| page.entries)
        .expect("read source effects");
    assert_eq!(source_effects.len(), 1);
    let source_manifest = store
        .merge()
        .manifest()
        .read(&FieldAt::new("issues", "row-1", "body"))
        .expect("read source manifest")
        .expect("source manifest is present");

    // `body: e.text()` is replaced by `note: e.doc()` under a new name, exactly the remedy the
    // kind-change refusal names.
    let mut target = document_target('5', MergeFieldKind::Text);
    target.tables[0].merge_fields = vec![MergeFieldDef {
        field: "note".to_owned(),
        kind: MergeFieldKind::Doc,
        optional: false,
        projection: None,
        member: None,
        shape: None,
    }];
    let candidate = support::prepare_migration(&store, &target).expect("copy candidate");
    let generation = candidate.candidate_generation;
    store
        .migration()
        .policy()
        .write(
            generation,
            r#"{"collectComplete":true,"thresholds":[],"cursor":null}"#,
        )
        .expect("queue policy");
    store
        .migration()
        .finalize(&target, generation)
        .expect("finalize prepare");
    store
        .migration()
        .bind(&target, generation)
        .expect("bind candidate");
    while !store
        .migration()
        .materialize()
        .step(generation)
        .expect("materialize")
        .done
    {}
    store.migration().unbind().expect("unbind candidate");
    store
        .migration()
        .cutover(&target, generation)
        .expect("cut over");

    assert_eq!(
        store
            .merge()
            .manifest()
            .read(&FieldAt::new("issues", "row-1", "body"))
            .expect("read dormant manifest"),
        Some(source_manifest)
    );
    assert_eq!(
        store
            .merge()
            .effect()
            .list_after(&FieldAt::new("issues", "row-1", "body"), None, 8)
            .map(|page| page.entries)
            .expect("read dormant effects"),
        source_effects
    );
}

/// A cold first pull writes its rows through a batched seed path. That path must strip declared
/// merge fields exactly like every other durable write: a server row's plain value for a merge field
/// is not that field's causal state, and surfacing it makes the app edit content the merge does not
/// have.
#[test]
fn a_cold_pull_seed_does_not_leave_plain_values_in_a_merge_field() {
    use storage::{AuthoritativeRow, RemoteMember, RemotePageWrite};

    let path = storage::testkit::Scratch::path("cold_seed.db");
    let store = document_store(&path, MergeFieldKind::Text);

    // The seed path engages only on a cold store and only above its batch floor.
    let count = 64;
    let members = (0..count)
        .map(|ordinal| RemoteMember {
            table: "issues".to_owned(),
            server_document_id: format!("srv-{ordinal}"),
        })
        .collect::<Vec<_>>();
    let projections = (0..count)
        .map(|ordinal| AuthoritativeRow {
            table: "issues".to_owned(),
            local_document_id: None,
            server_document_id: format!("srv-{ordinal}"),
            plain_hash: format!("plain:{ordinal}"),
            projection_hash: format!("projection:{ordinal}"),
            current_root_id: None,
            current_node_id: None,
            row: Some(format!(
                r#"{{"_id":"srv-{ordinal}","_creationTime":1,"title":"draft","body":"stale plain"}}"#
            )),
            logical_clock: Some(1.0),
            received_time: 1,
        })
        .collect::<Vec<_>>();

    store
        .remote()
        .page()
        .write(&RemotePageWrite {
            subscription: "issues:list".to_owned(),
            members,
            projections,
            merge: vec![],
            blobs: vec![],
            received_time: 1,
            result: None,
        })
        .expect("cold pull seed");

    let mappings = store
        .id()
        .page("issues", None, usize::MAX)
        .expect("read id mappings");
    let local_id = mappings
        .iter()
        .find(|mapping| mapping.convex_id() == Some("srv-0"))
        .map(|mapping| mapping.local_id.clone())
        .expect("seeded row has a local id");
    let row = store
        .doc()
        .read("issues", &local_id)
        .expect("read seeded row")
        .expect("seeded row is present")
        .document()
        .unwrap();
    let value = storage::json::encode(&row);
    let row = storage::testkit::text(&row);
    assert_eq!(
        value["title"], "draft",
        "a plain column must survive the seed"
    );
    assert_eq!(
        value["body"], "",
        "the merge field kept a plain value from the cold pull seed: {row}"
    );
}

const PULLED: &str = "j575pnjjhzf95ze91djp5v26b188xreb";

/// A page disclosing the pulled row and `effects` on its body, the source's history.
fn pulled_page(effects: Vec<storage::RemoteMergeEffect>) -> storage::RemotePageWrite {
    storage::RemotePageWrite {
        subscription: "issues:merge:{}".to_owned(),
        members: vec![storage::RemoteMember {
            table: "issues".to_owned(),
            server_document_id: PULLED.to_owned(),
        }],
        projections: vec![storage::AuthoritativeRow {
            table: "issues".to_owned(),
            local_document_id: None,
            server_document_id: PULLED.to_owned(),
            plain_hash: "plain".to_owned(),
            projection_hash: "projection".to_owned(),
            current_root_id: None,
            current_node_id: None,
            row: Some(format!(
                r#"{{"_id":"{PULLED}","_creationTime":1,"title":"remote","body":""}}"#
            )),
            logical_clock: Some(1.0),
            received_time: 10,
        }],
        merge: vec![storage::RemoteMergeChange {
            table: "issues".to_owned(),
            document_id: PULLED.to_owned(),
            field: "body".to_owned(),
            kind: MergeFieldKind::Text,
            lineage: [0x1c; 32],
            checkpoint: None,
            effects,
            accepted_cursor: None,
            lazy: false,
        }],
        blobs: Vec::new(),
        received_time: 10,
        result: None,
    }
}

/// A store that pulled the row, and the row's local id there.
fn pulled_store(name: &str) -> (EmbeddedStore, String) {
    let store = document_store_as(
        &storage::testkit::Scratch::path(name),
        MergeFieldKind::Text,
        name,
    );
    store
        .remote()
        .page()
        .write(&pulled_page(Vec::new()))
        .expect("the row");
    let local_id = store
        .id()
        .local()
        .read("issues", PULLED)
        .expect("mapping")
        .expect("the pulled row");
    (store, local_id)
}

fn keystroke(
    store: &EmbeddedStore,
    local_id: &str,
    index: usize,
    insert: &str,
) -> storage::MergeWireOp {
    store
        .doc()
        .commit(
            WriteBatch {
                merge_ops: vec![MergeOp {
                    row: RowKey {
                        table: "issues".to_owned(),
                        document_id: local_id.to_owned(),
                    },
                    field: "body".to_owned(),
                    seed: None,
                    operation: support::splice(
                        store,
                        &storage::FieldAt::new("issues", local_id, "body"),
                        index,
                        0,
                        insert,
                    ),
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .expect("keystroke")
        .merge_ops
        .into_iter()
        .next()
        .expect("one merge op")
}

/// Law: a replica's accepted frontier is the frontier of the groups the deployment accepted,
/// whatever it holds pending: a replica with more pending groups on a pulled field than one index
/// batch reads holds, after a pull, the accepted frontier of a replica that pulled the same groups
/// and authored none.
#[test]
fn a_pulled_field_s_accepted_frontier_names_none_of_its_pending_groups() {
    const PENDING: usize = 150;
    let (source, source_id) = pulled_store("accepted_source.db");
    let accepted: Vec<storage::RemoteMergeEffect> = (0..3)
        .map(|index| {
            let effect = keystroke(&source, &source_id, index, "x");
            storage::RemoteMergeEffect {
                learned: None,
                effect_id: effect.effect_id,
                cursor: format!("cursor:{index:08}"),
                payload: effect.payload,
                hash: effect.hash,
            }
        })
        .collect();
    let (device, device_id) = pulled_store("accepted_device.db");
    let (observer, observer_id) = pulled_store("accepted_observer.db");
    for store in [&device, &observer] {
        store
            .remote()
            .page()
            .write(&pulled_page(accepted[..2].to_vec()))
            .expect("accepted groups");
    }
    for index in 0..PENDING {
        keystroke(&device, &device_id, index, "y");
    }
    for store in [&device, &observer] {
        store
            .remote()
            .page()
            .write(&pulled_page(accepted[2..].to_vec()))
            .expect("one more accepted group");
    }
    let manifest = |store: &EmbeddedStore, id: &str| {
        store
            .merge()
            .manifest()
            .read(&FieldAt::new("issues", id, "body"))
            .expect("read the manifest")
            .expect("the pulled field")
    };
    let held = manifest(&device, &device_id);
    let clean = manifest(&observer, &observer_id);
    assert!(device
        .merge()
        .field(FieldAt::new("issues", &device_id, "body"))
        .has_pending()
        .expect("has pending"));
    assert_eq!(clean.accepted_frontier, clean.frontier);
    assert_ne!(held.frontier, held.accepted_frontier);
    assert_eq!(
        held.accepted_frontier, clean.accepted_frontier,
        "the accepted frontier names a pending group"
    );
}

/// `issues` whose `title` is plain, or a text field once `merge` is set.
fn titled(hash: char, merge: bool) -> StoreSchema {
    StoreSchema {
        hash: hash.to_string().repeat(64),
        tables: vec![TableDef {
            search_indexes: Vec::new(),
            name: "issues".to_owned(),
            placement: TablePlacement::Replicated,
            columns: Vec::new(),
            merge_fields: if merge {
                vec![MergeFieldDef {
                    field: "title".to_owned(),
                    kind: MergeFieldKind::Text,
                    optional: false,
                    projection: None,
                    member: None,
                    shape: None,
                }]
            } else {
                Vec::new()
            },
            document: None,
            indexes: Vec::new(),
        }],
    }
}

/// A row pulled with a plain `title`, and its local id.
fn pulled_title(store: &EmbeddedStore) -> String {
    store
        .remote()
        .page()
        .write(&storage::RemotePageWrite {
            subscription: "issues:list".to_owned(),
            members: vec![storage::RemoteMember {
                table: "issues".to_owned(),
                server_document_id: PULLED.to_owned(),
            }],
            projections: vec![storage::AuthoritativeRow {
                table: "issues".to_owned(),
                local_document_id: None,
                server_document_id: PULLED.to_owned(),
                plain_hash: "plain".to_owned(),
                projection_hash: "projection".to_owned(),
                current_root_id: None,
                current_node_id: None,
                row: Some(format!(
                    r#"{{"_id":"{PULLED}","_creationTime":1,"title":"draft"}}"#
                )),
                logical_clock: Some(1.0),
                received_time: 10,
            }],
            merge: Vec::new(),
            blobs: Vec::new(),
            received_time: 10,
            result: None,
        })
        .expect("the row");
    store
        .id()
        .local()
        .read("issues", PULLED)
        .expect("mapping")
        .expect("the pulled row")
}

/// A field that gained merge status reads as its row's plain value before its first edit, so an
/// edit locates a scalar of that value and anchors on it: the commit seeds the field first.
#[test]
fn a_field_that_gained_merge_status_locates_its_seed_and_an_edit_anchors_on_it() {
    let path = storage::testkit::Scratch::path("merge_seed_locate.db");
    let store =
        EmbeddedStore::open(path.to_str().expect("temporary path is UTF-8"), "", "").expect("open");
    store.setup(&titled('5', false)).expect("plain schema");
    let local_id = pulled_title(&store);
    let row = RowKey {
        table: "issues".to_owned(),
        document_id: local_id.clone(),
    };
    let target = titled('6', true);
    let candidate = support::prepare_migration(&store, &target).expect("copy candidate");
    support::complete_empty_queue_policy(&store, candidate.candidate_generation);
    support::cutover_migration(&store, &target, candidate.candidate_generation).expect("cut over");

    let at = FieldAt::new("issues", &local_id, "title");
    assert!(store
        .merge()
        .manifest()
        .read(&at)
        .expect("manifest")
        .is_none());
    let located: serde_json::Value = serde_json::from_str(
        &store
            .merge()
            .materialized()
            .read(
                &at,
                storage::MergeMaterializedReadRequest::from_json(
                    &serde_json::json!({
                        "address": {"kind": "text", "ref": null},
                        "method": "locate",
                        "args": {"index": "4"},
                    })
                    .to_string(),
                )
                .expect("a locate request"),
            )
            .expect("the seed is read before any edit")
            .into_json(),
    )
    .expect("json");
    assert_eq!(located["value"], "t");
    assert!(store
        .merge()
        .manifest()
        .read(&at)
        .expect("manifest")
        .is_none());
    let selector = serde_json::json!({
        "operationId": located["id"]["operationId"],
        "scalarOffset": located["id"]["scalarOffset"],
    });
    store
        .doc()
        .commit(
            WriteBatch {
                merge_ops: vec![MergeOp {
                    row,
                    field: "title".to_owned(),
                    seed: None,
                    operation: storage::MergeOperation::Plan {
                        plan: serde_json::json!({
                            "commands": [{
                                "type": "textInsert", "slot": 0, "target": {"type": "root"},
                                "anchor": {"type": "after", "ref": {"type": "externalScalar", "selector": selector}},
                                "text": "s",
                            }],
                            "result": {"type": "null"},
                        })
                        .to_string(),
                        group: None,
                    },
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .expect("an edit anchored on the seed commits");
    let row = support::read_doc(&store, "issues", &local_id).expect("row");
    assert_eq!(row["title"], "drafts");
}

/// An effect carrying `frame`, with what a replica on a state image learns beside it.
fn carried(index: usize, frame: &[u8], learned: Option<Vec<u8>>) -> storage::RemoteMergeEffect {
    use sha2::Digest;
    storage::RemoteMergeEffect {
        learned,
        effect_id: format!("effect:{index}"),
        cursor: format!("cursor:{index:08}"),
        payload: frame.to_vec(),
        hash: merge::bytes::hex(&sha2::Sha256::digest(frame)),
    }
}

fn pulled_body(store: &EmbeddedStore) -> serde_json::Value {
    let local_id = store
        .id()
        .local()
        .read("issues", PULLED)
        .expect("mapping")
        .expect("the pulled row");
    storage::json::encode(
        &store
            .doc()
            .read("issues", &local_id)
            .expect("the row reads")
            .expect("the row is held")
            .document()
            .expect("a document"),
    )["body"]
        .clone()
}

/// A pulled checkpoint of `bytes`, folded through the effect at `through`.
fn pulled_checkpoint(bytes: Vec<u8>, through: Option<usize>) -> storage::RemoteMergeCheckpoint {
    use sha2::Digest;
    storage::RemoteMergeCheckpoint {
        hash: merge::bytes::hex(&sha2::Sha256::digest(&bytes)),
        bytes,
        through_cursor: through.map(|at| format!("cursor:{at:08}")),
    }
}

/// The pulled field's manifest version.
fn pulled_version(store: &EmbeddedStore) -> i64 {
    let local_id = store
        .id()
        .local()
        .read("issues", PULLED)
        .expect("mapping")
        .expect("the pulled row");
    store
        .merge()
        .manifest()
        .read(&FieldAt::new("issues", &local_id, "body"))
        .expect("the manifest reads")
        .expect("the field has a manifest")
        .version
}

/// `page` with a foreign image, bytes that are no image, and a tail frame of another lineage,
/// each refused by `store`.
fn assert_refused(store: &EmbeddedStore, page: &storage::RemotePageWrite, image: &[u8]) {
    for (bytes, lineage) in [(image.to_vec(), [0x1d; 32]), (vec![0x03, 1, 2], [0x1c; 32])] {
        let mut refused = page.clone();
        refused.merge[0].checkpoint = Some(pulled_checkpoint(bytes, None));
        refused.merge[0].lineage = lineage;
        refused.merge[0].effects.clear();
        assert!(
            store.remote().page().write(&refused).is_err(),
            "a foreign or malformed image landed"
        );
    }
    if let Some(effect) = page.merge[0].effects.first() {
        let mut refused = page.clone();
        refused.merge[0].checkpoint = None;
        refused.merge[0].lineage = [0x1d; 32];
        refused.merge[0].effects = vec![effect.clone()];
        assert!(
            store.remote().page().write(&refused).is_err(),
            "a tail frame of another lineage landed"
        );
    }
}

/// The text engine of `frames`, scoped to the pulled field's lineage.
fn pulled_engine(frames: &[Vec<u8>]) -> merge::Engine {
    let mut engine = merge::Engine::new(&[merge::protocol::Container {
        id: String::new(),
        kind: merge::protocol::ContainerKind::Text,
    }])
    .expect("an empty field")
    .scoped([0x1c; 32]);
    for frame in frames {
        engine
            .deliver(&merge::decode_group(frame).expect("an authored frame decodes"))
            .expect("a group delivers");
    }
    engine
}

/// Law: a pull that carries a state image stands the field on it, and the tail past its cut lands
/// on top once each frame's learned section is admitted beside it: the field reads as a replica
/// that pulled the whole history as effects, and again once the store reopens. A pulled image or
/// tail frame that names another lineage is `foreignField`, and bytes that are no image are
/// refused and land nothing. A later image restores the held field and moves its version.
#[test]
fn a_pulled_state_image_and_its_tail_read_as_the_history() {
    let mut case = 0;
    hegel::Hegel::new(|tc: hegel::TestCase| {
        case += 1;
        let frames = support::history::text(&tc, [0x1c; 32]);
        let cut = tc.draw(hegel::generators::integers::<usize>().max_value(frames.len()));
        let whole = pulled_engine(&frames);
        let carried_frames: Vec<&[u8]> = frames[..cut].iter().map(Vec::as_slice).collect();
        let image = pulled_engine(&frames[..cut]).image(&carried_frames, false);
        let replayed = document_store_as(
            &storage::testkit::Scratch::path(&format!("image-replayed-{case}.db")),
            MergeFieldKind::Text,
            "replayed",
        );
        let effects = frames
            .iter()
            .enumerate()
            .map(|(at, frame)| carried(at, frame, None))
            .collect();
        replayed
            .remote()
            .page()
            .write(&pulled_page(effects))
            .expect("the whole history pulls");
        let path = storage::testkit::Scratch::path(&format!("image-installed-{case}.db"));
        let installed = document_store_as(&path, MergeFieldKind::Text, "installed");
        let tail = frames[cut..]
            .iter()
            .enumerate()
            .map(|(at, frame)| {
                let group = merge::decode_group(frame).expect("an authored frame decodes");
                carried(cut + at, frame, Some(whole.learned_for(&group)))
            })
            .collect();
        let mut page = pulled_page(tail);
        page.merge[0].checkpoint = Some(pulled_checkpoint(image.clone(), cut.checked_sub(1)));
        assert_refused(&installed, &page, &image);
        installed
            .remote()
            .page()
            .write(&page)
            .expect("the image and its tail pull");
        assert_eq!(pulled_body(&installed), pulled_body(&replayed));
        let before = pulled_version(&installed);
        let carried_whole: Vec<&[u8]> = frames.iter().map(Vec::as_slice).collect();
        let fresh = cut < frames.len();
        let mut restored = pulled_page(Vec::new());
        if fresh {
            restored.merge[0].checkpoint = Some(pulled_checkpoint(
                whole.image(&carried_whole, true),
                frames.len().checked_sub(1),
            ));
        }
        installed
            .remote()
            .page()
            .write(&restored)
            .expect("a newer image restores a held field");
        assert_eq!(
            pulled_version(&installed) > before,
            fresh,
            "a restore onto a newer image moves the field's version, and only then"
        );
        assert_eq!(pulled_body(&installed), pulled_body(&replayed));
        drop(installed);
        let reopened = document_store_as(&path, MergeFieldKind::Text, "installed");
        assert_eq!(pulled_body(&reopened), pulled_body(&replayed));
    })
    .settings(support::settings(40))
    .run();
}

/// Law: a page member the device holds without an id mapping is adopted from the projection the
/// page carries for it, and the mapping is back; a page that discloses the member without its row
/// is a desync, never a silent adoption.
#[test]
fn a_page_member_without_a_mapping_is_adopted_from_its_carried_row() {
    let (store, local_id) = pulled_store("adopt_unmapped.db");
    storage::testkit::id_mapping_set(&store, "issues", &local_id, None).expect("drop the mapping");
    let mut bare = pulled_page(Vec::new());
    bare.subscription = "issues:bare".to_owned();
    bare.projections.clear();
    bare.merge.clear();
    assert!(
        store.remote().page().write(&bare).is_err(),
        "a member without its row was adopted"
    );
    let mut adopting = pulled_page(Vec::new());
    adopting.subscription = "issues:adopt".to_owned();
    adopting.merge.clear();
    store
        .remote()
        .page()
        .write(&adopting)
        .expect("the member is adopted from its carried row");
    assert!(
        store
            .id()
            .local()
            .read("issues", PULLED)
            .expect("mapping")
            .is_some(),
        "the adopted member has no mapping"
    );
    assert_eq!(pulled_body(&store), serde_json::json!(""));
}
