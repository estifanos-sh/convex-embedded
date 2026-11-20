//! The device's field log under what it holds, each count at `n` and `10n`, a text read through
//! the row it renders into (docs/spec/fields/log.yaml, Rendered; docs/spec/fields/cost.yaml, Read).

#![expect(
    clippy::cast_precision_loss,
    reason = "a harness's small counts as a document's numbers"
)]

use std::path::Path;

use sequence::fold::{Bases, Fold, Row};
use sequence::{Kind, Writer};
use storage::{Cursor, MergeFieldDef, MergeFieldKind, Tail, TailRow, Value};
use value::Object;

use super::fold::{BODY, Device, KINDS, NOTES, Sent, stamped};
use crate::HEAP;

pub(super) type Failed = storage::StorageError;

pub(super) fn failed(said: impl std::fmt::Display) -> Failed {
    Failed::Unsatisfiable(said.to_string())
}

fn shaped(field: &str, kind: MergeFieldKind, shape: Option<&str>) -> MergeFieldDef {
    MergeFieldDef {
        field: field.to_owned(),
        kind,
        optional: true,
        validator: None,
        shape: shape.map(|shape| {
            let shape = storage::json::value(shape).unwrap_or(Value::Null);
            value::Encoded::from(&shape)
        }),
        member: None,
    }
}

const COUNT: &str = "count";
const SET: &str = "set";
const MAP: &str = "map";
const LIST: &str = "list";
const RICH: &str = "rich";
const TEXTS: &str = "texts";
const RICHES: &str = "riches";
const MAPS: &str = "maps";
const TREE: &str = "tree";

