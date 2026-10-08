//! The application value one field reads as, joined from the engine's containers.
//!
//! The engine renders each active container apart: a container published inside another is a
//! reference scalar beside its own state rather than inside it. This is where the two are joined,
//! by resolving each reference against the engine and inlining what it names, straight into the
//! binary value a row holds.
//!
//! It mirrors `packages/embedded/src/merge/project.ts` exactly, because the runtime lane reads a
//! field through this module while the hosted component reads the same groups through that one. A
//! divergence here is a field that renders one way on the device and another way in the component.

use std::collections::BTreeMap;
use std::sync::Arc;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use merge::engine::{Observed, ObservedText, ObservedTree};
use merge::hash::{HashMap, HashSet};
use merge::protocol::CanonicalValue;
use merge::Engine;
use rustc_hash::FxHashSet;
use serde_json::Value as JsonValue;
use value::Value;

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
#[cfg_attr(
    not(feature = "testkit"),
    expect(unreachable_pub, reason = "named by the testkit's inert listing")
)]
pub enum InertReason {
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

#[cfg(feature = "testkit")]
impl InertReason {
    /// The reason's name, as the TypeScript engine spells it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::UnknownReference => "unknownReference",
            Self::OwnershipCycle => "ownershipCycle",
            Self::LimitExceeded => "limitExceeded",
            Self::TargetNotLive => "targetNotLive",
            Self::StructuralIdentityNotLive => "structuralIdentityNotLive",
            Self::TreeCycle => "treeCycle",
            Self::InvalidTextMarkRange => "invalidTextMarkRange",
        }
    }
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
    pub(crate) value: Value,
    #[cfg_attr(
        not(feature = "testkit"),
        expect(dead_code, reason = "the inert listing is read by the parity corpus")
    )]
    pub(crate) inert: Vec<InertReference>,
}

/// One container resolved into the value an application reads.
#[cfg(feature = "testkit")]
pub(crate) fn project(engine: &Engine, id: &str) -> Result<Projection, StorageError> {
    project_shaped(engine, id, None)
}

/// A container's value as its field's shape declares it: a text the shape marks rich renders as
/// `{ text, marks }`, every other one as its string.
pub(crate) fn project_shaped(
    engine: &Engine,
    id: &str,
    shape: Option<&JsonValue>,
) -> Result<Projection, StorageError> {
    let mut projector = Projector {
        engine,
        observed: HashMap::default(),
        path: Vec::new(),
        inert: Vec::new(),
        seen: FxHashSet::default(),
        rich: HashSet::default(),
    };
    if let Some(shape) = shape {
        projector.rich = projector.rich_texts(id, shape);
    }
    let value = projector.container(id, 1)?;
    Ok(Projection {
        value,
        inert: projector.inert,
    })
}

/// The container `value` names, when it is a reference.
fn referenced(value: &CanonicalValue) -> Option<&str> {
    match value {
        CanonicalValue::Container { container_id, .. } => Some(container_id),
        _ => None,
    }
}

/// The walk from one container through every reference it publishes.
struct Projector<'a> {
    engine: &'a Engine,
    /// Each container the walk has read, so the shape's walk and the render read it once.
    observed: HashMap<String, Option<Arc<Observed>>>,
    path: Vec<String>,
    inert: Vec<InertReference>,
    /// What `inert` holds, so recording a reference again costs one lookup, not a scan.
    seen: FxHashSet<InertReference>,
    /// The text containers the field's shape declares rich.
    rich: HashSet<String>,
}

