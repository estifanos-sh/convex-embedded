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

use std::sync::Arc;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use merge::engine::{Observed, ObservedText, ObservedTree};
use merge::protocol::{Address, CanonicalValue};
use merge::Engine;
use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};
use value::Value;

use crate::error::StorageError;

/// A container's value as its field's shape declares it: a text the shape marks rich renders as
/// `{ text, marks }`, every other one as its string.
pub(crate) fn project_shaped(
    engine: &Engine,
    id: Address,
    shape: Option<&value::Value>,
) -> Result<Value, StorageError> {
    let mut projector = Projector {
        engine,
        observed: HashMap::default(),
        path: HashSet::default(),
        rich: HashSet::default(),
        names: HashMap::default(),
        id: Arc::from("_id"),
    };
    if let Some(shape) = shape.filter(|shape| declares_rich(shape)) {
        projector.rich = projector.rich_texts(id, shape);
    }
    projector.container(id, 1)
}

/// Whether `shape` declares a rich text anywhere: only then does a render look for one.
fn declares_rich(shape: &value::Value) -> bool {
    match shape.get("kind").and_then(value::Value::as_str) {
        Some("text") => shape.get("marks").and_then(value::Value::as_bool) == Some(true),
        Some("map") => shape
            .get("keys")
            .and_then(value::Value::as_object)
            .is_some_and(|keys| keys.iter().any(|(_, shape)| declares_rich(shape))),
        Some("list" | "tree") => shape.get("item").is_some_and(declares_rich),
        _ => false,
    }
}

/// The container `value` names, when it is a reference.
fn referenced(value: &CanonicalValue) -> Option<Address> {
    match value {
        CanonicalValue::Container { container_id, .. } => Some(Address::Created(*container_id)),
        _ => None,
    }
}

/// The walk from one container through every reference it publishes.
struct Projector<'a> {
    engine: &'a Engine,
    /// Each container the walk has read, so the shape's walk and the render read it once.
    observed: HashMap<Address, Option<Arc<Observed>>>,
    path: HashSet<Address>,
    /// The text containers the field's shape declares rich.
    rich: HashSet<Address>,
    /// Each map key the walk has rendered, so every object holding it shares one name.
    names: HashMap<String, Arc<str>>,
    /// The name of an item's identity.
    id: Arc<str>,
}

