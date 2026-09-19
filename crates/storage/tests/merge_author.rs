#![cfg(feature = "testkit")]

use std::{fs, path::PathBuf};

use merge::protocol::{
    CanonicalValue, ContainerKind, MarkBoundaryAffinity, ObjectEntry, TextMarkAffinity,
};
use merge::{GroupId, NodeId, OperationId, ScalarId};
use serde::Deserialize;
use serde_json::Value;
use storage::{
    CommitOptions, CommitPush, EmbeddedStore, IdMapping, IdMappingContent, MergeAuthorValue,
    MergeFieldAuthorRequest, MergeFieldDef, MergeFieldKind, MergeFieldManifest,
    MergeGroupRejectionCode, MergeMaterializedReadRequest, MergeOp, MergeOperation,
    MergeRecoveryCause, MergeRejection, MergeRemoteWrite, MergeToken, MutationCall,
    RemoteSettlementOutcome, RemoteSettlementWrite, RowKey, StoreSchema, TableDef, TablePlacement,
    WriteBatch,
};

#[path = "../../merge/tests/support/protocol.rs"]
mod protocol;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ObservationCorpus {
    cases: Vec<ObservationCase>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ObservationCase {
    name: String,
    scenario: String,
    group: String,
    actor_hex: String,
    kind: String,
    epoch: i64,
    version: i64,
    expected_group_hex: String,
}

fn corpus() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../protocol/merge")
}

fn read(path: &str) -> Vec<u8> {
    fs::read(corpus().join(path)).unwrap_or_else(|error| panic!("cannot read {path}: {error}"))
}

fn remap_identity(value: &str, actor_hex: &str) -> String {
    value.strip_prefix("alice:").map_or_else(
        || value.to_owned(),
        |suffix| format!("{actor_hex}:{suffix}"),
    )
}

fn remap_value(value: Value, actor_hex: &str) -> Value {
    match value {
        Value::Array(items) => Value::Array(
            items
                .into_iter()
                .map(|item| remap_value(item, actor_hex))
                .collect(),
        ),
        Value::Object(entries) => Value::Object(
            entries
                .into_iter()
                .map(|(key, value)| {
                    let value = if matches!(key.as_str(), "containerId" | "id" | "item") {
                        value
                            .as_str()
                            .map(|identity| Value::String(remap_identity(identity, actor_hex)))
                            .unwrap_or(value)
                    } else if key == "scalars" {
                        value.as_array().map_or(value.clone(), |scalars| {
                            Value::Array(
                                scalars
                                    .iter()
                                    .map(|scalar| {
                                        scalar.as_str().map_or_else(
                                            || scalar.clone(),
                                            |identity| {
                                                Value::String(remap_identity(identity, actor_hex))
                                            },
                                        )
                                    })
                                    .collect(),
                            )
                        })
                    } else {
                        remap_value(value, actor_hex)
                    };
                    (key, value)
                })
                .collect(),
        ),
        value => value,
    }
}

fn remap_observation(value: Value, actor_hex: &str) -> Value {
    let Value::Object(entries) = value else {
        panic!("observation table");
    };
    Value::Object(
        entries
            .into_iter()
            .map(|(key, value)| {
                let key = if key == "root" {
                    String::new()
                } else {
                    remap_identity(&key, actor_hex)
                };
                (key, remap_value(value, actor_hex))
            })
            .collect(),
    )
}

fn assert_group_id(_: &GroupId) {}
fn assert_operation_id(_: &OperationId) {}
fn assert_node_id(_: &NodeId) {}
fn assert_scalar_ids(_: &[ScalarId]) {}

fn test_store(name: &str, kind: MergeFieldKind, epoch: i64) -> EmbeddedStore {
    let path = storage::testkit::tmp_path(name);
    let store = EmbeddedStore::open(path.to_str().expect("temporary path is UTF-8"))
        .expect("open test store");
    store
        .setup(&StoreSchema {
            hash: "6".repeat(64),
            setup_hash: String::new(),
            tables: vec![TableDef {
                name: "notes".to_owned(),
                placement: TablePlacement::Replicated,
                columns: Vec::new(),
                merge_fields: vec![MergeFieldDef {
                    field: "body".to_owned(),
                    kind,
                    optional: false,
                }],
                local_fields: Vec::new(),
                document: None,
                indexes: Vec::new(),
            }],
        })
        .expect("setup test store");
    store
        .merge_manifest_write(&MergeFieldManifest {
            table: "notes".to_owned(),
            row_id: "note-1".to_owned(),
            field: "body".to_owned(),
            kind,
            epoch,
            version: 1,
            frontier: Vec::new(),
            accepted_frontier: Vec::new(),
            accepted_cursor: None,
            checkpoint: None,
        })
        .expect("install test manifest");
    store
}

fn group_request(
    effect_id: &str,
    kind: MergeFieldKind,
    created_time: i64,
) -> storage::testkit::MergeGroupRequest {
    storage::testkit::MergeGroupRequest {
        effect_id: effect_id.to_owned(),
        actor_id: "00000000000000000000000000000003".to_owned(),
        table: "notes".to_owned(),
        row_id: "note-1".to_owned(),
        field: "body".to_owned(),
        kind,
        created_time,
    }
}

fn field_author_request() -> MergeFieldAuthorRequest {
    MergeFieldAuthorRequest {
        table: "notes".to_owned(),
        row_id: "note-1".to_owned(),
        field: "body".to_owned(),
        kind: MergeFieldKind::Doc,
    }
}

struct CommittedFieldAuthor {
    group_id: MergeToken,
    observation: storage::MergeObservation,
    commit_seq: i64,
}