impl Projector<'_> {
    fn observed(&mut self, id: &str) -> Option<Arc<Observed>> {
        if let Some(observed) = self.observed.get(id) {
            return observed.clone();
        }
        let observed = self.engine.observed(id).map(Arc::new);
        self.observed.insert(id.to_owned(), observed.clone());
        observed
    }

    /// Every text container the shape declares rich, found by walking from `root` beside the
    /// shape: a map's keys, a list's elements and a tree's nodes each carry their own.
    fn rich_texts(&mut self, root: &str, shape: &JsonValue) -> HashSet<String> {
        let mut rich = HashSet::default();
        let mut pending = vec![(root.to_owned(), shape)];
        while let Some((id, shape)) = pending.pop() {
            let Some(observed) = self.observed(&id) else {
                continue;
            };
            match &*observed {
                Observed::Text(_) => {
                    if shape.get("kind").and_then(JsonValue::as_str) == Some("text")
                        && shape.get("marks").and_then(JsonValue::as_bool) == Some(true)
                    {
                        rich.insert(id);
                    }
                }
                Observed::Map(entries) => {
                    for (key, value) in entries {
                        let child = shape.get("keys").and_then(|keys| keys.get(key));
                        if let (Some(child), Some(target)) = (child, referenced(value)) {
                            pending.push((target.to_owned(), child));
                        }
                    }
                }
                Observed::Sequence(elements) => {
                    let Some(item) = shape.get("item") else {
                        continue;
                    };
                    for (_, value) in elements {
                        if let Some(target) = referenced(value) {
                            pending.push((target.to_owned(), item));
                        }
                    }
                }
                Observed::Tree(tree) => {
                    let Some(item) = shape.get("item") else {
                        continue;
                    };
                    for node in &tree.nodes {
                        if let Some(target) = referenced(&node.value) {
                            pending.push((target.to_owned(), item));
                        }
                    }
                }
                Observed::Cell(_) | Observed::Count(_) | Observed::Set(_) => {}
            }
        }
        rich
    }

    /// `id` renders as `null` for `reason`, recorded once.
    fn inert(&mut self, id: &str, reason: InertReason) -> Value {
        let inert = InertReference {
            container_id: id.to_owned(),
            reason,
        };
        if !self.seen.contains(&inert) {
            self.seen.insert(inert.clone());
            self.inert.push(inert);
        }
        Value::Null
    }

    /// `id` rendered at `depth`, the nesting level its own array or object would take.
    fn container(&mut self, id: &str, depth: usize) -> Result<Value, StorageError> {
        let Some(observed) = self.observed(id) else {
            return Ok(self.inert(id, InertReason::UnknownReference));
        };
        if self.path.iter().any(|seen| seen == id) {
            return Ok(self.inert(id, InertReason::OwnershipCycle));
        }
        let nests = matches!(
            &*observed,
            Observed::Map(_) | Observed::Set(_) | Observed::Sequence(_) | Observed::Tree(_)
        );
        if nests && depth > FIELD_DEPTH {
            return Ok(self.inert(id, InertReason::LimitExceeded));
        }
        self.path.push(id.to_owned());
        let value = self.observe(id, &observed, depth);
        self.path.pop();
        value
    }

    fn observe(
        &mut self,
        id: &str,
        observed: &Observed,
        depth: usize,
    ) -> Result<Value, StorageError> {
        Ok(match observed {
            Observed::Text(text) => {
                if !self.rich.contains(id) {
                    return Ok(Value::String(text.text.clone()));
                }
                let marks = self.marks(text, depth)?;
                Value::Object(BTreeMap::from([
                    ("text".to_owned(), Value::String(text.text.clone())),
                    ("marks".to_owned(), marks),
                ]))
            }
            // An exact sum crosses into the application as a number, which is the shape the field
            // has always had; a total past the safe range is a limit the count itself must carry.
            Observed::Count(sum) => Value::Float64(sum.parse::<f64>().unwrap_or(0.0)),
            Observed::Cell(Some(value)) => self.scalar(value, depth)?,
            Observed::Cell(None) => Value::Null,
            Observed::Set(values) => {
                let mut items = Vec::with_capacity(values.len());
                for value in values {
                    items.push(self.scalar(value, depth + 1)?);
                }
                Value::Array(items)
            }
            Observed::Map(entries) => {
                let mut object = BTreeMap::new();
                for (key, value) in entries {
                    object.insert(key.clone(), self.scalar(value, depth + 1)?);
                }
                Value::Object(object)
            }
            Observed::Sequence(elements) => {
                let mut items = Vec::with_capacity(elements.len());
                for (element, value) in elements {
                    let value = self.scalar(value, depth + 1)?;
                    items.push(item(element, value));
                }
                Value::Array(items)
            }
            Observed::Tree(tree) => Value::Array(self.nodes(id, tree, &tree.roots, depth + 1)?),
        })
    }

    /// Tree nodes as `{ _id, ...value, children }` objects at `depth`. A node renders only while its
    /// own `children` array fits under the bound too, empty or not; past that it is inert. The
    /// bound is what keeps this recursion shallow.
    fn nodes(
        &mut self,
        id: &str,
        tree: &ObservedTree,
        nodes: &[usize],
        depth: usize,
    ) -> Result<Vec<Value>, StorageError> {
        let mut projected = Vec::with_capacity(nodes.len());
        for index in nodes {
            if depth + 1 > FIELD_DEPTH {
                projected.push(self.inert(id, InertReason::LimitExceeded));
                continue;
            }
            let node = &tree.nodes[*index];
            let value = self.scalar(&node.value, depth + 1)?;
            let mut object = match item(&node.id, value) {
                Value::Object(object) => object,
                other => BTreeMap::from([
                    ("_id".to_owned(), Value::String(item_id(&node.id))),
                    ("value".to_owned(), other),
                ]),
            };
            object.insert(
                "children".to_owned(),
                Value::Array(self.nodes(id, tree, &node.children, depth + 2)?),
            );
            projected.push(Value::Object(object));
        }
        Ok(projected)
    }

    /// A rich text's marks as `{ from, to, key, value }` runs over character offsets: the
    /// scalars one key holds one value on, consecutively, in order of `from` then `key`.
    fn marks(&mut self, text: &ObservedText, depth: usize) -> Result<Value, StorageError> {
        let mut held: Vec<(&str, usize, Value)> = Vec::with_capacity(text.marks.len());
        for mark in &text.marks {
            held.push((&mark.key, mark.at, self.scalar(&mark.value, depth + 2)?));
        }
        held.sort_by(|left, right| left.0.cmp(right.0).then(left.1.cmp(&right.1)));
        let mut runs: Vec<(usize, usize, &str, Value)> = Vec::new();
        for (key, at, value) in held {
            if let Some(open) = runs.last_mut() {
                if open.2 == key && open.1 == at && open.3 == value {
                    open.1 = at + 1;
                    continue;
                }
            }
            runs.push((at, at + 1, key, value));
        }
        runs.sort_by(|left, right| left.0.cmp(&right.0).then(left.2.cmp(right.2)));
        Ok(Value::Array(
            runs.into_iter()
                .map(|(from, to, key, value)| {
                    Value::Object(BTreeMap::from([
                        ("from".to_owned(), offset(from)),
                        ("to".to_owned(), offset(to)),
                        ("key".to_owned(), Value::String(key.to_owned())),
                        ("value".to_owned(), value),
                    ]))
                })
                .collect(),
        ))
    }

    /// One canonical value at `depth`, with a container reference replaced by what it names.
    ///
    /// Dispatch is on the referenced container's own kind. The reference kind is consistency
    /// metadata resolved from its container creation, while the container is the projection source.
    fn scalar(&mut self, value: &CanonicalValue, depth: usize) -> Result<Value, StorageError> {
        let nests = matches!(
            value,
            CanonicalValue::Array { .. } | CanonicalValue::Object { .. }
        );
        if nests && depth > FIELD_DEPTH {
            let owner = self.path.last().cloned().unwrap_or_default();
            return Ok(self.inert(&owner, InertReason::LimitExceeded));
        }
        Ok(match value {
            CanonicalValue::Container { container_id, .. } => {
                return self.container(container_id, depth)
            }
            CanonicalValue::Array { items } => {
                let mut projected = Vec::with_capacity(items.len());
                for item in items {
                    projected.push(self.scalar(item, depth + 1)?);
                }
                Value::Array(projected)
            }
            CanonicalValue::Object { entries } => {
                let mut object = BTreeMap::new();
                for entry in entries {
                    object.insert(entry.key.clone(), self.scalar(&entry.value, depth + 1)?);
                }
                Value::Object(object)
            }
            CanonicalValue::Null => Value::Null,
            CanonicalValue::Boolean { value } => Value::Boolean(*value),
            CanonicalValue::String { value } => Value::String(value.clone()),
            CanonicalValue::Integer { value } => {
                value.parse::<i64>().map_or(Value::Null, Value::Int64)
            }
            CanonicalValue::Float { bits } => u64::from_str_radix(bits, 16)
                .map_or(Value::Null, |raw| Value::Float64(f64::from_bits(raw))),
            CanonicalValue::Bytes { base64 } => STANDARD
                .decode(base64)
                .map(Value::Bytes)
                .map_err(|_| invalid_value("bytes that are not base64"))?,
        })
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a character offset is far below 2^53"
)]
fn offset(at: usize) -> Value {
    Value::Float64(at as f64)
}

