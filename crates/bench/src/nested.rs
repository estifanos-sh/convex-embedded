//! A tree's value as the gates edit it, each node with its `children`, and as the engines take and
//! render it, one array of nodes naming their parents (docs/spec/fields/kinds.yaml, Diff: `tree`):
//! the gates' random edits are unchanged by the value's shape, so their figures stay comparable.

use value::{Object, Value};

/// `nested`'s nodes in pre-order, each naming its parent by `_id`, or by its index in the write
/// for a parent the write places new.
pub(crate) fn flat(nested: &Value) -> Value {
    let mut out = Vec::new();
    if let Value::Array(roots) = nested {
        let mut stack: Vec<(&Value, Option<usize>)> =
            roots.iter().rev().map(|root| (root, None)).collect();
        while let Some((node, parent)) = stack.pop() {
            let Value::Object(fields) = node else {
                out.push(node.clone());
                continue;
            };
            let mut flat = Object::with_capacity(fields.len());
            for (key, value) in fields.iter() {
                if key != "children" {
                    flat.insert(key, value.clone());
                }
            }
            if let Some((index, parent)) = parent.and_then(|index| Some((index, out.get(index)?))) {
                let named = match parent.get("_id") {
                    Some(Value::String(id)) => Value::String(id.clone()),
                    _ => Value::Float64(u32::try_from(index).map_or(0.0, f64::from)),
                };
                flat.insert("parent", named);
            }
            let placed = out.len();
            out.push(Value::Object(flat));
            if let Some(Value::Array(children)) = fields.get("children") {
                stack.extend(children.iter().rev().map(|child| (child, Some(placed))));
            }
        }
    }
    Value::Array(out)
}

/// `flat`'s nodes, each holding its children in order, a node naming no node of `flat` a root;
/// a value already nested is kept.
pub(crate) fn nested(flat: &Value) -> Value {
    fn built(index: usize, nodes: &[Value], children: &[Vec<usize>]) -> Value {
        let Some(Value::Object(fields)) = nodes.get(index) else {
            return nodes.get(index).cloned().unwrap_or(Value::Null);
        };
        let mut out = Object::with_capacity(fields.len() + 1);
        for (key, value) in fields.iter() {
            if key != "parent" {
                out.insert(key, value.clone());
            }
        }
        let below = children.get(index).map_or_else(Vec::new, |below| {
            below
                .iter()
                .map(|child| built(*child, nodes, children))
                .collect()
        });
        if !below.is_empty() || !fields.contains_key("children") {
            out.insert("children", Value::Array(below));
        }
        Value::Object(out)
    }
    let Value::Array(nodes) = flat else {
        return flat.clone();
    };
    let mut at: rustc_hash::FxHashMap<&str, usize> = rustc_hash::FxHashMap::default();
    for (index, node) in nodes.iter().enumerate() {
        if let Some(Value::String(id)) = node.get("_id") {
            at.insert(id.as_str(), index);
        }
    }
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
    let mut roots = Vec::new();
    for (index, node) in nodes.iter().enumerate() {
        let parent = match node.get("parent") {
            Some(Value::String(parent)) => at.get(parent.as_str()).copied(),
            Some(Value::Float64(parent)) => indexed(*parent),
            _ => None,
        };
        match parent.and_then(|parent| children.get_mut(parent)) {
            Some(siblings) => siblings.push(index),
            None => roots.push(index),
        }
    }
    Value::Array(
        roots
            .iter()
            .map(|root| built(*root, nodes, &children))
            .collect(),
    )
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a whole index at or past 0, as a write names a parent new in it"
)]
fn indexed(parent: f64) -> Option<usize> {
    (parent.fract() == 0.0 && parent >= 0.0).then_some(parent as usize)
}