fn commit_field_author(
    store: &EmbeddedStore,
    draft: storage::MergeFieldDraft,
    mutation_id: &str,
) -> CommittedFieldAuthor {
    let encoded = store
        .merge_field_author_encode(draft)
        .expect("encode field author");
    let group_id = encoded.group_id.clone();
    let committed = store
        .commit(
            WriteBatch {
                merge_ops: vec![MergeOp {
                    row: RowKey {
                        table: "notes".to_owned(),
                        document_id: "note-1".to_owned(),
                    },
                    field: "body".to_owned(),
                    seed: None,
                    operation: MergeOperation::FieldMerge {
                        update: encoded.into_update(),
                    },
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::terminal(
                MutationCall {
                    args: "{}".to_owned(),
                    mutation_id: mutation_id.to_owned(),
                    name: "notes:applyNativeGroup".to_owned(),
                },
                "null",
                true,
                Some(CommitPush {
                    mutation_id: mutation_id.to_owned(),
                    json: serde_json::json!({
                        "mutationId": mutation_id,
                        "commitSeq": 0,
                        "merge": [],
                        "revisionCheckpoints": [],
                    })
                    .to_string(),
                    now_ms: 1,
                    after_images_commit_ts: false,
                }),
            ),
        )
        .expect("commit field author");
    assert_eq!(committed.merge_ops.len(), 1);
    CommittedFieldAuthor {
        group_id,
        commit_seq: committed.commit_seq,
        observation: store
            .merge_observation_read("notes", "note-1", "body")
            .expect("read author observation")
            .expect("authored field observation"),
    }
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "the refusal lifecycle needs its complete descendant ordering and reopen proof in one scenario"
)]
fn terminal_refusal_is_durable_scoped_ordered_and_removed_descendants_first() {
    let behavior: Value = serde_json::from_slice(&read("binding/behavior.json"))
        .expect("decode binding behavior fixture");
    let recovery = &behavior["recovery"];
    assert_eq!(
        recovery["refusalOrder"],
        serde_json::json!(["local:3", "local:2", "local:1"])
    );
    let code = serde_json::from_value::<MergeGroupRejectionCode>(
        recovery["terminalCodeSamples"][0].clone(),
    )
    .expect("closed rejection code");
    let cause = serde_json::from_value::<MergeRecoveryCause>(recovery["terminalCause"].clone())
        .expect("bounded recovery cause");

    storage::testkit::set_merge_actor_draws(vec![[0x64; 16]]);
    let path = storage::testkit::tmp_path("merge-refusal-recovery.db");
    let store = EmbeddedStore::open(path.to_str().expect("UTF-8 path")).expect("open store");
    store
        .setup(&StoreSchema {
            hash: "6".repeat(64),
            setup_hash: String::new(),
            tables: vec![TableDef {
                name: "notes".to_owned(),
                placement: TablePlacement::Replicated,
                columns: Vec::new(),
                merge_fields: vec![MergeFieldDef {
                    field: "body".to_owned(),
                    kind: MergeFieldKind::Doc,
                    optional: false,
                }],
                local_fields: Vec::new(),
                document: None,
                indexes: Vec::new(),
            }],
        })
        .expect("setup store");
    store
        .merge_manifest_write(&MergeFieldManifest {
            table: "notes".to_owned(),
            row_id: "note-1".to_owned(),
            field: "body".to_owned(),
            kind: MergeFieldKind::Doc,
            epoch: 7,
            version: 1,
            frontier: Vec::new(),
            accepted_frontier: Vec::new(),
            accepted_cursor: None,
            checkpoint: None,
        })
        .expect("manifest");
    install_row_mapping(&store);

    let mut committed = Vec::new();
    for (index, key) in ["one", "two", "three"].into_iter().enumerate() {
        let mut draft = store
            .merge_field_author_open(field_author_request())
            .expect("open author");
        draft
            .map_assign(None, key, MergeAuthorValue::String(key.to_owned()))
            .expect("stage assignment");
        committed.push(commit_field_author(
            &store,
            draft,
            &format!("refusal-{index}"),
        ));
    }

    store
        .remote_settlement_write(&RemoteSettlementWrite {
            mutation_id: "refusal-0".to_owned(),
            expected_commit_seq: committed[0].commit_seq,
            now_ms: 20,
            outcome: RemoteSettlementOutcome::Rejected {
                schedules: Vec::new(),
                targets: Vec::new(),
                projections: Vec::new(),
                merge: Some(MergeRejection {
                    code,
                    cause: cause.clone(),
                }),
            },
        })
        .expect("retain terminal refusal");

    let queued = store
        .remote_push_envelope_read(8)
        .expect("hydrate causally rejected suffixes");
    assert_eq!(queued.len(), 2);
    assert!(queued.iter().all(|envelope| {
        serde_json::from_str::<serde_json::Value>(envelope)
            .expect("decode hydrated suffix")
            .get("merge")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|effects| effects[0].get("payload").is_some())
    }));
    store
        .remote_settlement_write(&RemoteSettlementWrite {
            mutation_id: "refusal-1".to_owned(),
            expected_commit_seq: committed[1].commit_seq,
            now_ms: 21,
            outcome: RemoteSettlementOutcome::Rejected {
                schedules: Vec::new(),
                targets: Vec::new(),
                projections: Vec::new(),
                merge: Some(MergeRejection {
                    code,
                    cause: cause.clone(),
                }),
            },
        })
        .expect("retain a rejection whose causal root was already rejected");

    assert_eq!(
        store
            .merge_refusal_count("notes", "note-1", "body")
            .unwrap(),
        3
    );
    assert_eq!(
        store
            .merge_observation_read("notes", "note-1", "body")
            .unwrap()
            .unwrap()
            .observation,
        serde_json::json!({"": {"kind": "map", "entries": []}})
    );
    let first = store
        .merge_refusal_page_read("notes", "note-1", "body", 1, None)
        .expect("first refusal page");
    let second = store
        .merge_refusal_page_read("notes", "note-1", "body", 1, Some(&first.continue_cursor))
        .expect("second refusal page");
    let third = store
        .merge_refusal_page_read("notes", "note-1", "body", 1, Some(&second.continue_cursor))
        .expect("third refusal page");
    assert_eq!(
        [
            first.page[0].id.clone(),
            second.page[0].id.clone(),
            third.page[0].id.clone(),
        ],
        [
            committed[2].group_id.clone(),
            committed[1].group_id.clone(),
            committed[0].group_id.clone(),
        ]
    );
    assert_eq!(third.page[0].code, code);
    assert_eq!(
        first.page[0].code,
        MergeGroupRejectionCode::DependencyRejected
    );
    assert_eq!(first.page[0].cause, cause);
    assert_eq!(
        store
            .merge_refusal_get("notes", "note-1", "body", &first.page[0].id)
            .expect("get scoped refusal"),
        Some(first.page[0].clone())
    );
    let mut wrong_scope = first.page[0].id.clone();
    wrong_scope.bytes[0] ^= 1;
    assert!(store
        .merge_refusal_get("notes", "note-1", "body", &wrong_scope)
        .is_err());
    assert!(third.is_done);
    assert!(store
        .merge_refusal_remove("notes", "note-1", "body", &committed[0].group_id)
        .is_err());

    drop(store);
    let store = EmbeddedStore::open(path.to_str().expect("UTF-8 path")).expect("reopen store");
    assert_eq!(
        store
            .merge_refusal_count("notes", "note-1", "body")
            .unwrap(),
        3
    );
    for item in committed.iter().rev() {
        assert!(store
            .merge_refusal_remove("notes", "note-1", "body", &item.group_id)
            .expect("remove next refusal"));
    }
    assert!(!store
        .merge_refusal_remove("notes", "note-1", "body", &committed[0].group_id)
        .expect("removal is idempotent"));
    assert_eq!(
        store
            .merge_refusal_count("notes", "note-1", "body")
            .unwrap(),
        0
    );
    assert!(store
        .merge_refusal_page_read("notes", "note-1", "body", 0, None)
        .is_err());
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "the authorized commit boundary is exercised through its complete replication lifecycle"
)]
fn prepared_group_replicates_only_through_one_authorized_mutation_commit() {
    let store = test_store("merge_author_authorized_push.db", MergeFieldKind::Doc, 7);
    store
        .id_write(&IdMapping {
            table: "notes".to_owned(),
            local_id: "note-1".to_owned(),
            mapping: IdMappingContent::Mapped {
                convex_id: "hosted-note-1".to_owned(),
            },
            created_time: 1,
            updated_time: 1,
        })
        .expect("install durable row provenance");
    let request = field_author_request();
    let mut draft = store
        .merge_field_author_open(request)
        .expect("reserve authoring group");
    draft
        .map_assign(None, "title", MergeAuthorValue::String("native".to_owned()))
        .expect("stage map assignment");
    let prepared = store
        .merge_field_author_encode(draft)
        .expect("prepare canonical group");

    assert!(store.remote_push_envelope_read(1).unwrap().is_empty());
    assert!(store
        .merge_effect_read("notes", "note-1", "body", "caller-effect-is-not-authority")
        .unwrap()
        .is_none());

    let mutation_id = "authorized-editor-mutation";
    let batch = WriteBatch {
        merge_ops: vec![MergeOp {
            row: RowKey {
                table: "notes".to_owned(),
                document_id: "note-1".to_owned(),
            },
            field: "body".to_owned(),
            seed: None,
            operation: MergeOperation::FieldMerge {
                update: prepared.update_for_testkit().to_vec(),
            },
        }],
        ..WriteBatch::default()
    };
    let options = CommitOptions::terminal(
        MutationCall {
            args: r#"{"field":"body"}"#.to_owned(),
            mutation_id: mutation_id.to_owned(),
            name: "notes:applyNativeGroup".to_owned(),
        },
        "null",
        true,
        Some(CommitPush {
            mutation_id: mutation_id.to_owned(),
            json: serde_json::json!({
                "mutationId": mutation_id,
                "commitSeq": 0,
                "merge": [],
                "revisionCheckpoints": [],
            })
            .to_string(),
            now_ms: 9,
            after_images_commit_ts: false,
        }),
    );
    let committed = store
        .commit(batch.clone(), &options)
        .expect("authorized commit");
    assert_eq!(committed.merge_ops.len(), 1);
    let effect = &committed.merge_ops[0];
    assert_eq!(effect.payload, prepared.update_for_testkit());

    let queued = store.remote_push_envelope_read(1).unwrap();
    assert_eq!(queued.len(), 1);
    let envelope: Value = serde_json::from_str(&queued[0]).expect("queued envelope");
    assert_eq!(envelope["mutationId"], mutation_id);
    assert_eq!(envelope["commitSeq"], committed.commit_seq);
    assert_eq!(envelope["merge"].as_array().unwrap().len(), 1);
    assert_eq!(envelope["merge"][0]["effectId"], effect.effect_id);
    assert_eq!(envelope["merge"][0]["hash"], effect.hash);
    assert_ne!(
        envelope["merge"][0]["effectId"],
        "caller-effect-is-not-authority"
    );

    assert!(store.commit(batch, &options).is_err());
    let epoch = store
        .merge_manifest_read("notes", "note-1", "body")
        .unwrap()
        .unwrap()
        .epoch;
    assert_eq!(
        store
            .merge_effect_page_read_after("notes", "note-1", "body", epoch, None, 8)
            .unwrap()
            .entries
            .len(),
        1
    );

    store
        .remote_settlement_write(&RemoteSettlementWrite {
            mutation_id: mutation_id.to_owned(),
            expected_commit_seq: committed.commit_seq,
            now_ms: 10,
            outcome: RemoteSettlementOutcome::Applied {
                ids: Vec::new(),
                schedules: Vec::new(),
                projections: Vec::new(),
                merge: vec![MergeRemoteWrite {
                    table: effect.table.clone(),
                    id: effect.row_id.clone(),
                    field: effect.field.clone(),
                    kind: effect.kind,
                    effect_id: effect.effect_id.clone(),
                    payload: effect.payload.clone(),
                    hash: effect.hash.clone(),
                }],
            },
        })
        .expect("settle authored group");
    assert!(store.remote_push_envelope_read(1).unwrap().is_empty());
}

