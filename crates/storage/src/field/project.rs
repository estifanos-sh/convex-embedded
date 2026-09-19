//! The application value one materialized observation table reads as.
//!
//! The engine observes a flat table: one entry per active container, and a container published
//! inside another crosses as a reference scalar sitting beside its own observation rather than
//! inside it. That table is the merge answer; it is not a document. This is where the two are
//! joined, by resolving each reference against the table and inlining what it names.
//!
//! It mirrors `packages/embedded/src/merge/project.ts` exactly, because the runtime lane reads a
//! field through this module while the hosted component reads the same groups through that one. A
//! divergence here is a field that renders one way on the device and another way in the component.

use std::collections::HashMap;

use serde_json::{json, Map as JsonMap, Number as JsonNumber, Value as JsonValue};

use crate::error::StorageError;

/// The owner-path bound of the rule, read from the other end.
///
/// Authoring rejects a sixty-fifth owner level, so no table a conforming peer produces nests deeper
/// than this. A table that does is not one this reader can render, and stopping is what keeps a
/// malformed one from being answered with an unbounded walk.
const OWNER_PATH_LIMIT: usize = 64;

/// One container's observation, resolved into the value an application reads.
pub(crate) fn project_container(table: &JsonValue, id: &str) -> Result<JsonValue, StorageError> {
    container(table, id, &mut Vec::new())
}

pub(crate) fn drop_json_iteratively(value: JsonValue) {
    let mut pending = vec![value];
    while let Some(mut value) = pending.pop() {
        match &mut value {
            JsonValue::Array(items) => pending.append(items),
            JsonValue::Object(fields) => {
                pending.extend(std::mem::take(fields).into_values());
            }
            _ => {}
        }
    }
}

