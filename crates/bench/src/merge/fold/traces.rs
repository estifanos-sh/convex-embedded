//! Typing and write traces, their replay and the seatings they land.

use super::super::kinds::named;
use super::super::kinds::short;
use sequence::fold::{Fold, Form, Frontier, Op, Placed, Row, Side, Work};
use sequence::{Change, Edit, Id, Kind, Writer};
use serde_json::{Value as Json, json};
use std::collections::VecDeque;
use value::{Object, Value};

use super::{Fail, History, Seating, counters, grown, hex, less, per, plus, schema, unhex};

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
    Ok(agreed)
}

/// docs/spec/fields/kinds.yaml, Diff
pub(super) fn writes(args: &[String]) -> Result<bool, Fail> {
    const KEYS: u32 = 16;
    let writer = Writer::replica("fold write");
    for bytes in args {
        let bytes: u32 = bytes.parse()?;
        for (name, kind, marks) in [
            ("text", Kind::Text, 0),
            ("rich", Kind::Rich, 0),
            ("rich marked", Kind::Rich, 8),
        ] {
            let mut fold = Fold::new(kind.clone(), Fold::TOP);
            let rich = matches!(kind, Kind::Rich);
            let mut edits = vec![Edit {
                path: Vec::new(),
                change: Change::Insert {
                    rank: 0,
                    text: "a".repeat(bytes as usize),
                },
            }];
            edits.extend((0..marks).map(|at: u32| Edit {
                path: Vec::new(),
                change: Change::Mark {
                    from: at * (bytes / 8),
                    to: at * (bytes / 8) + 64,
                    key: "b".to_owned(),
                    value: Some(Value::Boolean(true)),
                    covers: Vec::new(),
                },
            }));
            let mut clock = 1;
            fold.author(None, (&writer, 1), (&writer, clock), &edits)
                .map_err(|error| format!("{error:?}"))?;
            fold.settle(&writer, 1, 1)
                .map_err(|error| format!("{error:?}"))?;
            clock += u64::from(bytes);
            let mut text: Vec<char> = "a".repeat(bytes as usize).chars().collect();
            let mut held = fold.value(None).map_err(|error| format!("{error:?}"))?;
            let mut total = heap::Usage::default();
            let start = fold.work;
            for key in 0..KEYS {
                let at = (bytes / 2 + key) as usize;
                text.insert(at, 'k');
                let shown: String = text.iter().collect();
                let target = if rich {
                    let mut value = Object::with_capacity(2);
                    let marks = held
                        .get("marks")
                        .cloned()
                        .unwrap_or(Value::Array(Vec::new()));
                    value.insert("marks", shifted(&marks, at));
                    value.insert("text", Value::String(shown));
                    Value::Object(value)
                } else {
                    Value::String(shown)
                };
                let counter = u64::from(key) + 2;
                let (usage, ops) = crate::HEAP
                    .measure(|| fold.write(None, (&writer, counter), (&writer, clock), &target));
                let ops = ops.map_err(|error| format!("{error:?}"))?;
                clock += ops.iter().map(Op::minted).sum::<u64>();
                total.allocated += usage.allocated;
                total.blocks += usage.blocks;
                total.peak = total.peak.max(usage.peak);
                fold.settle(&writer, counter, counter + 1)
                    .map_err(|error| format!("{error:?}"))?;
                held = target;
            }
            println!(
                "{}",
                json!({
                    "write": name,
                    "bytes": bytes,
                    "blocks": total.blocks / u64::from(KEYS),
                    "allocated": total.allocated / u64::from(KEYS),
                    "peak": total.peak,
                    "work": per(&less(&fold.work, &start), u64::from(KEYS)),
                })
            );
        }
    }
    Ok(true)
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

pub(super) fn trace(args: &[String]) -> Result<bool, Fail> {
    let ([seed, steps, writers, out] | [seed, steps, writers, out, _]) = args else {
        return Err(
            "usage: fold trace <seed> <steps> <writers> <out.json> [purged|cycles|seeded|grouped|reopened]"
                .into(),
        );
    };
    let (seed, steps, writers): (u64, u64, usize) =
        (seed.parse()?, steps.parse()?, writers.parse()?);
    let form = args.get(4).map(String::as_str);
    let mut history = History::new(seed, steps, writers, true, form == Some("purged"));
    history.grouped = form == Some("grouped");
    history.cycles = form == Some("cycles") || (history.grouped && seed.is_multiple_of(2));
    history.seeded = form == Some("seeded");
    history.paused = history.seeded;
    history.reopens = form == Some("reopened");
    history.run(steps);
    println!("{}", history.checks(1));
    let Some(trace) = history.folds.trace.take() else {
        return Err("a history recorded no trace".into());
    };
    let json = json!({
        "seed": seed,
        "steps": steps,
        "folds": writers + 2,
        "writers": trace.writers.iter().map(|writer| hex(&writer.0)).collect::<Vec<_>>(),
        "rows": trace.rows,
        "events": trace.events,
    });
    std::fs::write(out, json.to_string())?;
    Ok(history.tally.failures.is_empty())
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

pub(super) fn seatings(fold: &Fold, row: &Row) -> Vec<Seating> {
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
            Some(Seating {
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

pub(super) fn frontier(json: &Json, writers: &[Writer]) -> Result<Option<Frontier>, Fail> {
    let Some(entries) = json.as_array() else {
        return Ok(None);
    };
    let mut known = Vec::with_capacity(entries.len());
    for entry in entries {
        let writer = entry[0]
            .as_u64()
            .and_then(|at| writers.get(usize::try_from(at).ok()?))
            .ok_or("a frontier's writer")?;
        known.push((*writer, entry[1].as_u64().ok_or("a frontier's counter")?));
    }
    Ok(Some(Frontier::new(known)))
}

pub(super) type Waiting = Vec<(Writer, VecDeque<(usize, bool)>)>;

pub(super) fn landed(fold: &Fold, seatings: &[Seating], done: bool) -> String {
    if !done {
        return "refused".to_owned();
    }
    if seatings.is_empty() {
        return "ok".to_owned();
    }
    let seated = seatings
        .iter()
        .filter(|seating| {
            seating.between
                && fold
                    .walk(&seating.path, seating.parent.as_ref())
                    .iter()
                    .position(|placed| placed.id == seating.first)
                    == seating.seat
        })
        .count();
    format!("ok seated={seated}/{}", seatings.len())
}

#[expect(clippy::too_many_lines, reason = "one line per event kind")]
pub(super) fn replay(path: &str) -> Result<Vec<String>, Fail> {
    let json: Json = serde_json::from_str(&std::fs::read_to_string(path)?)?;
    let writers: Vec<Writer> = json["writers"]
        .as_array()
        .ok_or("a trace's writers")?
        .iter()
        .map(|text| {
            let bytes = unhex(text.as_str().unwrap_or_default())?;
            Ok(Writer(bytes.try_into().map_err(|_| "a writer's bytes")?))
        })
        .collect::<Result<_, Fail>>()?;
    let rows: Vec<Row> = json["rows"]
        .as_array()
        .ok_or("a trace's rows")?
        .iter()
        .map(|text| Ok(Row::decode(&unhex(text.as_str().unwrap_or_default())?)?))
        .collect::<Result<_, Fail>>()?;
    let count = usize::try_from(json["folds"].as_u64().ok_or("a trace's folds")?)?;
    let kinds: Vec<Kind> = (0..count)
        .map(|at| match json["kinds"][at].as_str() {
            Some(name) => Ok(named(name).ok_or("a trace's kind")?),
            None => Ok(schema()),
        })
        .collect::<Result<_, Fail>>()?;
    let mut folds: Vec<Fold> = kinds
        .iter()
        .map(|kind| Fold::new(kind.clone(), Fold::TOP))
        .collect();
    let mut lines = Vec::new();
    let number = |json: &Json| -> Result<usize, Fail> {
        Ok(usize::try_from(json.as_u64().ok_or("a number")?)?)
    };
    let ok = |done: bool| if done { "ok" } else { "refused" };
    let mut waiting: Vec<Waiting> = (0..count).map(|_| Vec::new()).collect();
    for event in json["events"].as_array().ok_or("a trace's events")? {
        let at = number(&event[1])?;
        let fold = folds.get_mut(at).ok_or("an event's fold")?;
        let writer = |at: &Json| -> Result<&Writer, Fail> {
            Ok(writers.get(number(at)?).ok_or("an event's writer")?)
        };
        let line = match event[0].as_str().unwrap_or_default() {
            "apply" => {
                let row = rows.get(number(&event[2])?).ok_or("an event's row")?;
                let seatings = seatings(fold, row);
                let applied = fold.apply(row).is_ok();
                format!("apply {}", landed(fold, &seatings, applied))
            }
            "arrive" => {
                let row = number(&event[2])?;
                let entry = (row, event[3].as_bool().ok_or("an arrival's outcome")?);
                let writer = rows.get(row).ok_or("an event's row")?.writer;
                let queues = waiting.get_mut(at).ok_or("an event's fold")?;
                match queues.iter_mut().find(|(held, _)| *held == writer) {
                    Some((_, queue)) => queue.push_back(entry),
                    None => queues.push((writer, VecDeque::from([entry]))),
                }
                let mut errors = 0;
                let applied = drain(fold, queues, &rows, &mut errors);
                format!("arrive {applied} errors={errors}")
            }
            "spend" => {
                let spent = fold.spend(writer(&event[2])?, event[3].as_u64().ok_or("a counter")?);
                format!("spend {}", ok(spent.is_ok()))
            }
            "hold" => {
                let row = rows.get(number(&event[2])?).ok_or("an event's row")?;
                let seatings = seatings(fold, row);
                let held = fold.hold(row).is_ok();
                format!("hold {}", landed(fold, &seatings, held))
            }
            "restore" => {
                let row = rows.get(number(&event[2])?).ok_or("an event's row")?;
                let restored = fold.restore(row, writer(&event[3])?);
                format!("restore {}", ok(restored.is_ok()))
            }
            "refold" => format!("refold {}", ok(fold.refold().is_ok())),
            "refuse" => {
                let refused =
                    fold.refuse(writer(&event[2])?, event[3].as_u64().ok_or("a counter")?);
                format!("refuse {}", ok(refused.is_ok()))
            }
            "replace" => {
                let row = match event[4].as_u64() {
                    Some(at) => {
                        let at = usize::try_from(at)?;
                        Some(rows.get(at).ok_or("an event's row")?)
                    }
                    None => None,
                };
                let replaced = fold.replace(
                    writer(&event[2])?,
                    event[3].as_u64().ok_or("a counter")?,
                    row,
                );
                format!("replace {}", ok(replaced.is_ok()))
            }
            "author" => {
                let at = frontier(&event[2], &writers)?;
                let edits = Edit::decode(&unhex(event[7].as_str().unwrap_or_default())?)?;
                let authored = fold.author(
                    at.as_ref(),
                    (writer(&event[3])?, event[4].as_u64().ok_or("a counter")?),
                    (writer(&event[5])?, event[6].as_u64().ok_or("a clock")?),
                    &edits,
                );
                match authored {
                    Ok(ops) => format!("author {}", short(&Op::bytes(&ops))),
                    Err(_) => "author refused".to_owned(),
                }
            }
            "write" => {
                let at = frontier(&event[2], &writers)?;
                let minter = writer(&event[3])?;
                let written = Value::decode(&unhex(event[6].as_str().unwrap_or_default())?)?;
                let wrote = fold.write(
                    at.as_ref(),
                    (minter, event[4].as_u64().ok_or("a counter")?),
                    (minter, event[5].as_u64().ok_or("a clock")?),
                    &written,
                );
                match wrote {
                    Ok(ops) => format!("write {}", short(&Op::bytes(&ops))),
                    Err(_) => "write refused".to_owned(),
                }
            }
            "renew" => {
                let kind = kinds.get(at).ok_or("an event's fold")?.clone();
                let renewed = match event[2].as_str() {
                    Some(text) => Fold::decode(kind, Fold::TOP, &unhex(text)?).ok(),
                    None => Some(Fold::new(kind, Fold::TOP)),
                };
                if let Some(renewed) = renewed {
                    *fold = renewed;
                    "renew ok".to_owned()
                } else {
                    "renew refused".to_owned()
                }
            }
            "encode" => match fold.encode() {
                Ok(bytes) => format!("encode {}", short(&bytes)),
                Err(_) => "encode refused".to_owned(),
            },
            "purge" => {
                let floor = frontier(&event[2], &writers)?.unwrap_or_default();
                fold.purge(&floor);
                "purge".to_owned()
            }
            "settle" => {
                let settled = fold.settle(
                    writer(&event[2])?,
                    event[3].as_u64().ok_or("a counter")?,
                    event[4].as_u64().ok_or("a stamp")?,
                );
                format!("settle {}", ok(settled.is_ok()))
            }
            "remove" => {
                fold.remove(writer(&event[2])?, event[3].as_u64().ok_or("a counter")?)
                    .map_err(|error| format!("a trace's remove refused: {error:?}"))?;
                "remove ok".to_owned()
            }
            "value" => {
                let at = frontier(&event[2], &writers)?;
                match fold.value(at.as_ref()) {
                    Ok(value) => format!("value {}", short(&value.encode())),
                    Err(_) => "value refused".to_owned(),
                }
            }
            other => return Err(format!("an event {other}").into()),
        };
        lines.push(line);
    }
    for (at, fold) in folds.iter_mut().enumerate() {
        let shape = short(&fold.shape());
        let mut work = fold.work;
        (work.corrected, work.rendered) = (0, 0);
        let work = counters(&work).map(|count| count.to_string()).join(",");
        lines.push(format!(
            "fold {at} items={} shape={shape} work={work}",
            fold.items()
        ));
    }
    lines.push(format!(
        "end events={}",
        json["events"].as_array().map_or_default(Vec::len)
    ));
    Ok(lines)
}
