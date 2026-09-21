#![cfg(feature = "testkit")]

use std::{fs, path::Path};
use storage::FieldAt;

use merge::checkpoint::{CausalScope, FieldLineage};
use merge::token::GroupTokenValue;
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use storage::testkit::{
    install_merge_insert_provenance, merge_lineage_ensure, merge_lineage_read, merge_lineage_rekey,
};
use storage::{
    CommitOptions, EmbeddedStore, IdMapping, IdMappingContent, MergeFieldDef, MergeFieldKind,
    MergeFieldManifest, MergeRestore, RowKey, StoreSchema, TableDef, TablePlacement, WriteBatch,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Workload {
    lineage_key_cases: Vec<LineageVector>,
    precedence: Vec<String>,
    push_cases: Vec<Value>,
    allocation_cases: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LineageVector {
    name: String,
    field_lineage: LineagePreimage,
    expected_key_hex: String,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
enum LineagePreimage {
    Final {
        table: String,
        #[serde(rename = "hostedRowId")]
        hosted_row_id: String,
        field: String,
    },
    Provisional {
        #[serde(rename = "digestHex")]
        digest_hex: String,
    },
}

impl LineagePreimage {
    fn lineage(self) -> FieldLineage {
        match self {
            Self::Final {
                table,
                hosted_row_id,
                field,
            } => FieldLineage::Final {
                table,
                hosted_row_id,
                field,
            },
            Self::Provisional { digest_hex } => FieldLineage::Provisional {
                digest: merge::bytes::decode_hex(&digest_hex)
                    .unwrap()
                    .try_into()
                    .unwrap(),
            },
        }
    }
}

fn fixture(path: &str) -> Vec<u8> {
    fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../protocol/merge")
            .join(path),
    )
    .unwrap()
}

fn corpus() -> Workload {
    let corpus: Workload =
        serde_json::from_slice(&fixture("production-codec/workload.json")).unwrap();
    assert!(!corpus.lineage_key_cases.is_empty());
    assert!(!corpus.precedence.is_empty());
    assert!(!corpus.allocation_cases.is_empty());
    corpus
}

fn final_lineage() -> FieldLineage {
    let corpus = corpus();
    let case = corpus
        .push_cases
        .iter()
        .find(|case| case["name"] == "raw push bytes at boundary from complete groups")
        .unwrap();
    let members = case["members"].as_array().unwrap();
    let value = members
        .iter()
        .find(|member| {
            let value = &member["fieldLineage"];
            value["table"] == "notes" && value["hostedRowId"] == "row-1" && value["field"] == "body"
        })
        .unwrap();
    serde_json::from_value::<LineagePreimage>(value["fieldLineage"].clone())
        .unwrap()
        .lineage()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct InsertVector {
    name: String,
    identity_key_hex: String,
    mutation_id: String,
    insert_ordinal: u32,
    table: String,
    field: String,
    utf8_lengths: std::collections::BTreeMap<String, usize>,
    irrelevant: Value,
    expected: String,
}

fn insert_vector() -> InsertVector {
    let corpus: Value = serde_json::from_slice(&fixture("identity/vectors.json")).unwrap();
    let vector = corpus["provisionalLineages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|case| case["name"] == "baseline")
        .unwrap();
    let vector: InsertVector = serde_json::from_value(vector.clone()).unwrap();
    assert_eq!(vector.name, "baseline");
    assert_eq!(vector.utf8_lengths["mutationId"], vector.mutation_id.len());
    assert_eq!(vector.utf8_lengths["table"], vector.table.len());
    assert_eq!(vector.utf8_lengths["field"], vector.field.len());
    assert!(vector.irrelevant.is_object());
    vector
}

fn schema() -> StoreSchema {
    StoreSchema {
        hash: "8".repeat(64),
        setup_hash: String::new(),
        tables: vec![TableDef {
            name: "notes".to_owned(),
            placement: TablePlacement::Replicated,
            columns: Vec::new(),
            merge_fields: ["body", "other"]
                .into_iter()
                .map(|field| MergeFieldDef {
                    field: field.to_owned(),
                    kind: MergeFieldKind::Doc,
                    optional: false,
                    projection: None,
                    member: None,
                })
                .collect(),
            local_fields: Vec::new(),
            document: None,
            indexes: Vec::new(),
        }],
    }
}

fn open(path: &Path, schema: &StoreSchema) -> EmbeddedStore {
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(schema).unwrap();
    store
}

fn read(store: &EmbeddedStore, row: &str) -> CausalScope {
    merge_lineage_read(store, "notes", row, "body")
        .unwrap()
        .unwrap()
}

fn restore(store: &EmbeddedStore, row: &str, clear: bool) {
    let bytes = storage::field::MergeField::default().checkpoint_bytes();
    store
        .doc()
        .commit(
            WriteBatch {
                merge_restores: vec![MergeRestore {
                    row: RowKey {
                        table: "notes".to_owned(),
                        document_id: row.to_owned(),
                    },
                    field: "body".to_owned(),
                    kind: MergeFieldKind::Doc,
                    clear,
                    hash: (!clear).then(|| merge::bytes::hex(&Sha256::digest(&bytes))),
                    bytes: (!clear).then_some(bytes),
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .unwrap();
}

#[test]
fn committed_inserts_derive_lineage_from_persisted_identity_and_preserve_retry_identity() {
    let vector = insert_vector();
    let corpus: Value = serde_json::from_slice(&fixture("identity/vectors.json")).unwrap();
    for authenticated in [false, true] {
        let path = storage::testkit::tmp_path(if authenticated {
            "lineage-authenticated"
        } else {
            "lineage-unauthenticated"
        });
        let store = open(&path, &schema());
        let namespace = if authenticated {
            "namespace-is-not-protocol-key"
        } else {
            "unauthenticated"
        };
        let snapshot = authenticated.then(|| {
            serde_json::json!({"tokenIdentifier": corpus["identityKeys"][0]["tokenIdentifier"]})
                .to_string()
        });
        store
            .identity()
            .write(namespace, snapshot.as_deref())
            .unwrap();
        let call = storage::MutationCall {
            args: "{}".into(),
            mutation_id: vector.mutation_id.clone(),
            name: "notes:insert".into(),
        };
        store.mutation().write(&call).unwrap();
        let batch = WriteBatch {
            fresh_ids: vec![RowKey {
                table: "notes".into(),
                document_id: "inserted".into(),
            }],
            doc_writes: vec![storage::DocWrite {
                table: "notes".into(),
                id: "inserted".into(),
                data: "{}".into(),
                cols: vec![],
                creation_time: 1.0,
            }],
            id_mappings: vec![IdMapping {
                table: "notes".into(),
                local_id: "inserted".into(),
                mapping: IdMappingContent::Local,
                created_time: 1,
                updated_time: 1,
            }],
            ..WriteBatch::default()
        };
        let options = CommitOptions {
            mutation: storage::CommitMutation::Existing {
                mutation_id: call.mutation_id.clone(),
                result: Some("null".into()),
            },
            ..CommitOptions::default()
        };
        store.doc().commit(batch, &options).unwrap();
        let key = if authenticated {
            merge::checkpoint::authenticated_identity_key(
                corpus["identityKeys"][0]["tokenIdentifier"]
                    .as_str()
                    .unwrap(),
            )
            .unwrap()
        } else {
            merge::checkpoint::unauthenticated_identity_key()
        };
        let expected =
            FieldLineage::from_insert_provenance(&key, &call.mutation_id, 0, "notes", "body")
                .unwrap();
        let original = read(&store, "inserted");
        assert_eq!(original.lineage_key, expected.key());
        assert_eq!(
            store.mutation().cache().read(&call).unwrap().mutation_id,
            call.mutation_id
        );
        drop(store);
        let store = EmbeddedStore::open(path.to_str().unwrap(), "", namespace).unwrap();
        store.setup(&schema()).unwrap();
        assert_eq!(read(&store, "inserted"), original);
    }
}

#[test]
fn lineage_keys_match_every_registered_workload_vector() {
    for vector in corpus().lineage_key_cases {
        assert_eq!(
            merge::bytes::hex(&vector.field_lineage.lineage().key()),
            vector.expected_key_hex,
            "{}",
            vector.name
        );
    }
}

#[test]
fn final_lineage_uses_hosted_identity_and_distinguishes_fields() {
    let final_lineage = final_lineage();
    let path = storage::testkit::tmp_path("lineage-final.db");
    let schema = schema();
    let store = open(&path, &schema);
    store
        .id()
        .write(&IdMapping {
            table: "notes".to_owned(),
            local_id: "local-row".to_owned(),
            mapping: IdMappingContent::Mapped {
                convex_id: "row-1".to_owned(),
            },
            created_time: 1,
            updated_time: 1,
        })
        .unwrap();
    let scope = merge_lineage_ensure(&store, "notes", "local-row", "body").unwrap();
    assert_eq!(scope.lineage_key, final_lineage.key());
    let other = FieldLineage::Final {
        table: "notes".to_owned(),
        hosted_row_id: "row-1".to_owned(),
        field: "other".to_owned(),
    };
    let foreign = merge_lineage_ensure(&store, "notes", "local-row", "other").unwrap();
    assert_ne!(scope.lineage_key, foreign.lineage_key);
    assert_eq!(foreign.lineage_key, other.key());
    drop(store);
    assert_eq!(read(&open(&path, &schema), "local-row"), scope);
}

fn remote_doc_checkpoint() -> storage::RemoteMergeCheckpoint {
    let mut field = storage::field::MergeField::default();
    field
        .author(
            MergeFieldKind::Doc,
            [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 7],
            0,
            &[merge::AuthoredOperation::MapAssign {
                container: None,
                key: "title".to_owned(),
                value: merge::protocol::CanonicalValue::String {
                    value: "remote".to_owned(),
                },
            }],
        )
        .unwrap();
    let bytes = field.checkpoint_bytes();
    storage::RemoteMergeCheckpoint {
        hash: merge::bytes::hex(&Sha256::digest(&bytes)),
        bytes,
        through_cursor: None,
    }
}

fn remote_doc_page(
    local_id: &str,
    epoch: i64,
    checkpoint: Option<storage::RemoteMergeCheckpoint>,
) -> storage::RemotePageWrite {
    storage::RemotePageWrite {
        subscription: "notes:read".to_owned(),
        members: vec![storage::RemoteMember {
            table: "notes".to_owned(),
            server_document_id: "hosted-note".to_owned(),
        }],
        projections: vec![storage::AuthoritativeRow {
            table: "notes".to_owned(),
            local_document_id: Some(local_id.to_owned()),
            server_document_id: "hosted-note".to_owned(),
            plain_hash: "a".repeat(64),
            projection_hash: "b".repeat(64),
            current_root_id: None,
            current_node_id: None,
            row: Some(r#"{"_id":"hosted-note","_creationTime":1}"#.to_owned()),
            logical_clock: None,
            received_time: epoch + 1,
        }],
        merge: vec![storage::RemoteMergeChange {
            table: "notes".to_owned(),
            document_id: "hosted-note".to_owned(),
            field: "body".to_owned(),
            kind: MergeFieldKind::Doc,
            epoch,
            checkpoint,
            effects: Vec::new(),
            accepted_cursor: None,
            lazy: false,
        }],
        blobs: Vec::new(),
        cursor: Some(format!("cursor:{local_id}:{epoch}")),
        received_time: epoch + 1,
        result: None,
    }
}

#[test]
fn remote_merge_import_rebuilds_final_lineage_for_each_receiver_local_id() {
    let schema = schema();
    let checkpoint = remote_doc_checkpoint();
    let request = storage::MergeMaterializedReadRequest::from_json(
        r#"{"address":{"kind":"map","ref":null},"method":"get","args":{"key":"title"}}"#,
    )
    .unwrap();
    let receivers = [
        (
            "notes|0000000000000000000000000000000a",
            storage::testkit::tmp_path("lineage-remote-a.db"),
        ),
        (
            "notes|0000000000000000000000000000000b",
            storage::testkit::tmp_path("lineage-remote-b.db"),
        ),
    ];
    for (local_id, path) in receivers {
        let store = open(&path, &schema);
        store
            .remote()
            .page()
            .write(&remote_doc_page(local_id, 0, Some(checkpoint.clone())))
            .unwrap();
        let materialized = store
            .merge()
            .materialized()
            .read(&FieldAt::new("notes", local_id, "body"), request.clone())
            .expect("remote merge import must retain durable lineage")
            .expect("remote merge import must retain the field");
        let materialized: Value = serde_json::from_str(&materialized.into_json()).unwrap();
        assert_eq!(
            materialized["value"],
            serde_json::json!({"type": "string", "value": "remote"})
        );
        let scope = read(&store, local_id);
        assert_eq!(
            scope.lineage_key,
            FieldLineage::Final {
                table: "notes".to_owned(),
                hosted_row_id: "hosted-note".to_owned(),
                field: "body".to_owned(),
            }
            .key()
        );
        assert_eq!(scope.epoch, 0);
        store
            .remote()
            .page()
            .write(&remote_doc_page(local_id, 2, Some(checkpoint.clone())))
            .unwrap();
        let execution = store
            .merge().author().execute(
                storage::MergeFieldAuthorRequest {
                    table: "notes".to_owned(),
                    row_id: local_id.to_owned(),
                    field: "body".to_owned(),
                    kind: MergeFieldKind::Doc,
                },
                storage::MergeAuthorPlan::from_json(
                    r#"{"commands":[{"type":"mapAssign","slot":0,"target":{"type":"root"},"key":"local","value":{"type":"string","value":"author"}}],"result":{"type":"null"}}"#,
                )
                .unwrap(),
            )
            .unwrap();
        assert_eq!(
            GroupTokenValue::decode(&execution.group_id.bytes)
                .unwrap()
                .epoch,
            2
        );
        let materialized = store
            .merge()
            .materialized()
            .read(&FieldAt::new("notes", local_id, "body"), request.clone())
            .expect("remote merge epoch change must retain durable lineage")
            .expect("remote merge epoch change must retain the field");
        let materialized: Value = serde_json::from_str(&materialized.into_json()).unwrap();
        assert_eq!(
            materialized["value"],
            serde_json::json!({"type": "string", "value": "remote"})
        );
        assert_eq!(read(&store, local_id).epoch, 2);
        store
            .remote()
            .page()
            .write(&remote_doc_page(local_id, 2, Some(checkpoint.clone())))
            .unwrap();
        assert_eq!(read(&store, local_id).epoch, 2);
        store
            .remote()
            .page()
            .write(&remote_doc_page(local_id, 1, Some(checkpoint.clone())))
            .unwrap();
        assert_eq!(read(&store, local_id).epoch, 2);
    }
}

#[test]
fn remote_merge_epoch_change_rejects_an_existing_manifest_without_lineage() {
    let local_id = "notes|0000000000000000000000000000000c";
    let store = open(
        &storage::testkit::tmp_path("lineage-remote-missing.db"),
        &schema(),
    );
    store
        .merge()
        .manifest()
        .write(&MergeFieldManifest {
            table: "notes".to_owned(),
            row_id: local_id.to_owned(),
            field: "body".to_owned(),
            kind: MergeFieldKind::Doc,
            epoch: 0,
            version: 1,
            frontier: Vec::new(),
            accepted_frontier: Vec::new(),
            accepted_cursor: None,
            checkpoint: None,
            held: true,
        })
        .unwrap();
    assert!(matches!(
        store.remote().page().write(&remote_doc_page(local_id, 1, Some(remote_doc_checkpoint()))),
        Err(storage::StorageError::Unsatisfiable(message))
            if message == "remote merge epoch change requires durable lineage"
    ));
}

#[test]
fn provisional_lineage_survives_authoritative_id_reconciliation_and_reopen() {
    let vector = insert_vector();
    let provisional = FieldLineage::Provisional {
        digest: merge::bytes::decode_hex(vector.expected.strip_prefix("pf_").unwrap())
            .unwrap()
            .try_into()
            .unwrap(),
    };
    let path = storage::testkit::tmp_path("lineage-provisional.db");
    let schema = schema();
    let store = open(&path, &schema);
    store
        .id()
        .write(&IdMapping {
            table: "notes".to_owned(),
            local_id: "offline-row".to_owned(),
            mapping: IdMappingContent::Local,
            created_time: 1,
            updated_time: 1,
        })
        .unwrap();
    let identity: [u8; 32] = merge::bytes::decode_hex(&vector.identity_key_hex)
        .unwrap()
        .try_into()
        .unwrap();
    install_merge_insert_provenance(
        &store,
        &vector.table,
        "offline-row",
        &vector.field,
        &identity,
        &vector.mutation_id,
        vector.insert_ordinal,
    )
    .unwrap();
    let scope = merge_lineage_ensure(&store, "notes", "offline-row", "body").unwrap();
    assert_eq!(scope.lineage_key, provisional.key());
    store
        .id()
        .write(&IdMapping {
            table: "notes".to_owned(),
            local_id: "offline-row".to_owned(),
            mapping: IdMappingContent::Mapped {
                convex_id: "hosted-row".to_owned(),
            },
            created_time: 1,
            updated_time: 2,
        })
        .unwrap();
    store
        .remote()
        .page()
        .write(&storage::RemotePageWrite {
            subscription: "lineage-reconciliation".to_owned(),
            members: vec![storage::RemoteMember {
                table: "notes".to_owned(),
                server_document_id: "hosted-row".to_owned(),
            }],
            projections: vec![storage::AuthoritativeRow {
                table: "notes".to_owned(),
                local_document_id: Some("offline-row".to_owned()),
                server_document_id: "hosted-row".to_owned(),
                plain_hash: "a".repeat(64),
                projection_hash: "b".repeat(64),
                current_root_id: None,
                current_node_id: None,
                row: Some(r#"{"_id":"hosted-row","_creationTime":1}"#.to_owned()),
                logical_clock: None,
                received_time: 2,
            }],
            merge: Vec::new(),
            blobs: Vec::new(),
            cursor: None,
            received_time: 2,
            result: None,
        })
        .unwrap();
    let resolved = store
        .remote()
        .projection()
        .read("notes", "hosted-row")
        .unwrap()
        .unwrap();
    assert_eq!(read(&store, &resolved.local_document_id), scope);
    assert_eq!(read(&store, "offline-row"), scope);
    drop(store);
    assert_eq!(read(&open(&path, &schema), "offline-row"), scope);
}

#[test]
fn restore_clear_and_generation_migration_never_revive_an_old_scope() {
    let final_lineage = final_lineage();
    let path = storage::testkit::tmp_path("lineage-lifecycle.db");
    let mut target = schema();
    let store = open(&path, &target);
    store
        .id()
        .write(&IdMapping {
            table: "notes".to_owned(),
            local_id: "local-row".to_owned(),
            mapping: IdMappingContent::Mapped {
                convex_id: "row-1".to_owned(),
            },
            created_time: 1,
            updated_time: 1,
        })
        .unwrap();
    let original = merge_lineage_ensure(&store, "notes", "local-row", "body").unwrap();
    assert_eq!(original.lineage_key, final_lineage.key());
    restore(&store, "local-row", false);
    let restored = read(&store, "local-row");
    assert_eq!(restored.lineage_key, original.lineage_key);
    assert_eq!(restored.epoch, original.epoch + 1);
    restore(&store, "local-row", true);
    drop(store);
    let store = open(&path, &target);
    target.hash = "9".repeat(64);
    let candidate = storage::testkit::prepare_migration(&store, &target).unwrap();
    assert!(candidate.required);
    let generation = candidate.candidate_generation;
    assert_ne!(generation, candidate.active_generation);
    store
        .migration()
        .policy()
        .write(
            generation,
            r#"{"collectComplete":true,"thresholds":[],"cursor":null}"#,
        )
        .unwrap();
    store.migration().finalize(&target, generation).unwrap();
    store.migration().bind(&target, generation).unwrap();
    while !store
        .migration()
        .materialize()
        .step(generation)
        .unwrap()
        .done
    {}
    store.migration().unbind().unwrap();
    store.migration().cutover(&target, generation).unwrap();
    let current = store.migration().prepare(&target).unwrap();
    assert!(!current.required);
    assert_eq!(current.active_generation, generation);
    let recreated = merge_lineage_ensure(&store, "notes", "local-row", "body").unwrap();
    assert_eq!(recreated.lineage_key, original.lineage_key);
    assert!(recreated.epoch > restored.epoch);
    assert_eq!(read(&store, "local-row"), recreated);
    drop(store);
    assert_eq!(read(&open(&path, &target), "local-row"), recreated);
}

#[test]
fn clearing_manifest_before_lineage_is_initialized_preserves_its_epoch_floor() {
    let path = storage::testkit::tmp_path("lineage-manifest-first-clear.db");
    let schema = schema();
    let store = open(&path, &schema);
    store
        .id()
        .write(&IdMapping {
            table: "notes".to_owned(),
            local_id: "manifest-first-row".to_owned(),
            mapping: IdMappingContent::Mapped {
                convex_id: "manifest-first-hosted-row".to_owned(),
            },
            created_time: 1,
            updated_time: 1,
        })
        .unwrap();
    store
        .merge()
        .manifest()
        .write(&MergeFieldManifest {
            table: "notes".to_owned(),
            row_id: "manifest-first-row".to_owned(),
            field: "body".to_owned(),
            kind: MergeFieldKind::Doc,
            epoch: 7,
            version: 1,
            frontier: Vec::new(),
            accepted_frontier: Vec::new(),
            accepted_cursor: None,
            checkpoint: None,
            held: true,
        })
        .unwrap();

    restore(&store, "manifest-first-row", true);
    assert!(
        merge_lineage_read(&store, "notes", "manifest-first-row", "body")
            .unwrap()
            .is_none()
    );
    let recreated = merge_lineage_ensure(&store, "notes", "manifest-first-row", "body").unwrap();
    assert_eq!(recreated.epoch, 8);
}

#[test]
fn alias_conflict_rolls_back_a_partially_copied_lineage() {
    let vector = insert_vector();
    let path = storage::testkit::tmp_path("lineage-alias-conflict.db");
    let schema = schema();
    let store = open(&path, &schema);
    let identity: [u8; 32] = merge::bytes::decode_hex(&vector.identity_key_hex)
        .unwrap()
        .try_into()
        .unwrap();
    install_merge_insert_provenance(
        &store,
        "notes",
        "source",
        "body",
        &identity,
        "source-mutation",
        0,
    )
    .unwrap();
    let source = merge_lineage_ensure(&store, "notes", "source", "body").unwrap();
    install_merge_insert_provenance(
        &store,
        "notes",
        "target",
        "body",
        &identity,
        "target-mutation",
        0,
    )
    .unwrap();

    assert!(merge_lineage_rekey(&store, "notes", "source", "target").is_err());
    assert_eq!(read(&store, "source"), source);
    assert!(merge_lineage_read(&store, "notes", "target", "body")
        .unwrap()
        .is_none());
}
