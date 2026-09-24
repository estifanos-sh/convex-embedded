#[path = "support/protocol.rs"]
mod protocol;

use std::{fs, path::PathBuf};

use protocol::Scenario;

use merge::{
    protocol::{CanonicalValue, Container, ContainerKind, Group, MarkBoundaryAffinity, Operation},
    AuthoredOperation, Engine, GroupHeader,
};
use serde::Deserialize;
use serde_json::Value;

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
    epoch: u64,
    version: i64,
    expected_group_hex: String,
}

fn corpus() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../protocol/merge")
}

fn read(path: &str) -> Vec<u8> {
    fs::read(corpus().join(path)).unwrap_or_else(|error| panic!("cannot read {path}: {error}"))
}

fn operation_id(value: &str, actor: &[u8; 16]) -> [u8; 25] {
    let (group, ordinal) = value.rsplit_once(':').expect("operation identity");
    let (semantic_actor, counter) = group.split_once(':').expect("group identity");
    assert_eq!(semantic_actor, "alice");
    let mut output = [0u8; 25];
    output[..16].copy_from_slice(actor);
    output[16..24].copy_from_slice(
        &counter
            .parse::<u64>()
            .expect("numeric counter")
            .to_be_bytes(),
    );
    output[24] = ordinal.parse().expect("operation ordinal");
    output
}

fn scalar_id(value: &str, actor: &[u8; 16]) -> [u8; 27] {
    let (operation, offset) = value.split_once('/').expect("scalar identity");
    let mut output = [0u8; 27];
    output[..25].copy_from_slice(&operation_id(operation, actor));
    output[25..].copy_from_slice(&offset.parse::<u16>().expect("scalar offset").to_be_bytes());
    output
}

fn container(value: &str, actor: &[u8; 16]) -> Option<[u8; 25]> {
    (value != "root").then(|| operation_id(value, actor))
}

fn production_value(value: &CanonicalValue, actor: &[u8; 16]) -> CanonicalValue {
    match value {
        CanonicalValue::Container { container_id, kind } => CanonicalValue::Container {
            container_id: format!("{}{}", merge::bytes::hex(actor), &container_id[5..]),
            kind: *kind,
        },
        CanonicalValue::Array { items } => CanonicalValue::Array {
            items: items
                .iter()
                .map(|item| production_value(item, actor))
                .collect(),
        },
        CanonicalValue::Object { entries } => CanonicalValue::Object {
            entries: entries
                .iter()
                .map(|entry| merge::protocol::ObjectEntry {
                    key: entry.key.clone(),
                    value: production_value(&entry.value, actor),
                })
                .collect(),
        },
        value => value.clone(),
    }
}

fn kind_tag(kind: ContainerKind) -> u8 {
    match kind {
        ContainerKind::Cell => 0,
        ContainerKind::Count => 1,
        ContainerKind::Set => 2,
        ContainerKind::Map => 3,
        ContainerKind::Sequence => 4,
        ContainerKind::Text => 5,
        ContainerKind::Tree => 6,
    }
}

fn authored(operation: &Operation, actor: &[u8; 16]) -> AuthoredOperation {
    match operation {
        Operation::ContainerCreate { kind, .. } => AuthoredOperation::ContainerCreate {
            kind: kind_tag(*kind),
        },
        Operation::MapAssign {
            container_id,
            key,
            value,
            ..
        } => AuthoredOperation::MapAssign {
            container: container(container_id, actor),
            key: key.clone(),
            value: production_value(value, actor),
        },
        Operation::TreeInsert {
            container_id,
            parent_node_id,
            after_position_id,
            value,
            ..
        } => AuthoredOperation::TreeInsert {
            container: container(container_id, actor),
            parent: parent_node_id.as_deref().map(|id| operation_id(id, actor)),
            after: after_position_id
                .as_deref()
                .map(|id| operation_id(id, actor)),
            value: production_value(value, actor),
        },
        Operation::TextInsert {
            container_id,
            after_scalar_id,
            text,
            ..
        } => AuthoredOperation::TextInsert {
            container: container(container_id, actor),
            after: after_scalar_id.as_deref().map(|id| scalar_id(id, actor)),
            text: text.clone(),
        },
        Operation::TextMarkAssign {
            container_id,
            scalar_ids,
            key,
            value,
            affinity,
            ..
        } => AuthoredOperation::TextMarkAssign {
            container: container(container_id, actor),
            scalars: scalar_ids.iter().map(|id| scalar_id(id, actor)).collect(),
            key: key.clone(),
            value: production_value(value, actor),
            affinity: affinity.unwrap_or(merge::protocol::TextMarkAffinity {
                start: MarkBoundaryAffinity::Fixed,
                end: MarkBoundaryAffinity::Fixed,
            }),
        },
        operation => panic!("unsupported observation producer operation {operation:?}"),
    }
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
fn both_production_encoders_are_held_to_the_observation_recipe() {
    let corpus: ObservationCorpus =
        serde_json::from_slice(&read("observation/cases.json")).expect("observation corpus");
    assert!(!corpus.cases.is_empty());
    for vector in corpus.cases {
        assert_eq!(vector.kind, "doc", "{}", vector.name);
        assert!(vector.version > 0, "{}", vector.name);
        let scenario = Scenario::decode_json(&read(&vector.scenario)).expect("semantic scenario");
        assert_eq!(scenario.epoch, vector.epoch.to_string(), "{}", vector.name);
        let group: &Group = scenario
            .groups
            .iter()
            .find(|group| group.id == vector.group)
            .expect("producer group");
        let actor: [u8; 16] = merge::bytes::decode_hex(&vector.actor_hex)
            .expect("actor hex")
            .try_into()
            .expect("sixteen-byte actor");
        let bytes = merge::encode_group(
            &GroupHeader {
                actor,
                counter: group.counter.parse().expect("numeric counter"),
                epoch: vector.epoch,
                context_root: merge::engine::empty_context_root(vector.epoch),
                context: Vec::new(),
            },
            &group
                .operations
                .iter()
                .map(|operation| authored(operation, &actor))
                .collect::<Vec<_>>(),
        )
        .expect("canonical production group");
        // The recorded group is this encoder's output: `MERGE_CORPUS_WRITE=1` rewrites it.
        if std::env::var_os("MERGE_CORPUS_WRITE").is_some() {
            let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../protocol/merge/observation/cases.json");
            let text = std::fs::read_to_string(&path).expect("observation corpus");
            std::fs::write(
                &path,
                text.replace(
                    &format!("\"{}\"", vector.expected_group_hex),
                    &format!("\"{}\"", merge::bytes::hex(&bytes)),
                ),
            )
            .expect("write observation corpus");
            continue;
        }
        assert_eq!(
            merge::bytes::hex(&bytes),
            vector.expected_group_hex,
            "{}",
            vector.name
        );

        let mut engine = Engine::new(
            &vector.epoch.to_string(),
            &[Container {
                id: String::new(),
                kind: ContainerKind::Map,
            }],
        )
        .expect("document engine");
        // The recipe's lone group sits at its scenario counter with no predecessor, so it is
        // materialized through the readable path rather than admitted as a received group.
        let mut group = merge::decode_group(&bytes).expect("produced group decodes");
        group.context_root = None;
        engine.deliver(&group).expect("produced group merges");
        assert_eq!(
            engine.observe(),
            remap_observation(scenario.expected, &vector.actor_hex),
            "{}",
            vector.name
        );
    }
}
