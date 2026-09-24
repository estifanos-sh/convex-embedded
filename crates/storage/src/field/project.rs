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

use serde_json::{json, Map as JsonMap, Number as JsonNumber, Value as JsonValue};

use crate::error::StorageError;

/// The deepest a field's value may nest. A row verifies as a Convex value of at most sixteen levels
/// and the field sits one level inside its row, so the field's own value counts from one. Admission
/// refuses a group that would nest past it; a render past it (a tree grown deep by later moves, or
/// history admitted before the law) is inert rather than an invalid value.
/// `packages/embedded/src/merge/materialize.ts` holds the same bound.
const FIELD_DEPTH: usize = 16;

/// Why a container reference renders as `null`: the groups that produced it are admitted, so a
/// read must render the rest of the field instead of refusing it.
#[derive(
    Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, serde::Deserialize, serde::Serialize,
)]
#[serde(rename_all = "camelCase")]
pub(crate) enum InertReason {
    /// The reference names no container the table holds.
    UnknownReference,
    /// The reference names a container already on its own owner path.
    OwnershipCycle,
    /// Rendering the container would nest the field past its depth.
    LimitExceeded,
    /// The operation writes a container a concurrent group retired.
    TargetNotLive,
    /// The tree move names a node that is retracted or was never introduced.
    StructuralIdentityNotLive,
    /// The cycle law refused the tree placement; its node renders at the next candidate.
    TreeCycle,
    /// The mark's named run skips a scalar its author held, so it applies nothing.
    InvalidTextMarkRange,
}

/// One container reference a projection rendered as `null`, and why.
#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InertReference {
    pub(crate) container_id: String,
    pub(crate) reason: InertReason,
}

/// A container's application value, with every reference it rendered inert, each once, in the
/// order the walk first met it.
pub(crate) struct Projection {
    pub(crate) value: JsonValue,
    pub(crate) inert: Vec<InertReference>,
}

/// One container's observation, resolved into the value an application reads.
pub(crate) fn project(table: &JsonValue, id: &str) -> Result<Projection, StorageError> {
    let mut projector = Projector {
        table,
        path: Vec::new(),
        inert: Vec::new(),
    };
    let value = projector.container(id, 1)?;
    Ok(Projection {
        value,
        inert: projector.inert,
    })
}

pub(crate) fn project_container(table: &JsonValue, id: &str) -> Result<JsonValue, StorageError> {
    project(table, id).map(|projection| projection.value)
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

/// The walk from one container through every reference it publishes.
struct Projector<'a> {
    table: &'a JsonValue,
    path: Vec<String>,
    inert: Vec<InertReference>,
}

