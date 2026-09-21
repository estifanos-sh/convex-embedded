#![cfg(feature = "testkit")]

use std::{fs, path::PathBuf};
use storage::FieldAt;

use merge::protocol::{ContainerKind, MarkBoundaryAffinity, TextMarkAffinity};
use serde::Deserialize;
use serde_json::Value;
use storage::{
    CommitOptions, CommitPush, EmbeddedStore, IdMapping, IdMappingContent, MergeEffectStatus,
    MergeFieldAuthorRequest, MergeFieldDef, MergeFieldKind, MergeFieldManifest,
    MergeMaterializedReadRequest, MergeOp, MergeOperation, MergeRemoteWrite, MergeToken,
    MergeValue, MutationCall, RemoteSettlementOutcome, RemoteSettlementWrite, RowKey, StoreSchema,
    TableDef, TablePlacement, WriteBatch,
};

#[path = "../../merge/tests/support/protocol.rs"]
mod protocol;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ObservationCorpus {
    cases: Vec<ObservationCase>,
}

/// Only the scenario path is read; the rest of the corpus row addresses the merge crate's own
/// corpus tests.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ObservationCase {
    scenario: String,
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

fn test_store(name: &str, kind: MergeFieldKind, epoch: i64) -> EmbeddedStore {
    let path = storage::testkit::tmp_path(name);
    open_store(path.to_str().expect("temporary path is UTF-8"), kind, epoch)
}

fn notes_schema(kind: MergeFieldKind) -> StoreSchema {
    StoreSchema {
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
                projection: None,
                member: None,
            }],
            local_fields: Vec::new(),
            document: None,
            indexes: Vec::new(),
        }],
    }
}

fn open_store(path: &str, kind: MergeFieldKind, epoch: i64) -> EmbeddedStore {
    let store = EmbeddedStore::open(path, "", "").expect("open test store");
    store.setup(&notes_schema(kind)).expect("setup test store");
    store
        .merge()
        .manifest()
        .write(&MergeFieldManifest {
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
            held: true,
        })
        .expect("install test manifest");
    store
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
        .merge()
        .author()
        .encode(draft)
        .expect("encode field author");
    let group_id = encoded.group_id.clone();
    let committed = store
        .doc()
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
                        update: encoded.update,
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
            .merge()
            .observation()
            .read(&FieldAt::new("notes", "note-1", "body"))
            .expect("read author observation")
            .expect("authored field observation"),
    }
}

fn rejected_settlement(mutation_id: &str, commit_seq: i64, now_ms: i64) -> RemoteSettlementWrite {
    RemoteSettlementWrite {
        mutation_id: mutation_id.to_owned(),
        expected_commit_seq: commit_seq,
        now_ms,
        outcome: RemoteSettlementOutcome::Rejected {
            schedules: Vec::new(),
            targets: Vec::new(),
            projections: Vec::new(),
        },
    }
}

fn effect_statuses(store: &EmbeddedStore) -> Vec<MergeEffectStatus> {
    store
        .merge()
        .effect()
        .list_after(&FieldAt::new("notes", "note-1", "body"), 7, None, 8)
        .expect("read effects")
        .entries
        .into_iter()
        .map(|effect| effect.status)
        .collect()
}

fn observation(store: &EmbeddedStore) -> Value {
    store
        .merge()
        .observation()
        .read(&FieldAt::new("notes", "note-1", "body"))
        .expect("read observation")
        .expect("observed field")
        .observation
        .clone()
}