/// The opaque `_id` an item renders with; an engine name that is not an operation (a fixture's)
/// renders as itself.
fn item_id(id: &str) -> String {
    merge::item_id(id).unwrap_or_else(|| id.to_owned())
}

/// A list item or tree node as it renders: an object value carries its engine identity under the
/// reserved key `_id`, as a Convex document carries its own; any other value renders as itself.
fn item(id: &str, value: Value) -> Value {
    let Value::Object(mut fields) = value else {
        return value;
    };
    fields.insert("_id".to_owned(), Value::String(item_id(id)));
    Value::Object(fields)
}

#[cold]
#[inline(never)]
fn invalid_value(part: &str) -> StorageError {
    StorageError::Unsatisfiable(format!("merge container holds {part}"))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use crate::field::MergeField;
    use crate::types::MergeFieldKind;
    use value::Value;

    /// One canonical group frame carrying a nested document, spelled as bytes.
    ///
    /// The same frame is encoded operation by operation in
    /// `packages/embedded/tests/unit/native.ts`, which asserts these exact bytes before reading
    /// them through the TypeScript reader. Both sides then assert the projection below, so a
    /// divergence between the two readers fails one of them rather than passing quietly.
    const NESTED_DOC_FRAME: &str = "00000133aabbccddeeff0011223344556677889900000000000000000f73b9b088fcbe1ab5a2a0eb70ac3806f2def10198cdfebb78402218b7330e55000000000000000000000000000000000000000000000000000000000000000000080003000500010500046d65746109010372656607aabbccddeeff0011223344556677889900000000000000000000050004626f647907aabbccddeeff00112233445566778899000000000000000000010501aabbccddeeff001122334455667788990000000000000000000005776f726473080207aabbccddeeff00112233445566778899000000000000000000020301780a01aabbccddeeff0011223344556677889900000000000000000001000568656c6c6f0201aabbccddeeff001122334455667788990000000000000000000201070000";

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
    fn a_tree_deeper_than_a_field_nests_renders_within_the_bound() {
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
                .author(MergeFieldKind::Doc, actor, &operations)
                .expect("deep tree group is valid");
            counter += 1;
        }
        // The tree is deeper than a field may nest: what renders past the bound is inert, and the
        // value builds and drops without recursing through all of it.
        let value = field
            .value_shaped(MergeFieldKind::Doc, None)
            .expect("projects");
        let Value::Object(fields) = &value else {
            panic!("a document renders as an object");
        };
        assert!(matches!(fields.get("outline"), Some(Value::Array(_))));
    }

    #[test]
    fn a_nested_document_reads_the_same_through_the_field_as_through_the_component() {
        let mut field = MergeField::default();
        field
            .admit(MergeFieldKind::Doc, &bytes_of(NESTED_DOC_FRAME))
            .expect("the frame is canonical");
        let text = |text: &str| Value::String(text.to_owned());
        let object = |entries: Vec<(&str, Value)>| {
            Value::Object(
                entries
                    .into_iter()
                    .map(|(key, value)| (key.to_owned(), value))
                    .collect::<BTreeMap<_, _>>(),
            )
        };
        assert_eq!(
            field
                .value_shaped(MergeFieldKind::Doc, None)
                .expect("projects"),
            object(vec![
                ("body", text("hello")),
                (
                    "meta",
                    object(vec![(
                        "ref",
                        object(vec![(
                            "words",
                            Value::Array(vec![Value::Float64(7.0), text("x")])
                        )])
                    )])
                ),
            ])
        );
    }
}
