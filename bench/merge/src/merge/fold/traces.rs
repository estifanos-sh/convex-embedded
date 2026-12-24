//! Typing and write traces, their replay and the seatings they land.

use sequence::fold::{Fold, Form, Frontier, Placed, Row, Side, Work};
use sequence::{Change, Edit, Id, Kind, Writer};
use serde_json::json;
use std::collections::VecDeque;
use value::{Object, Value};

use super::{Fail, Seated, grown, less, per, plus};

pub(super) fn typing(args: &[String]) -> Result<bool, Fail> {
    let n: u64 = args.first().ok_or("usage: fold typing <n>")?.parse()?;
    let writer = Writer::replica("fold typing");
    let mut agreed = true;
    for (name, kind, front) in [
        ("text end", Kind::Text, false),
        ("text front", Kind::Text, true),
        ("list end", Kind::List(Box::new(Kind::Value)), false),
        ("list front", Kind::List(Box::new(Kind::Value)), true),
    ] {
        let mut lines = Vec::new();
        for count in [n, n * 10] {
            let mut fold = Fold::new(kind.clone(), Fold::TOP);
            let (mut author, mut settle) = (Work::default(), Work::default());
            for counter in 1..=count {
                let rank = if front {
                    0
                } else {
                    u32::try_from(counter - 1)?
                };
                let change = if matches!(kind, Kind::Text) {
                    Change::Insert {
                        rank,
                        text: "a".to_owned(),
                    }
                } else {
                    Change::Place {
                        parent: None,
                        rank,
                        values: vec![Value::Float64(1.0)],
                    }
                };
                let edits = [Edit {
                    path: Vec::new(),
                    change,
                }];
                let before = fold.work;
                fold.author(None, (&writer, counter), (&writer, counter), &edits)
                    .map_err(|error| format!("{error:?}"))?;
                plus(&mut author, &less(&fold.work, &before));
                let before = fold.work;
                fold.settle(&writer, counter, counter)
                    .map_err(|error| format!("{error:?}"))?;
                plus(&mut settle, &less(&fold.work, &before));
            }
            let line = json!({
                "case": name,
                "n": count,
                "author": per(&author, count),
                "settle": per(&settle, count),
            });
            println!("{line}");
            lines.push(line);
        }
        let (grown, floored) = grown(&lines[0], &lines[1], &["author", "settle"]);
        println!(
            "{}",
            json!({ "case": name, "grown": grown, "floored": floored })
        );
        agreed &= grown.is_empty();
    }
    Ok(agreed && counted(n)?)
}

/// docs/spec/fields/merge.yaml, Positioned: `n` and `10n` increments of one count, two writers
/// alternating, each at a frontier excluding the other's latest row, as `bench/walker/lensed.ts`
/// counts them: a count's view corrects its total by the rows its frontier excludes alone.
fn counted(n: u64) -> Result<bool, Fail> {
    let kind = Kind::Map(vec![("n".to_owned(), Kind::Count)]);
    let (a, b) = (Writer::replica("a"), Writer::replica("b"));
    let mut lines = Vec::new();
    for count in [n, n * 10] {
        let mut fold = Fold::new(kind.clone(), Fold::TOP);
        let mut write = Work::default();
        for at in 0..count {
            let (own, other) = if at % 2 == 0 { (&a, &b) } else { (&b, &a) };
            let counter = at / 2 + 1;
            let seen = if at % 2 == 0 {
                counter.saturating_sub(2)
            } else {
                counter - 1
            };
            let named = [(*own, counter - 1), (*other, seen)];
            let frontier = Frontier::new(
                named
                    .into_iter()
                    .filter(|(_, through)| *through > 0)
                    .collect(),
            );
            #[expect(clippy::cast_precision_loss, reason = "a count below 2^53")]
            let written = Value::Object(Object::from([("n", Value::Float64(at.max(1) as f64))]));
            let before = fold.work;
            fold.write(Some(&frontier), (own, counter), (own, counter), &written)
                .map_err(|error| format!("{error:?}"))?;
            fold.settle(own, counter, at + 1)
                .map_err(|error| format!("{error:?}"))?;
            plus(&mut write, &less(&fold.work, &before));
        }
        let line =
            json!({ "case": "count excluding one row", "n": count, "write": per(&write, count) });
        println!("{line}");
        lines.push(line);
    }
    let (grown, floored) = grown(&lines[0], &lines[1], &["write"]);
    println!(
        "{}",
        json!({ "case": "count excluding one row", "grown": grown, "floored": floored })
    );
    Ok(grown.is_empty())
}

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
