mod support;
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
                    member: None,
                },
                MergeFieldDef {
                    field: "notes".into(),
                    kind: MergeFieldKind::Text,
                    optional: false,
                    projection: None,
                    member: None,
                },
            ],
            document: None,
            indexes: vec![],
        }],
    }
}

fn store(name: &str) -> EmbeddedStore {
    let store = EmbeddedStore::open(tmp_path(name).to_str().unwrap(), "", "").unwrap();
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

/// A row the deployment projected, so a restore has the durable provenance it requires; with a
/// checkpoint, its body arrives as canonical history.
fn pulled(store: &EmbeddedStore, row: &str, checkpoint: Option<&RemoteMergeCheckpoint>) -> String {
    store
        .remote()
        .page()
        .write(&RemotePageWrite {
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
                    checkpoint: Some(checkpoint.clone()),
                    effects: Vec::new(),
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
        .unwrap();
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

/// What a deployment would fold a body of `text` to at epoch 1: another store's materialization
/// of it, carried into that epoch.
fn folded(text: &str) -> RemoteMergeCheckpoint {
    let origin = store("recovery_origin.db");
    create(&origin, "o");
    write(&origin, vec![splice("body", "o", 0, text)]);
    let body = origin
        .merge()
        .materialization()
        .read("issues", "o", &[])
        .unwrap()
        .into_iter()
        .find(|value| value.field == "body")
        .unwrap();
    let bytes = merge::checkpoint::Checkpoint::decode(&body.bytes)
        .unwrap()
        .rekey(1)
        .unwrap();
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
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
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
    digest["version"] = serde_json::json!(cut.version + 1);
    assert!(FieldCut::decode(&serde_json::to_vec(&digest).unwrap()).is_err());

    let mut state = good.clone();
    let mut bytes = cut.state.clone();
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

    let mut settled = good.clone();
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
