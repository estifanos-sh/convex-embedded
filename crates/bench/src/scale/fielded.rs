//! The device's field log under what it holds, each count at `n` and `10n`, a text read through
//! the row it renders into (docs/spec/fields/log.yaml, Rendered; docs/spec/fields/cost.yaml, Read).

#![expect(
    clippy::cast_precision_loss,
    reason = "a harness's small counts as a document's numbers"
)]

use std::path::Path;

use sequence::fold::{Fold, Row};
use sequence::{Kind, Writer};
use storage::{
    Cursor, MergeFieldDef, MergeFieldKind, RunEffects, RunFinish, RunPush, RunRoom, RunStart,
    RunWrite, Tail, TailRow, Value,
};
use value::Object;

use super::fold::{stamped, Device, Sent, BODY, KINDS, NOTES};
use super::stays;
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
        projection: None,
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
            MergeFieldKind::Doc,
            Some(&format!(r#"{{"kind":"list","item":{item}}}"#)),
        )
    };
    vec![
        list(TEXTS, r#"{"kind":"map","keys":{"text":{"kind":"text"}}}"#),
        list(
            RICHES,
            r#"{"kind":"map","keys":{"text":{"kind":"text","marks":true}}}"#,
        ),
        list(MAPS, r#"{"kind":"map"}"#),
        shaped(
            TREE,
            MergeFieldKind::Doc,
            Some(r#"{"kind":"tree","item":{"kind":"map"}}"#),
        ),
        shaped(COUNT, MergeFieldKind::Count, None),
        shaped(SET, MergeFieldKind::Set, None),
        shaped(MAP, MergeFieldKind::Doc, None),
        shaped(LIST, MergeFieldKind::Doc, Some(r#"{"kind":"list"}"#)),
        shaped(
            RICH,
            MergeFieldKind::Text,
            Some(r#"{"kind":"text","marks":true}"#),
        ),
    ]
}

pub(super) struct Log {
    model: Fold,
    other: Writer,
    counter: u64,
    stamp: u64,
    cursor: i64,
}

impl Log {
    pub(super) fn new(kind: Kind) -> Self {
        Self {
            model: Fold::new(kind, Fold::TOP),
            other: Writer([7; sequence::WRITER]),
            counter: 0,
            stamp: 0,
            cursor: 0,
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
                    row: row.encode(),
                    refused: false,
                })
                .collect(),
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

fn fed(dir: &Path, chars: usize, rich: bool) -> Result<Fed, Failed> {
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
        if rich {
            let mut body = Object::new();
            body.insert("marks", Value::Array(marks.to_vec()));
            body.insert("text", Value::String(text.to_owned()));
            Value::Object(body)
        } else {
            Value::String(text.to_owned())
        }
    };
    let mut text = "a".repeat(chars);
    let setup = if rich {
        (KINDS, RICH, Kind::Rich)
    } else {
        (NOTES, BODY, Kind::Text)
    };
    let label = format!("fielded-fed-{rich}-{chars}");
    let mut landed = Landed::open(dir, &label, setup, shown(&text, &marks))?;
    let mut cost = Fed::default();
    for key in 0..KEYS {
        text = typed(&text, spot(key));
        for mark in &mut marks {
            if let Value::Object(mark) = mark {
                for end in ["from", "to"] {
                    if let Some(Value::Float64(at)) = mark.get(end).cloned() {
                        if at >= spot(key) as f64 {
                            mark.insert(end, Value::Float64(at + 1.0));
                        }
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
pub(super) fn feeds(dir: &Path, rich: bool) -> Result<bool, Failed> {
    let (small, large) = (fed(dir, 100_000, rich)?, fed(dir, 1_000_000, rich)?);
    let named = |name: &str| {
        if rich {
            format!("rich {name}")
        } else {
            name.to_owned()
        }
    };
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
                if let Value::Array(items) = value {
                    if let Some(slot) = items.get_mut(at % SLOTS) {
                        *slot = plain(SLOTS + at);
                    }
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
                if let Value::Array(items) = value {
                    if let Some(slot) = items.last_mut() {
                        *slot = Value::String(format!("m{at:08}"));
                    }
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
    read: u64,
    steps: u64,
    keystroke: u64,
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
    let before = landed.device.store.maintenance().steps();
    let (answer, went) = HEAP.measure(|| landed.fed(&tail));
    went?;
    let steps = landed.device.store.maintenance().steps() - before;
    let (read, value) = HEAP.measure(|| landed.read());
    let Some(mut value) = value? else {
        return Err(failed("a field read nothing"));
    };
    (edit.next)(&mut value, n);
    let before = landed.device.store.maintenance().steps();
    landed.write(edit.field, value)?;
    let keystroke = landed.device.store.maintenance().steps() - before;
    Ok(Applied {
        blocks: answer.blocks + read.blocks,
        answer: answer.peak,
        read: read.peak,
        steps,
        keystroke,
    })
}

fn texts(dir: &Path) -> Result<bool, Failed> {
    let (n, chars) = (500, 100);
    let text = text();
    let mut held = true;
    for (own, name) in [(false, "remote apply"), (true, "own apply")] {
        let named = |what: &str| format!("{name}{what}");
        let (small, large) = (
            applied(dir, &text, chars, n, own)?,
            applied(dir, &text, chars, 10 * n, own)?,
        );
        let at = n as u64;
        held &= super::flat(2, name, "allocations", at, small.blocks, large.blocks);
        held &= super::linear(
            2,
            &named(" read peak"),
            "peak bytes",
            at,
            small.read,
            large.read,
        );
        held &= super::flat(
            2,
            &named(" steps"),
            "entries stepped",
            at,
            small.steps,
            large.steps,
        );
        held &= super::flat(
            2,
            &named(" keystroke steps"),
            "entries stepped",
            at,
            small.keystroke,
            large.keystroke,
        );
        let (full, more, long) = (
            applied(dir, &text, 50_000, n, own)?,
            applied(dir, &text, 50_000, 10 * n, own)?,
            applied(dir, &text, 500_000, n, own)?,
        );
        held &= super::flat(
            2,
            &named(" answer peak"),
            "peak bytes",
            at,
            full.answer,
            more.answer,
        );
        held &= super::linear(
            2,
            &named(" answer peak by length"),
            "peak bytes",
            50_000,
            full.answer,
            long.answer,
        );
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

/// docs/spec/sync/push.yaml, Batch
const WINDOW: usize = 256;

fn drained(dir: &Path, n: usize) -> Result<u64, Failed> {
    let (landed, _) = offline(dir, &format!("fielded-drain-{n}"), &text(), 100, n)?;
    let queue = landed.device.store.remote().envelope();
    let fields = landed.device.store.fields();
    let (usage, read) = HEAP.measure(|| -> Result<usize, Failed> {
        let mut previous: Option<(i64, String)> = None;
        let mut read = 0;
        while read < WINDOW {
            let after = previous.as_ref().map(|(seq, id)| (*seq, id.as_str()));
            let Some(item) = queue.after(after)? else {
                break;
            };
            fields.landing(&item.push)?;
            previous = Some((item.push.commit_seq, item.push.mutation_id));
            read += 1;
        }
        Ok(read)
    });
    let read = read?;
    if read != WINDOW {
        return Err(failed(format!("{read} envelopes were queued of {WINDOW}")));
    }
    Ok(usage.blocks)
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

fn refused(dir: &Path, chars: usize, n: usize) -> Result<u64, Failed> {
    Ok(refused_on(dir, &text(), chars, n)?.0)
}

fn refused_on(dir: &Path, edit: &Edited, chars: usize, n: usize) -> Result<(u64, u64), Failed> {
    let label = format!("fielded-refusal-{}{chars}-{n}", edit.name.trim_end());
    let (landed, sent) = offline(dir, &label, edit, chars, n)?;
    let first = sent.first().ok_or_else(|| failed("no write is held"))?;
    let (usage, settled) = HEAP.measure(|| landed.device.rejected(first));
    settled?;
    Ok((usage.blocks, usage.allocated))
}

fn written(dir: &Path, n: usize) -> Result<u64, Failed> {
    let device = Device::open_on(dir, &format!("fielded-fields-{n}"), NOTES, BODY)?;
    let room = RunRoom {
        read: usize::MAX,
        written: usize::MAX,
    };
    let store = &device.store;
    let (usage, wrote) = HEAP.measure(|| {
        store.run().start(RunStart {
            device: false,
            args: Some(Value::Object(Object::new())),
            call: None,
            push: Some(RunPush {
                mutation_id: "fields".to_owned(),
                function: "notes:put".to_owned(),
                id_paths: Vec::new(),
                schema_hash: "0".repeat(64),
                module_graph_hash: "0".repeat(64),
            }),
        })?;
        for at in 0..n {
            let mut row = Object::new();
            row.insert(BODY, Value::String(String::new()));
            store.run().write(
                &RunWrite::Insert {
                    table: NOTES.to_owned(),
                    id: crate::fixture::minted(NOTES, at),
                    root: true,
                },
                room,
                &Value::Object(row).encode(),
            )?;
        }
        store.run().finish(RunFinish::Returned {
            result: None,
            commit_ts: false,
            effects: RunEffects::default(),
            changes: false,
        })
    });
    wrote?;
    Ok(usage.blocks / u64::try_from(n).unwrap_or(1).max(1))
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
        Ok(sent.row.map_or(0, |row| row.encode().len() as u64))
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

struct Backlog {
    resident: u64,
    peak: u64,
    folds: u64,
    inserted: u64,
    updated: u64,
    reads: u64,
}

fn file_reads() -> u64 {
    storage::FILES
        .read()
        .iter()
        .map(|class| class.reads)
        .sum::<u64>()
}

fn backlog(dir: &Path, n: usize) -> Result<Backlog, Failed> {
    const TYPED: usize = 64;
    let mut device = Device::open_on(dir, &format!("fielded-backlog-{n}"), NOTES, BODY)?;
    let settle = |device: &Device| -> Result<(), Failed> {
        while device.store.maintenance().idle()? {}
        Ok(())
    };
    let insert = |device: &mut Device, at: usize| {
        let mut row = Object::new();
        row.insert(BODY, Value::String("k".repeat(TYPED)));
        device
            .insert(crate::fixture::minted(NOTES, at), row)
            .map(drop)
    };
    settle(&device)?;
    let engine = device.store.maintenance().held()?;
    let (written, wrote) = HEAP.measure(|| {
        for at in 0..n {
            insert(&mut device, at)?;
        }
        settle(&device)
    });
    wrote?;
    let engine = device.store.maintenance().held()?.cast_signed() - engine.cast_signed();
    let before = device.store.maintenance().held()?;
    let (one, inserted) = HEAP.measure(|| insert(&mut device, n));
    inserted?;
    let chunk = device.store.maintenance().held()?.saturating_sub(before);
    let folds = device.store.fields().resident() as u64;
    let reads = file_reads();
    let (update, updated) = HEAP.measure(|| {
        let mut patch = Object::new();
        patch.insert(BODY, Value::String("u".repeat(TYPED)));
        device.put(patch).map(drop)
    });
    updated?;
    Ok(Backlog {
        resident: (written.live - engine).max(0).cast_unsigned(),
        peak: one.peak.saturating_sub(chunk),
        folds,
        inserted: one.blocks,
        updated: update.blocks,
        reads: file_reads() - reads,
    })
}

fn answered(dir: &Path, n: usize) -> Result<(u64, u64, u64), Failed> {
    let mut device = Device::open_on(dir, &format!("fielded-answered-{n}"), NOTES, BODY)?;
    let mut sent = Vec::with_capacity(n);
    for at in 0..n {
        let mut row = Object::new();
        row.insert(BODY, Value::String("k".repeat(64)));
        sent.push(device.insert(crate::fixture::minted(NOTES, at), row)?);
    }
    let outbox = || storage::FILES.read()[lsm::counted::Class::Outbox as usize];
    let before = outbox();
    let (usage, settled) = HEAP.measure(|| -> Result<(), Failed> {
        for one in &sent {
            device.merged(one)?;
        }
        Ok(())
    });
    settled?;
    Ok((usage.blocks, usage.peak, outbox().since(before).fetched))
}

fn backlogged(dir: &Path) -> Result<bool, Failed> {
    let (small, large) = (backlog(dir, 25_000)?, backlog(dir, 250_000)?);
    let mut held = super::flat(
        "backlog",
        "unsynced inserts resident",
        "bytes held",
        25_000,
        small.resident,
        large.resident,
    );
    held &= super::flat(
        "backlog",
        "unsynced insert peak",
        "peak bytes",
        25_000,
        small.peak,
        large.peak,
    );
    held &= super::flat(
        "backlog",
        "unsynced inserts folds held",
        "folds",
        25_000,
        small.folds,
        large.folds,
    );
    held &= super::flat(
        "backlog",
        "unsynced insert",
        "allocations",
        25_000,
        small.inserted,
        large.inserted,
    );
    held &= super::flat(
        "backlog",
        "unsynced update",
        "allocations",
        25_000,
        small.updated,
        large.updated,
    );
    held &= super::flat(
        "backlog",
        "unsynced update reads",
        "file reads",
        25_000,
        small.reads,
        large.reads,
    );
    let (before, after) = (answered(dir, 25_000)?, answered(dir, 250_000)?);
    held &= super::linear(
        "backlog",
        "unsynced answered",
        "allocations",
        25_000,
        before.0,
        after.0,
    );
    held &= super::linear(
        "backlog",
        "unsynced answered peak",
        "peak bytes",
        25_000,
        before.1,
        after.1,
    );
    held &= super::linear(
        "backlog",
        "unsynced answered outbox reads",
        "bytes read",
        25_000,
        before.2,
        after.2,
    );
    Ok(held)
}

fn tallied(device: &Device) -> Result<u64, Failed> {
    Ok(device
        .store
        .maintenance()
        .tally()?
        .iter()
        .map(|(_, _, keys, values)| keys + values)
        .sum())
}

fn outbox(path: &str) -> u64 {
    [0, 1]
        .iter()
        .filter_map(|at| std::fs::read(format!("{path}-outbox-{at}")).ok())
        .map(|bytes| {
            bytes
                .iter()
                .rposition(|&byte| byte != 0)
                .map_or(0, |last| last as u64 + 1)
        })
        .sum()
}

/// docs/spec/storage/outbox.md, Append
fn queued(dir: &Path, k: usize, document: usize) -> Result<(u64, u64), Failed> {
    let mut device = Device::open_on(dir, &format!("fielded-queued-{k}-{document}"), NOTES, BODY)?;
    let mut row = Object::new();
    row.insert("text", Value::String("a".repeat(document)));
    device.put(row)?;
    let (before, carried) = (tallied(&device)?, outbox(&device.path));
    for at in 1..=k {
        let mut row = Object::new();
        row.insert("label", Value::String(format!("title {at:026}")));
        device.put(row)?;
    }
    let k = u64::try_from(k).unwrap_or(u64::MAX);
    Ok((
        tallied(&device)?.saturating_sub(before) / k,
        outbox(&device.path).saturating_sub(carried) / k,
    ))
}

/// docs/spec/fields/sequencer.yaml, Lag
fn owing(dir: &Path, n: usize) -> Result<(u64, u64), Failed> {
    let mut device = Device::open_on(dir, &format!("fielded-owing-{n}"), NOTES, BODY)?;
    let mut sent = Vec::with_capacity(n);
    for at in 0..n {
        sent.push(device.write(Some(if at % 2 == 0 { "a" } else { "b" }))?);
    }
    for one in &sent {
        device.merged(one)?;
    }
    let place = device.place();
    let reads = file_reads();
    let (usage, owed) = HEAP.measure(|| device.store.fields().owed(&place));
    if owed?.is_none() {
        return Err(failed("an answered row is owed"));
    }
    Ok((usage.blocks, file_reads() - reads))
}

fn keystrokes(dir: &Path) -> Result<bool, Failed> {
    const DOCUMENT: usize = 16 * 1024;
    let ((blocks, reads), (blocks_large, reads_large)) = (owing(dir, 1_000)?, owing(dir, 10_000)?);
    let mut owes = super::flat(
        "B1",
        "owed per keystroke",
        "blocks",
        1_000,
        blocks,
        blocks_large,
    );
    owes &= super::flat(
        "B1",
        "owed per keystroke: reads",
        "file reads",
        1_000,
        reads,
        reads_large,
    );
    let ((small, carried), (large, carried_large)) =
        (queued(dir, 100, DOCUMENT)?, queued(dir, 1_000, DOCUMENT)?);
    let (_, carried_wide) = queued(dir, 100, 10 * DOCUMENT)?;
    let under = (DOCUMENT / 4) as u64;
    let mut pass = true;
    for (gate, n, (at, at_m)) in [
        ("queued per keystroke", (100, 1_000), (small, large)),
        (
            "outbox per keystroke",
            (100, 1_000),
            (carried, carried_large),
        ),
        (
            "outbox per keystroke: row size",
            (DOCUMENT as u64, 10 * DOCUMENT as u64),
            (carried, carried_wide),
        ),
    ] {
        let held = at_m <= 2 * at.max(1) && at < under && at_m < under;
        pass &= held;
        println!(
            "{}",
            super::gate(
                "B1",
                gate,
                "bytes held a keystroke",
                n,
                (at, at_m),
                "<= 2x, < d/4",
                held
            )
        );
    }
    Ok(pass && owes)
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

fn refused_all(dir: &Path, chars: usize, n: usize) -> Result<u64, Failed> {
    refused_all_on(dir, &text(), chars, n)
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
    let mut held = stays::run(dir)?;
    held &= texts(dir)?;
    held &= super::flat(
        1,
        "drain",
        "allocations",
        1_000,
        drained(dir, 1_000)?,
        drained(dir, 10_000)?,
    );
    let (small, large) = (
        refused_on(dir, &text(), 1_000, 500)?,
        refused_on(dir, &text(), 1_000, 5_000)?,
    );
    held &= super::linear(3, "refusal pending", "allocations", 500, small.0, large.0);
    held &= super::linear(
        3,
        "refusal pending, bytes allocated",
        "bytes",
        500,
        small.1,
        large.1,
    );
    held &= super::linear(
        3,
        "refusal of every pending",
        "allocations",
        500,
        refused_all(dir, 1_000, 500)?,
        refused_all(dir, 1_000, 5_000)?,
    );
    held &= independent(dir)?;
    held &= super::linear(
        3,
        "refusal text",
        "allocations",
        1_000,
        refused(dir, 1_000, 200)?,
        refused(dir, 10_000, 200)?,
    );
    held &= super::flat(
        14,
        "fields",
        "allocations a field",
        20,
        written(dir, 20)?,
        written(dir, 200)?,
    );
    held &= appends(dir)?;
    held &= backlogged(dir)?;
    held &= keystrokes(dir)?;
    held &= edits(dir)?;
    held &= super::exited::run(dir)?;
    Ok(held)
}