pub(super) fn kinds() -> Vec<MergeFieldDef> {
    let list = |field, item: &str| {
        shaped(
            field,
            MergeFieldKind::List,
            Some(&format!(r#"{{"kind":"list","item":{item}}}"#)),
        )
    };
    vec![
        list(TEXTS, r#"{"kind":"map","keys":{"text":{"kind":"text"}}}"#),
        list(RICHES, r#"{"kind":"map","keys":{"text":{"kind":"rich"}}}"#),
        list(MAPS, r#"{"kind":"map"}"#),
        shaped(
            TREE,
            MergeFieldKind::Tree,
            Some(r#"{"kind":"tree","item":{"kind":"map"}}"#),
        ),
        shaped(COUNT, MergeFieldKind::Count, None),
        shaped(SET, MergeFieldKind::Set, None),
        shaped(MAP, MergeFieldKind::Object, None),
        shaped(LIST, MergeFieldKind::List, Some(r#"{"kind":"list"}"#)),
        shaped(RICH, MergeFieldKind::Rich, None),
    ]
}

pub(super) struct Log {
    model: Fold,
    other: Writer,
    counter: u64,
    stamp: u64,
    cursor: i64,
    bases: Bases,
}

impl Log {
    pub(super) fn new(kind: Kind) -> Self {
        Self {
            model: Fold::new(kind, Fold::TOP),
            other: Writer([7; sequence::WRITER]),
            counter: 0,
            stamp: 0,
            cursor: 0,
            bases: Bases::default(),
        }
    }

    pub(super) fn own(&mut self, sent: &Sent) -> Result<Row, Failed> {
        self.stamp += 1;
        let row = sent.row.as_ref().map(|row| stamped(row, self.stamp));
        let row = row.ok_or_else(|| failed("a write carried no row"))?;
        self.model.apply(&row).map_err(failed)?;
        Ok(row)
    }

    pub(super) fn tail(&mut self, rows: &[&Row]) -> Tail {
        self.cursor += 1;
        Tail {
            rows: rows
                .iter()
                .map(|row| TailRow {
                    row: self.bases.log(row),
                    refused: false,
                })
                .collect(),
            prefix: rows.len(),
            cursor: Some(Cursor {
                ts: self.cursor,
                seq: 0,
            }),
            more: false,
        }
    }

    pub(super) fn theirs(&mut self, value: &Value) -> Result<Row, Failed> {
        self.counter += 1;
        self.stamp += 1;
        let frontier = self.model.frontier();
        let ops = self
            .model
            .write(
                None,
                (&self.other, self.counter),
                (&self.other, self.counter << 24),
                value,
            )
            .map_err(failed)?;
        let row = Row {
            writer: self.other,
            counter: self.counter,
            stamp: self.stamp,
            frontier,
            ops,
        };
        self.model.apply(&row).map_err(failed)?;
        Ok(row)
    }
}

pub(super) struct Landed {
    pub(super) device: Device,
    log: Log,
}

impl Landed {
    pub(super) fn open(
        dir: &Path,
        label: &str,
        (table, field, kind): (&'static str, &'static str, Kind),
        value: Value,
    ) -> Result<Self, Failed> {
        let mut device = Device::open_on(dir, label, table, field)?;
        let mut patch = Object::new();
        patch.insert(field, value);
        let sent = device.put(patch)?;
        device.merged(&sent)?;
        let mut log = Log::new(kind);
        let row = log.own(&sent)?;
        let tail = log.tail(&[&row]);
        let landed = Self { device, log };
        landed.follow()?;
        landed.fed(&tail)?;
        Ok(landed)
    }

    /// docs/spec/storage/fields/cost.md, Resident
    pub(super) fn follow(&self) -> Result<(), Failed> {
        let (table, row, field) = self.device.place();
        self.device
            .store
            .fields()
            .grant_all(&[(table, row, field, "cap".to_owned(), 0)])
    }

    fn reopened(self) -> Result<Self, Failed> {
        Ok(Self {
            device: self.device.reopen()?,
            ..self
        })
    }

    fn land(&mut self, field: &'static str, value: Value) -> Result<(), Failed> {
        let sent = self.write(field, value)?;
        self.landed(&sent)
    }

    pub(super) fn landed(&mut self, sent: &Sent) -> Result<(), Failed> {
        self.device.merged(sent)?;
        let row = self.log.own(sent)?;
        let tail = self.tail(&[&row]);
        self.fed(&tail)
    }

    fn tail(&mut self, rows: &[&Row]) -> Tail {
        self.log.tail(rows)
    }

    fn fed(&self, tail: &Tail) -> Result<(), Failed> {
        self.device
            .store
            .fields()
            .feed(&self.device.place(), tail, None)
            .map(drop)
    }

    fn theirs(&mut self, value: &Value) -> Result<Row, Failed> {
        self.log.theirs(value)
    }

    pub(super) fn read(&self) -> Result<Option<Value>, Failed> {
        self.device.value()
    }

    pub(super) fn write(&mut self, field: &str, value: Value) -> Result<Sent, Failed> {
        let mut patch = Object::new();
        patch.insert(field, value);
        self.device.put(patch)
    }
}

pub(super) fn typed(text: &str, at: usize) -> String {
    let mut text = text.to_owned();
    text.insert(at.min(text.len()), 'k');
    text
}

#[derive(Default)]
struct Fed {
    blocks: u64,
    bytes: u64,
    peak: u64,
    steps: u64,
}

fn fed(dir: &Path, chars: usize) -> Result<Fed, Failed> {
    const KEYS: usize = 8;
    const MARKS: usize = 64;
    let spot = |key: usize| chars * (2 * key + 1) / (2 * KEYS);
    let mark = |from: usize, to: usize, key: &str| {
        let mut mark = Object::new();
        mark.insert("from", Value::Float64(from as f64));
        mark.insert("key", Value::String(key.to_owned()));
        mark.insert("to", Value::Float64(to as f64));
        mark.insert("value", Value::Boolean(true));
        Value::Object(mark)
    };
    let mut marks: Vec<Value> = (0..MARKS)
        .map(|nth| {
            let from = nth * (chars / MARKS);
            mark(from, from + 5, "b")
        })
        .collect();
    marks.extend((0..KEYS).map(|key| mark(spot(key) - 4, spot(key) + 4, "i")));
    let shown = |text: &str, marks: &[Value]| {
        let mut body = Object::new();
        body.insert("marks", Value::Array(marks.to_vec()));
        body.insert("text", Value::String(text.to_owned()));
        Value::Object(body)
    };
    let mut text = "a".repeat(chars);
    let setup = (KINDS, RICH, Kind::Rich);
    let label = format!("fielded-fed-{chars}");
    let mut landed = Landed::open(dir, &label, setup, shown(&text, &marks))?;
    let mut cost = Fed::default();
    for key in 0..KEYS {
        text = typed(&text, spot(key));
        for mark in &mut marks {
            if let Value::Object(mark) = mark {
                for end in ["from", "to"] {
                    if let Some(Value::Float64(at)) = mark.get(end).cloned()
                        && at >= spot(key) as f64
                    {
                        mark.insert(end, Value::Float64(at + 1.0));
                    }
                }
            }
        }
        let row = landed.theirs(&shown(&text, &marks))?;
        let tail = landed.tail(&[&row]);
        let before = landed.device.store.maintenance().steps();
        let (usage, went) = HEAP.measure(|| landed.fed(&tail));
        went?;
        cost.steps += landed.device.store.maintenance().steps() - before;
        cost.blocks += usage.blocks;
        cost.bytes += usage.allocated;
        cost.peak = cost.peak.max(usage.peak);
    }
    Ok(cost)
}

/// docs/spec/fields/log.yaml, Rendered: an answer writes the whole value, so its bytes follow the
/// text while its allocations do not.
pub(super) fn feeds(dir: &Path) -> Result<bool, Failed> {
    let (small, large) = (fed(dir, 100_000)?, fed(dir, 1_000_000)?);
    let named = |name: &str| format!("rich {name}");
    let n = 100_000;
    let mut held = super::flat(
        2,
        &named("feed entry"),
        "allocations",
        n,
        small.blocks,
        large.blocks,
    );
    held &= super::flat(
        2,
        &named("feed entry steps"),
        "entries stepped",
        n,
        small.steps,
        large.steps,
    );
    held &= super::linear(
        2,
        &named("feed entry bytes"),
        "bytes allocated",
        n,
        small.bytes,
        large.bytes,
    );
    held &= super::linear(
        2,
        &named("feed entry peak"),
        "peak bytes",
        n,
        small.peak,
        large.peak,
    );
    Ok(held)
}

pub(super) struct Edited {
    name: &'static str,
    table: &'static str,
    field: &'static str,
    kind: Kind,
    pub(super) start: fn(usize) -> Value,
    pub(super) next: fn(&mut Value, usize),
}

pub(super) fn text() -> Edited {
    Edited {
        name: "",
        table: NOTES,
        field: BODY,
        kind: Kind::Text,
        start: |chars| Value::String("a".repeat(chars)),
        next: |value, at| {
            if let Value::String(text) = value {
                *text = typed(text, usize::midpoint(text.chars().count(), at));
            }
        },
    }
}

fn edited() -> [Edited; 4] {
    const SLOTS: usize = 8;
    [
        Edited {
            name: "count ",
            table: KINDS,
            field: COUNT,
            kind: Kind::Count,
            start: |_| Value::Float64(0.0),
            next: |value, _| counted(value, 0),
        },
        Edited {
            name: "list ",
            table: KINDS,
            field: LIST,
            kind: Kind::List(Box::new(Kind::Value)),
            start: |_| Value::Array((0..SLOTS).map(plain).collect()),
            next: |value, at| {
                if let Value::Array(items) = value
                    && let Some(slot) = items.get_mut(at % SLOTS)
                {
                    *slot = plain(SLOTS + at);
                }
            },
        },
        Edited {
            name: "map ",
            table: KINDS,
            field: MAP,
            kind: Kind::Map(Vec::new()),
            start: |_| Value::Object(Object::from([("n".to_owned(), plain(0))])),
            next: |value, at| {
                if let Value::Object(object) = value {
                    object.insert("n", plain(at));
                }
            },
        },
        Edited {
            name: "set ",
            table: KINDS,
            field: SET,
            kind: Kind::Set,
            start: |_| Value::Array(vec![Value::String("a".to_owned())]),
            next: |value, at| {
                if let Value::Array(items) = value
                    && let Some(slot) = items.last_mut()
                {
                    *slot = Value::String(format!("m{at:08}"));
                }
            },
        },
    ]
}

pub(super) fn offline(
    dir: &Path,
    label: &str,
    edit: &Edited,
    size: usize,
    n: usize,
) -> Result<(Landed, Vec<Sent>), Failed> {
    let mut value = (edit.start)(size);
    let mut landed = Landed::open(
        dir,
        label,
        (edit.table, edit.field, edit.kind.clone()),
        value.clone(),
    )?;
    let mut sent = Vec::with_capacity(n);
    for at in 0..n {
        (edit.next)(&mut value, at);
        sent.push(landed.write(edit.field, value.clone())?);
    }
    Ok((landed, sent))
}

struct Applied {
    blocks: u64,
    answer: u64,
}

fn applied(dir: &Path, edit: &Edited, size: usize, n: usize, own: bool) -> Result<Applied, Failed> {
    const ROWS: usize = 32;
    let label = format!("fielded-{}{own}-{size}-{n}", edit.name.trim_end());
    let (mut landed, sent) = offline(dir, &label, edit, size, n)?;
    let tail = if own {
        let first = sent.first().ok_or_else(|| failed("no write is held"))?;
        landed.device.merged(first)?;
        let row = first.row.as_ref().map(|row| stamped(row, 2));
        let row = row.ok_or_else(|| failed("a held write carried no row"))?;
        landed.tail(&[&row])
    } else {
        let mut base = (edit.start)(size);
        let mut rows = Vec::with_capacity(ROWS);
        for at in 0..ROWS {
            (edit.next)(&mut base, at);
            rows.push(landed.theirs(&base)?);
        }
        let rows: Vec<&Row> = rows.iter().collect();
        landed.tail(&rows)
    };
    let (answer, went) = HEAP.measure(|| landed.fed(&tail));
    went?;
    let (read, value) = HEAP.measure(|| landed.read());
    if value?.is_none() {
        return Err(failed("a field read nothing"));
    }
    Ok(Applied {
        blocks: answer.blocks + read.blocks,
        answer: answer.peak,
    })
}

/// An answer applied to each kind the field log holds, its own or another writer's rows. A text
/// is held (`storage::held`): its rows count on the held path in `bench merge chunk held`.
fn texts(dir: &Path) -> Result<bool, Failed> {
    let (n, chars) = (500, 100);
    let mut held = true;
    for (own, name) in [(false, "remote apply"), (true, "own apply")] {
        let at = n as u64;
        for edit in &edited() {
            let (small, large) = (
                applied(dir, edit, chars, n, own)?,
                applied(dir, edit, chars, 10 * n, own)?,
            );
            let named = format!("{}{name}", edit.name);
            held &= super::flat(2, &named, "allocations", at, small.blocks, large.blocks);
            held &= super::flat(
                2,
                &format!("{named} peak"),
                "peak bytes",
                at,
                small.answer,
                large.answer,
            );
        }
    }
    Ok(held)
}

fn tally() -> Edited {
    Edited {
        name: "tally ",
        table: KINDS,
        field: COUNT,
        kind: Kind::Count,
        start: |_| Value::Float64(0.0),
        next: |value, _| counted(value, 0),
    }
}

fn keyed() -> Edited {
    Edited {
        name: "keyed ",
        table: KINDS,
        field: MAP,
        kind: Kind::Map(Vec::new()),
        start: |_| Value::Object(Object::new()),
        next: |value, at| {
            if let Value::Object(object) = value {
                object.insert(format!("k{at}"), plain(at));
            }
        },
    }
}

fn refused_on(dir: &Path, edit: &Edited, chars: usize, n: usize) -> Result<(u64, u64), Failed> {
    let label = format!("fielded-refusal-{}{chars}-{n}", edit.name.trim_end());
    let (landed, sent) = offline(dir, &label, edit, chars, n)?;
    let first = sent.first().ok_or_else(|| failed("no write is held"))?;
    let (usage, settled) = HEAP.measure(|| landed.device.rejected(first));
    settled?;
    Ok((usage.blocks, usage.allocated))
}

struct Appended {
    blocks: u64,
    record: u64,
    peak: u64,
}

fn appended(
    dir: &Path,
    field: &'static str,
    kind: Kind,
    next: fn(&mut Value, usize),
    n: usize,
) -> Result<Appended, Failed> {
    let mut value = Value::Array(Vec::new());
    next(&mut value, 0);
    let label = format!("fielded-append-{field}-{n}");
    let mut landed = Landed::open(dir, &label, (KINDS, field, kind), value)?;
    let mut append = |at: usize| -> Result<u64, Failed> {
        let Some(mut value) = landed.read()? else {
            return Err(failed("the field reads nothing"));
        };
        next(&mut value, at);
        let sent = landed.write(field, value)?;
        Ok(sent.row.map_or_default(|row| row.encode().len() as u64))
    };
    for at in 1..n {
        append(at)?;
    }
    let (usage, record) = HEAP.measure(|| append(n));
    Ok(Appended {
        blocks: usage.blocks,
        record: record?,
        peak: usage.peak,
    })
}

fn listed(value: &mut Value, at: usize) {
    let item = Value::Object(Object::from([("n".to_owned(), Value::Float64(at as f64))]));
    match value {
        Value::Array(items) => items.push(item),
        _ => *value = Value::Array(vec![item]),
    }
}

fn counted(value: &mut Value, _: usize) {
    *value = match value {
        Value::Float64(count) => Value::Float64(*count + 1.0),
        _ => Value::Float64(1.0),
    };
}

fn appends(dir: &Path) -> Result<bool, Failed> {
    let n = 500;
    let list = || Kind::List(Box::new(Kind::Value));
    let (small, large) = (
        appended(dir, LIST, list(), listed, n)?,
        appended(dir, LIST, list(), listed, 10 * n)?,
    );
    let at = n as u64;
    let mut held = super::linear(
        "append",
        "list append",
        "allocations a read and write",
        at,
        small.blocks,
        large.blocks,
    );
    held &= super::flat(
        "append",
        "list append record",
        "record bytes",
        at,
        small.record,
        large.record,
    );
    held &= super::linear(
        "append",
        "pending appends peak",
        "peak bytes",
        at,
        small.peak,
        large.peak,
    );
    let (small, large) = (
        appended(dir, COUNT, Kind::Count, counted, n)?,
        appended(dir, COUNT, Kind::Count, counted, 10 * n)?,
    );
    held &= super::flat(
        "append",
        "count append",
        "allocations a read and write",
        at,
        small.blocks,
        large.blocks,
    );
    held &= super::flat(
        "append",
        "pending counts peak",
        "peak bytes",
        at,
        small.peak,
        large.peak,
    );
    Ok(held)
}

struct Shaped {
    name: &'static str,
    field: &'static str,
    kind: Kind,
    item: fn(usize) -> Value,
}

fn plain(at: usize) -> Value {
    Value::Float64(at as f64)
}

fn mapped(at: usize) -> Value {
    Value::Object(Object::from([("n".to_owned(), plain(at))]))
}

fn word(at: usize) -> Value {
    Value::Object(Object::from([(
        "text".to_owned(),
        Value::String(format!("item {at}")),
    )]))
}

fn marked(at: usize) -> Value {
    Value::Object(Object::from([(
        "text".to_owned(),
        Value::Object(Object::from([
            ("marks".to_owned(), Value::Array(Vec::new())),
            ("text".to_owned(), Value::String(format!("item {at}"))),
        ])),
    )]))
}

fn node(at: usize) -> Value {
    Value::Object(Object::from([
        ("children".to_owned(), Value::Array(Vec::new())),
        ("n".to_owned(), plain(at)),
    ]))
}

fn over(item: &mut Value, fresh: Value) {
    match (item, fresh) {
        (Value::Object(item), Value::Object(fresh)) => {
            for (key, value) in fresh {
                item.insert(key, value);
            }
        }
        (item, fresh) => *item = fresh,
    }
}

/// docs/spec/fields/kinds.yaml, Commands: the list lands in records of `CHUNK` items.
fn opened(dir: &Path, shape: &Shaped, n: usize) -> Result<(u64, u64, u64), Failed> {
    const CHUNK: usize = 16;
    let at = (KINDS, shape.field, shape.kind.clone());
    let label = format!("fielded-open-{}-{n}", shape.name.replace(' ', "-"));
    let first = (0..CHUNK).map(shape.item).collect();
    let mut landed = Landed::open(dir, &label, at, Value::Array(first))?;
    let items = |landed: &Landed| match landed.read()? {
        Some(Value::Array(items)) => Ok(items),
        _ => Err(failed("a list read no items")),
    };
    for end in (CHUNK..n).step_by(CHUNK) {
        let mut held = items(&landed)?;
        held.extend((end..n.min(end + CHUNK)).map(shape.item));
        landed.land(shape.field, Value::Array(held))?;
    }
    let mut landed = landed.reopened()?;
    let mut held = items(&landed)?;
    if let Some(item) = held.get_mut(n / 2) {
        over(item, (shape.item)(n + 1));
    }
    let value = Value::Array(held);
    let before = landed.device.store.maintenance().steps();
    let (usage, wrote) = HEAP.measure(|| landed.write(shape.field, value));
    wrote?;
    let steps = landed.device.store.maintenance().steps() - before;
    Ok((usage.blocks, usage.peak, steps))
}

fn itemed(dir: &Path, n: usize, rich: bool) -> Result<(u64, u64, u64), Failed> {
    let word = |text: String| {
        let text = Value::String(text);
        let held = if rich {
            Value::Object(Object::from([
                ("marks".to_owned(), Value::Array(Vec::new())),
                ("text".to_owned(), text),
            ]))
        } else {
            text
        };
        Value::Object(Object::from([("text".to_owned(), held)]))
    };
    let (field, kind) = if rich {
        (RICHES, Kind::Rich)
    } else {
        (TEXTS, Kind::Text)
    };
    let label = format!("fielded-item-{rich}-{n}");
    let first = Value::Array(vec![word("a".repeat(n))]);
    let at = (KINDS, field, Kind::List(Box::new(texted(kind))));
    let mut landed = Landed::open(dir, &label, at, first)?.reopened()?;
    let Some(Value::Array(mut items)) = landed.read()? else {
        return Err(failed("a list read no items"));
    };
    if let Some(item) = items.first_mut() {
        over(item, word(typed(&"a".repeat(n), n / 2)));
    }
    let value = Value::Array(items);
    let before = landed.device.store.maintenance().steps();
    let (usage, wrote) = HEAP.measure(|| landed.write(field, value));
    wrote?;
    let steps = landed.device.store.maintenance().steps() - before;
    Ok((usage.blocks, usage.peak, steps))
}

fn texted(kind: Kind) -> Kind {
    Kind::Map(vec![("text".to_owned(), kind)])
}

fn edits(dir: &Path) -> Result<bool, Failed> {
    let n = 500;
    let list = |item| Kind::List(Box::new(item));
    let shapes = [
        Shaped {
            name: "list",
            field: LIST,
            kind: list(Kind::Value),
            item: plain,
        },
        Shaped {
            name: "list of maps",
            field: MAPS,
            kind: list(Kind::Map(Vec::new())),
            item: mapped,
        },
        Shaped {
            name: "list of texts",
            field: TEXTS,
            kind: list(texted(Kind::Text)),
            item: word,
        },
        Shaped {
            name: "list of rich texts",
            field: RICHES,
            kind: list(texted(Kind::Rich)),
            item: marked,
        },
        Shaped {
            name: "tree",
            field: TREE,
            kind: Kind::Tree(Box::new(Kind::Map(Vec::new()))),
            item: node,
        },
    ];
    let at = n as u64;
    let mut held = true;
    let open = |dir: &Path, shape: &Shaped| {
        Ok::<_, Failed>((opened(dir, shape, n)?, opened(dir, shape, 10 * n)?))
    };
    let mut rows = Vec::new();
    for shape in &shapes {
        rows.push((shape.name, at, open(dir, shape)?));
    }
    for (name, rich) in [("item text", false), ("item rich text", true)] {
        let sizes = (itemed(dir, 50_000, rich)?, itemed(dir, 500_000, rich)?);
        rows.push((name, 50_000, sizes));
    }
    for (name, at, (small, large)) in rows {
        let named = |what: &str| format!("{name} open edit{what}");
        held &= super::linear(2, &named(""), "allocations", at, small.0, large.0);
        held &= super::linear(2, &named(" peak"), "peak bytes", at, small.1, large.1);
        held &= super::linear(2, &named(" steps"), "entries stepped", at, small.2, large.2);
    }
    Ok(held)
}

fn refused_all_on(dir: &Path, edit: &Edited, chars: usize, n: usize) -> Result<u64, Failed> {
    let label = format!("fielded-refused-all-{}{chars}-{n}", edit.name.trim_end());
    let (landed, sent) = offline(dir, &label, edit, chars, n)?;
    let (usage, settled) = HEAP.measure(|| -> Result<(), Failed> {
        for one in &sent {
            landed.device.rejected(one)?;
        }
        Ok(())
    });
    settled?;
    Ok(usage.blocks)
}

fn independent(dir: &Path) -> Result<bool, Failed> {
    let mut held = true;
    held &= super::flat(
        3,
        "refusal of a row nothing stands on",
        "allocations",
        500,
        refused_on(dir, &tally(), 0, 500)?.0,
        refused_on(dir, &tally(), 0, 5_000)?.0,
    );
    held &= super::linear(
        3,
        "refusal of every pending count",
        "allocations",
        500,
        refused_all_on(dir, &tally(), 0, 500)?,
        refused_all_on(dir, &tally(), 0, 5_000)?,
    );
    let (small, large) = (
        refused_all_on(dir, &keyed(), 0, 100)?,
        refused_all_on(dir, &keyed(), 0, 1_000)?,
    );
    let pass = large <= 200 * small.max(1);
    println!(
        "{}",
        super::gate(
            3,
            "refusal of every pending key, a render of the value each",
            "allocations",
            (100, 1_000),
            (small, large),
            "<= 200x",
            pass
        )
    );
    held &= pass;
    Ok(held)
}

pub(super) fn run(dir: &Path) -> Result<bool, Failed> {
    let mut held = texts(dir)?;
    held &= independent(dir)?;
    held &= appends(dir)?;
    held &= edits(dir)?;
    held &= super::exited::run(dir)?;
    Ok(held)
}
