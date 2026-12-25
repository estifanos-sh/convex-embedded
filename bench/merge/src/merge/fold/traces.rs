//! Typing and write traces, their replay and the seatings they land.

use sequence::fold::{Fold, Form, Placed, Row, Side};
use sequence::{Id, Writer};
use std::collections::VecDeque;
use value::{Object, Value};

use super::Seated;

pub(super) fn shifted(marks: &Value, at: usize) -> Value {
    let Value::Array(marks) = marks else {
        return Value::Array(Vec::new());
    };
    let moved = |value: Option<&Value>| match value {
        #[expect(
            clippy::cast_precision_loss,
            reason = "a text's ranks stay far below 2^52"
        )]
        Some(Value::Float64(rank)) if *rank > at as f64 => Value::Float64(*rank + 1.0),
        Some(held) => held.clone(),
        None => Value::Null,
    };
    Value::Array(
        marks
            .iter()
            .map(|mark| {
                let mut out = Object::with_capacity(4);
                out.insert("from", moved(mark.get("from")));
                out.insert("key", mark.get("key").cloned().unwrap_or(Value::Null));
                out.insert("to", moved(mark.get("to")));
                out.insert("value", mark.get("value").cloned().unwrap_or(Value::Null));
                Value::Object(out)
            })
            .collect(),
    )
}

pub(super) fn drain(
    fold: &mut Fold,
    waiting: &mut [(Writer, VecDeque<(usize, bool)>)],
    rows: &[Row],
    errors: &mut usize,
) -> usize {
    let mut count = 0;
    loop {
        let mut progress = false;
        for (_, queue) in waiting.iter_mut() {
            while let Some((next, applied)) = queue.front().copied() {
                let row = &rows[next];
                if !applied {
                    if fold.spend(&row.writer, row.counter).is_err() {
                        *errors += 1;
                    }
                } else if !fold.ready(row) {
                    break;
                } else if fold.apply(row).is_err() {
                    *errors += 1;
                }
                queue.pop_front();
                count += 1;
                progress = true;
            }
        }
        if !progress {
            return count;
        }
    }
}

/// docs/spec/fields/conflicts.yaml, Seat
pub(super) fn seat(between: &[Placed], anchor: Option<&Id>, side: Side, id: &Id) -> usize {
    let index: std::collections::HashMap<Id, usize> = (0..)
        .zip(between)
        .map(|(at, placed)| (placed.id, at))
        .collect();
    let sibling = |placed: &Placed| placed.anchor.as_ref() == anchor && placed.side == side;
    let mut owner: Vec<Option<Option<usize>>> = vec![None; between.len()];
    let mut chain = Vec::new();
    for start in 0..between.len() {
        let mut node = Some(start);
        let found = loop {
            let Some(at) = node else {
                break None;
            };
            if let Some(known) = owner[at] {
                break known;
            }
            chain.push(at);
            if sibling(&between[at]) {
                break Some(at);
            }
            node = between[at]
                .anchor
                .as_ref()
                .and_then(|parent| index.get(parent).copied());
        };
        for at in &chain {
            owner[*at] = Some(found);
        }
        chain.clear();
    }
    let mut last = None;
    for (at, held) in owner.iter().enumerate() {
        let Some(Some(top)) = held else {
            continue;
        };
        if between[*top].id > *id {
            return at;
        }
        last = Some(at);
    }
    match side {
        Side::Right => last.map_or_default(|last| last + 1),
        Side::Left => between.len(),
    }
}

pub(super) fn seatings(fold: &Fold, row: &Row) -> Vec<Seated> {
    row.ops
        .iter()
        .filter_map(|op| {
            let (parent, left, right, side, first) = match &op.form {
                Form::Insert {
                    left,
                    right,
                    side,
                    first,
                    ..
                }
                | Form::Place {
                    left,
                    right,
                    side,
                    first,
                    parent: None,
                    ..
                } => (None, *left, *right, *side, *first),
                Form::Place {
                    parent: Some(parent),
                    left,
                    right,
                    side,
                    first,
                    ..
                } => (Some(*parent), *left, *right, *side, *first),
                Form::Move {
                    key,
                    parent,
                    left,
                    right,
                    side,
                    ..
                } => (*parent, *left, *right, *side, *key),
                _ => return None,
            };
            let walk = fold.walk(&op.path, parent.as_ref());
            let at = |id: Option<Id>| id.map(|id| walk.iter().position(|placed| placed.id == id));
            let start = match at(left) {
                None => Some(0),
                Some(found) => found.map(|left| left + 1),
            };
            let end = match at(right) {
                None => Some(walk.len()),
                Some(found) => found,
            };
            let (seat, between) = match (start, end) {
                (Some(start), Some(end)) if start <= end => {
                    let slice = &walk[start..end];
                    (
                        Some(start + seat(slice, side.anchor(left, right).as_ref(), side, &first)),
                        true,
                    )
                }
                _ => (None, false),
            };
            Some(Seated {
                path: op.path.clone(),
                parent,
                first,
                seat,
                between,
                left: side == Side::Left,
            })
        })
        .collect()
}
