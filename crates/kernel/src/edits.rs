//! The edits that turn the answer a watch last published into its next (docs/laws/pages.md,
//! "Watched answers"), so a host hands its subscribers what changed rather than the answer. One
//! rule decides every edit: objects are compared field by field; strings by their common prefix
//! and suffix in UTF-16 units, a host's string positions; arrays by the same window, whose items
//! are compared pairwise when both sides have as many and otherwise matched by `_id`, so only the
//! rows that came, went or changed are edited; and any other value is set when it differs. A file
//! URL is set whole, since a host swaps it for a local URL of its own. An edit carries no payload:
//! it names where its value stands in the new answer, which the host decoded once.

use std::collections::BTreeSet;

use binding::WatchEdit;
use value::{Object, Value};

/// The path a file URL the core hands a handler names (`handlers/session.rs`).
const FILE: &str = "/__convex_embedded/file/";

/// The edits from the answer `previous` to `next`, both encoded values: `None` when either does
/// not decode or `next` replaces `previous` at its root.
pub(crate) fn between(previous: &[u8], next: &[u8]) -> Option<Vec<WatchEdit>> {
    let (Ok(previous), Ok(next)) = (Value::decode(previous), Value::decode(next)) else {
        return None;
    };
    let mut edits = Vec::new();
    diff(&previous, &next, &mut Vec::new(), &mut edits);
    match edits.first() {
        Some(WatchEdit::Set { path }) if path.is_empty() => None,
        _ => Some(edits),
    }
}

fn diff(previous: &Value, next: &Value, path: &mut Vec<String>, edits: &mut Vec<WatchEdit>) {
    match (previous, next) {
        (Value::Array(before), Value::Array(after)) => {
            let (at, cut) = window(before.len(), after.len(), &|left, right| {
                same(&before[left], &after[right])
            });
            let put = after.len() + cut - before.len();
            rows(before, after, (at, cut, put), path, edits);
        }
        (Value::String(before), Value::String(after))
            if !before.contains(FILE) && !after.contains(FILE) =>
        {
            if before == after {
                return;
            }
            let before: Vec<u16> = before.encode_utf16().collect();
            let after: Vec<u16> = after.encode_utf16().collect();
            let (at, cut) = window(before.len(), after.len(), &|left, right| {
                before[left] == after[right]
            });
            edits.push(WatchEdit::Splice {
                path: path.clone(),
                at: count(at),
                cut: count(cut),
                put: count(after.len() + cut - before.len()),
            });
        }
        (Value::Object(before), Value::Object(after)) => fields(before, after, path, edits),
        _ => {
            if !same(previous, next) {
                edits.push(WatchEdit::Set { path: path.clone() });
            }
        }
    }
}

/// The edits between two objects, whose fields both hold in ascending order of their names.
fn fields(before: &Object, after: &Object, path: &mut Vec<String>, edits: &mut Vec<WatchEdit>) {
    let mut gone = before.iter().peekable();
    for (name, value) in after.iter() {
        while let Some((left, _)) = gone.next_if(|(left, _)| *left < name) {
            path.push(left.to_owned());
            edits.push(WatchEdit::Remove { path: path.clone() });
            path.pop();
        }
        path.push(name.to_owned());
        match gone.next_if(|(left, _)| *left == name) {
            Some((_, held)) => diff(held, value, path, edits),
            None => edits.push(WatchEdit::Set { path: path.clone() }),
        }
        path.pop();
    }
    for (left, _) in gone {
        path.push(left.to_owned());
        edits.push(WatchEdit::Remove { path: path.clone() });
        path.pop();
    }
}

/// The edits for the array window `[at, at + cut)` of `before` that became `[at, at + put)` of
/// `after`. Each is addressed in `after`'s positions, since the edits before it have made
/// everything left of it equal to `after`.
fn rows(
    before: &[Value],
    after: &[Value],
    (at, cut, put): (usize, usize, usize),
    path: &mut Vec<String>,
    edits: &mut Vec<WatchEdit>,
) {
    if cut == put {
        for row in at..at + cut {
            path.push(row.to_string());
            diff(&before[row], &after[row], path, edits);
            path.pop();
        }
        return;
    }
    let held: BTreeSet<&str> = before[at..at + cut].iter().filter_map(id).collect();
    let came: BTreeSet<&str> = after[at..at + put].iter().filter_map(id).collect();
    let absent = |ids: &BTreeSet<&str>, item: &Value| id(item).is_none_or(|id| !ids.contains(id));
    let (mut left, mut right) = (at, at);
    while left < at + cut || right < at + put {
        let matched = before
            .get(left)
            .filter(|_| left < at + cut && right < at + put)
            .and_then(id)
            .is_some_and(|held| id(&after[right]) == Some(held));
        if matched {
            path.push(right.to_string());
            diff(&before[left], &after[right], path, edits);
            path.pop();
            left += 1;
            right += 1;
            continue;
        }
        let (from, gone) = (right, left);
        while left < at + cut && absent(&came, &before[left]) {
            left += 1;
        }
        while right < at + put && absent(&held, &after[right]) {
            right += 1;
        }
        if left == gone && right == from {
            edits.push(WatchEdit::Splice {
                path: path.clone(),
                at: count(from),
                cut: count(at + cut - left),
                put: count(at + put - from),
            });
            return;
        }
        edits.push(WatchEdit::Splice {
            path: path.clone(),
            at: count(from),
            cut: count(left - gone),
            put: count(right - from),
        });
    }
}

fn id(item: &Value) -> Option<&str> {
    item.get("_id")?.as_str()
}

/// Whether two values are the same answer: a float by its bits, so a NaN equals itself.
fn same(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Float64(left), Value::Float64(right)) => left.to_bits() == right.to_bits(),
        (Value::Array(left), Value::Array(right)) => {
            left.len() == right.len() && left.iter().zip(right).all(|(l, r)| same(l, r))
        }
        (Value::Object(left), Value::Object(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right.iter())
                    .all(|((ln, lv), (rn, rv))| ln == rn && same(lv, rv))
        }
        _ => left == right,
    }
}

/// The window `[at, at + cut)` of a sequence of `before` items that differs from one of `after`:
/// past their common prefix and before their common suffix.
fn window(before: usize, after: usize, same: &dyn Fn(usize, usize) -> bool) -> (usize, usize) {
    let mut at = 0;
    while at < before && at < after && same(at, at) {
        at += 1;
    }
    let mut tail = 0;
    while tail < before - at && tail < after - at && same(before - 1 - tail, after - 1 - tail) {
        tail += 1;
    }
    (at, before - at - tail)
}

/// A position as the wire carries it: an answer is bounded by Convex's value size, far below.
fn count(position: usize) -> u32 {
    u32::try_from(position).unwrap_or(u32::MAX)
}