pub(crate) fn encode_json_iteratively(value: JsonValue) -> String {
    enum Step {
        Value(JsonValue),
        Text(String),
        Static(&'static str),
    }

    let mut output = String::new();
    let mut pending = vec![Step::Value(value)];
    while let Some(step) = pending.pop() {
        match step {
            Step::Text(text) => output.push_str(&text),
            Step::Static(text) => output.push_str(text),
            Step::Value(JsonValue::Null) => output.push_str("null"),
            Step::Value(JsonValue::Bool(value)) => {
                output.push_str(if value { "true" } else { "false" });
            }
            Step::Value(JsonValue::Number(value)) => output.push_str(&value.to_string()),
            Step::Value(JsonValue::String(value)) => {
                output.push_str(&serde_json::to_string(&value).expect("a JSON string serializes"));
            }
            Step::Value(JsonValue::Array(items)) => {
                output.push('[');
                pending.push(Step::Static("]"));
                for (index, item) in items.into_iter().enumerate().rev() {
                    pending.push(Step::Value(item));
                    if index > 0 {
                        pending.push(Step::Static(","));
                    }
                }
            }
            Step::Value(JsonValue::Object(fields)) => {
                output.push('{');
                pending.push(Step::Static("}"));
                for (index, (key, value)) in fields.into_iter().enumerate().rev() {
                    pending.push(Step::Value(value));
                    pending.push(Step::Static(":"));
                    pending.push(Step::Text(
                        serde_json::to_string(&key).expect("a JSON key serializes"),
                    ));
                    if index > 0 {
                        pending.push(Step::Static(","));
                    }
                }
            }
        }
    }
    output
}

pub(crate) fn json_equal_iteratively(left: &JsonValue, right: &JsonValue) -> bool {
    let mut pending = vec![(left, right)];
    while let Some((left, right)) = pending.pop() {
        match (left, right) {
            (JsonValue::Null, JsonValue::Null) => {}
            (JsonValue::Bool(left), JsonValue::Bool(right)) if left == right => {}
            (JsonValue::Number(left), JsonValue::Number(right)) if left == right => {}
            (JsonValue::String(left), JsonValue::String(right)) if left == right => {}
            (JsonValue::Array(left), JsonValue::Array(right)) if left.len() == right.len() => {
                pending.extend(left.iter().zip(right));
            }
            (JsonValue::Object(left), JsonValue::Object(right)) if left.len() == right.len() => {
                for (key, left) in left {
                    let Some(right) = right.get(key) else {
                        return false;
                    };
                    pending.push((left, right));
                }
            }
            _ => return false,
        }
    }
    true
}

fn container(
    table: &JsonValue,
    id: &str,
    path: &mut Vec<String>,
) -> Result<JsonValue, StorageError> {
    // Ownership is a forest — a fresh reference may be published exactly once — so a cycle is a
    // table that broke that rule, and it is refused rather than walked until the bound catches it.
    if path.iter().any(|seen| seen == id) {
        return Err(StorageError::Unsatisfiable(format!(
            "merge container ownership is cyclic at {id}"
        )));
    }
    if path.len() > OWNER_PATH_LIMIT {
        return Err(StorageError::Unsatisfiable(format!(
            "merge container nesting exceeds {OWNER_PATH_LIMIT} owner levels"
        )));
    }
    let observed = table.get(id).ok_or_else(|| unknown_reference(id))?;
    path.push(id.to_owned());
    let value = observe(table, observed, path);
    path.pop();
    value
}

#[expect(
    clippy::too_many_lines,
    reason = "the projection dispatch keeps every container kind's recursive ownership traversal together"
)]
fn observe(
    table: &JsonValue,
    observed: &JsonValue,
    path: &mut Vec<String>,
) -> Result<JsonValue, StorageError> {
    match observed.get("kind").and_then(JsonValue::as_str) {
        Some("text") => Ok(JsonValue::String(
            observed
                .get("text")
                .and_then(JsonValue::as_str)
                .unwrap_or_default()
                .to_owned(),
        )),
        Some("count") => {
            let exact = observed
                .get("value")
                .and_then(JsonValue::as_str)
                .unwrap_or("0");
            // An exact sum crosses into the application as a number, which is the shape the field
            // has always had; a total past the safe range is a limit the count itself must carry.
            Ok(json!(exact.parse::<f64>().unwrap_or(0.0)))
        }
        Some("register") => match observed.get("value") {
            Some(value) if observed.get("assigned") == Some(&JsonValue::Bool(true)) => {
                scalar(table, value, path)
            }
            _ => Ok(JsonValue::Null),
        },
        Some("set") => {
            let mut values = Vec::new();
            for value in observed
                .get("values")
                .and_then(JsonValue::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default()
            {
                values.push(scalar(table, value, path)?);
            }
            Ok(JsonValue::Array(values))
        }
        Some("map") => {
            let mut object = JsonMap::new();
            for entry in observed
                .get("entries")
                .and_then(JsonValue::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default()
            {
                let Some(key) = entry.get("key").and_then(JsonValue::as_str) else {
                    continue;
                };
                let value = match entry.get("value") {
                    Some(value) => scalar(table, value, path)?,
                    None => JsonValue::Null,
                };
                object.insert(key.to_owned(), value);
            }
            Ok(JsonValue::Object(object))
        }
        Some("sequence") => {
            let elements = observed
                .get("elements")
                .and_then(JsonValue::as_array)
                .ok_or_else(|| invalid_observation("sequence elements"))?;
            let mut projected = Vec::with_capacity(elements.len());
            for element in elements {
                let value = element
                    .get("value")
                    .ok_or_else(|| invalid_observation("sequence element value"))?;
                projected.push(scalar(table, value, path)?);
            }
            Ok(JsonValue::Array(projected))
        }
        Some("tree") => {
            let roots = observed
                .get("roots")
                .and_then(JsonValue::as_array)
                .ok_or_else(|| invalid_observation("tree roots"))?;
            let mut built = HashMap::<String, JsonValue>::new();
            let mut pending = roots
                .iter()
                .rev()
                .map(|node| (node, false))
                .collect::<Vec<_>>();
            while let Some((node, expanded)) = pending.pop() {
                let (_, _, children) = tree_node_parts(node)?;
                if !expanded {
                    pending.push((node, true));
                    pending.extend(children.iter().rev().map(|child| (child, false)));
                    continue;
                }
                let (id, value, children) = tree_node_parts(node)?;
                let projected_children = children
                    .iter()
                    .map(|child| {
                        let child_id = child
                            .get("id")
                            .and_then(JsonValue::as_str)
                            .ok_or_else(|| invalid_observation("tree node id"))?;
                        built
                            .remove(child_id)
                            .ok_or_else(|| invalid_observation("tree child"))
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let mut projected = JsonMap::new();
                projected.insert("id".to_owned(), JsonValue::String(id.to_owned()));
                projected.insert("value".to_owned(), scalar(table, value, path)?);
                projected.insert("children".to_owned(), JsonValue::Array(projected_children));
                built.insert(id.to_owned(), JsonValue::Object(projected));
            }
            let projected = roots
                .iter()
                .map(|root| {
                    let id = root
                        .get("id")
                        .and_then(JsonValue::as_str)
                        .ok_or_else(|| invalid_observation("tree node id"))?;
                    built
                        .remove(id)
                        .ok_or_else(|| invalid_observation("tree root"))
                })
                .collect::<Result<Vec<_>, _>>()?;
            Ok(JsonValue::Array(projected))
        }
        _ => Err(StorageError::Unsatisfiable(
            "merge container observation names no kind".to_owned(),
        )),
    }
}

fn tree_node_parts(node: &JsonValue) -> Result<(&str, &JsonValue, &[JsonValue]), StorageError> {
    let id = node
        .get("id")
        .and_then(JsonValue::as_str)
        .ok_or_else(|| invalid_observation("tree node id"))?;
    let value = node
        .get("value")
        .ok_or_else(|| invalid_observation("tree node value"))?;
    let children = node
        .get("children")
        .and_then(JsonValue::as_array)
        .ok_or_else(|| invalid_observation("tree node children"))?;
    Ok((id, value, children))
}

/// One canonical value as plain JSON, with a container reference replaced by what it names.
///
/// Dispatch is on the referenced observation's own kind. The reference kind is consistency
/// metadata resolved from its container creation, while the observation is the projection source.
fn scalar(
    table: &JsonValue,
    value: &JsonValue,
    path: &mut Vec<String>,
) -> Result<JsonValue, StorageError> {
    match value.get("type").and_then(JsonValue::as_str) {
        Some("container") => {
            let id = value
                .get("containerId")
                .and_then(JsonValue::as_str)
                .ok_or_else(|| unknown_reference("<unnamed>"))?;
            container(table, id, path)
        }
        Some("array") => {
            let mut items = Vec::new();
            for item in value
                .get("items")
                .and_then(JsonValue::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default()
            {
                items.push(scalar(table, item, path)?);
            }
            Ok(JsonValue::Array(items))
        }
        Some("object") => {
            let mut object = JsonMap::new();
            for entry in value
                .get("entries")
                .and_then(JsonValue::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default()
            {
                if let Some(key) = entry.get("key").and_then(JsonValue::as_str) {
                    let inner = match entry.get("value") {
                        Some(inner) => scalar(table, inner, path)?,
                        None => JsonValue::Null,
                    };
                    object.insert(key.to_owned(), inner);
                }
            }
            Ok(JsonValue::Object(object))
        }
        _ => Ok(plain(value)),
    }
}

/// A leaf canonical value: everything that names no other container.
fn plain(value: &JsonValue) -> JsonValue {
    match value.get("type").and_then(JsonValue::as_str) {
        Some("null") => JsonValue::Null,
        Some("boolean" | "string") => value.get("value").cloned().unwrap_or(JsonValue::Null),
        Some("integer") => value
            .get("value")
            .and_then(JsonValue::as_str)
            .and_then(|text| text.parse::<f64>().ok())
            .map_or(JsonValue::Null, |number| json!(number)),
        Some("float") => value
            .get("bits")
            .and_then(JsonValue::as_str)
            .and_then(|bits| u64::from_str_radix(bits, 16).ok())
            .map_or(JsonValue::Null, application_float),
        // Bytes have no plain rendering; they cross as themselves, which is what the client's own
        // reader does with them.
        _ => value.clone(),
    }
}

fn application_float(raw: u64) -> JsonValue {
    let value = f64::from_bits(raw);
    if value.is_finite() && raw != (-0.0_f64).to_bits() {
        return JsonNumber::from_f64(value).map_or(JsonValue::Null, JsonValue::Number);
    }
    json!({ "$float": base64::encode(raw.to_le_bytes()) })
}

fn unknown_reference(id: &str) -> StorageError {
    StorageError::Unsatisfiable(format!(
        "merge container reference names no active container: {id}"
    ))
}

fn invalid_observation(part: &str) -> StorageError {
    StorageError::Unsatisfiable(format!("merge container observation has no {part}"))
}

#[cfg(test)]
#[path = "../../../merge/tests/support/protocol.rs"]
mod protocol;

#[cfg(test)]
mod tests {
    use super::protocol;
    use super::{drop_json_iteratively, project_container};
    use crate::field::MergeField;
    use crate::types::MergeFieldKind;
    use serde::Deserialize;
    use serde_json::{json, Value as JsonValue};
    use std::{fs, path::PathBuf};

    /// One canonical group frame carrying a nested document, spelled as bytes.
    ///
    /// The same frame is encoded operation by operation in
    /// `packages/embedded/tests/unit/native.ts`, which asserts these exact bytes before reading
    /// them through the TypeScript reader. Both sides then assert the projection below, so a
    /// divergence between the two readers fails one of them rather than passing quietly.
    const NESTED_DOC_FRAME: &str = "00000113aabbccddeeff0011223344556677889900000000000000000000000000000000fce744fc9b41217aaad9e290aaec98e08e8e8364a9a19316a6c9bcc2b9d8d81d00080003000500010500046d65746109010372656607aabbccddeeff00112233445566778899000000000000000000050004626f647907aabbccddeeff001122334455667788990000000000000000010501aabbccddeeff0011223344556677889900000000000000000005776f726473080207aabbccddeeff001122334455667788990000000000000000020301780a01aabbccddeeff00112233445566778899000000000000000001000568656c6c6f0201aabbccddeeff001122334455667788990000000000000000020107";

    fn bytes_of(text: &str) -> Vec<u8> {
        (0..text.len() / 2)
            .map(|at| u8::from_str_radix(&text[at * 2..at * 2 + 2], 16).expect("hex"))
            .collect()
    }

    fn operation_id(actor: [u8; 16], counter: u64, ordinal: u8) -> [u8; 25] {
        let mut id = [0_u8; 25];
        id[..16].copy_from_slice(&actor);
        id[16..24].copy_from_slice(&counter.to_be_bytes());
        id[24] = ordinal;
        id
    }

    #[test]
    fn deep_value_owns_and_serializes_a_deep_tree_iteratively() {
        use merge::protocol::{CanonicalValue, ContainerKind};
        use merge::AuthoredOperation;

        let actor = [0xa1; 16];
        let actor_hex = merge::bytes::hex(&actor);
        let tree = operation_id(actor, 0, 0);
        let mut field = MergeField::default();
        let mut inserted = 0_usize;
        let mut counter = 0_u64;
        let mut parent = None;
        while inserted < 2048 {
            let mut operations = Vec::new();
            if counter == 0 {
                operations.push(AuthoredOperation::ContainerCreate { kind: 6 });
                operations.push(AuthoredOperation::MapAssign {
                    container: None,
                    key: "outline".to_owned(),
                    value: CanonicalValue::Container {
                        container_id: format!("{actor_hex}:0:0"),
                        kind: ContainerKind::Tree,
                    },
                });
            }
            while operations.len() < 256 && inserted < 2048 {
                let ordinal = u8::try_from(operations.len()).expect("group ordinal");
                operations.push(AuthoredOperation::TreeInsert {
                    container: Some(tree),
                    parent,
                    after: None,
                    value: CanonicalValue::String {
                        value: inserted.to_string(),
                    },
                });
                parent = Some(operation_id(actor, counter, ordinal));
                inserted += 1;
            }
            field
                .author(MergeFieldKind::Doc, actor, 1, &operations)
                .expect("deep tree group is valid");
            counter += 1;
        }
        let encoded = field.deep_value().into_json();
        assert_eq!(encoded.matches("\"id\":").count(), 2048);
        assert!(encoded.contains("\"value\":\"2047\""));
    }

    #[test]
    fn a_nested_document_reads_the_same_through_the_field_as_through_the_component() {
        let mut field = MergeField::default();
        field
            .admit(&bytes_of(NESTED_DOC_FRAME))
            .expect("the frame is canonical");
        assert_eq!(
            field
                .value(MergeFieldKind::Doc)
                .expect("projects")
                .into_json(),
            json!({ "body": "hello", "meta": { "ref": { "words": [7.0, "x"] } } }).to_string()
        );
    }

    fn reference(id: &str, kind: &str) -> serde_json::Value {
        json!({ "type": "container", "containerId": id, "kind": kind })
    }

    #[test]
    fn a_reference_projects_the_observation_of_the_container_it_names() {
        let table = json!({
            "": { "kind": "map", "entries": [
                { "key": "body", "value": reference("a:1:0", "text") },
                { "key": "meta", "value": reference("a:1:1", "map") },
            ] },
            "a:1:0": { "kind": "text", "text": "hello", "scalars": [], "marks": [] },
            "a:1:1": { "kind": "map", "entries": [
                { "key": "tags", "value": { "type": "array", "items": [
                    { "type": "string", "value": "x" },
                    reference("a:1:2", "count"),
                ] } },
            ] },
            "a:1:2": { "kind": "count", "value": "7" },
        });
        assert_eq!(
            project_container(&table, "").expect("projects"),
            json!({ "body": "hello", "meta": { "tags": ["x", 7.0] } })
        );
    }

    #[test]
    fn a_reference_to_an_absent_container_is_a_defined_failure() {
        let table = json!({
            "": { "kind": "map", "entries": [{ "key": "body", "value": reference("gone", "text") }] },
        });
        let error = project_container(&table, "").expect_err("refuses");
        assert!(
            format!("{error:?}").contains("names no active container"),
            "{error:?}"
        );
    }

    #[test]
    fn a_cycle_is_refused_rather_than_walked() {
        let table = json!({
            "": { "kind": "map", "entries": [{ "key": "a", "value": reference("a:1:0", "map") }] },
            "a:1:0": { "kind": "map", "entries": [{ "key": "back", "value": reference("", "map") }] },
        });
        let error = project_container(&table, "").expect_err("refuses");
        assert!(format!("{error:?}").contains("cyclic"), "{error:?}");
    }

    #[test]
    fn nesting_past_the_owner_path_bound_is_refused() {
        let mut table = serde_json::Map::new();
        let id = |level: usize| format!("a:1:{level}");
        table.insert(
            String::new(),
            json!({ "kind": "map", "entries": [{ "key": "next", "value": reference(&id(0), "map") }] }),
        );
        for level in 0..70 {
            table.insert(
                id(level),
                json!({ "kind": "map", "entries": [
                    { "key": "next", "value": reference(&id(level + 1), "map") },
                ] }),
            );
        }
        table.insert(id(70), json!({ "kind": "count", "value": "1" }));
        let table = serde_json::Value::Object(table);
        let error = project_container(&table, "").expect_err("refuses");
        assert!(format!("{error:?}").contains("owner levels"), "{error:?}");
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct ProjectionCorpus {
        cases: Vec<ProjectionCase>,
    }

    #[derive(Deserialize)]
    #[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
    enum ProjectionCase {
        Scenario {
            name: String,
            scenario: String,
            #[serde(rename = "containerId")]
            container_id: String,
            encoding: ProjectionEncoding,
            #[serde(default, rename = "ownKeys")]
            own_keys: Vec<String>,
            expected: JsonValue,
        },
        GeneratedTree {
            name: String,
            depth: usize,
            #[serde(rename = "operationsPerGroup")]
            operations_per_group: usize,
            expected: TreeExpectation,
        },
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    enum ProjectionEncoding {
        Plain,
        ConvexJson,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct TreeExpectation {
        root_id: String,
        leaf_id: String,
        leaf_value: String,
    }

    fn tree_scenario(depth: usize, operations_per_group: usize) -> protocol::Scenario {
        let mut groups = Vec::new();
        let mut parent_node_id = JsonValue::Null;
        for offset in (0..depth).step_by(operations_per_group) {
            let counter = offset / operations_per_group + 1;
            let group_id = format!("generated:{counter}");
            let mut operations = Vec::new();
            for ordinal in 0..operations_per_group.min(depth - offset) {
                let id = format!("{group_id}:{ordinal}");
                operations.push(json!({
                    "type": "treeInsert",
                    "id": id,
                    "containerId": "generated",
                    "nodeId": id,
                    "parentNodeId": parent_node_id,
                    "afterPositionId": null,
                    "value": { "type": "string", "value": (offset + ordinal).to_string() },
                }));
                parent_node_id = JsonValue::String(id);
            }
            groups.push(json!({
                "id": group_id,
                "actorId": "generated",
                "counter": counter.to_string(),
                "epoch": "1",
                "dependencyGroupIds": if counter == 1 {
                    Vec::<String>::new()
                } else {
                    vec![format!("generated:{}", counter - 1)]
                },
                "operations": operations,
            }));
        }
        let deliveries = vec![groups
            .iter()
            .filter_map(|group| {
                group
                    .get("id")
                    .and_then(JsonValue::as_str)
                    .map(str::to_owned)
            })
            .collect::<Vec<_>>()];
        let bytes = serde_json::to_vec(&json!({
            "law": "tree.stable-placement",
            "name": "generated deep tree",
            "epoch": "1",
            "containers": [{ "id": "generated", "kind": "tree" }],
            "groups": groups,
            "deliveries": deliveries,
            "expected": {},
        }))
        .expect("serializes generated tree");
        protocol::Scenario::decode_json(&bytes).expect("generated tree is semantic")
    }

    fn tree_summary(value: &JsonValue) -> (usize, &str, &str, &str) {
        let mut node = &value.as_array().expect("tree projection is an array")[0];
        let root = node.get("id").and_then(JsonValue::as_str).expect("root id");
        let mut depth = 1;
        loop {
            let children = node
                .get("children")
                .and_then(JsonValue::as_array)
                .expect("node children");
            if children.is_empty() {
                let leaf = node.get("id").and_then(JsonValue::as_str).expect("leaf id");
                let value = node
                    .get("value")
                    .and_then(JsonValue::as_str)
                    .expect("leaf value");
                return (depth, root, leaf, value);
            }
            assert_eq!(children.len(), 1);
            node = &children[0];
            depth += 1;
        }
    }

    fn protocol() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../protocol/merge")
    }

    fn read_protocol(path: &str) -> Vec<u8> {
        fs::read(protocol().join(path))
            .unwrap_or_else(|error| panic!("cannot read {path}: {error}"))
    }

    #[test]
    fn rust_projects_every_registered_projection_case() {
        let manifest = protocol::Manifest::decode_json(&read_protocol("manifest.json"))
            .expect("valid manifest");
        assert!(!manifest.projection.is_empty());
        let mut failures = Vec::new();
        for file in &manifest.projection {
            let corpus: ProjectionCorpus = serde_json::from_slice(&read_protocol(&file.path))
                .unwrap_or_else(|error| panic!("invalid projection corpus {}: {error}", file.path));
            assert!(!corpus.cases.is_empty());
            for case in corpus.cases {
                match case {
                    ProjectionCase::Scenario {
                        name,
                        scenario,
                        container_id,
                        encoding,
                        own_keys,
                        expected,
                    } => {
                        assert!(
                            manifest
                                .cases
                                .iter()
                                .any(|candidate| candidate.path == scenario),
                            "{name} references an unregistered scenario {scenario}"
                        );
                        let scenario_value =
                            protocol::Scenario::decode_json(&read_protocol(&scenario))
                                .unwrap_or_else(|error| {
                                    panic!("invalid scenario {scenario}: {error}")
                                });
                        assert_eq!(scenario_value.containers[0].id, container_id);
                        for delivery in &scenario_value.deliveries {
                            let table = protocol::evaluate(&scenario_value, delivery)
                                .unwrap_or_else(|error| {
                                    panic!("{name} refused delivery {delivery:?}: {error}")
                                });
                            match project_container(&table, &container_id) {
                                Ok(actual) if actual == expected => {
                                    for key in &own_keys {
                                        assert!(
                                            actual.as_object().is_some_and(|object| object.contains_key(key)),
                                            "{name} lost own key {key}"
                                        );
                                    }
                                    match encoding {
                                        ProjectionEncoding::Plain | ProjectionEncoding::ConvexJson => {}
                                    }
                                    let encoded = crate::types::MergeProjectedValue::from_json(actual)
                                        .into_json();
                                    assert_eq!(
                                        encoded,
                                        serde_json::to_string(&expected).expect("expected serializes"),
                                        "{name} changed JSON bytes"
                                    );
                                }
                                Ok(actual) => failures.push(format!(
                                    "{name} under {delivery:?}\n  expected {expected}\n  actual   {actual}"
                                )),
                                Err(error) => failures.push(format!(
                                    "{name} under {delivery:?}\n  expected {expected}\n  refused  {error}"
                                )),
                            }
                        }
                    }
                    ProjectionCase::GeneratedTree {
                        name,
                        depth,
                        operations_per_group,
                        expected,
                    } => {
                        let scenario = tree_scenario(depth, operations_per_group);
                        let table = protocol::evaluate(&scenario, &scenario.deliveries[0])
                            .unwrap_or_else(|error| panic!("{name} refused delivery: {error}"));
                        let actual = project_container(&table, "generated")
                            .unwrap_or_else(|error| panic!("{name} refused projection: {error}"));
                        assert_eq!(
                            tree_summary(&actual),
                            (
                                depth,
                                expected.root_id.as_str(),
                                expected.leaf_id.as_str(),
                                expected.leaf_value.as_str(),
                            ),
                            "{name}"
                        );
                        let encoded =
                            crate::types::MergeProjectedValue::from_json(actual).into_json();
                        assert_eq!(encoded.matches("\"id\":").count(), depth);
                        drop_json_iteratively(table);
                    }
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}
