use crate::support;
use std::sync::Arc;

use sha2::{Digest, Sha256};
use storage::*;
use support::*;

fn schema() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        setup_hash: String::new(),
        tables: vec![TableDef {
            name: "issues".into(),
            placement: TablePlacement::Replicated,
            local_fields: vec![],
            columns: vec![],
            merge_fields: vec![
                MergeFieldDef {
                    field: "body".into(),
                    kind: MergeFieldKind::Text,
                    optional: false,
                    projection: None,
                    paged: false,
                    member: None,
                },
                MergeFieldDef {
                    field: "notes".into(),
                    kind: MergeFieldKind::Text,
                    optional: false,
                    projection: None,
                    paged: false,
                    member: None,
                },
            ],
            document: None,
            indexes: vec![],
        }],
    }
}

fn store(name: &str) -> EmbeddedStore {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path(name).to_str().unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    store
}

fn splice(field: &str, row: &str, index: i64, insert: &str) -> MergeOp {
    MergeOp {
        row: RowKey {
            table: "issues".into(),
            document_id: row.into(),
        },
        field: field.into(),
        seed: None,
        operation: MergeOperation::TextSplice {
            index,
            delete: 0,
            insert: insert.into(),
        },
    }
}

/// The canonical lineage of `row`'s body: the deployment projected the row, so its final key.
fn lineage(row: &str) -> [u8; 32] {
    merge::checkpoint::FieldLineage::Final {
        table: "issues".into(),
        hosted_row_id: format!("server-{row}"),
        field: "body".into(),
    }
    .key()
}

/// A row the deployment projected, so a restore has the durable provenance it requires; with a
/// checkpoint, its body arrives as canonical history.
fn pulled(store: &EmbeddedStore, row: &str, checkpoint: Option<&RemoteMergeCheckpoint>) -> String {
    pull(store, row, checkpoint, &[]).unwrap();
    let page = store
        .doc()
        .page()
        .read(&ReadSpec {
            table: "issues".into(),
            ..ReadSpec::default()
        })
        .unwrap();
    parse_docs(&page)[0]["_id"].as_str().unwrap().to_owned()
}