impl Projector<'_> {
    /// The container as the engine observes it, read once: the shape's walk keeps what it read
    /// for the render, which takes it.
    fn observed(&mut self, id: Address) -> Option<Arc<Observed>> {
        if let Some(observed) = self.observed.remove(&id) {
            return observed;
        }
        self.engine.observed(id).map(Arc::new)
    }

    fn walked(&mut self, id: Address) -> Option<Arc<Observed>> {
        let observed = self.engine.observed(id).map(Arc::new);
        self.observed.insert(id, observed.clone());
        observed
    }

    /// Every text container the shape declares rich, found by walking from `root` beside the
    /// shape: a map's keys, a list's elements and a tree's nodes each carry their own.
    fn rich_texts(&mut self, root: Address, shape: &value::Value) -> HashSet<Address> {
        let mut rich = HashSet::default();
        let mut pending = vec![(root, shape)];
        while let Some((id, shape)) = pending.pop() {
            let Some(observed) = self.walked(id) else {
                continue;
            };
            match &*observed {
                Observed::Text(_) => {
                    if shape.get("kind").and_then(value::Value::as_str) == Some("text")
                        && shape.get("marks").and_then(value::Value::as_bool) == Some(true)
                    {
                        rich.insert(id);
                    }
                }
                Observed::Map(entries) => {
                    for (key, value) in entries {
                        let child = shape.get("keys").and_then(|keys| keys.get(key));
                        if let (Some(child), Some(target)) = (child, referenced(value)) {
                            pending.push((target, child));
                        }
                    }
                }
                Observed::Sequence(elements) => {
                    let Some(item) = shape.get("item") else {
                        continue;
                    };
                    for (_, value) in elements {
                        if let Some(target) = referenced(value) {
                            pending.push((target, item));
                        }
                    }
                }
                Observed::Tree(tree) => {
                    let Some(item) = shape.get("item") else {
                        continue;
                    };
                    for node in &tree.nodes {
                        if let Some(target) = referenced(&node.value) {
                            pending.push((target, item));
                        }
                    }
                }
                Observed::Cell(_) | Observed::Count(_) | Observed::Set(_) => {}
            }
        }
        rich
    }

    /// `id` rendered at `depth`, the nesting level its own array or object would take.
    fn container(&mut self, id: Address, depth: usize) -> Result<Value, StorageError> {
        let mut chain = Vec::new();
        let value = self.resolve(id, depth, &mut chain);
        for id in &chain {
            self.path.remove(id);
        }
        value
    }

    /// `id` rendered at `depth`, each container it passes through recorded in `chain`.
    ///
    /// A cell holding a reference renders what it names at its own depth, so nothing but the
    /// field's containers bounds a chain of cells: it is followed in a loop, never on the stack.
    fn resolve(
        &mut self,
        mut id: Address,
        depth: usize,
        chain: &mut Vec<Address>,
    ) -> Result<Value, StorageError> {
        loop {
            let Some(observed) = self.observed(id) else {
                return Ok(Value::Null);
            };
            if !self.path.insert(id) {
                return Ok(Value::Null);
            }
            chain.push(id);
            if let Observed::Cell(Some(CanonicalValue::Container { container_id, .. })) = &*observed
            {
                id = Address::Created(*container_id);
                continue;
            }
            let nests = matches!(
                &*observed,
                Observed::Map(_) | Observed::Set(_) | Observed::Sequence(_) | Observed::Tree(_)
            );
            if nests && depth > value::Limits::FIELD_DEPTH {
                return Ok(Value::Null);
            }
            return self.observe(id, &observed, depth);
        }
    }

    fn observe(
        &mut self,
        id: Address,
        observed: &Observed,
        depth: usize,
    ) -> Result<Value, StorageError> {
        Ok(match observed {
            Observed::Text(text) => {
                if !self.rich.contains(&id) {
                    return Ok(Value::String(text.text.clone()));
                }
                let marks = self.marks(text, depth)?;
                Value::Object(::value::Object::from([
                    ("text".to_owned(), Value::String(text.text.clone())),
                    ("marks".to_owned(), marks),
                ]))
            }
            // An exact sum crosses into the application as a number, which is the shape the field
            // has always had; a total past the safe range is a limit the count itself must carry.
            Observed::Count(sum) => Value::Float64(sum.to_f64()),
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
                // An item's object gains its `_id`, so it is made with room for one.
                let mut fields = ::value::Object::with_capacity(entries.len() + 1);
                for (key, value) in entries {
                    let value = self.scalar(value, depth + 1)?;
                    fields.insert(self.name(key), value);
                }
                Value::Object(fields)
            }
            Observed::Sequence(elements) => {
                let mut items = Vec::with_capacity(elements.len());
                for (element, value) in elements {
                    let value = self.scalar(value, depth + 1)?;
                    items.push(self.item(*element, value));
                }
                Value::Array(items)
            }
            Observed::Tree(tree) => Value::Array(self.nodes(tree, &tree.roots, depth + 1)?),
        })
    }

    /// Tree nodes as `{ _id, ...value, children }` objects at `depth`. A node renders only while its
    /// own `children` array fits under the bound too, empty or not; past that it is inert. The
    /// bound is what keeps this recursion shallow.
    fn nodes(
        &mut self,
        tree: &ObservedTree,
        nodes: &[usize],
        depth: usize,
    ) -> Result<Vec<Value>, StorageError> {
        let mut projected = Vec::with_capacity(nodes.len());
        for index in nodes {
            if depth + 1 > value::Limits::FIELD_DEPTH {
                projected.push(Value::Null);
                continue;
            }
            let node = &tree.nodes[*index];
            let value = self.scalar(&node.value, depth + 1)?;
            let mut object = match self.item(node.id, value) {
                Value::Object(object) => object,
                other => ::value::Object::from([
                    ("_id".to_owned(), Value::String(merge::item_id(&node.id))),
                    ("value".to_owned(), other),
                ]),
            };
            object.insert(
                "children".to_owned(),
                Value::Array(self.nodes(tree, &node.children, depth + 2)?),
            );
            projected.push(Value::Object(object));
        }
        Ok(projected)
    }

    /// A rich text's marks as `{ from, to, key, value }` runs over character offsets: the
    /// scalars one key holds one value on, consecutively, in order of `from` then `key`.
    fn marks(&mut self, text: &ObservedText, depth: usize) -> Result<Value, StorageError> {
        // The engine's runs join scalars whose values are equal; two runs whose values render
        // equal join here too.
        let mut held: Vec<(&str, usize, usize, Value)> = Vec::with_capacity(text.marks.len());
        for mark in &text.marks {
            held.push((
                &mark.key,
                mark.from,
                mark.to,
                self.scalar(&mark.value, depth + 2)?,
            ));
        }
        held.sort_by(|left, right| left.0.cmp(right.0).then(left.1.cmp(&right.1)));
        let mut runs: Vec<(usize, usize, &str, Value)> = Vec::new();
        for (key, from, to, value) in held {
            if let Some(open) = runs.last_mut() {
                if open.2 == key && open.1 == from && open.3 == value {
                    open.1 = to;
                    continue;
                }
            }
            runs.push((from, to, key, value));
        }
        Ok(mark_runs(
            runs.into_iter()
                .map(|(from, to, key, value)| (from, to, key.to_owned(), value))
                .collect(),
        ))
    }

    fn name(&mut self, key: &str) -> Arc<str> {
        if let Some(name) = self.names.get(key) {
            return Arc::clone(name);
        }
        let name: Arc<str> = Arc::from(key);
        self.names.insert(key.to_owned(), Arc::clone(&name));
        name
    }

    /// A list item or tree node as it renders: an object value carries its engine identity under
    /// the reserved key `_id`, as a Convex document carries its own; any other value renders as
    /// itself.
    fn item(&self, id: merge::OperationId, value: Value) -> Value {
        let Value::Object(mut fields) = value else {
            return value;
        };
        fields.insert(Arc::clone(&self.id), Value::String(merge::item_id(&id)));
        Value::Object(fields)
    }

    /// One canonical value at `depth`, with a container reference replaced by what it names.
    ///
    /// Dispatch is on the referenced container's own kind. The reference kind is consistency
    /// metadata resolved from its container creation, while the container is the projection source.
    fn scalar(&mut self, value: &CanonicalValue, depth: usize) -> Result<Value, StorageError> {
        canonical(value, depth, &mut |id, depth| self.container(id, depth))
    }
}