#[test]
fn field_author_open_request_cannot_carry_replication_authority() {
    let accepted = serde_json::from_value::<MergeFieldAuthorRequest>(serde_json::json!({
        "table": "notes",
        "rowId": "note-1",
        "field": "body",
        "kind": "doc",
    }));
    assert!(accepted.is_ok());
    for field in ["effectId", "actorId", "createdTime"] {
        let mut value = serde_json::json!({
            "table": "notes",
            "rowId": "note-1",
            "field": "body",
            "kind": "doc",
        });
        value[field] = Value::String("caller-selected".to_owned());
        assert!(
            serde_json::from_value::<MergeFieldAuthorRequest>(value).is_err(),
            "accepted replication authority field {field}"
        );
    }
}

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "the visibility group must be checked through its authored, committed, and decoded forms"
)]
fn visibility_is_a_separate_actor_scoped_single_operation_group() {
    let behavior: Value = serde_json::from_slice(&read("binding/behavior.json"))
        .expect("decode binding behavior fixture");
    let requirement = behavior["change"]["actions"]
        .as_array()
        .expect("change actions")
        .iter()
        .find(|action| action["name"] == "author-visibility")
        .expect("author visibility requirement");
    assert_eq!(requirement["groupKind"], "visibility");
    assert_eq!(requirement["visible"], false);

    storage::testkit::set_merge_actor_draws(vec![[0x61; 16]]);
    let store = test_store("merge-author-visibility.db", MergeFieldKind::Doc, 7);
    install_row_mapping(&store);
    let mut ordinary = store
        .merge_field_author_open(field_author_request())
        .expect("open ordinary author");
    ordinary
        .map_assign(
            None,
            "title",
            MergeAuthorValue::String("visible".to_owned()),
        )
        .expect("stage ordinary group");
    let ordinary = commit_field_author(&store, ordinary, "ordinary");
    let materialized: Value = serde_json::from_slice(&read("binding/materialized-read.json"))
        .expect("materialized read fixture");
    assert_eq!(
        materialized["groupVisibility"],
        serde_json::json!({
            "target": "ordinary-same-scope-group-token",
            "cases": [
                {"name": "uncontrolled", "expected": true},
                {"name": "winning-hidden-control", "expected": false},
                {"name": "winning-visible-control", "expected": true}
            ],
            "winner": "highest-priority-actor-scoped-control",
            "unknown": null,
            "crossScope": "refused"
        })
    );
    let read_visibility = |id: &MergeToken| {
        store
            .merge_materialized_read(
                "notes",
                "note-1",
                "body",
                MergeMaterializedReadRequest::from_json(
                    &serde_json::json!({
                        "address": {"kind": "map", "ref": null},
                        "method": "visibility.get",
                        "args": {"id": id},
                    })
                    .to_string(),
                )
                .expect("visibility request"),
            )
            .expect("visibility read")
            .expect("materialized visibility")
    };
    assert_eq!(
        serde_json::from_str::<Value>(&read_visibility(&ordinary.group_id).into_json())
            .expect("uncontrolled visibility"),
        serde_json::json!({"id": ordinary.group_id, "visible": true})
    );

    let visibility = store
        .merge_field_visibility_encode(field_author_request(), &ordinary.group_id, false)
        .expect("encode visibility control");
    assert_ne!(visibility.group_id, ordinary.group_id);
    assert_ne!(visibility.operation_id, visibility.group_id);
    let decoded = merge::decode_group(visibility.update_for_testkit()).expect("decode visibility");
    assert_eq!(decoded.operations.len(), 1);
    let merge::protocol::Operation::GroupVisibilityAssign {
        group_id, visible, ..
    } = &decoded.operations[0]
    else {
        panic!("visibility encoder produced an ordinary operation");
    };
    assert!(!*visible);
    let target =
        merge::token::decode_group_token(&ordinary.group_id.bytes).expect("decode target token");
    let actor = merge::bytes::hex(&target.raw_group_id[..16]);
    let counter = u64::from_be_bytes(target.raw_group_id[16..].try_into().expect("counter bytes"));
    assert_eq!(group_id, &format!("{actor}:{counter}"));

    let committed = store
        .commit(
            WriteBatch {
                merge_ops: vec![MergeOp {
                    row: RowKey {
                        table: "notes".to_owned(),
                        document_id: "note-1".to_owned(),
                    },
                    field: "body".to_owned(),
                    seed: None,
                    operation: MergeOperation::FieldMerge {
                        update: visibility.update_for_testkit().to_vec(),
                    },
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::terminal(
                MutationCall {
                    args: "{}".to_owned(),
                    mutation_id: "visibility".to_owned(),
                    name: "notes:applyNativeGroup".to_owned(),
                },
                "null",
                true,
                Some(CommitPush {
                    mutation_id: "visibility".to_owned(),
                    json: r#"{"mutationId":"visibility","commitSeq":0,"merge":[],"revisionCheckpoints":[]}"#
                        .to_owned(),
                    now_ms: 2,
                    after_images_commit_ts: false,
                }),
            ),
    )
    .expect("commit visibility group");
    assert_eq!(committed.merge_ops.len(), 1);
    assert_eq!(
        serde_json::from_str::<Value>(&read_visibility(&ordinary.group_id).into_json())
            .expect("hidden visibility"),
        serde_json::json!({"id": ordinary.group_id, "visible": false})
    );
    assert_eq!(read_visibility(&visibility.group_id).into_json(), "null");
    assert!(store
        .merge_field_visibility_encode(field_author_request(), &visibility.group_id, true)
        .is_err());

    let restored = store
        .merge_field_visibility_encode(field_author_request(), &ordinary.group_id, true)
        .expect("encode winning visibility control");
    store
        .commit(
            WriteBatch {
                merge_ops: vec![MergeOp {
                    row: RowKey {
                        table: "notes".to_owned(),
                        document_id: "note-1".to_owned(),
                    },
                    field: "body".to_owned(),
                    seed: None,
                    operation: MergeOperation::FieldMerge {
                        update: restored.update_for_testkit().to_vec(),
                    },
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::terminal(
                MutationCall {
                    args: "{}".to_owned(),
                    mutation_id: "visibility-restored".to_owned(),
                    name: "notes:applyNativeGroup".to_owned(),
                },
                "null",
                true,
                Some(CommitPush {
                    mutation_id: "visibility-restored".to_owned(),
                    json: r#"{"mutationId":"visibility-restored","commitSeq":0,"merge":[],"revisionCheckpoints":[]}"#
                        .to_owned(),
                    now_ms: 3,
                    after_images_commit_ts: false,
                }),
            ),
        )
        .expect("commit winning visibility control");
    assert_eq!(
        serde_json::from_str::<Value>(&read_visibility(&ordinary.group_id).into_json())
            .expect("restored visibility"),
        serde_json::json!({"id": ordinary.group_id, "visible": true})
    );
}

#[test]
fn copied_capsule_stages_without_storage_and_worker_validates_the_exact_frame() {
    storage::testkit::set_merge_actor_draws(vec![[0x3c; 16]]);
    let store = test_store("merge-author-capsule.db", MergeFieldKind::Doc, 7);
    install_row_mapping(&store);
    let retained = store
        .merge_field_author_open(field_author_request())
        .expect("open retained author");
    let capsule = retained.capsule();
    let copied = capsule.clone();
    let mut caller =
        storage::MergeFieldDraft::from_capsule(&copied).expect("rehydrate copied author capsule");
    caller
        .map_assign(
            None,
            "title",
            MergeAuthorValue::String("capsule".to_owned()),
        )
        .expect("stage without store access");
    let encoded = caller.encode_capsule().expect("encode caller plan");
    let validated = store
        .merge_field_author_validate(retained, encoded)
        .expect("validate caller frame against retained reservation");

    assert_eq!(copied, capsule);
    assert!(!validated.update_for_testkit().is_empty());
    assert!(store.remote_push_envelope_read(1).unwrap().is_empty());
    assert!(store
        .merge_effect_read("notes", "note-1", "body", "capsule")
        .unwrap()
        .is_none());
}

#[test]
fn capsule_stage_and_encode_do_not_call_storage() {
    storage::testkit::set_merge_actor_draws(vec![[0x3d; 16]]);
    let store = test_store("merge-author-capsule-offline.db", MergeFieldKind::Doc, 7);
    install_row_mapping(&store);
    let draft = store
        .merge_field_author_open(field_author_request())
        .expect("open retained author");
    let capsule = draft.capsule();
    drop(draft);
    drop(store);

    let mut caller =
        storage::MergeFieldDraft::from_capsule(&capsule).expect("rehydrate copied author capsule");
    caller
        .map_assign(
            None,
            "title",
            MergeAuthorValue::String("offline".to_owned()),
        )
        .expect("stage after store close");
    assert!(!caller
        .encode_capsule()
        .expect("encode after store close")
        .update_for_testkit()
        .is_empty());
}

#[test]
fn worker_refuses_forged_capsules_frames_and_mismatched_reservations() {
    storage::testkit::set_merge_actor_draws(vec![[0x3e; 16]]);
    let store = test_store("merge-author-capsule-refusal.db", MergeFieldKind::Doc, 7);
    install_row_mapping(&store);

    let retained = store
        .merge_field_author_open(field_author_request())
        .expect("open retained author");
    let mut forged_capsule = retained.capsule();
    forged_capsule[0] ^= 1;
    assert!(storage::MergeFieldDraft::from_capsule(&forged_capsule).is_err());

    let mut caller = storage::MergeFieldDraft::from_capsule(&retained.capsule())
        .expect("rehydrate caller author");
    caller
        .map_assign(None, "title", MergeAuthorValue::String("frame".to_owned()))
        .expect("stage frame");
    let encoded = caller.encode_capsule().expect("encode frame");
    let mut frame = encoded.update_for_testkit().to_vec();
    frame[0] ^= 1;
    let forged = storage::testkit::merge_encoded_group(encoded.group_id.clone(), frame);
    assert!(store.merge_field_author_validate(retained, forged).is_err());

    let retained = store
        .merge_field_author_open(field_author_request())
        .expect("open next retained author");
    let mut wrong_scope = retained.capsule();
    wrong_scope[5] ^= 1;
    assert!(storage::MergeFieldDraft::from_capsule(&wrong_scope).is_err());

    let retained = store
        .merge_field_author_open(field_author_request())
        .expect("open third retained author");
    let other = store
        .merge_field_author_open(field_author_request())
        .expect("open mismatched reservation");
    let mut caller = storage::MergeFieldDraft::from_capsule(&other.capsule())
        .expect("rehydrate mismatched reservation");
    caller
        .map_assign(None, "title", MergeAuthorValue::String("other".to_owned()))
        .expect("stage mismatched frame");
    assert!(store
        .merge_field_author_validate(retained, caller.encode_capsule().expect("encode mismatch"))
        .is_err());
}

fn install_row_mapping(store: &EmbeddedStore) {
    store
        .id_write(&IdMapping {
            table: "notes".to_owned(),
            local_id: "note-1".to_owned(),
            mapping: IdMappingContent::Mapped {
                convex_id: "hosted-note-1".to_owned(),
            },
            created_time: 1,
            updated_time: 1,
        })
        .expect("install durable row provenance");
}

fn assign_root(draft: &mut storage::testkit::MergeGroupDraft, key: &str) -> OperationId {
    draft
        .map_assign(None, key, CanonicalValue::Boolean { value: true })
        .expect("assign root")
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "the editor observation test verifies authoring, durability, and reopen in one lifecycle"
)]
fn one_native_group_authors_the_editor_observation_and_survives_reopen() {
    let corpus: ObservationCorpus =
        serde_json::from_slice(&read("observation/cases.json")).expect("observation corpus");
    let vector = corpus
        .cases
        .iter()
        .find(|case| case.scenario == "cases/container/editor-observation.json")
        .expect("editor observation vector");
    assert_eq!(vector.kind, "doc", "{}", vector.name);
    assert_eq!(vector.group, "alice:1");
    assert_eq!(vector.version, 11);
    let scenario =
        protocol::Scenario::decode_json(&read(&vector.scenario)).expect("semantic scenario");
    let expected_frame =
        merge::bytes::decode_hex(&vector.expected_group_hex).expect("production group hex");
    let actor: [u8; 16] = merge::bytes::decode_hex(&vector.actor_hex)
        .expect("actor hex")
        .try_into()
        .expect("16-byte actor");

    let path = storage::testkit::tmp_path("merge-author-editor.db");
    let store = EmbeddedStore::open(path.to_str().expect("temporary path is UTF-8"))
        .expect("open authoring store");
    let schema = StoreSchema {
        hash: "5".repeat(64),
        setup_hash: String::new(),
        tables: vec![TableDef {
            name: "notes".to_owned(),
            placement: TablePlacement::Replicated,
            columns: Vec::new(),
            merge_fields: vec![MergeFieldDef {
                field: "body".to_owned(),
                kind: MergeFieldKind::Doc,
                optional: false,
            }],
            local_fields: Vec::new(),
            document: None,
            indexes: Vec::new(),
        }],
    };
    store.setup(&schema).expect("setup authoring store");
    store
        .merge_manifest_write(&MergeFieldManifest {
            table: "notes".to_owned(),
            row_id: "note-1".to_owned(),
            field: "body".to_owned(),
            kind: MergeFieldKind::Doc,
            epoch: vector.epoch,
            version: 1,
            frontier: Vec::new(),
            accepted_frontier: Vec::new(),
            accepted_cursor: None,
            checkpoint: None,
        })
        .expect("install manifest");
    storage::testkit::set_merge_actor_draws(vec![[0; 16], actor]);

    let abandoned = storage::testkit::merge_group_begin(
        &store,
        storage::testkit::MergeGroupRequest {
            effect_id: "abandoned".to_owned(),
            actor_id: "00000000000000000000000000000003".to_owned(),
            table: "notes".to_owned(),
            row_id: "note-1".to_owned(),
            field: "body".to_owned(),
            kind: MergeFieldKind::Doc,
            created_time: 1,
        },
    )
    .expect("begin abandoned group");
    let abandoned_id = *abandoned.group_id();
    drop(abandoned);

    let mut draft = storage::testkit::merge_group_begin(
        &store,
        storage::testkit::MergeGroupRequest {
            effect_id: "editor-transaction".to_owned(),
            actor_id: "00000000000000000000000000000003".to_owned(),
            table: "notes".to_owned(),
            row_id: "note-1".to_owned(),
            field: "body".to_owned(),
            kind: MergeFieldKind::Doc,
            created_time: 2,
        },
    )
    .expect("begin editor group");
    let group_id = *draft.group_id();
    assert_ne!(group_id, abandoned_id);

    let tree = draft
        .container_create(ContainerKind::Tree)
        .expect("create tree");
    let outline = draft.container_value(&tree).expect("tree value");
    let map_assign = draft
        .map_assign(None, "outline", outline)
        .expect("publish tree");
    let text = draft
        .container_create(ContainerKind::Text)
        .expect("create text");
    let title = draft.container_value(&text).expect("text value");
    let node = draft
        .tree_insert(
            &tree,
            None,
            None,
            CanonicalValue::Object {
                entries: vec![ObjectEntry {
                    key: "title".to_owned(),
                    value: title,
                }],
            },
        )
        .expect("insert tree node");
    let insertion = draft
        .text_insert(&text, None, "Hello")
        .expect("insert title");
    let mark = draft
        .text_mark_assign(
            &text,
            &insertion.scalars,
            "bold",
            CanonicalValue::Boolean { value: true },
            TextMarkAffinity {
                start: MarkBoundaryAffinity::Fixed,
                end: MarkBoundaryAffinity::Fixed,
            },
        )
        .expect("mark title");

    assert_group_id(&group_id);
    assert_operation_id(&map_assign);
    assert_operation_id(&insertion.operation_id);
    assert_operation_id(&mark);
    assert_node_id(&node);
    assert_scalar_ids(&insertion.scalars);
    assert_eq!(insertion.scalars.len(), 5);

    let published = storage::testkit::merge_group_publish(&store, draft).expect("publish group");
    assert_eq!(published.group_id, group_id);
    assert_eq!(published.operation_ids.len(), 6);
    assert_eq!(published.operation_ids[1], map_assign);
    assert_eq!(published.operation_ids[4], insertion.operation_id);
    assert_eq!(published.operation_ids[5], mark);
    let effect = store
        .merge_effect_read("notes", "note-1", "body", "editor-transaction")
        .expect("read authored effect")
        .expect("authored effect");
    assert_eq!(
        effect.actor_id.as_deref(),
        Some("00000000000000000000000000000003")
    );
    assert_eq!(effect.payload, expected_frame);
    let decoded = merge::decode_group(&effect.payload).expect("decode authored group");
    assert_eq!(decoded.operations.len(), 6);
    assert_eq!(decoded.epoch, vector.epoch.to_string());
    drop(store);

    let reopened = EmbeddedStore::open(path.to_str().expect("temporary path is UTF-8"))
        .expect("reopen authoring store");
    reopened.setup(&schema).expect("setup reopened store");
    let observed = reopened
        .merge_observation_read("notes", "note-1", "body")
        .expect("read observation")
        .expect("authored field");
    assert_eq!(
        observed.observation,
        remap_observation(scenario.expected, &vector.actor_hex)
    );
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "the native author surface is verified as one scoped token and observation lifecycle"
)]
fn scoped_field_authoring_returns_only_tokens_and_the_durable_editor_observation() {
    storage::testkit::set_merge_actor_draws(vec![[0x24; 16]]);
    let store = test_store("merge-field-author-editor.db", MergeFieldKind::Doc, 7);
    store
        .id_write(&IdMapping {
            table: "notes".to_owned(),
            local_id: "note-1".to_owned(),
            mapping: IdMappingContent::Mapped {
                convex_id: "hosted-note-1".to_owned(),
            },
            created_time: 1,
            updated_time: 1,
        })
        .expect("install durable row provenance");
    let abandoned = store
        .merge_field_author_open(MergeFieldAuthorRequest {
            table: "notes".to_owned(),
            row_id: "note-1".to_owned(),
            field: "body".to_owned(),
            kind: MergeFieldKind::Doc,
        })
        .expect("reserve abandoned scoped field author");
    drop(abandoned);
    let mut draft = store
        .merge_field_author_open(MergeFieldAuthorRequest {
            table: "notes".to_owned(),
            row_id: "note-1".to_owned(),
            field: "body".to_owned(),
            kind: MergeFieldKind::Doc,
        })
        .expect("begin scoped field author");
    let tree = draft
        .create_container(ContainerKind::Tree)
        .expect("create tree");
    draft
        .map_assign(
            None,
            "outline",
            MergeAuthorValue::Container {
                id: tree.id.clone(),
                kind: ContainerKind::Tree,
            },
        )
        .expect("publish tree ref");
    let text = draft
        .create_container(ContainerKind::Text)
        .expect("create text");
    let tree_start = draft
        .position_capture(
            Some(&tree.id),
            None,
            0,
            merge::token::PositionAffinity::Left,
        )
        .expect("capture tree start");
    let node = draft
        .tree_insert_at(
            Some(&tree.id),
            &tree_start,
            MergeAuthorValue::Object(vec![(
                "title".to_owned(),
                MergeAuthorValue::Container {
                    id: text.id.clone(),
                    kind: ContainerKind::Text,
                },
            )]),
        )
        .expect("insert block");
    let tree_end = draft
        .position_capture(
            Some(&tree.id),
            None,
            1,
            merge::token::PositionAffinity::Left,
        )
        .expect("capture tree end");
    let text_start = draft
        .position_capture(
            Some(&text.id),
            None,
            0,
            merge::token::PositionAffinity::Left,
        )
        .expect("capture text start");
    let insertion = draft
        .text_insert_at(Some(&text.id), &text_start, "Hello")
        .expect("insert text");
    let text_middle = draft
        .position_capture(
            Some(&text.id),
            None,
            1,
            merge::token::PositionAffinity::Right,
        )
        .expect("capture text middle");
    draft
        .text_mark_assign(
            Some(&text.id),
            &insertion.scalars,
            "bold",
            MergeAuthorValue::Boolean(true),
            TextMarkAffinity {
                start: MarkBoundaryAffinity::Fixed,
                end: MarkBoundaryAffinity::Fixed,
            },
        )
        .expect("assign bold mark");
    let published = commit_field_author(&store, draft, "field-editor");

    for token in [
        &tree.id,
        &tree.operation_id,
        &text.id,
        &text.operation_id,
        &node.id,
        &node.operation_id,
        &tree_start,
        &tree_end,
        &text_start,
        &published.group_id,
    ] {
        assert!(!token.bytes.is_empty());
        assert!(!token.key.is_empty());
    }
    assert_eq!(published.observation.epoch, 7);
    assert_eq!(published.observation.version, 2);

    let corpus: ObservationCorpus = serde_json::from_slice(&read("observation/cases.json"))
        .expect("observation corpus decodes");
    let vector = corpus
        .cases
        .into_iter()
        .find(|case| case.scenario == "cases/container/editor-observation.json")
        .expect("editor observation vector");
    let scenario: protocol::Scenario =
        serde_json::from_slice(&read(&vector.scenario)).expect("scenario");
    let group = merge::token::decode_group_token(&published.group_id.bytes)
        .expect("published group token decodes");
    let actor_hex = merge::bytes::hex(&group.raw_group_id[..16]);
    let expected = remap_observation(scenario.expected, &actor_hex);
    assert_eq!(published.observation.observation, expected);

    let materialized_fixture: Value =
        serde_json::from_slice(&read("binding/materialized-read.json"))
            .expect("materialized-read fixture decodes");
    assert!(materialized_fixture["positionedLists"]
        .as_array()
        .is_some_and(|cases| !cases.is_empty()));
    let root = serde_json::json!({
        "address": {"kind": "map", "ref": null},
        "method": "get",
        "args": {"key": "outline"},
    });
    let root = store
        .merge_materialized_read(
            "notes",
            "note-1",
            "body",
            MergeMaterializedReadRequest::from_json(&root.to_string()).expect("root read request"),
        )
        .expect("root materialized read")
        .expect("root field exists");
    let root: Value = serde_json::from_str(&root.into_json()).expect("root read result");
    assert_eq!(root["value"]["kind"], "tree");
    assert_eq!(root["value"]["id"], serde_json::to_value(&tree.id).unwrap());

    let tree_list = serde_json::json!({
        "address": {"kind": "tree", "ref": {"id": tree.id.clone(), "kind": "tree"}},
        "method": "list",
        "args": {
            "parentNodeId": null,
            "position": tree_start.clone(),
            "paginationOpts": {"numItems": 64, "cursor": null},
        },
    });
    let tree_list = store
        .merge_materialized_read(
            "notes",
            "note-1",
            "body",
            MergeMaterializedReadRequest::from_json(&tree_list.to_string())
                .expect("tree list request"),
        )
        .expect("tree materialized read")
        .expect("tree field exists");
    let tree_list: Value = serde_json::from_str(&tree_list.into_json()).expect("tree list result");
    assert_eq!(
        tree_list["page"][0]["id"],
        serde_json::to_value(&node.id).unwrap()
    );

    let text_list = serde_json::json!({
        "address": {"kind": "text", "ref": {"id": text.id.clone(), "kind": "text"}},
        "method": "list",
        "args": {
            "position": text_middle,
            "paginationOpts": {"numItems": 64, "cursor": null},
        },
    });
    let text_list = store
        .merge_materialized_read(
            "notes",
            "note-1",
            "body",
            MergeMaterializedReadRequest::from_json(&text_list.to_string())
                .expect("text list request"),
        )
        .expect("text materialized read")
        .expect("text field exists");
    let text_list: Value = serde_json::from_str(&text_list.into_json()).expect("text list result");
    assert_eq!(text_list["page"][0]["text"], "ello");

    let text_locate = serde_json::json!({
        "address": {"kind": "text", "ref": {"id": text.id.clone(), "kind": "text"}},
        "method": "position.locate",
        "args": {"position": text_middle.clone()},
    });
    let text_locate = store
        .merge_materialized_read(
            "notes",
            "note-1",
            "body",
            MergeMaterializedReadRequest::from_json(&text_locate.to_string())
                .expect("text locate request"),
        )
        .expect("text locate")
        .expect("text field exists");
    assert_eq!(text_locate.into_json(), r#""1""#);

    let tree_locate = serde_json::json!({
        "address": {"kind": "tree", "ref": {"id": tree.id.clone(), "kind": "tree"}},
        "method": "position.locate",
        "args": {"position": tree_end.clone()},
    });
    let tree_locate = store
        .merge_materialized_read(
            "notes",
            "note-1",
            "body",
            MergeMaterializedReadRequest::from_json(&tree_locate.to_string())
                .expect("tree locate request"),
        )
        .expect("tree locate")
        .expect("tree field exists");
    assert_eq!(
        serde_json::from_str::<Value>(&tree_locate.into_json()).unwrap(),
        serde_json::json!({"parentNodeId": null, "index": "1"})
    );

    let mark_get = serde_json::json!({
        "address": {"kind": "text", "ref": {"id": text.id.clone(), "kind": "text"}},
        "method": "mark.get",
        "args": {"scalarId": insertion.scalars[0].clone(), "key": "bold"},
    });
    let mark_get = store
        .merge_materialized_read(
            "notes",
            "note-1",
            "body",
            MergeMaterializedReadRequest::from_json(&mark_get.to_string())
                .expect("mark get request"),
        )
        .expect("mark get")
        .expect("text field exists");
    let mark_get: Value = serde_json::from_str(&mark_get.into_json()).expect("mark get result");
    assert_eq!(mark_get["key"], "bold");
    assert_eq!(
        mark_get["value"],
        serde_json::json!({"type": "boolean", "value": true})
    );
}

#[test]
fn materialized_text_cache_miss_and_hit_preserve_exact_response_bytes() {
    storage::testkit::set_merge_actor_draws(vec![[0x2c; 16]]);
    let store = test_store(
        "merge-materialized-cache-parity.db",
        MergeFieldKind::Text,
        7,
    );
    install_row_mapping(&store);
    let mut draft = store
        .merge_field_author_open(MergeFieldAuthorRequest {
            table: "notes".to_owned(),
            row_id: "note-1".to_owned(),
            field: "body".to_owned(),
            kind: MergeFieldKind::Text,
        })
        .expect("open text author");
    let start = draft
        .position_capture(None, None, 0, merge::token::PositionAffinity::Left)
        .expect("capture text start");
    draft
        .text_insert_at(None, &start, "cache parity")
        .expect("insert text");
    let _ = commit_field_author(&store, draft, "cache-parity");
    let request = serde_json::json!({
        "address": {"kind": "text", "ref": null},
        "method": "list",
        "args": {"position": null, "paginationOpts": {"numItems": 64, "cursor": null}},
    });
    let read = || {
        store
            .merge_materialized_read(
                "notes",
                "note-1",
                "body",
                MergeMaterializedReadRequest::from_json(&request.to_string())
                    .expect("text read request"),
            )
            .expect("text materialized read")
            .expect("text materialized field")
            .into_json()
    };
    storage::testkit::merge_hydrated_cache_clear(&store);
    assert_eq!(storage::testkit::merge_hydrated_cache_len(&store), 0);
    let cold = read();
    assert_eq!(storage::testkit::merge_hydrated_cache_len(&store), 1);
    let warm = read();
    storage::testkit::merge_hydrated_cache_clear(&store);
    assert_eq!(cold, warm);
    assert_eq!(cold, read());
}

#[test]
fn materialized_activity_distinguishes_active_dormant_and_unknown_containers() {
    storage::testkit::set_merge_actor_draws(vec![[0x2d; 16]]);
    let store = test_store("merge-materialized-activity.db", MergeFieldKind::Doc, 7);
    install_row_mapping(&store);
    let mut draft = store
        .merge_field_author_open(field_author_request())
        .expect("open activity author");
    let active = draft
        .create_container(ContainerKind::Text)
        .expect("create active text");
    draft
        .map_assign(
            None,
            "active",
            MergeAuthorValue::Container {
                id: active.id.clone(),
                kind: ContainerKind::Text,
            },
        )
        .expect("publish active text");
    let dormant = draft
        .create_container(ContainerKind::Text)
        .expect("create dormant text");
    draft
        .map_assign(
            None,
            "discarded",
            MergeAuthorValue::Container {
                id: dormant.id.clone(),
                kind: ContainerKind::Text,
            },
        )
        .expect("publish dormant text");
    commit_field_author(&store, draft, "materialized-activity");
    let mut replacement = store
        .merge_field_author_open(field_author_request())
        .expect("open activity replacement");
    let current = replacement
        .create_container(ContainerKind::Text)
        .expect("create replacement text");
    replacement
        .map_assign(
            None,
            "discarded",
            MergeAuthorValue::Container {
                id: current.id,
                kind: ContainerKind::Text,
            },
        )
        .expect("replace dormant text owner");
    commit_field_author(&store, replacement, "materialized-activity-replacement");

    let mut unknown = dormant.id.clone();
    *unknown.bytes.last_mut().expect("identity ordinal") ^= 0x40;
    unknown.key = merge::token::identity_token_key(&unknown.bytes);
    let cases = [
        (active.id, serde_json::json!("active")),
        (dormant.id, serde_json::json!("dormant")),
        (unknown, Value::Null),
    ];
    let fixture: Value = serde_json::from_slice(&read("binding/materialized-read.json"))
        .expect("materialized-read fixture");
    for expected in cases.iter().map(|(_, expected)| expected) {
        assert!(fixture["containerActivity"]
            .as_array()
            .expect("activity cases")
            .iter()
            .any(|case| &case["expected"] == expected));
    }
    for (id, expected) in cases {
        let request = serde_json::json!({
            "address": {"kind": "text", "ref": {"id": id, "kind": "text"}},
            "method": "activity",
            "args": {},
        });
        let result = store
            .merge_materialized_read(
                "notes",
                "note-1",
                "body",
                MergeMaterializedReadRequest::from_json(&request.to_string())
                    .expect("activity request"),
            )
            .expect("activity read")
            .expect("activity field exists");
        assert_eq!(
            serde_json::from_str::<Value>(&result.into_json()).expect("activity result"),
            expected
        );
    }
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "the scope validation fixture keeps every independent token rejection in one public boundary"
)]
fn scoped_tokens_reparse_and_validate_key_scope_epoch_kind_and_membership() {
    storage::testkit::set_merge_actor_draws(vec![[0x25; 16]]);
    let store = test_store("merge-field-author-tokens.db", MergeFieldKind::Doc, 7);
    install_row_mapping(&store);
    let behavior: Value = serde_json::from_slice(&read("binding/behavior.json"))
        .expect("binding behavior fixture decodes");
    let token_fixture = &behavior["identityToken"];
    let expected = &token_fixture["expected"];

    let mut source = store
        .merge_field_author_open(field_author_request())
        .expect("begin token source");
    let tree = source
        .create_container(ContainerKind::Tree)
        .expect("create source tree");

    let mut forged = tree.id.clone();
    forged.key.push('x');
    let error = source
        .tree_insert(&forged, None, None, MergeAuthorValue::Null)
        .expect_err("forged token key is refused");
    assert!(error.to_string().contains("forged"));

    let error = source
        .tree_insert(&tree.operation_id, None, None, MergeAuthorValue::Null)
        .expect_err("operation token cannot select a container");
    assert!(error
        .to_string()
        .contains(expected["wrongKind"].as_str().expect("wrong kind label")));

    let decoded = merge::token::decode_identity_token(&tree.id.bytes)
        .expect("container identity token decodes");
    let mut stale_value = decoded.clone();
    stale_value.epoch += 1;
    let stale_bytes = merge::token::encode_identity_token(&stale_value)
        .expect("stale identity token encodes")
        .to_vec();
    let stale = MergeToken {
        key: merge::token::identity_token_key(&stale_bytes),
        bytes: stale_bytes,
    };
    let error = source
        .tree_insert(&stale, None, None, MergeAuthorValue::Null)
        .expect_err("stale token is refused");
    assert!(error.to_string().contains(
        expected["staleAfterRestore"]
            .as_str()
            .expect("stale epoch label")
    ));

    let mut cross_scope_value = decoded;
    cross_scope_value.field_lineage_key = merge::bytes::decode_hex_array(
        token_fixture["otherLineageKeyHex"]
            .as_str()
            .expect("other lineage key"),
    )
    .expect("other lineage key decodes");
    let cross_scope_bytes = merge::token::encode_identity_token(&cross_scope_value)
        .expect("cross-scope identity token encodes")
        .to_vec();
    let cross_scope = MergeToken {
        key: merge::token::identity_token_key(&cross_scope_bytes),
        bytes: cross_scope_bytes,
    };
    let error = source
        .tree_insert(&cross_scope, None, None, MergeAuthorValue::Null)
        .expect_err("cross-scope token is refused");
    assert!(error.to_string().contains(
        expected["crossScope"]
            .as_str()
            .expect("scope mismatch label")
    ));

    let mut unpublished = store
        .merge_field_author_open(field_author_request())
        .expect("begin unpublished draft");
    let unpublished_tree = unpublished
        .create_container(ContainerKind::Tree)
        .expect("create unpublished tree");
    assert!(source
        .tree_insert(&unpublished_tree.id, None, None, MergeAuthorValue::Null)
        .is_err());
    drop(unpublished);

    source
        .map_assign(
            None,
            "outline",
            MergeAuthorValue::Container {
                id: tree.id.clone(),
                kind: ContainerKind::Tree,
            },
        )
        .expect("publish source tree reference");
    commit_field_author(&store, source, "token-source");

    let mut consumer = store
        .merge_field_author_open(field_author_request())
        .expect("begin token consumer");
    consumer
        .tree_insert(&tree.id, None, None, MergeAuthorValue::Null)
        .expect("materialized container token remains a selector");
    assert!(consumer
        .map_assign(
            None,
            "republish",
            MergeAuthorValue::Container {
                id: tree.id,
                kind: ContainerKind::Tree,
            },
        )
        .is_err());
    commit_field_author(&store, consumer, "token-consumer");
}

#[test]
fn group_positions_are_draft_local_scoped_and_fail_without_consuming_an_ordinal() {
    storage::testkit::set_merge_actor_draws(vec![[0x26; 16]]);
    let store = test_store("merge-field-author-positions.db", MergeFieldKind::Doc, 7);
    install_row_mapping(&store);
    let mut source = store
        .merge_field_author_open(field_author_request())
        .expect("begin position source");
    let tree = source
        .create_container(ContainerKind::Tree)
        .expect("create tree");
    let other_tree = source
        .create_container(ContainerKind::Tree)
        .expect("create other tree");
    let text = source
        .create_container(ContainerKind::Text)
        .expect("create text");
    let position = source
        .position_capture(
            Some(&tree.id),
            None,
            0,
            merge::token::PositionAffinity::Left,
        )
        .expect("capture tree start");

    let mut forged = position.clone();
    forged.key.push('x');
    assert!(source
        .tree_insert_at(Some(&tree.id), &forged, MergeAuthorValue::Null)
        .is_err());
    assert!(source
        .tree_insert_at(Some(&other_tree.id), &position, MergeAuthorValue::Null)
        .is_err());
    assert!(source
        .text_insert_at(Some(&text.id), &position, "wrong kind")
        .is_err());

    let mut other = store
        .merge_field_author_open(field_author_request())
        .expect("begin other draft");
    assert!(other
        .tree_insert_at(Some(&tree.id), &position, MergeAuthorValue::Null)
        .is_err());
    drop(other);

    let node = source
        .tree_insert_at(Some(&tree.id), &position, MergeAuthorValue::Null)
        .expect("valid insert after refusals");
    let node_identity = merge::token::decode_identity_token(&node.operation_id.bytes)
        .expect("node operation token");
    assert_eq!(node_identity.raw_identity[24], 3);
    assert!(source
        .position_capture(
            Some(&other_tree.id),
            Some(&node.id),
            0,
            merge::token::PositionAffinity::Left,
        )
        .is_err());
    let other_start = source
        .position_capture(
            Some(&other_tree.id),
            None,
            0,
            merge::token::PositionAffinity::Right,
        )
        .expect("capture other tree start");
    let after_parent_refusal = source
        .tree_insert_at(Some(&other_tree.id), &other_start, MergeAuthorValue::Null)
        .expect("valid insert after wrong-parent refusal");
    let identity = merge::token::decode_identity_token(&after_parent_refusal.operation_id.bytes)
        .expect("node operation token");
    assert_eq!(identity.raw_identity[24], 4);
}

#[test]
fn malformed_canonical_values_are_refused_without_consuming_an_ordinal() {
    storage::testkit::set_merge_actor_draws(vec![[0x27; 16]]);
    let store = test_store("merge-field-author-values.db", MergeFieldKind::Doc, 7);
    install_row_mapping(&store);
    let mut draft = store
        .merge_field_author_open(field_author_request())
        .expect("begin value draft");
    for value in [
        MergeAuthorValue::Integer("01".to_owned()),
        MergeAuthorValue::Float("7FF8000000000000".to_owned()),
        MergeAuthorValue::Float("7ff0000000000001".to_owned()),
        MergeAuthorValue::Bytes("!".to_owned()),
    ] {
        assert!(draft.map_assign(None, "invalid", value).is_err());
    }
    let operation = draft
        .map_assign(None, "valid", MergeAuthorValue::Integer("1".to_owned()))
        .expect("valid canonical value after refusals");
    let identity =
        merge::token::decode_identity_token(&operation.bytes).expect("operation identity token");
    assert_eq!(identity.raw_identity[24], 0);
}

#[test]
fn a_draft_cannot_publish_through_another_store() {
    storage::testkit::set_merge_actor_draws(vec![[0x11; 16]]);
    let source = test_store("merge-author-source.db", MergeFieldKind::Doc, 7);
    let destination = test_store("merge-author-destination.db", MergeFieldKind::Doc, 7);
    let mut draft = storage::testkit::merge_group_begin(
        &source,
        group_request("cross-store", MergeFieldKind::Doc, 1),
    )
    .expect("begin source draft");
    assign_root(&mut draft, "source");

    assert!(storage::testkit::merge_group_publish(&destination, draft).is_err());
    assert!(destination
        .merge_effect_read("notes", "note-1", "body", "cross-store")
        .expect("read destination effect")
        .is_none());
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "the draft rejection matrix covers every invalid membership and publication transition together"
)]
fn draft_rejects_wrong_kinds_duplicate_publication_and_foreign_members() {
    storage::testkit::set_merge_actor_draws(vec![[0x12; 16]]);
    let count = test_store("merge-author-count-kind.db", MergeFieldKind::Count, 7);
    let mut wrong_root = storage::testkit::merge_group_begin(
        &count,
        group_request("wrong-root", MergeFieldKind::Count, 1),
    )
    .expect("begin count draft");
    assert!(wrong_root
        .map_assign(None, "wrong", CanonicalValue::Boolean { value: true })
        .is_err());

    storage::testkit::set_merge_actor_draws(vec![[0x13; 16]]);
    let store = test_store("merge-author-members.db", MergeFieldKind::Doc, 7);
    let mut duplicate = storage::testkit::merge_group_begin(
        &store,
        group_request("duplicate-owner", MergeFieldKind::Doc, 1),
    )
    .expect("begin duplicate draft");
    let tree = duplicate
        .container_create(ContainerKind::Tree)
        .expect("create duplicate tree");
    let first = duplicate.container_value(&tree).expect("first tree ref");
    let second = duplicate.container_value(&tree).expect("second tree ref");
    duplicate
        .map_assign(
            None,
            "duplicate",
            CanonicalValue::Array {
                items: vec![first, second],
            },
        )
        .expect("stage duplicate publication");
    assert!(storage::testkit::merge_group_publish(&store, duplicate).is_err());

    let mut source = storage::testkit::merge_group_begin(
        &store,
        group_request("member-source", MergeFieldKind::Doc, 2),
    )
    .expect("begin member source");
    let source_tree = source
        .container_create(ContainerKind::Tree)
        .expect("create source tree");
    let source_tree_value = source
        .container_value(&source_tree)
        .expect("source tree value");
    source
        .map_assign(None, "source-tree", source_tree_value)
        .expect("publish source tree ref");
    let foreign_node = source
        .tree_insert(
            &source_tree,
            None,
            None,
            CanonicalValue::Boolean { value: true },
        )
        .expect("insert foreign node");
    let source_text = source
        .container_create(ContainerKind::Text)
        .expect("create source text");
    let source_text_value = source
        .container_value(&source_text)
        .expect("source text value");
    source
        .map_assign(None, "source-text", source_text_value)
        .expect("publish source text ref");
    let foreign_scalars = source
        .text_insert(&source_text, None, "x")
        .expect("insert foreign scalar")
        .scalars;

    let mut target = storage::testkit::merge_group_begin(
        &store,
        group_request("member-target", MergeFieldKind::Doc, 3),
    )
    .expect("begin member target");
    let target_tree = target
        .container_create(ContainerKind::Tree)
        .expect("create target tree");
    assert!(target
        .tree_insert(
            &target_tree,
            Some(&foreign_node),
            None,
            CanonicalValue::Boolean { value: true },
        )
        .is_err());
    let target_text = target
        .container_create(ContainerKind::Text)
        .expect("create target text");
    assert!(target
        .text_mark_assign(
            &target_text,
            &foreign_scalars,
            "bold",
            CanonicalValue::Boolean { value: true },
            TextMarkAffinity {
                start: MarkBoundaryAffinity::Fixed,
                end: MarkBoundaryAffinity::Fixed,
            },
        )
        .is_err());

    let mut cross_container = storage::testkit::merge_group_begin(
        &store,
        group_request("cross-container", MergeFieldKind::Doc, 4),
    )
    .expect("begin cross-container draft");
    let first_tree = cross_container
        .container_create(ContainerKind::Tree)
        .expect("create first tree");
    let second_tree = cross_container
        .container_create(ContainerKind::Tree)
        .expect("create second tree");
    let first_node = cross_container
        .tree_insert(
            &first_tree,
            None,
            None,
            CanonicalValue::Boolean { value: true },
        )
        .expect("insert first-tree node");
    assert!(cross_container
        .tree_insert(
            &second_tree,
            Some(&first_node),
            None,
            CanonicalValue::Boolean { value: true },
        )
        .is_err());
    let first_text = cross_container
        .container_create(ContainerKind::Text)
        .expect("create first text");
    let second_text = cross_container
        .container_create(ContainerKind::Text)
        .expect("create second text");
    let first_text_scalars = cross_container
        .text_insert(&first_text, None, "x")
        .expect("insert first text")
        .scalars;
    assert!(cross_container
        .text_mark_assign(
            &second_text,
            &first_text_scalars,
            "bold",
            CanonicalValue::Boolean { value: true },
            TextMarkAffinity {
                start: MarkBoundaryAffinity::Fixed,
                end: MarkBoundaryAffinity::Fixed,
            },
        )
        .is_err());

    let mut unrooted = storage::testkit::merge_group_begin(
        &store,
        group_request("unrooted", MergeFieldKind::Doc, 5),
    )
    .expect("begin unrooted draft");
    unrooted
        .container_create(ContainerKind::Tree)
        .expect("create unrooted tree");
    assign_root(&mut unrooted, "primitive");
    assert!(storage::testkit::merge_group_publish(&store, unrooted).is_err());

    let mut self_owned = storage::testkit::merge_group_begin(
        &store,
        group_request("self-owned", MergeFieldKind::Doc, 6),
    )
    .expect("begin self-owned draft");
    let map = self_owned
        .container_create(ContainerKind::Map)
        .expect("create self-owned map");
    let map_value = self_owned.container_value(&map).expect("self map value");
    self_owned
        .map_assign(Some(&map), "self", map_value)
        .expect("stage self ownership");
    assert!(storage::testkit::merge_group_publish(&store, self_owned).is_err());

    let mut cycle =
        storage::testkit::merge_group_begin(&store, group_request("cycle", MergeFieldKind::Doc, 7))
            .expect("begin cyclic draft");
    let first = cycle
        .container_create(ContainerKind::Map)
        .expect("create first map");
    let second = cycle
        .container_create(ContainerKind::Map)
        .expect("create second map");
    let second_value = cycle.container_value(&second).expect("second map value");
    cycle
        .map_assign(Some(&first), "second", second_value)
        .expect("stage first ownership edge");
    let first_value = cycle.container_value(&first).expect("first map value");
    cycle
        .map_assign(Some(&second), "first", first_value)
        .expect("stage second ownership edge");
    assert!(storage::testkit::merge_group_publish(&store, cycle).is_err());
}

#[test]
fn frozen_view_admits_prior_container_node_and_scalar_membership() {
    storage::testkit::set_merge_actor_draws(vec![[0x17; 16]]);
    let store = test_store("merge-author-prior-members.db", MergeFieldKind::Doc, 7);
    let mut source = storage::testkit::merge_group_begin(
        &store,
        group_request("prior-source", MergeFieldKind::Doc, 1),
    )
    .expect("begin prior source");
    let tree = source
        .container_create(ContainerKind::Tree)
        .expect("create prior tree");
    let tree_value = source.container_value(&tree).expect("prior tree value");
    source
        .map_assign(None, "tree", tree_value.clone())
        .expect("publish prior tree ref");
    let node = source
        .tree_insert(&tree, None, None, CanonicalValue::Boolean { value: true })
        .expect("insert prior node");
    let text = source
        .container_create(ContainerKind::Text)
        .expect("create prior text");
    let text_value = source.container_value(&text).expect("prior text value");
    source
        .map_assign(None, "text", text_value)
        .expect("publish prior text ref");
    let scalars = source
        .text_insert(&text, None, "x")
        .expect("insert prior scalar")
        .scalars;
    storage::testkit::merge_group_publish(&store, source).expect("publish prior source");
    let mut next = storage::testkit::merge_group_begin(
        &store,
        group_request("prior-next", MergeFieldKind::Doc, 2),
    )
    .expect("begin prior consumer");
    assert!(next.map_assign(None, "republish", tree_value).is_err());
    next.tree_insert(
        &tree,
        Some(&node),
        None,
        CanonicalValue::Boolean { value: false },
    )
    .expect("insert under prior node");
    next.text_mark_assign(
        &text,
        &scalars,
        "bold",
        CanonicalValue::Boolean { value: true },
        TextMarkAffinity {
            start: MarkBoundaryAffinity::Fixed,
            end: MarkBoundaryAffinity::Fixed,
        },
    )
    .expect("mark prior scalar");
    storage::testkit::merge_group_publish(&store, next).expect("publish prior consumer");
}

#[test]
fn text_marks_require_a_nonempty_contiguous_unique_scalar_range() {
    storage::testkit::set_merge_actor_draws(vec![[0x19; 16]]);
    let store = test_store("merge-author-mark-range.db", MergeFieldKind::Doc, 7);
    let mut draft = storage::testkit::merge_group_begin(
        &store,
        group_request("mark-range", MergeFieldKind::Doc, 1),
    )
    .expect("begin mark range draft");
    let text = draft
        .container_create(ContainerKind::Text)
        .expect("create text");
    let text_value = draft.container_value(&text).expect("text value");
    draft
        .map_assign(None, "text", text_value)
        .expect("publish text ref");
    let scalars = draft
        .text_insert(&text, None, "abc")
        .expect("insert text")
        .scalars;
    let affinity = TextMarkAffinity {
        start: MarkBoundaryAffinity::Fixed,
        end: MarkBoundaryAffinity::Fixed,
    };
    assert!(draft
        .text_mark_assign(
            &text,
            &[],
            "empty",
            CanonicalValue::Boolean { value: true },
            affinity,
        )
        .is_err());
    assert!(draft
        .text_mark_assign(
            &text,
            &[scalars[0], scalars[0]],
            "duplicate",
            CanonicalValue::Boolean { value: true },
            affinity,
        )
        .is_err());
    assert!(draft
        .text_mark_assign(
            &text,
            &[scalars[0], scalars[2]],
            "gap",
            CanonicalValue::Boolean { value: true },
            affinity,
        )
        .is_err());
    draft
        .text_mark_assign(
            &text,
            &scalars[..2],
            "bold",
            CanonicalValue::Boolean { value: true },
            affinity,
        )
        .expect("contiguous mark range");
    storage::testkit::merge_group_publish(&store, draft).expect("publish mark range draft");
}

#[test]
fn failed_publish_rolls_back_and_keeps_the_reserved_gap() {
    storage::testkit::set_merge_actor_draws(vec![[0x14; 16]]);
    let store = test_store("merge-author-publish-fault.db", MergeFieldKind::Doc, 7);
    let mut failed = storage::testkit::merge_group_begin(
        &store,
        group_request("failed", MergeFieldKind::Doc, 1),
    )
    .expect("begin failed draft");
    assign_root(&mut failed, "failed");
    storage::testkit::fail_next_merge_publish();
    assert!(storage::testkit::merge_group_publish(&store, failed).is_err());
    assert!(store
        .merge_effect_read("notes", "note-1", "body", "failed")
        .expect("read failed effect")
        .is_none());

    let mut next =
        storage::testkit::merge_group_begin(&store, group_request("next", MergeFieldKind::Doc, 2))
            .expect("begin next draft");
    assign_root(&mut next, "next");
    storage::testkit::merge_group_publish(&store, next).expect("publish next draft");
    let effect = store
        .merge_effect_read("notes", "note-1", "body", "next")
        .expect("read next effect")
        .expect("next effect");
    assert_eq!(
        merge::decode_group(&effect.payload)
            .expect("decode next group")
            .counter,
        "1"
    );
}

#[test]
fn stale_epoch_draft_is_refused_without_an_effect() {
    storage::testkit::set_merge_actor_draws(vec![[0x15; 16]]);
    let store = test_store("merge-author-stale.db", MergeFieldKind::Doc, 7);
    let mut draft =
        storage::testkit::merge_group_begin(&store, group_request("stale", MergeFieldKind::Doc, 1))
            .expect("begin stale draft");
    assign_root(&mut draft, "stale");
    store
        .merge_manifest_write(&MergeFieldManifest {
            table: "notes".to_owned(),
            row_id: "note-1".to_owned(),
            field: "body".to_owned(),
            kind: MergeFieldKind::Doc,
            epoch: 8,
            version: 2,
            frontier: Vec::new(),
            accepted_frontier: Vec::new(),
            accepted_cursor: None,
            checkpoint: None,
        })
        .expect("advance epoch");

    assert!(storage::testkit::merge_group_publish(&store, draft).is_err());
    assert!(store
        .merge_effect_read("notes", "note-1", "body", "stale")
        .expect("read stale effect")
        .is_none());
}

#[test]
fn intervening_write_does_not_change_a_drafts_frozen_context() {
    storage::testkit::set_merge_actor_draws(vec![[0x16; 16]]);
    let store = test_store("merge-author-frozen-context.db", MergeFieldKind::Doc, 7);
    let mut early =
        storage::testkit::merge_group_begin(&store, group_request("early", MergeFieldKind::Doc, 1))
            .expect("begin early draft");
    assign_root(&mut early, "early");
    let mut intervening = storage::testkit::merge_group_begin(
        &store,
        group_request("intervening", MergeFieldKind::Doc, 2),
    )
    .expect("begin intervening draft");
    assign_root(&mut intervening, "intervening");
    storage::testkit::merge_group_publish(&store, intervening).expect("publish intervening draft");
    storage::testkit::merge_group_publish(&store, early).expect("publish early draft");

    // Both drafts were begun on the empty field, so both stand on the empty clock — the one
    // published second included, whatever landed in between.
    for effect_id in ["early", "intervening"] {
        let effect = store
            .merge_effect_read("notes", "note-1", "body", effect_id)
            .expect("read frozen effect")
            .expect("frozen effect");
        assert_eq!(
            merge::decode_group(&effect.payload)
                .expect("decode frozen group")
                .context_root,
            Some(merge::engine::empty_context_root(7))
        );
    }
    let mut later =
        storage::testkit::merge_group_begin(&store, group_request("later", MergeFieldKind::Doc, 3))
            .expect("begin later draft");
    assign_root(&mut later, "later");
    storage::testkit::merge_group_publish(&store, later).expect("publish later draft");
    let effect = store
        .merge_effect_read("notes", "note-1", "body", "later")
        .expect("read later effect")
        .expect("later effect");
    assert_ne!(
        merge::decode_group(&effect.payload)
            .expect("decode later group")
            .context_root,
        Some(merge::engine::empty_context_root(7))
    );
}

#[test]
fn migration_cutover_invalidates_a_draft_before_publication() {
    storage::testkit::set_merge_actor_draws(vec![[0x18; 16]]);
    let store = test_store("merge-author-cutover.db", MergeFieldKind::Doc, 7);
    let mut draft = storage::testkit::merge_group_begin(
        &store,
        group_request("pre-cutover", MergeFieldKind::Doc, 1),
    )
    .expect("begin pre-cutover draft");
    assign_root(&mut draft, "pre-cutover");

    let target = StoreSchema {
        hash: "7".repeat(64),
        setup_hash: String::new(),
        tables: vec![TableDef {
            name: "notes".to_owned(),
            placement: TablePlacement::Replicated,
            columns: Vec::new(),
            merge_fields: vec![MergeFieldDef {
                field: "body".to_owned(),
                kind: MergeFieldKind::Doc,
                optional: false,
            }],
            local_fields: Vec::new(),
            document: None,
            indexes: Vec::new(),
        }],
    };
    let candidate = storage::testkit::prepare_migration(&store, &target).expect("begin migration");
    assert!(store
        .migration_queue_policy_write(
            candidate.candidate_generation,
            r#"{"collectComplete":true,"thresholds":[]}"#,
        )
        .expect("complete migration queue policy"));
    storage::testkit::cutover_migration(&store, &target, candidate.candidate_generation)
        .expect("commit migration");

    assert!(storage::testkit::merge_group_publish(&store, draft).is_err());
    assert!(store
        .merge_effect_read("notes", "note-1", "body", "pre-cutover")
        .expect("read pre-cutover effect")
        .is_none());
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "the operation surface needs each registered operation in one scoped token contract"
)]
fn field_author_exposes_every_registered_native_operation_through_scoped_tokens() {
    let fixture: Value = serde_json::from_slice(&read("production-codec/operation.json"))
        .expect("operation vectors");
    let fixture_types = fixture["cases"]
        .as_array()
        .expect("operation cases")
        .iter()
        .filter(|case| case["expected"]["status"] == "valid")
        .filter_map(|case| case["expected"]["type"].as_str())
        .collect::<std::collections::BTreeSet<_>>();

    storage::testkit::set_merge_actor_draws(vec![[0x2a; 16]]);
    let store = test_store("merge-author-operations.db", MergeFieldKind::Doc, 7);
    install_row_mapping(&store);
    let mut draft = store
        .merge_field_author_open(field_author_request())
        .expect("open field author");

    let mut create = |key: &str, kind| {
        let created = draft.create_container(kind).expect("create container");
        draft
            .map_assign(
                None,
                key,
                MergeAuthorValue::Container {
                    id: created.id.clone(),
                    kind,
                },
            )
            .expect("publish container");
        created.id
    };
    let register = create("register", ContainerKind::Register);
    let count = create("count", ContainerKind::Count);
    let set = create("set", ContainerKind::Set);
    let sequence = create("sequence", ContainerKind::Sequence);
    let tree = create("tree", ContainerKind::Tree);
    let text = create("text", ContainerKind::Text);

    draft
        .register_assign(Some(&register), MergeAuthorValue::Null)
        .expect("register assign");
    draft.count_add(Some(&count), "1").expect("count add");
    draft
        .set_add(Some(&set), MergeAuthorValue::String("member".to_owned()))
        .expect("set add");
    draft
        .set_retract(Some(&set), MergeAuthorValue::String("member".to_owned()))
        .expect("set retract");
    draft.map_retract(None, "obsolete").expect("map retract");

    let start = draft
        .position_capture(
            Some(&sequence),
            None,
            0,
            merge::token::PositionAffinity::Left,
        )
        .expect("sequence start");
    let first = draft
        .sequence_insert_at(
            Some(&sequence),
            &start,
            MergeAuthorValue::String("first".to_owned()),
        )
        .expect("first element");
    let end = draft
        .position_capture(
            Some(&sequence),
            None,
            1,
            merge::token::PositionAffinity::Right,
        )
        .expect("sequence end");
    let second = draft
        .sequence_insert_at(
            Some(&sequence),
            &end,
            MergeAuthorValue::String("second".to_owned()),
        )
        .expect("second element");
    assert_eq!(
        merge::token::decode_identity_token(&second.position_id.bytes)
            .expect("sequence insertion position")
            .kind,
        merge::token::IdentityKind::Position
    );
    let moved = draft
        .sequence_move_at(Some(&sequence), &second.id, &start)
        .expect("sequence move");
    assert_eq!(
        merge::token::decode_identity_token(&moved.id.bytes)
            .expect("sequence move position")
            .kind,
        merge::token::IdentityKind::Position
    );
    assert_eq!(
        merge::token::decode_identity_token(&moved.operation_id.bytes)
            .expect("sequence move operation")
            .kind,
        merge::token::IdentityKind::Operation
    );
    draft
        .sequence_retract(Some(&sequence), &first.id)
        .expect("sequence retract");

    let tree_start = draft
        .position_capture(Some(&tree), None, 0, merge::token::PositionAffinity::Left)
        .expect("tree start");
    let first_node = draft
        .tree_insert_at(
            Some(&tree),
            &tree_start,
            MergeAuthorValue::String("first node".to_owned()),
        )
        .expect("first node");
    let tree_end = draft
        .position_capture(Some(&tree), None, 1, merge::token::PositionAffinity::Right)
        .expect("tree end");
    let second_node = draft
        .tree_insert_at(
            Some(&tree),
            &tree_end,
            MergeAuthorValue::String("second node".to_owned()),
        )
        .expect("second node");
    let moved = draft
        .tree_move_at(Some(&tree), &second_node.id, &tree_start)
        .expect("tree move");
    assert_eq!(
        merge::token::decode_identity_token(&moved.id.bytes)
            .expect("tree move position")
            .kind,
        merge::token::IdentityKind::Position
    );
    assert_eq!(
        merge::token::decode_identity_token(&moved.operation_id.bytes)
            .expect("tree move operation")
            .kind,
        merge::token::IdentityKind::Operation
    );
    draft
        .tree_retract(Some(&tree), &first_node.id)
        .expect("tree retract");

    let text_start = draft
        .position_capture(Some(&text), None, 0, merge::token::PositionAffinity::Left)
        .expect("text start");
    let insertion = draft
        .text_insert_at(Some(&text), &text_start, "abc")
        .expect("text insert");
    let affinity = TextMarkAffinity {
        start: MarkBoundaryAffinity::Fixed,
        end: MarkBoundaryAffinity::Expand,
    };
    draft
        .text_mark_assign(
            Some(&text),
            &insertion.scalars[..2],
            "bold",
            MergeAuthorValue::Boolean(true),
            affinity,
        )
        .expect("mark assign");
    draft
        .text_mark_retract(Some(&text), &insertion.scalars[..2], "bold", affinity)
        .expect("mark retract");
    draft
        .text_retract(Some(&text), &insertion.scalars[1..])
        .expect("text retract");

    let encoded = store
        .merge_field_author_encode(draft)
        .expect("encode authored operations");
    let decoded = merge::decode_group(encoded.update_for_testkit()).expect("decode group");
    let authored_types = decoded
        .operations
        .iter()
        .map(|operation| {
            serde_json::to_value(operation).expect("operation json")["type"]
                .as_str()
                .expect("operation type")
                .to_owned()
        })
        .collect::<std::collections::BTreeSet<_>>();
    for operation in fixture_types {
        if operation != "groupVisibilityAssign" {
            assert!(
                authored_types.contains(operation),
                "missing authored {operation}"
            );
        }
    }
}

#[test]
fn text_root_marks_and_u64_position_indices_use_one_cross_platform_surface() {
    storage::testkit::set_merge_actor_draws(vec![[0x2b; 16]]);
    let store = test_store("merge-author-text-root.db", MergeFieldKind::Text, 7);
    install_row_mapping(&store);
    let mut draft = store
        .merge_field_author_open(MergeFieldAuthorRequest {
            table: "notes".to_owned(),
            row_id: "note-1".to_owned(),
            field: "body".to_owned(),
            kind: MergeFieldKind::Text,
        })
        .expect("open text root author");
    assert!(draft
        .position_capture(None, None, u64::MAX, merge::token::PositionAffinity::Left)
        .is_err());
    let start = draft
        .position_capture(None, None, 0, merge::token::PositionAffinity::Left)
        .expect("capture root text start");
    let insertion = draft
        .text_insert_at(None, &start, "root")
        .expect("insert root text");
    draft
        .text_mark_assign(
            None,
            &insertion.scalars,
            "bold",
            MergeAuthorValue::Boolean(true),
            TextMarkAffinity {
                start: MarkBoundaryAffinity::Fixed,
                end: MarkBoundaryAffinity::Fixed,
            },
        )
        .expect("mark root text");
    let encoded = store
        .merge_field_author_encode(draft)
        .expect("encode text root author");
    let decoded = merge::decode_group(encoded.update_for_testkit()).expect("decode text root");
    assert_eq!(decoded.operations.len(), 2);
    assert!(decoded.operations.iter().all(|operation| {
        let value = serde_json::to_value(operation).expect("operation JSON");
        value.get("containerId").and_then(Value::as_str) == Some("")
    }));
}
