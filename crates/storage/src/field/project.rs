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

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use rustc_hash::FxHashSet;
use serde_json::{json, Map as JsonMap, Number as JsonNumber, Value as JsonValue};
use std::collections::HashSet;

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
    Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, serde::Deserialize, serde::Serialize,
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
#[derive(Clone, Debug, Eq, Hash, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InertReference {
    pub(crate) container_id: String,
    pub(crate) reason: InertReason,
}

/// A container's application value, with every reference it rendered inert, each once, in the
/// order the walk first met it.
pub(crate) struct Projection {
    pub(crate) value: JsonValue,
    #[cfg_attr(
        not(feature = "testkit"),
        expect(
            dead_code,
            reason = "the inert listing is read by the parity corpus and its cost gate"
        )
    )]
    pub(crate) inert: Vec<InertReference>,
    /// Inert references the walk compared or looked up while recording each once: the work a
    /// cost gate counts.
    #[cfg_attr(
        not(feature = "testkit"),
        expect(
            dead_code,
            reason = "the inert listing is read by the parity corpus and its cost gate"
        )
    )]
    pub(crate) work: u64,
}

/// One container's observation, resolved into the value an application reads.
#[cfg(feature = "testkit")]
pub(crate) fn project(table: &JsonValue, id: &str) -> Result<Projection, StorageError> {
    project_shaped(table, id, None)
}

/// A container's value as its field's shape declares it: a text the shape marks rich renders as
/// `{ text, marks }`, every other one as its string.
pub(crate) fn project_shaped(
    table: &JsonValue,
    id: &str,
    shape: Option<&JsonValue>,
) -> Result<Projection, StorageError> {
    let mut projector = Projector {
        table,
        path: Vec::new(),
        inert: Vec::new(),
        seen: FxHashSet::default(),
        work: 0,
        rich: shape.map_or_default(|shape| rich_texts(table, id, shape)),
    };
    let value = projector.container(id, 1)?;
    Ok(Projection {
        value,
        inert: projector.inert,
        work: projector.work,
    })
}

pub(crate) fn project_container(
    table: &JsonValue,
    id: &str,
    shape: Option<&JsonValue>,
) -> Result<JsonValue, StorageError> {
    project_shaped(table, id, shape).map(|projection| projection.value)
}

/// Every text container the shape declares rich, found by walking the table from `root` beside
/// the shape: a map's keys, a list's elements and a tree's nodes each carry their own.
fn rich_texts(table: &JsonValue, root: &str, shape: &JsonValue) -> HashSet<String> {
    let mut rich = HashSet::new();
    let mut pending = vec![(root.to_owned(), shape)];
    while let Some((id, shape)) = pending.pop() {
        let Some(observed) = table.get(id.as_str()) else {
            continue;
        };
        let referenced = |value: Option<&JsonValue>| {
            value
                .filter(|value| value.get("type").and_then(JsonValue::as_str) == Some("container"))
                .and_then(|value| value.get("containerId"))
                .and_then(JsonValue::as_str)
                .map(str::to_owned)
        };
        match observed.get("kind").and_then(JsonValue::as_str) {
            Some("text") => {
                if shape.get("kind").and_then(JsonValue::as_str) == Some("text")
                    && shape.get("marks").and_then(JsonValue::as_bool) == Some(true)
                {
                    rich.insert(id);
                }
            }
            Some("map") => {
                for entry in observed
                    .get("entries")
                    .and_then(JsonValue::as_array)
                    .map_or_default(Vec::as_slice)
                {
                    let key = entry
                        .get("key")
                        .and_then(JsonValue::as_str)
                        .unwrap_or_default();
                    let child = shape.get("keys").and_then(|keys| keys.get(key));
                    if let (Some(child), Some(target)) = (child, referenced(entry.get("value"))) {
                        pending.push((target, child));
                    }
                }
            }
            Some("sequence") => {
                let Some(item) = shape.get("item") else {
                    continue;
                };
                for element in observed
                    .get("elements")
                    .and_then(JsonValue::as_array)
                    .map_or_default(Vec::as_slice)
                {
                    if let Some(target) = referenced(element.get("value")) {
                        pending.push((target, item));
                    }
                }
            }
            Some("tree") => {
                let Some(item) = shape.get("item") else {
                    continue;
                };
                let mut nodes: Vec<&JsonValue> = observed
                    .get("roots")
                    .and_then(JsonValue::as_array)
                    .map_or_default(|roots| roots.iter().collect());
                while let Some(node) = nodes.pop() {
                    if let Some(target) = referenced(node.get("value")) {
                        pending.push((target, item));
                    }
                    if let Some(children) = node.get("children").and_then(JsonValue::as_array) {
                        nodes.extend(children.iter());
                    }
                }
            }
            _ => {}
        }
    }
    rich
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
    /// What `inert` holds, so recording a reference again costs one lookup, not a scan.
    seen: FxHashSet<InertReference>,
    work: u64,
    /// The text containers the field's shape declares rich.
    rich: HashSet<String>,
}

