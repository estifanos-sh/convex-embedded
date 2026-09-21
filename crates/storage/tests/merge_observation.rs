#![cfg(feature = "testkit")]

use storage::FieldAt;
#[path = "../../merge/tests/support/protocol.rs"]
mod protocol;

use std::{fs, path::PathBuf};

use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use storage::{
    ColumnDef, EmbeddedStore, MergeCheckpoint, MergeCheckpointRef, MergeFieldDef, MergeFieldKind,
    MergeFieldManifest, StoreSchema, TableDef, TablePlacement,
};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ObservationCorpus {
    cases: Vec<ObservationCase>,
}

#[derive(Debug, Deserialize)]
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

fn hash(bytes: &[u8]) -> String {
    merge::bytes::hex(&Sha256::digest(bytes))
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

#[test]
#[allow(clippy::too_many_lines)]
fn storage_observes_canonical_editor_identity_with_one_manifest_revision() {
    let corpus: ObservationCorpus =
        serde_json::from_slice(&read("observation/cases.json")).expect("observation corpus");
    assert!(!corpus.cases.is_empty());
    for (index, vector) in corpus.cases.iter().enumerate() {
        assert_eq!(vector.kind, "doc", "{}", vector.name);
        let scenario =
            protocol::Scenario::decode_json(&read(&vector.scenario)).expect("semantic scenario");
        assert!(
            scenario.groups.iter().any(|group| group.id == vector.group),
            "{}",
            vector.name
        );
        let frame =
            merge::bytes::decode_hex(&vector.expected_group_hex).expect("production group hex");
        let mut checkpoint_bytes = Vec::with_capacity(frame.len() + 4);
        checkpoint_bytes.extend_from_slice(
            &u32::try_from(frame.len())
                .expect("fixture frame length")
                .to_be_bytes(),
        );
        checkpoint_bytes.extend_from_slice(&frame);
        let checkpoint_hash = hash(&checkpoint_bytes);

        let store = EmbeddedStore::open(
            storage::testkit::tmp_path(&format!("merge-observation-{index}.db"))
                .to_str()
                .expect("temporary path is UTF-8"),
            "",
            "",
        )
        .expect("open store");
        store
            .setup(&StoreSchema {
                hash: "1".repeat(64),
                setup_hash: String::new(),
                tables: vec![TableDef {
                    name: "notes".to_owned(),
                    placement: TablePlacement::Replicated,
                    columns: vec![ColumnDef {
                        name: "title".to_owned(),
                        field: None,
                    }],
                    merge_fields: vec![MergeFieldDef {
                        field: "body".to_owned(),
                        kind: MergeFieldKind::Doc,
                        optional: false,
                        projection: None,
                        member: None,
                    }],
                    local_fields: Vec::new(),
                    document: None,
                    indexes: Vec::new(),
                }],
            })
            .expect("setup store");
        let manifest = |version, checkpoint| MergeFieldManifest {
            table: "notes".to_owned(),
            row_id: "note-1".to_owned(),
            field: "body".to_owned(),
            kind: MergeFieldKind::Doc,
            epoch: vector.epoch,
            version,
            frontier: Vec::new(),
            accepted_frontier: Vec::new(),
            accepted_cursor: None,
            checkpoint,
            held: true,
        };
        store
            .merge()
            .manifest()
            .write(&manifest(vector.version - 1, None))
            .expect("install manifest");
        store
            .merge()
            .checkpoint()
            .write(&MergeCheckpoint {
                table: "notes".to_owned(),
                row_id: "note-1".to_owned(),
                field: "body".to_owned(),
                kind: MergeFieldKind::Doc,
                epoch: vector.epoch,
                hash: checkpoint_hash.clone(),
                through_cursor: None,
                bytes: checkpoint_bytes,
                created_time: 1,
            })
            .expect("install checkpoint");
        store
            .merge()
            .manifest()
            .write(&manifest(
                vector.version,
                Some(MergeCheckpointRef {
                    hash: checkpoint_hash,
                    through_cursor: None,
                }),
            ))
            .expect("advance manifest");

        let observed = store
            .merge()
            .observation()
            .read(&FieldAt::new("notes", "note-1", "body"))
            .expect("read observation")
            .expect("field exists");
        assert_eq!(observed.kind, MergeFieldKind::Doc);
        assert_eq!(observed.epoch, vector.epoch);
        assert_eq!(observed.version, vector.version);
        assert_eq!(
            observed.observation,
            remap_observation(scenario.expected, &vector.actor_hex)
        );
    }
}