fn pull(
    store: &EmbeddedStore,
    row: &str,
    checkpoint: Option<&RemoteMergeCheckpoint>,
    effects: &[RemoteMergeEffect],
) -> Result<RemotePageWriteResult, StorageError> {
    store.remote().page().write(&RemotePageWrite {
        subscription: format!(r#"issues:merge:{{"row":"{row}"}}"#),
        members: vec![RemoteMember {
            table: "issues".into(),
            server_document_id: format!("server-{row}"),
        }],
        projections: vec![AuthoritativeRow {
            table: "issues".into(),
            local_document_id: None,
            server_document_id: format!("server-{row}"),
            plain_hash: format!("plain:{row}"),
            projection_hash: format!("projection:{row}"),
            current_root_id: None,
            current_node_id: None,
            row: Some(format!(
                r#"{{"_id":"server-{row}","_creationTime":1,"body":"","notes":""}}"#
            )),
            logical_clock: Some(1.0),
            received_time: 10,
        }],
        merge: checkpoint
            .map(|checkpoint| RemoteMergeChange {
                table: "issues".into(),
                document_id: format!("server-{row}"),
                field: "body".into(),
                kind: MergeFieldKind::Text,
                epoch: 1,
                lineage: lineage(row),
                checkpoint: Some(checkpoint.clone()),
                effects: effects.to_vec(),
                accepted_cursor: None,
                lazy: false,
            })
            .into_iter()
            .collect(),
        blobs: Vec::new(),
        cursor: Some(format!("cursor:{row}")),
        received_time: 10,
        result: None,
    })
}

/// What a deployment would fold a body of `text` to at epoch 1: another store's materialization
/// of it, carried into that epoch.
fn store_named_origin() -> EmbeddedStore {
    let origin = store("recovery_origin.db");
    create(&origin, "o");
    origin
}

fn folded(text: &str) -> RemoteMergeCheckpoint {
    let origin = store_named_origin();
    write(&origin, vec![splice("body", "o", 0, text)]);
    let body = origin
        .merge()
        .materialization()
        .read("issues", "o", &[])
        .unwrap()
        .into_iter()
        .find(|value| value.field == "body")
        .unwrap();
    let bytes = storage::testkit::relineage(
        &merge::checkpoint::Checkpoint::decode(&body.bytes)
            .unwrap()
            .rekey(1)
            .unwrap(),
        lineage("a"),
    );
    RemoteMergeCheckpoint {
        hash: merge::bytes::hex(&Sha256::digest(&bytes)),
        bytes,
        through_cursor: None,
    }
}

fn create(store: &EmbeddedStore, row: &str) {
    store
        .doc()
        .commit(
            WriteBatch {
                doc_writes: vec![DocWrite {
                    table: "issues".into(),
                    id: row.into(),
                    data: "{}".into(),
                    cols: vec![],
                    creation_time: store.clock().read().unwrap(),
                }],
                fresh_ids: vec![RowKey {
                    table: "issues".into(),
                    document_id: row.into(),
                }],
                ..WriteBatch::default()
            },
            &inserting(format!("create-{row}")),
        )
        .unwrap();
}

fn write(store: &EmbeddedStore, ops: Vec<MergeOp>) {
    store
        .doc()
        .commit(
            WriteBatch {
                merge_ops: ops,
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .unwrap();
}

fn body(store: &EmbeddedStore, row: &str) -> serde_json::Value {
    let doc = store.doc().read("issues", row).unwrap().unwrap();
    serde_json::from_str::<serde_json::Value>(&doc).unwrap()["body"].clone()
}

/// A cut whose digest is recomputed over tampered contents: a digest is not a signature, so every
/// member must also agree with the history it carries.
fn resealed(mut cut: serde_json::Value) -> Vec<u8> {
    cut.as_object_mut().unwrap().remove("digest");
    let digest = merge::bytes::hex(&Sha256::digest(serde_json::to_vec(&cut).unwrap()));
    cut["digest"] = serde_json::Value::String(digest);
    serde_json::to_vec(&cut).unwrap()
}

fn written() -> (EmbeddedStore, String, FieldCut) {
    let source = store("recovery_source.db");
    let row = pulled(&source, "a", Some(&folded("hello")));
    write(&source, vec![splice("body", &row, 5, " world")]);
    let cut = source
        .recovery()
        .cut()
        .read(&FieldAt::new("issues", &row, "body"))
        .unwrap();
    (source, row, cut)
}

#[test]
fn a_cut_round_trips_and_restores_its_state_byte_identically_into_a_fresh_store() {
    let (_, row, cut) = written();
    assert_eq!(FieldCut::decode(&cut.encode()).unwrap(), cut);
    assert!(cut.checkpoint.is_some() && !cut.state.is_empty());
    assert_eq!(
        cut.drafts.len(),
        1,
        "the unpushed splice is a draft beside the history"
    );

    let fresh = store("recovery_fresh.db");
    assert_eq!(
        pulled(&fresh, "a", None),
        row,
        "a projected row has one local id"
    );
    let at = FieldAt::new("issues", &row, "body");
    fresh
        .recovery()
        .cut()
        .restore(&at, &FieldCut::decode(&cut.encode()).unwrap())
        .unwrap();
    let restored = fresh.recovery().cut().read(&at).unwrap();
    let carried = merge::checkpoint::Checkpoint::decode(&cut.state)
        .unwrap()
        .rekey(u64::try_from(restored.epoch).unwrap())
        .unwrap();
    assert_eq!(
        restored.state, carried,
        "the restored state is the cut's, carried to its epoch"
    );
    assert_eq!(
        body(&fresh, &row),
        "hello",
        "the drafts are carried, never restored"
    );
}

#[test]
fn a_corrupted_cut_refuses() {
    let (_, _, cut) = written();
    let good: serde_json::Value = serde_json::from_slice(&cut.encode()).unwrap();

    let mut digest = good.clone();
    digest["acceptedCursor"] = serde_json::json!("tampered");
    assert!(FieldCut::decode(&serde_json::to_vec(&digest).unwrap()).is_err());

    let mut state = good.clone();
    let mut bytes = cut.state;
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    state["state"] = serde_json::Value::String(merge::bytes::hex(&bytes));
    let refused = FieldCut::decode(&resealed(state)).unwrap_err().to_string();
    assert!(refused.contains("refused"), "{refused}");

    let mut dropped = good.clone();
    dropped["checkpoint"] = serde_json::Value::Null;
    assert!(FieldCut::decode(&resealed(dropped)).is_err());

    let mut hash = good.clone();
    hash["drafts"][0]["hash"] = serde_json::Value::String("0".repeat(64));
    assert!(FieldCut::decode(&resealed(hash)).is_err());

    let mut settled = good;
    settled["drafts"][0]["status"] = serde_json::json!("applied");
    assert!(FieldCut::decode(&resealed(settled)).is_err());

    assert!(FieldCut::decode(b"not a cut").is_err());
}

#[test]
fn a_cut_from_another_field_or_epoch_refuses() {
    let (source, row, cut) = written();
    let recovery = source.recovery();
    let refused = recovery
        .cut()
        .restore(&FieldAt::new("issues", &row, "notes"), &cut)
        .unwrap_err()
        .to_string();
    assert!(refused.contains("another field"), "{refused}");

    let mut epoch: serde_json::Value = serde_json::from_slice(&cut.encode()).unwrap();
    epoch["epoch"] = serde_json::json!(cut.epoch + 1);
    let refused = FieldCut::decode(&resealed(epoch)).unwrap_err().to_string();
    assert!(refused.contains("epoch"), "{refused}");

    let at = FieldAt::new("issues", &row, "body");
    recovery.cut().restore(&at, &cut).unwrap();
    assert_ne!(recovery.cut().read(&at).unwrap().epoch, cut.epoch);
    let refused = recovery.cut().restore(&at, &cut).unwrap_err().to_string();
    assert!(refused.contains("another epoch"), "{refused}");
}

#[test]
fn a_cut_taken_under_concurrent_writes_is_one_consistent_read() {
    let store = Arc::new(store("recovery_concurrent.db"));
    let row = pulled(&store, "a", Some(&folded("x")));
    let writer = {
        let store = Arc::clone(&store);
        let row = row.clone();
        std::thread::spawn(move || {
            for index in 1..=40 {
                write(&store, vec![splice("body", &row, index, "y")]);
            }
        })
    };
    let at = FieldAt::new("issues", &row, "body");
    let mut groups = 0;
    loop {
        let cut = FieldCut::decode(&store.recovery().cut().read(&at).unwrap().encode()).unwrap();
        let seen = cut.tail.len() + cut.drafts.len();
        assert!(seen >= groups, "a later cut never holds fewer groups");
        groups = seen;
        if writer.is_finished() {
            break;
        }
    }
    writer.join().unwrap();
    let last = store.recovery().cut().read(&at).unwrap();
    assert_eq!(last.tail.len() + last.drafts.len(), 40);
}

#[test]
fn the_inventory_pages_every_field_with_its_settlements_and_mutates_nothing() {
    let store = store("recovery_inventory.db");
    for row in ["a", "b", "c"] {
        create(&store, row);
        write(&store, vec![splice("body", row, 0, row)]);
    }
    assert!(store.recovery().inventory().list(None, 0).is_err());
    assert!(store.recovery().inventory().list(None, 65).is_err());
    let mut seen = Vec::new();
    let mut after = None;
    loop {
        let page = store
            .recovery()
            .inventory()
            .list(after.as_ref(), 1)
            .unwrap();
        assert!(page.entries.len() <= 1);
        seen.extend(page.entries);
        if page.is_done {
            break;
        }
        after = page.cursor;
    }
    let bodies: Vec<_> = seen.iter().filter(|entry| entry.field == "body").collect();
    assert_eq!(
        bodies
            .iter()
            .map(|entry| entry.row_id.as_str())
            .collect::<Vec<_>>(),
        ["a", "b", "c"]
    );
    for entry in &bodies {
        assert!(entry.held);
        assert_eq!(
            entry.groups.pending + entry.groups.applied + entry.groups.accepted,
            1
        );
        assert_eq!(entry.groups.rejected, 0);
        assert_eq!(entry.inert, 0);
        let expected = if entry.groups.pending > 0 {
            FieldDisposition::Pending
        } else {
            FieldDisposition::Settled
        };
        assert_eq!(entry.disposition, expected);
    }
    let again = store.recovery().inventory().list(None, 64).unwrap();
    assert!(again.is_done);
    assert_eq!(
        again.entries, seen,
        "listing twice reports the same unchanged fields"
    );
}

/// A pulled checkpoint and tail stand on the manifest's epoch: a group naming another one is
/// refused before anything lands, however well its hash matches its bytes.
#[test]
fn a_pull_refuses_a_checkpoint_or_tail_whose_groups_name_another_epoch() {
    let store = store("recovery_foreign_epoch.db");
    let origin = store_named_origin();
    write(&origin, vec![splice("body", "o", 0, "epoch zero")]);
    let body = origin
        .merge()
        .materialization()
        .read("issues", "o", &[])
        .unwrap()
        .into_iter()
        .find(|value| value.field == "body")
        .unwrap();
    let foreign = RemoteMergeCheckpoint {
        hash: body.hash.clone(),
        bytes: body.bytes.clone(),
        through_cursor: None,
    };
    let refused = pull(&store, "a", Some(&foreign), &[]).unwrap_err();
    assert!(refused.to_string().contains("foreignEpoch"), "{refused}");
    assert!(store
        .recovery()
        .inventory()
        .list(None, 64)
        .unwrap()
        .entries
        .is_empty());

    let frame = merge::checkpoint::Checkpoint::decode(&body.bytes)
        .unwrap()
        .frames()[0]
        .to_vec();
    let effect = RemoteMergeEffect {
        effect_id: "foreign".into(),
        cursor: "cursor:1".into(),
        hash: merge::bytes::hex(&Sha256::digest(&frame)),
        payload: frame,
    };
    let refused = pull(&store, "a", Some(&folded("x")), &[effect]).unwrap_err();
    assert!(refused.to_string().contains("foreignEpoch"), "{refused}");
    assert!(store
        .recovery()
        .inventory()
        .list(None, 64)
        .unwrap()
        .entries
        .is_empty());
}

fn reopen(path: &std::path::Path) -> EmbeddedStore {
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();
    store
}

fn only(store: &EmbeddedStore) -> FieldInventory {
    let mut page = store.recovery().inventory().list(None, 64).unwrap();
    page.entries.retain(|entry| entry.field == "body");
    assert_eq!(page.entries.len(), 1, "{:?}", page.entries);
    page.entries.remove(0)
}

/// A draft class holds across a fresh process: the inventory reports it and an export carries it,
/// and neither changes anything the next inventory would see.
fn survives(path: &std::path::Path, class: FieldDisposition) -> (FieldInventory, Option<FieldCut>) {
    let store = reopen(path);
    let entry = only(&store);
    assert_eq!(entry.disposition, class, "{entry:?}");
    let at = FieldAt::new("issues", &entry.row_id, "body");
    let cut = store
        .recovery()
        .cut()
        .read(&at)
        .ok()
        .map(|cut| FieldCut::decode(&cut.encode()).unwrap());
    assert_eq!(
        only(&store),
        entry,
        "inventory and export leave the store as they found it"
    );
    (entry, cut)
}

fn pushed(store: &EmbeddedStore, row: &str, mutation: &str, now_ms: i64) -> CommitResult {
    store
        .doc()
        .commit(
            WriteBatch {
                merge_ops: vec![splice("body", row, 1, "!")],
                ..WriteBatch::default()
            },
            &terminal_options(
                MutationCall {
                    args: "{}".into(),
                    mutation_id: mutation.into(),
                    name: "issues:edit".into(),
                },
                "null",
                false,
                Some((
                    format!(r#"{{"mutationId":"{mutation}","commitSeq":0,"merge":[]}}"#),
                    now_ms,
                )),
            ),
        )
        .unwrap()
}

#[test]
fn a_rejected_draft_survives_reopen_and_exports_as_a_terminal_draft() {
    let path = storage::testkit::Scratch::path("recovery_rejected.db");
    {
        let store = reopen(&path);
        let row = pulled(&store, "a", Some(&folded("x")));
        let committed = pushed(&store, &row, "m-rejected", wall());
        store
            .remote()
            .settlement()
            .write(&RemoteSettlementWrite {
                mutation_id: "m-rejected".into(),
                expected_commit_seq: committed.commit_seq,
                now_ms: wall(),
                outcome: RemoteSettlementOutcome::Rejected {
                    rejection: storage::Rejection::Rejected,
                    schedules: Vec::new(),
                    targets: Vec::new(),
                    projections: Vec::new(),
                },
            })
            .unwrap();
    }
    let (entry, cut) = survives(&path, FieldDisposition::Rejected);
    assert_eq!(entry.groups.rejected, 1);
    let cut = cut.expect("a rejected draft is exportable");
    assert!(cut.drafts.iter().any(|group| group.status == "rejected"));
}

#[test]
fn an_expired_draft_survives_reopen_and_exports_as_a_pending_draft() {
    let path = storage::testkit::Scratch::path("recovery_expired.db");
    {
        let store = reopen(&path);
        let row = pulled(&store, "a", Some(&folded("x")));
        pushed(&store, &row, "m-expired", wall() - 3_600_000);
    }
    let (entry, cut) = survives(&path, FieldDisposition::Expired);
    assert_eq!((entry.expired, entry.groups.pending), (1, 1));
    assert!(cut
        .expect("an expired draft is exportable")
        .drafts
        .iter()
        .any(|group| group.status == "pending"));

    let fresh = storage::testkit::Scratch::path("recovery_unexpired.db");
    {
        let store = reopen(&fresh);
        let row = pulled(&store, "a", Some(&folded("x")));
        pushed(&store, &row, "m-fresh", wall());
    }
    survives(&fresh, FieldDisposition::Pending);
}

#[test]
fn a_stranded_draft_survives_reopen_and_exports_beside_its_ended_epoch() {
    let path = storage::testkit::Scratch::path("recovery_stranded.db");
    {
        let store = reopen(&path);
        let row = pulled(&store, "a", Some(&folded("hello")));
        write(&store, vec![splice("body", &row, 5, " world")]);
        let at = FieldAt::new("issues", &row, "body");
        let cut = store.recovery().cut().read(&at).unwrap();
        store.recovery().cut().restore(&at, &cut).unwrap();
    }
    let (entry, cut) = survives(&path, FieldDisposition::Stranded);
    assert_eq!(entry.stranded, 1);
    let cut = cut.expect("a stranded draft is exportable");
    assert_eq!(cut.stranded.len(), 1);
    assert!(cut.stranded[0].epoch < cut.epoch);
}

#[test]
fn an_unheld_field_survives_reopen_inventoried_and_refuses_an_export_it_cannot_make() {
    let path = storage::testkit::Scratch::path("recovery_unheld.db");
    {
        let store = reopen(&path);
        let mut lazy = RemotePageWrite {
            subscription: "issues:list:{}".into(),
            members: Vec::new(),
            projections: Vec::new(),
            merge: Vec::new(),
            blobs: Vec::new(),
            cursor: None,
            received_time: 10,
            result: None,
        };
        pull(&store, "a", None, &[]).unwrap();
        lazy.merge = vec![RemoteMergeChange {
            table: "issues".into(),
            document_id: "server-a".into(),
            field: "body".into(),
            kind: MergeFieldKind::Text,
            epoch: 1,
            lineage: lineage("a"),
            checkpoint: None,
            effects: Vec::new(),
            accepted_cursor: None,
            lazy: true,
        }];
        lazy.members = vec![RemoteMember {
            table: "issues".into(),
            server_document_id: "server-a".into(),
        }];
        lazy.cursor = Some("cursor:lazy".into());
        store.remote().page().write(&lazy).unwrap();
    }
    let (entry, cut) = survives(&path, FieldDisposition::Unheld);
    assert!(!entry.held);
    assert!(
        cut.is_none(),
        "a field whose history is not held has nothing to export"
    );
}

/// A store written under another physical layout is refused at open, byte for byte as it was, in
/// every fresh process: its files are its export, for the build whose layout it names.
#[test]
fn a_store_under_a_rotated_layout_contract_is_refused_and_preserved_across_reopens() {
    let path = storage::testkit::Scratch::path("recovery_layout.db");
    {
        let store = reopen(&path);
        let row = pulled(&store, "a", Some(&folded("x")));
        write(&store, vec![splice("body", &row, 1, "!")]);
    }
    {
        let io: Arc<dyn turso_core::IO> = Arc::new(turso_core::PlatformIO::new().unwrap());
        let db = turso_core::Database::open_file_with_flags(
            io,
            path.to_str().unwrap(),
            turso_core::OpenFlags::Create,
            turso_core::DatabaseOpts::new(),
            None,
        )
        .unwrap();
        let connection = db.connect().unwrap();
        let mut statement = connection
            .query("SELECT value FROM __embedded_bootstrap WHERE key = 'active_contract'")
            .unwrap()
            .unwrap();
        let rows = statement.run_collect_rows().unwrap();
        let turso_core::Value::Blob(bytes) = &rows[0][0] else {
            panic!("the active contract is a blob");
        };
        let mut contract: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        contract["bootstrapLayoutHash"] = serde_json::json!("0".repeat(64));
        let rotated = merge::bytes::hex(&serde_json::to_vec(&contract).unwrap());
        connection
            .execute(format!(
                "UPDATE __embedded_bootstrap SET value = X'{rotated}' WHERE key = 'active_contract'"
            ))
            .unwrap();
        connection
            .checkpoint(turso_core::CheckpointMode::Truncate {
                upper_bound_inclusive: None,
            })
            .unwrap();
    }
    let files = || {
        ["", "-wal"]
            .map(|suffix| std::fs::read(format!("{}{suffix}", path.display())).unwrap_or_default())
    };
    let before = files();
    for _ in 0..2 {
        let refused = EmbeddedStore::open(path.to_str().unwrap(), "", "")
            .err()
            .expect("a store under another layout is refused");
        assert!(
            matches!(refused, StorageError::IncompatibleStore(_)),
            "{refused}"
        );
        assert!(refused.to_string().contains("preserved"), "{refused}");
        assert_eq!(
            files(),
            before,
            "the refused store is preserved byte for byte"
        );
    }
}

fn wall() -> i64 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a wall time in ms fits an i64"
    )]
    let ms = wall_ms().unwrap() as i64;
    ms
}