#[test]
fn a_rejected_group_takes_its_causal_descendants_out_of_materialization() {
    storage::testkit::set_merge_actor_draws(vec![[0x64; 16]]);
    let path = storage::testkit::tmp_path("merge-rejection.db");
    let path = path.to_str().expect("UTF-8 path");
    let store = open_store(path, MergeFieldKind::Doc, 7);
    install_row_mapping(&store);

    let mut committed = Vec::new();
    for (index, key) in ["one", "two", "three"].into_iter().enumerate() {
        let mut draft = store
            .merge()
            .author()
            .open(field_author_request())
            .expect("open author");
        draft
            .map_assign(
                None,
                key,
                MergeValue::String {
                    value: key.to_owned(),
                },
            )
            .expect("stage assignment");
        committed.push(commit_field_author(
            &store,
            draft,
            &format!("rejected-{index}"),
        ));
    }
    assert_eq!(effect_statuses(&store), vec![MergeEffectStatus::Pending; 3]);

    store
        .remote()
        .settlement()
        .write(&rejected_settlement(
            "rejected-0",
            committed[0].commit_seq,
            20,
        ))
        .expect("reject the causal root");
    let empty = serde_json::json!({"": {"kind": "map", "entries": []}});
    assert_eq!(
        effect_statuses(&store),
        vec![MergeEffectStatus::Rejected; 3]
    );
    assert_eq!(observation(&store), empty);

    let queued = store
        .remote()
        .envelope()
        .list(8)
        .expect("hydrate causally rejected suffixes");
    assert_eq!(queued.len(), 2);
    store
        .remote()
        .settlement()
        .write(&rejected_settlement(
            "rejected-1",
            committed[1].commit_seq,
            21,
        ))
        .expect("a rejection whose causal root was already rejected settles");

    drop(store);
    let store = EmbeddedStore::open(path, "", "").expect("reopen store");
    store
        .setup(&notes_schema(MergeFieldKind::Doc))
        .expect("setup reopened store");
    assert_eq!(
        effect_statuses(&store),
        vec![MergeEffectStatus::Rejected; 3]
    );
    assert_eq!(observation(&store), empty);
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "the authorized commit boundary is exercised through its complete replication lifecycle"
)]
fn prepared_group_replicates_only_through_one_authorized_mutation_commit() {
    let store = test_store("merge_author_authorized_push.db", MergeFieldKind::Doc, 7);
    store
        .id()
        .write(&IdMapping {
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
        .merge()
        .author()
        .open(request)
        .expect("reserve authoring group");
    draft
        .map_assign(
            None,
            "title",
            MergeValue::String {
                value: "native".to_owned(),
            },
        )
        .expect("stage map assignment");
    let prepared = store
        .merge()
        .author()
        .encode(draft)
        .expect("prepare canonical group");

    assert!(store.remote().envelope().list(1).unwrap().is_empty());
    assert!(store
        .merge()
        .effect()
        .read(
            &FieldAt::new("notes", "note-1", "body"),
            "caller-effect-is-not-authority"
        )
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
                update: prepared.update.clone(),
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
        .doc()
        .commit(batch.clone(), &options)
        .expect("authorized commit");
    assert_eq!(committed.merge_ops.len(), 1);
    let effect = &committed.merge_ops[0];
    assert_eq!(effect.payload, prepared.update);

    let queued = store.remote().envelope().list(1).unwrap();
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

    assert!(store.doc().commit(batch, &options).is_err());
    let epoch = store
        .merge()
        .manifest()
        .read(&FieldAt::new("notes", "note-1", "body"))
        .unwrap()
        .unwrap()
        .epoch;
    assert_eq!(
        store
            .merge()
            .effect()
            .list_after(&FieldAt::new("notes", "note-1", "body"), epoch, None, 8)
            .unwrap()
            .entries
            .len(),
        1
    );

    store
        .remote()
        .settlement()
        .write(&RemoteSettlementWrite {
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
    assert!(store.remote().envelope().list(1).unwrap().is_empty());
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
        .merge()
        .author()
        .open(field_author_request())
        .expect("open ordinary author");
    ordinary
        .map_assign(
            None,
            "title",
            MergeValue::String {
                value: "visible".to_owned(),
            },
        )
        .expect("stage ordinary group");
    let ordinary = commit_field_author(&store, ordinary, "ordinary");
    let titled = |store: &EmbeddedStore| {
        !observation(store)[""]["entries"]
            .as_array()
            .expect("entries")
            .is_empty()
    };
    assert!(titled(&store));

    let visibility = store
        .merge()
        .visibility()
        .encode(field_author_request(), &ordinary.group_id, false)
        .expect("encode visibility control");
    assert_ne!(visibility.group_id, ordinary.group_id);
    assert_ne!(visibility.operation_id, visibility.group_id);
    let decoded = merge::decode_group(&visibility.update).expect("decode visibility");
    assert_eq!(decoded.operations.len(), 1);
    let merge::protocol::Operation::GroupVisibilityAssign {
        group_id, visible, ..
    } = &decoded.operations[0]
    else {
        panic!("visibility encoder produced an ordinary operation");
    };
    assert!(!*visible);
    let target = merge::token::GroupTokenValue::decode(&ordinary.group_id.bytes)
        .expect("decode target token");
    let actor = merge::bytes::hex(&target.raw_group_id[..16]);
    let counter = u64::from_be_bytes(target.raw_group_id[16..].try_into().expect("counter bytes"));
    assert_eq!(group_id, &format!("{actor}:{counter}"));

    let committed = store
        .doc().commit(
            WriteBatch {
                merge_ops: vec![MergeOp {
                    row: RowKey {
                        table: "notes".to_owned(),
                        document_id: "note-1".to_owned(),
                    },
                    field: "body".to_owned(),
                    seed: None,
                    operation: MergeOperation::FieldMerge {
                        update: visibility.update.clone(),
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
    assert!(!titled(&store));
    assert!(store
        .merge()
        .visibility()
        .encode(field_author_request(), &visibility.group_id, true)
        .is_err());

    let restored = store
        .merge()
        .visibility()
        .encode(field_author_request(), &ordinary.group_id, true)
        .expect("encode winning visibility control");
    store
        .doc().commit(
            WriteBatch {
                merge_ops: vec![MergeOp {
                    row: RowKey {
                        table: "notes".to_owned(),
                        document_id: "note-1".to_owned(),
                    },
                    field: "body".to_owned(),
                    seed: None,
                    operation: MergeOperation::FieldMerge {
                        update: restored.update.clone(),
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
    assert!(titled(&store));
}

fn install_row_mapping(store: &EmbeddedStore) {
    store
        .id()
        .write(&IdMapping {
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

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "the native author surface is verified as one scoped token and observation lifecycle"
)]
fn scoped_field_authoring_returns_only_tokens_and_the_durable_editor_observation() {
    storage::testkit::set_merge_actor_draws(vec![[0x24; 16]]);
    let store = test_store("merge-field-author-editor.db", MergeFieldKind::Doc, 7);
    store
        .id()
        .write(&IdMapping {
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
        .merge()
        .author()
        .open(MergeFieldAuthorRequest {
            table: "notes".to_owned(),
            row_id: "note-1".to_owned(),
            field: "body".to_owned(),
            kind: MergeFieldKind::Doc,
        })
        .expect("reserve abandoned scoped field author");
    drop(abandoned);
    let mut draft = store
        .merge()
        .author()
        .open(MergeFieldAuthorRequest {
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
            MergeValue::Container {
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
            MergeValue::Object {
                entries: vec![storage::MergeObjectEntry {
                    key: "title".to_owned(),
                    value: MergeValue::Container {
                        id: text.id.clone(),
                        kind: ContainerKind::Text,
                    },
                }],
            },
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
            MergeValue::Boolean { value: true },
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
    let group = merge::token::GroupTokenValue::decode(&published.group_id.bytes)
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
        .merge()
        .materialized()
        .read(
            &FieldAt::new("notes", "note-1", "body"),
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
        .merge()
        .materialized()
        .read(
            &FieldAt::new("notes", "note-1", "body"),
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
        .merge()
        .materialized()
        .read(
            &FieldAt::new("notes", "note-1", "body"),
            MergeMaterializedReadRequest::from_json(&text_list.to_string())
                .expect("text list request"),
        )
        .expect("text materialized read")
        .expect("text field exists");
    let text_list: Value = serde_json::from_str(&text_list.into_json()).expect("text list result");
    assert_eq!(text_list["page"][0]["text"], "ello");

    let mark_list = serde_json::json!({
        "address": {"kind": "text", "ref": {"id": text.id.clone(), "kind": "text"}},
        "method": "mark.list",
        "args": {
            "scalarId": insertion.scalars[0].clone(),
            "paginationOpts": {"numItems": 64, "cursor": null},
        },
    });
    let mark_list = store
        .merge()
        .materialized()
        .read(
            &FieldAt::new("notes", "note-1", "body"),
            MergeMaterializedReadRequest::from_json(&mark_list.to_string())
                .expect("mark list request"),
        )
        .expect("mark list")
        .expect("text field exists");
    let mark_list: Value = serde_json::from_str(&mark_list.into_json()).expect("mark list result");
    assert_eq!(mark_list["page"][0]["key"], "bold");
    assert_eq!(
        mark_list["page"][0]["value"],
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
        .merge()
        .author()
        .open(MergeFieldAuthorRequest {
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
            .merge()
            .materialized()
            .read(
                &FieldAt::new("notes", "note-1", "body"),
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
        .merge()
        .author()
        .open(field_author_request())
        .expect("open activity author");
    let active = draft
        .create_container(ContainerKind::Text)
        .expect("create active text");
    draft
        .map_assign(
            None,
            "active",
            MergeValue::Container {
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
            MergeValue::Container {
                id: dormant.id.clone(),
                kind: ContainerKind::Text,
            },
        )
        .expect("publish dormant text");
    commit_field_author(&store, draft, "materialized-activity");
    let mut replacement = store
        .merge()
        .author()
        .open(field_author_request())
        .expect("open activity replacement");
    let current = replacement
        .create_container(ContainerKind::Text)
        .expect("create replacement text");
    replacement
        .map_assign(
            None,
            "discarded",
            MergeValue::Container {
                id: current.id,
                kind: ContainerKind::Text,
            },
        )
        .expect("replace dormant text owner");
    commit_field_author(&store, replacement, "materialized-activity-replacement");

    let mut unknown = dormant.id.clone();
    *unknown.bytes.last_mut().expect("identity ordinal") ^= 0x40;
    unknown.key = merge::token::IdentityTokenValue::key(&unknown.bytes);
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
            .merge()
            .materialized()
            .read(
                &FieldAt::new("notes", "note-1", "body"),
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
        .merge()
        .author()
        .open(field_author_request())
        .expect("begin token source");
    let tree = source
        .create_container(ContainerKind::Tree)
        .expect("create source tree");

    let mut forged = tree.id.clone();
    forged.key.push('x');
    let error = source
        .tree_insert(&forged, None, None, MergeValue::Null)
        .expect_err("forged token key is refused");
    assert!(error.to_string().contains("forged"));

    let error = source
        .tree_insert(&tree.operation_id, None, None, MergeValue::Null)
        .expect_err("operation token cannot select a container");
    assert!(error
        .to_string()
        .contains(expected["wrongKind"].as_str().expect("wrong kind label")));

    let decoded = merge::token::IdentityTokenValue::decode(&tree.id.bytes)
        .expect("container identity token decodes");
    let mut stale_value = decoded.clone();
    stale_value.epoch += 1;
    let stale_bytes = stale_value
        .encode()
        .expect("stale identity token encodes")
        .to_vec();
    let stale = MergeToken {
        key: merge::token::IdentityTokenValue::key(&stale_bytes),
        bytes: stale_bytes,
    };
    let error = source
        .tree_insert(&stale, None, None, MergeValue::Null)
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
    let cross_scope_bytes = cross_scope_value
        .encode()
        .expect("cross-scope identity token encodes")
        .to_vec();
    let cross_scope = MergeToken {
        key: merge::token::IdentityTokenValue::key(&cross_scope_bytes),
        bytes: cross_scope_bytes,
    };
    let error = source
        .tree_insert(&cross_scope, None, None, MergeValue::Null)
        .expect_err("cross-scope token is refused");
    assert!(error.to_string().contains(
        expected["crossScope"]
            .as_str()
            .expect("scope mismatch label")
    ));

    let mut unpublished = store
        .merge()
        .author()
        .open(field_author_request())
        .expect("begin unpublished draft");
    let unpublished_tree = unpublished
        .create_container(ContainerKind::Tree)
        .expect("create unpublished tree");
    assert!(source
        .tree_insert(&unpublished_tree.id, None, None, MergeValue::Null)
        .is_err());
    drop(unpublished);

    source
        .map_assign(
            None,
            "outline",
            MergeValue::Container {
                id: tree.id.clone(),
                kind: ContainerKind::Tree,
            },
        )
        .expect("publish source tree reference");
    commit_field_author(&store, source, "token-source");

    let mut consumer = store
        .merge()
        .author()
        .open(field_author_request())
        .expect("begin token consumer");
    consumer
        .tree_insert(&tree.id, None, None, MergeValue::Null)
        .expect("materialized container token remains a selector");
    assert!(consumer
        .map_assign(
            None,
            "republish",
            MergeValue::Container {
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
        .merge()
        .author()
        .open(field_author_request())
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
        .tree_insert_at(Some(&tree.id), &forged, MergeValue::Null)
        .is_err());
    assert!(source
        .tree_insert_at(Some(&other_tree.id), &position, MergeValue::Null)
        .is_err());
    assert!(source
        .text_insert_at(Some(&text.id), &position, "wrong kind")
        .is_err());

    let mut other = store
        .merge()
        .author()
        .open(field_author_request())
        .expect("begin other draft");
    assert!(other
        .tree_insert_at(Some(&tree.id), &position, MergeValue::Null)
        .is_err());
    drop(other);

    let node = source
        .tree_insert_at(Some(&tree.id), &position, MergeValue::Null)
        .expect("valid insert after refusals");
    let node_identity = merge::token::IdentityTokenValue::decode(&node.operation_id.bytes)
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
        .tree_insert_at(Some(&other_tree.id), &other_start, MergeValue::Null)
        .expect("valid insert after wrong-parent refusal");
    let identity =
        merge::token::IdentityTokenValue::decode(&after_parent_refusal.operation_id.bytes)
            .expect("node operation token");
    assert_eq!(identity.raw_identity[24], 4);
}

#[test]
fn malformed_canonical_values_are_refused_without_consuming_an_ordinal() {
    storage::testkit::set_merge_actor_draws(vec![[0x27; 16]]);
    let store = test_store("merge-field-author-values.db", MergeFieldKind::Doc, 7);
    install_row_mapping(&store);
    let mut draft = store
        .merge()
        .author()
        .open(field_author_request())
        .expect("begin value draft");
    for value in [
        MergeValue::Integer {
            value: "01".to_owned(),
        },
        MergeValue::Float {
            bits: "7FF8000000000000".to_owned(),
        },
        MergeValue::Float {
            bits: "7ff0000000000001".to_owned(),
        },
        MergeValue::Bytes {
            base64: "!".to_owned(),
        },
    ] {
        assert!(draft.map_assign(None, "invalid", value).is_err());
    }
    let operation = draft
        .map_assign(
            None,
            "valid",
            MergeValue::Integer {
                value: "1".to_owned(),
            },
        )
        .expect("valid canonical value after refusals");
    let identity = merge::token::IdentityTokenValue::decode(&operation.bytes)
        .expect("operation identity token");
    assert_eq!(identity.raw_identity[24], 0);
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
        .merge()
        .author()
        .open(field_author_request())
        .expect("open field author");

    let mut create = |key: &str, kind| {
        let created = draft.create_container(kind).expect("create container");
        draft
            .map_assign(
                None,
                key,
                MergeValue::Container {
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
        .register_assign(Some(&register), MergeValue::Null)
        .expect("register assign");
    draft.count_add(Some(&count), "1").expect("count add");
    draft
        .set_add(
            Some(&set),
            MergeValue::String {
                value: "member".to_owned(),
            },
        )
        .expect("set add");
    draft
        .set_retract(
            Some(&set),
            MergeValue::String {
                value: "member".to_owned(),
            },
        )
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
            MergeValue::String {
                value: "first".to_owned(),
            },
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
            MergeValue::String {
                value: "second".to_owned(),
            },
        )
        .expect("second element");
    assert_eq!(
        merge::token::IdentityTokenValue::decode(&second.position_id.bytes)
            .expect("sequence insertion position")
            .kind,
        merge::token::IdentityKind::Position
    );
    let moved = draft
        .sequence_move_at(Some(&sequence), &second.id, &start)
        .expect("sequence move");
    assert_eq!(
        merge::token::IdentityTokenValue::decode(&moved.position_id.bytes)
            .expect("sequence move position")
            .kind,
        merge::token::IdentityKind::Position
    );
    assert_eq!(
        merge::token::IdentityTokenValue::decode(&moved.operation_id.bytes)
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
            MergeValue::String {
                value: "first node".to_owned(),
            },
        )
        .expect("first node");
    let tree_end = draft
        .position_capture(Some(&tree), None, 1, merge::token::PositionAffinity::Right)
        .expect("tree end");
    let second_node = draft
        .tree_insert_at(
            Some(&tree),
            &tree_end,
            MergeValue::String {
                value: "second node".to_owned(),
            },
        )
        .expect("second node");
    let moved = draft
        .tree_move_at(Some(&tree), &second_node.id, &tree_start)
        .expect("tree move");
    assert_eq!(
        merge::token::IdentityTokenValue::decode(&moved.position_id.bytes)
            .expect("tree move position")
            .kind,
        merge::token::IdentityKind::Position
    );
    assert_eq!(
        merge::token::IdentityTokenValue::decode(&moved.operation_id.bytes)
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
            MergeValue::Boolean { value: true },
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
        .merge()
        .author()
        .encode(draft)
        .expect("encode authored operations");
    let decoded = merge::decode_group(&encoded.update).expect("decode group");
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
        .merge()
        .author()
        .open(MergeFieldAuthorRequest {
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
            MergeValue::Boolean { value: true },
            TextMarkAffinity {
                start: MarkBoundaryAffinity::Fixed,
                end: MarkBoundaryAffinity::Fixed,
            },
        )
        .expect("mark root text");
    let encoded = store
        .merge()
        .author()
        .encode(draft)
        .expect("encode text root author");
    let decoded = merge::decode_group(&encoded.update).expect("decode text root");
    assert_eq!(decoded.operations.len(), 2);
    assert!(decoded.operations.iter().all(|operation| {
        let value = serde_json::to_value(operation).expect("operation JSON");
        value.get("containerId").and_then(Value::as_str) == Some("")
    }));
}
