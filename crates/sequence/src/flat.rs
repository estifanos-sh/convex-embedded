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
    named.reserve(written.len());
    for (at, node) in written.iter().enumerate() {
        if let Some(Value::String(id)) = node.get("_id") {
            named.entry(id.as_str()).or_insert(at);
        }
    }
    let root = written.len();
    let mut parents = Vec::with_capacity(written.len());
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
        if parent == Some(at) {
            return Err(Error::invalid("a tree node naming itself as its parent"));
        }
        parents.push(parent.unwrap_or(root));
    }
    let (places, starts) = grouped(&parents, root + 1);
    let mut out = Vec::with_capacity(written.len());
    let mut stack: Vec<(usize, Option<usize>)> = group(&places, &starts, root)
        .iter()
        .rev()
        .map(|node| (*node, None))
        .collect();
    while let Some((at, parent)) = stack.pop() {
        let Some(node) = written.get(at) else {
            continue;
        };
        let here = out.len();
        out.push((node, parent));
        stack.extend(
            group(&places, &starts, at)
                .iter()
                .rev()
                .map(|child| (*child, Some(here))),
        );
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
pub(crate) fn indexed(index: f64, len: usize) -> Result<usize, Error> {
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

/// The places of `parents` grouped by the slot each names, slots `0..slots`, each group in place
/// order, as one array of places and the start of each slot's group in it: allocated three times
/// however many slots hold places, not once a slot.
pub(crate) fn grouped(parents: &[usize], slots: usize) -> (Vec<usize>, Vec<usize>) {
    let mut starts = vec![0usize; slots + 1];
    for slot in parents {
        if let Some(count) = starts.get_mut(*slot + 1) {
            *count += 1;
        }
    }
    for at in 1..starts.len() {
        let before = starts.get(at - 1).copied().unwrap_or(0);
        if let Some(start) = starts.get_mut(at) {
            *start += before;
        }
    }
    let mut next = starts.clone();
    let mut places = vec![0usize; parents.len()];
    for (place, slot) in parents.iter().enumerate() {
        if let Some(at) = next.get_mut(*slot) {
            if let Some(entry) = places.get_mut(*at) {
                *entry = place;
            }
            *at += 1;
        }
    }
    (places, starts)
}

/// Slot `slot`'s places as [`grouped`] holds them.
pub(crate) fn group<'a>(places: &'a [usize], starts: &[usize], slot: usize) -> &'a [usize] {
    let from = starts.get(slot).copied().unwrap_or(0);
    let to = starts.get(slot + 1).copied().unwrap_or(from);
    places.get(from..to).unwrap_or_default()
}