/// One canonical value at `depth`, a container reference rendered by `container`.
pub(crate) fn canonical(
    value: &CanonicalValue,
    depth: usize,
    container: &mut dyn FnMut(Address, usize) -> Result<Value, StorageError>,
) -> Result<Value, StorageError> {
    let nests = matches!(
        value,
        CanonicalValue::Array { .. } | CanonicalValue::Object { .. }
    );
    if nests && depth > value::Limits::FIELD_DEPTH {
        return Ok(Value::Null);
    }
    Ok(match value {
        CanonicalValue::Container { container_id, .. } => {
            return container(Address::Created(*container_id), depth)
        }
        CanonicalValue::Array { items } => {
            let mut projected = Vec::with_capacity(items.len());
            for item in items {
                projected.push(canonical(item, depth + 1, container)?);
            }
            Value::Array(projected)
        }
        CanonicalValue::Object { entries } => {
            let mut fields = Vec::with_capacity(entries.len());
            for entry in entries {
                fields.push((
                    entry.key.as_str(),
                    canonical(&entry.value, depth + 1, container)?,
                ));
            }
            Value::Object(fields.into_iter().collect())
        }
        CanonicalValue::Null => Value::Null,
        CanonicalValue::Boolean { value } => Value::Boolean(*value),
        CanonicalValue::String { value } => Value::String(value.clone()),
        CanonicalValue::Integer { value } => value.parse::<i64>().map_or(Value::Null, Value::Int64),
        CanonicalValue::Float { bits } => u64::from_str_radix(bits, 16)
            .map_or(Value::Null, |raw| Value::Float64(f64::from_bits(raw))),
        CanonicalValue::Bytes { base64 } => STANDARD
            .decode(base64)
            .map(Value::Bytes)
            .map_err(|_| invalid_value("bytes that are not base64"))?,
    })
}

/// A rich text's marks as `{ from, to, key, value }`, in order of `from` then `key`.
pub(crate) fn mark_runs(mut runs: Vec<(usize, usize, String, Value)>) -> Value {
    runs.sort_by(|left, right| left.0.cmp(&right.0).then_with(|| left.2.cmp(&right.2)));
    Value::Array(
        runs.into_iter()
            .map(|(from, to, key, value)| {
                Value::Object(::value::Object::from([
                    ("from", offset(from)),
                    ("to", offset(to)),
                    ("key", Value::String(key)),
                    ("value", value),
                ]))
            })
            .collect(),
    )
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a character offset is far below 2^53"
)]
fn offset(at: usize) -> Value {
    Value::Float64(at as f64)
}

#[cold]
#[inline(never)]
fn invalid_value(part: &str) -> StorageError {
    StorageError::Unsatisfiable(format!("merge container holds {part}"))
}