impl Projector<'_> {
    /// `id` renders as `null` for `reason`, recorded once.
    fn inert(&mut self, id: &str, reason: InertReason) -> JsonValue {
        let inert = InertReference {
            container_id: id.to_owned(),
            reason,
        };
        if !self.inert.contains(&inert) {
            self.inert.push(inert);
        }
        JsonValue::Null
    }

    /// `id` rendered at `depth`, the nesting level its own array or object would take.
    fn container(&mut self, id: &str, depth: usize) -> Result<JsonValue, StorageError> {
        let table = self.table;
        let Some(observed) = table.get(id) else {
            return Ok(self.inert(id, InertReason::UnknownReference));
        };
        if self.path.iter().any(|seen| seen == id) {
            return Ok(self.inert(id, InertReason::OwnershipCycle));
        }
        let nests = matches!(
            observed.get("kind").and_then(JsonValue::as_str),
            Some("map" | "set" | "sequence" | "tree")
        );
        if nests && depth > FIELD_DEPTH {
            return Ok(self.inert(id, InertReason::LimitExceeded));
        }
        self.path.push(id.to_owned());
        let value = self.observe(id, observed, depth);
        self.path.pop();
        value
    }

    fn observe(
        &mut self,
        id: &str,
        observed: &JsonValue,
        depth: usize,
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
            Some("cell") => match observed.get("value") {
                Some(value) if observed.get("assigned") == Some(&JsonValue::Bool(true)) => {
                    self.scalar(value, depth)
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
                    values.push(self.scalar(value, depth + 1)?);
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
                        Some(value) => self.scalar(value, depth + 1)?,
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
                    projected.push(self.scalar(value, depth + 1)?);
                }
                Ok(JsonValue::Array(projected))
            }
            Some("tree") => {
                let roots = observed
                    .get("roots")
                    .and_then(JsonValue::as_array)
                    .ok_or_else(|| invalid_observation("tree roots"))?;
                self.nodes(id, roots, depth + 1).map(JsonValue::Array)
            }
            _ => Err(StorageError::Unsatisfiable(
                "merge container observation names no kind".to_owned(),
            )),
        }
    }

    /// Tree nodes as `{ id, value, children }` objects at `depth`. A node renders only while its own
    /// `children` array fits under the bound too, empty or not; past that it is inert. The bound
    /// is what keeps this recursion shallow.
    fn nodes(
        &mut self,
        tree: &str,
        nodes: &[JsonValue],
        depth: usize,
    ) -> Result<Vec<JsonValue>, StorageError> {
        let mut projected = Vec::with_capacity(nodes.len());
        for node in nodes {
            if depth + 1 > FIELD_DEPTH {
                projected.push(self.inert(tree, InertReason::LimitExceeded));
                continue;
            }
            let (id, value, children) = tree_node_parts(node)?;
            let mut object = JsonMap::new();
            object.insert("id".to_owned(), JsonValue::String(id.to_owned()));
            object.insert("value".to_owned(), self.scalar(value, depth + 1)?);
            object.insert(
                "children".to_owned(),
                JsonValue::Array(self.nodes(tree, children, depth + 2)?),
            );
            projected.push(JsonValue::Object(object));
        }
        Ok(projected)
    }

    /// One canonical value as plain JSON at `depth`, with a container reference replaced by what
    /// it names.
    ///
    /// Dispatch is on the referenced observation's own kind. The reference kind is consistency
    /// metadata resolved from its container creation, while the observation is the projection source.
    fn scalar(&mut self, value: &JsonValue, depth: usize) -> Result<JsonValue, StorageError> {
        let kind = value.get("type").and_then(JsonValue::as_str);
        if matches!(kind, Some("array" | "object")) && depth > FIELD_DEPTH {
            let owner = self.path.last().cloned().unwrap_or_default();
            return Ok(self.inert(&owner, InertReason::LimitExceeded));
        }
        match kind {
            Some("container") => {
                let id = value
                    .get("containerId")
                    .and_then(JsonValue::as_str)
                    .ok_or_else(|| unknown_reference("<unnamed>"))?;
                self.container(id, depth)
            }
            Some("array") => {
                let mut items = Vec::new();
                for item in value
                    .get("items")
                    .and_then(JsonValue::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or_default()
                {
                    items.push(self.scalar(item, depth + 1)?);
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
                            Some(inner) => self.scalar(inner, depth + 1)?,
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
}

fn node_id(node: &JsonValue) -> Result<&str, StorageError> {
    node.get("id")
        .and_then(JsonValue::as_str)
        .ok_or_else(|| invalid_observation("tree node id"))
}

fn tree_node_parts(node: &JsonValue) -> Result<(&str, &JsonValue, &[JsonValue]), StorageError> {
    let id = node_id(node)?;
    let value = node
        .get("value")
        .ok_or_else(|| invalid_observation("tree node value"))?;
    let children = node
        .get("children")
        .and_then(JsonValue::as_array)
        .ok_or_else(|| invalid_observation("tree node children"))?;
    Ok((id, value, children))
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
    use super::{drop_json_iteratively, project, project_container, InertReference};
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
        let encoded = crate::field::encode_json_iteratively(
            field.observation(MergeFieldKind::Doc).expect("observes"),
        );
        assert_eq!(encoded.matches("\"id\":").count(), 2048);
        assert!(encoded.contains("\"value\":\"2047\""));
    }

    #[test]
    fn a_nested_document_reads_the_same_through_the_field_as_through_the_component() {
        let mut field = MergeField::default();
        field
            .admit(MergeFieldKind::Doc, &bytes_of(NESTED_DOC_FRAME))
            .expect("the frame is canonical");
        assert_eq!(
            field.value_json(MergeFieldKind::Doc).expect("projects"),
            json!({ "body": "hello", "meta": { "ref": { "words": [7.0, "x"] } } })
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
        rendered_depth: usize,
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
            if children.is_empty() || children.iter().all(JsonValue::is_null) {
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
        let cases = protocol::fixtures("cases");
        let mut failures = Vec::new();
        for path in protocol::fixtures("projection") {
            let corpus: ProjectionCorpus = serde_json::from_slice(&read_protocol(&path))
                .unwrap_or_else(|error| panic!("invalid projection corpus {path}: {error}"));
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
                            cases.contains(&scenario),
                            "{name} references a missing scenario {scenario}"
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
                                    let encoded = crate::types::MergeProjectedValue::decode(actual)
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
                                expected.rendered_depth,
                                expected.root_id.as_str(),
                                expected.leaf_id.as_str(),
                                expected.leaf_value.as_str(),
                            ),
                            "{name}"
                        );
                        let encoded = crate::types::MergeProjectedValue::decode(actual).into_json();
                        assert_eq!(encoded.matches("\"id\":").count(), expected.rendered_depth);
                        drop_json_iteratively(table);
                    }
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct InertCase {
        name: String,
        epoch: String,
        containers: Vec<merge::protocol::Container>,
        groups: Vec<merge::protocol::Group>,
        deliveries: Vec<Vec<String>>,
        expected: InertExpected,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct InertExpected {
        projection: JsonValue,
        inert: Vec<InertReference>,
        #[serde(default)]
        same_as_without: Vec<String>,
        #[serde(default)]
        table: Option<JsonValue>,
        #[serde(default)]
        operations: Vec<Discarded>,
    }

    #[derive(Debug, Deserialize, PartialEq)]
    #[serde(rename_all = "camelCase")]
    struct Discarded {
        operation_id: String,
        reason: String,
    }

    fn observe(case: &InertCase, delivery: &[String]) -> JsonValue {
        engine(case, delivery).observe()
    }

    fn engine(case: &InertCase, delivery: &[String]) -> merge::Engine {
        let mut engine = merge::Engine::new(&case.epoch, &case.containers).expect("engine");
        for id in delivery {
            let group = case
                .groups
                .iter()
                .find(|group| &group.id == id)
                .unwrap_or_else(|| panic!("{}: delivery names unknown group {id}", case.name));
            engine
                .deliver(group)
                .expect("the engine never refuses a delivery");
        }
        engine
    }

    #[test]
    fn rust_renders_every_inert_case_like_the_component() {
        for path in protocol::fixtures("inert") {
            let case: InertCase = serde_json::from_slice(&read_protocol(&path))
                .unwrap_or_else(|error| panic!("invalid inert case {path}: {error}"));
            let root = &case.containers[0].id;
            for delivery in &case.deliveries {
                let table = observe(&case, delivery);
                let projection =
                    project(&table, root).unwrap_or_else(|error| panic!("{}: {error}", case.name));
                assert_eq!(
                    projection.value, case.expected.projection,
                    "{} {delivery:?}",
                    case.name
                );
                assert_eq!(
                    projection.inert, case.expected.inert,
                    "{} {delivery:?}",
                    case.name
                );
                let discarded: Vec<Discarded> = engine(&case, delivery)
                    .materialized()
                    .discarded()
                    .into_iter()
                    .map(|entry| Discarded {
                        operation_id: entry.operation_id,
                        reason: entry.reason.to_string(),
                    })
                    .collect();
                assert_eq!(
                    discarded, case.expected.operations,
                    "{} {delivery:?}",
                    case.name
                );
                if let Some(expected) = &case.expected.table {
                    assert_eq!(&table, expected, "{} {delivery:?}", case.name);
                }
                if case.expected.same_as_without.is_empty() {
                    continue;
                }
                let kept: Vec<String> = delivery
                    .iter()
                    .filter(|id| !case.expected.same_as_without.contains(id))
                    .cloned()
                    .collect();
                assert_eq!(table, observe(&case, &kept), "{} {delivery:?}", case.name);
            }
        }
    }
}
