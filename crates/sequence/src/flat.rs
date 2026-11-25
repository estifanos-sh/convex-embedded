//! A tree's written value: one array of nodes, each naming its parent by the `_id` of another node
//! of the write or by that node's index in it, a root naming none (docs/spec/fields/kinds.yaml,
//! Diff: `tree`). Both engines place a parent before its children and siblings in the write's
//! order, so the nodes are taken in pre-order.

use rustc_hash::FxHashMap;
use value::Value;

use crate::error::Error;

/// `written`'s nodes in pre-order, each with its parent's place in the result: refused when a
/// node's `parent` names no node of the write, names the node itself, or is on a cycle.
pub(crate) fn preorder(written: &[Value]) -> Result<Vec<(&Value, Option<usize>)>, Error> {
    let mut named: FxHashMap<&str, usize> = FxHashMap::default();
    for (at, node) in written.iter().enumerate() {
        if let Some(Value::String(id)) = node.get("_id") {
            named.entry(id.as_str()).or_insert(at);
        }
    }
    let mut roots = Vec::new();
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); written.len()];
    for (at, node) in written.iter().enumerate() {
        let parent = match node.get("parent") {
            None => None,
            Some(Value::String(id)) => Some(*named.get(id.as_str()).ok_or_else(unnamed)?),
            Some(Value::Float64(index)) => Some(indexed(*index, written.len())?),
            Some(_) => {
                return Err(Error::invalid(
                    "a tree node's parent is the _id or the index of a node of the write",
                ));
            }
        };
        match parent {
            None => roots.push(at),
            Some(parent) if parent == at => {
                return Err(Error::invalid("a tree node naming itself as its parent"));
            }
            Some(parent) => {
                if let Some(siblings) = children.get_mut(parent) {
                    siblings.push(at);
                }
            }
        }
    }
    let mut out = Vec::with_capacity(written.len());
    let mut stack: Vec<(usize, Option<usize>)> =
        roots.iter().rev().map(|root| (*root, None)).collect();
    while let Some((at, parent)) = stack.pop() {
        let Some(node) = written.get(at) else {
            continue;
        };
        let placed = out.len();
        out.push((node, parent));
        if let Some(below) = children.get(at) {
            stack.extend(below.iter().rev().map(|child| (*child, Some(placed))));
        }
    }
    if out.len() == written.len() {
        Ok(out)
    } else {
        Err(Error::invalid("a cycle of tree nodes' parents"))
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a whole index at or past 0, which saturates, then checked below the write's length"
)]
fn indexed(index: f64, len: usize) -> Result<usize, Error> {
    let at = index as usize;
    if index.fract() == 0.0 && index >= 0.0 && at < len {
        Ok(at)
    } else {
        Err(unnamed())
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unnamed() -> Error {
    Error::invalid("a tree node's parent names no node of the write")
}