impl Projector<'_> {
    /// `id` renders as `null` for `reason`, recorded once.
    fn inert(&mut self, id: &str, reason: InertReason) -> JsonValue {
        let inert = InertReference {
            container_id: id.to_owned(),
            reason,
        };
        self.work += 1;
        if !self.seen.contains(&inert) {
            self.seen.insert(inert.clone());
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
            Some("text") => {
                let text = JsonValue::String(
                    observed
                        .get("text")
                        .and_then(JsonValue::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                );
                if !self.rich.contains(id) {
                    return Ok(text);
                }
                let marks = self.marks(observed, depth)?;
                Ok(json!({ "text": text, "marks": marks }))
            }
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
                    .map_or_default(Vec::as_slice)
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
                    .map_or_default(Vec::as_slice)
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
                    let id = element
                        .get("id")
                        .and_then(JsonValue::as_str)
                        .ok_or_else(|| invalid_observation("sequence element id"))?;
                    projected.push(item(id, self.scalar(value, depth + 1)?));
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

    /// Tree nodes as `{ _id, ...value, children }` objects at `depth`. A node renders only while its own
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
            let mut object = match item(id, self.scalar(value, depth + 1)?) {
                JsonValue::Object(object) if !tagged_object(&object) => object,
                other => {
                    let mut object = JsonMap::new();
                    object.insert("_id".to_owned(), JsonValue::String(item_id(id)));
                    object.insert("value".to_owned(), other);
                    object
                }
            };
            object.insert(
                "children".to_owned(),
                JsonValue::Array(self.nodes(tree, children, depth + 2)?),
            );
            projected.push(JsonValue::Object(object));
        }
        Ok(projected)
    }

    /// A rich text's marks as `{ from, to, key, value }` runs over character offsets: the
    /// scalars one key holds one value on, consecutively, in order of `from` then `key`.
    fn marks(&mut self, observed: &JsonValue, depth: usize) -> Result<JsonValue, StorageError> {
        let at: std::collections::HashMap<&str, usize> = observed
            .get("scalars")
            .and_then(JsonValue::as_array)
            .map_or_default(Vec::as_slice)
            .iter()
            .enumerate()
            .filter_map(|(index, id)| id.as_str().map(|id| (id, index)))
            .collect();
        let mut held: Vec<(String, usize, JsonValue)> = Vec::new();
        for mark in observed
            .get("marks")
            .and_then(JsonValue::as_array)
            .map_or_default(Vec::as_slice)
        {
            let (Some(item), Some(key), Some(value)) = (
                mark.get("item").and_then(JsonValue::as_str),
                mark.get("key").and_then(JsonValue::as_str),
                mark.get("value"),
            ) else {
                continue;
            };
            if let Some(index) = at.get(item) {
                held.push((key.to_owned(), *index, self.scalar(value, depth + 2)?));
            }
        }
        held.sort_by(|left, right| left.0.cmp(&right.0).then(left.1.cmp(&right.1)));
        let mut runs: Vec<(usize, usize, String, JsonValue)> = Vec::new();
        for (key, index, value) in held {
            if let Some(open) = runs.last_mut() {
                if open.2 == key && open.1 == index && open.3 == value {
                    open.1 = index + 1;
                    continue;
                }
            }
            runs.push((index, index + 1, key, value));
        }
        runs.sort_by(|left, right| left.0.cmp(&right.0).then(left.2.cmp(&right.2)));
        Ok(JsonValue::Array(
            runs.into_iter()
                .map(|(from, to, key, value)| {
                    json!({ "from": from, "to": to, "key": key, "value": value })
                })
                .collect(),
        ))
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
                    .map_or_default(Vec::as_slice)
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
                    .map_or_default(Vec::as_slice)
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

/// The opaque `_id` an item renders with; an engine name that is not an operation (a fixture's)
/// renders as itself.
fn item_id(id: &str) -> String {
    merge::item_id(id).unwrap_or_else(|| id.to_owned())
}

/// A list item or tree node as it renders: an object value carries its engine identity under the
/// reserved key `_id`, as a Convex document carries its own; any other value renders as itself.
fn item(id: &str, value: JsonValue) -> JsonValue {
    if tagged(&value) {
        return value;
    }
    let JsonValue::Object(fields) = value else {
        return value;
    };
    let mut object = JsonMap::with_capacity(fields.len() + 1);
    object.insert("_id".to_owned(), JsonValue::String(item_id(id)));
    for (key, entry) in fields {
        if key != "_id" {
            object.insert(key, entry);
        }
    }
    JsonValue::Object(object)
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
            .and_then(|text| text.parse::<i64>().ok())
            .map_or(
                JsonValue::Null,
                |integer| json!({ "$integer": STANDARD.encode(integer.to_le_bytes()) }),
            ),
        Some("float") => value
            .get("bits")
            .and_then(JsonValue::as_str)
            .and_then(|bits| u64::from_str_radix(bits, 16).ok())
            .map_or(JsonValue::Null, application_float),
        Some("bytes") => value
            .get("base64")
            .cloned()
            .map_or(JsonValue::Null, |base64| json!({ "$bytes": base64 })),
        _ => value.clone(),
    }
}

/// Whether `value` is a leaf in Convex's JSON: an object of one `$`-prefixed key, which renders
/// an int64, a float JSON cannot spell, or bytes.
fn tagged(value: &JsonValue) -> bool {
    value.as_object().is_some_and(tagged_object)
}

fn tagged_object(object: &JsonMap<String, JsonValue>) -> bool {
    object.len() == 1 && object.keys().all(|key| key.starts_with('$'))
}

fn application_float(raw: u64) -> JsonValue {
    let value = f64::from_bits(raw);
    if value.is_finite() && raw != (-0.0_f64).to_bits() {
        return JsonNumber::from_f64(value).map_or(JsonValue::Null, JsonValue::Number);
    }
    json!({ "$float": STANDARD.encode(raw.to_le_bytes()) })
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
mod tests {
    use super::project_container;
    use crate::field::MergeField;
    use crate::types::MergeFieldKind;
    use serde_json::json;

    /// One canonical group frame carrying a nested document, spelled as bytes.
    ///
    /// The same frame is encoded operation by operation in
    /// `packages/embedded/tests/unit/native.ts`, which asserts these exact bytes before reading
    /// them through the TypeScript reader. Both sides then assert the projection below, so a
    /// divergence between the two readers fails one of them rather than passing quietly.
    const NESTED_DOC_FRAME: &str = "0000013baabbccddeeff001122334455667788990000000000000000000000000000000081f09adef995908b160a9d707f944cc9b185b201fca1404b733ba3e003e0e9ff000000000000000000000000000000000000000000000000000000000000000000080003000500010500046d65746109010372656607aabbccddeeff0011223344556677889900000000000000000000050004626f647907aabbccddeeff00112233445566778899000000000000000000010501aabbccddeeff001122334455667788990000000000000000000005776f726473080207aabbccddeeff00112233445566778899000000000000000000020301780a01aabbccddeeff0011223344556677889900000000000000000001000568656c6c6f0201aabbccddeeff001122334455667788990000000000000000000201070000";

    fn bytes_of(text: &str) -> Vec<u8> {
        (0..text.len() / 2)
            .map(|at| u8::from_str_radix(&text[at * 2..at * 2 + 2], 16).expect("hex"))
            .collect()
    }

    fn operation_id(actor: [u8; 16], counter: u64, ordinal: u16) -> [u8; 26] {
        let mut id = [0_u8; 26];
        id[..16].copy_from_slice(&actor);
        id[16..24].copy_from_slice(&counter.to_be_bytes());
        id[24..].copy_from_slice(&ordinal.to_be_bytes());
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
                parent = Some(operation_id(actor, counter, u16::from(ordinal)));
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
            project_container(&table, "", None).expect("projects"),
            json!({ "body": "hello", "meta": { "tags": ["x", 7.0] } })
        );
    }
}
