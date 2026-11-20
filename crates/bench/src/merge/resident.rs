//! `resident <records>`: what a device holds for one rich text it folds by replaying its stored
//! log, as `fields_build` (`crates/storage/src/store/fields.rs`) does at every reopen, on the
//! counting allocator. Writers type at their own views and push in batches; 78% of edits are
//! keystrokes, 12% marks and 10% deletes (`marks`), or 90% keystrokes and 10% deletes
//! (`typing`), at 2 and 8 writers, at `records` and ten times it; or, as `items`, 88% keystrokes
//! and 12% marks over a list of `ITEMS` items each holding a rich text. Each history prints one JSON
//! line: the live bytes, blocks and bytes allocated a row of the replayed fold, the live bytes
//! each of its structures frees when dropped in turn, and a digest of its value's and seed's
//! bytes. It holds one view: every writer's fold and the replay end on the same value and seed.
use std::hash::Hasher;

use rustc_hash::FxHasher;
use sequence::fold::{Fold, Form, Op, PENDING, Row};
use sequence::{Change, Edit, Id, Kind, Step, Writer};
use serde_json::json;
use value::Value;

type Fail = Box<dyn std::error::Error>;

const ITEMS: usize = 50;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Shape {
    Marks,
    Typing,
    Items,
}

impl Shape {
    fn name(self) -> &'static str {
        match self {
            Self::Marks => "marks",
            Self::Typing => "typing",
            Self::Items => "items",
        }
    }

    fn kind(self) -> Kind {
        match self {
            Self::Items => Kind::Map(vec![(
                "items".to_owned(),
                Kind::List(Box::new(Kind::Map(vec![("body".to_owned(), Kind::Rich)]))),
            )]),
            _ => Kind::Rich,
        }
    }
}

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound.max(1)
    }

    fn rank(&mut self, bound: u32) -> u32 {
        u32::try_from(self.below(u64::from(bound))).unwrap_or(0)
    }
}

pub(super) struct Device {
    writer: Writer,
    fold: Fold,
    counter: u64,
    clock: u64,
    length: u32,
    cursor: u32,
    unpushed: Vec<Row>,
    seen: usize,
    lens: Vec<u32>,
}

pub(super) fn fail(error: impl std::fmt::Debug) -> Fail {
    format!("{error:?}").into()
}

fn chars(ops: &[Op]) -> (u32, u32) {
    let (mut inserted, mut deleted) = (0u32, 0u32);
    for op in ops {
        match &op.form {
            Form::Insert { text, .. } => {
                inserted += u32::try_from(text.chars().count()).unwrap_or(0);
            }
            Form::Delete { first, last } if first.writer == last.writer => {
                deleted += u32::try_from(last.clock.abs_diff(first.clock) + 1).unwrap_or(0);
            }
            Form::Delete { .. } => deleted += 1,
            _ => {}
        }
    }
    (inserted, deleted)
}

fn edit(random: &mut Random, device: &mut Device, marks: bool) -> Change {
    let roll = random.below(100);
    let length = device.length;
    if marks && roll < 12 && length > 4 {
        let from = random.rank(length - 1);
        let to = (from + 1 + random.rank(16)).min(length);
        return Change::Mark {
            from,
            to,
            key: if random.below(2) == 0 { "b" } else { "i" }.to_owned(),
            value: (random.below(3) != 0).then_some(Value::Boolean(true)),
            covers: Vec::new(),
        };
    }
    if (12..22).contains(&roll) && length > 4 {
        let rank = random.rank(length);
        device.cursor = rank;
        return Change::Delete { rank, len: 1 };
    }
    if random.below(100) < 15 {
        device.cursor = random.rank(length + 1);
    }
    let rank = device.cursor.min(length);
    device.cursor = rank + 1;
    let letter = char::from(b'a' + u8::try_from(random.below(26)).unwrap_or(0));
    Change::Insert {
        rank,
        text: letter.to_string(),
    }
}

fn body(items: &[Id], at: usize) -> Vec<Step> {
    vec![
        Step::Key("items".to_owned()),
        Step::Item(items[at]),
        Step::Key("body".to_owned()),
    ]
}

fn item_edit(random: &mut Random, device: &mut Device, items: &[Id]) -> Edit {
    let at = usize::try_from(random.below(items.len() as u64)).unwrap_or(0);
    let length = device.lens[at];
    let change = if random.below(100) < 12 && length > 4 {
        let from = random.rank(length - 1);
        let to = (from + 1 + random.rank(16)).min(length);
        Change::Mark {
            from,
            to,
            key: if random.below(2) == 0 { "b" } else { "i" }.to_owned(),
            value: (random.below(3) != 0).then_some(Value::Boolean(true)),
            covers: Vec::new(),
        }
    } else {
        let rank = random.rank(length + 1);
        let letter = char::from(b'a' + u8::try_from(random.below(26)).unwrap_or(0));
        Change::Insert {
            rank,
            text: letter.to_string(),
        }
    };
    if let Change::Insert { .. } = change {
        device.lens[at] += 1;
    }
    Edit {
        path: body(items, at),
        change,
    }
}

/// Every row a device reads from the log: its own settle, another's fold.
fn read(device: &mut Device, log: &[Row], items: &[Id]) -> Result<bool, Fail> {
    let mut deleted = false;
    while let Some(row) = log.get(device.seen) {
        device.seen += 1;
        if row.writer == device.writer {
            device
                .fold
                .settle(&device.writer, row.counter, row.stamp)
                .map_err(fail)?;
        } else {
            device.fold.apply(row).map_err(fail)?;
            for op in &row.ops {
                if let Some(Step::Item(id)) = op.path.get(1)
                    && let Some(at) = items.iter().position(|item| item == id)
                {
                    device.lens[at] += chars(std::slice::from_ref(op)).0;
                }
            }
            let (inserted, removed) = chars(&row.ops);
            device.length = (device.length + inserted).saturating_sub(removed);
            deleted |= removed > 0;
        }
    }
    Ok(deleted)
}

/// A list of `ITEMS` empty items, placed by the first writer and read by the rest.
fn place(devices: &mut [Device], log: &mut Vec<Row>) -> Result<Vec<Id>, Fail> {
    let first = &mut devices[0];
    let frontier = first.fold.frontier();
    first.counter += 1;
    let edits = [Edit {
        path: vec![Step::Key("items".to_owned())],
        change: Change::Place {
            parent: None,
            rank: 0,
            values: vec![Value::Object(value::Object::new()); ITEMS],
        },
    }];
    let ops = first
        .fold
        .author(
            None,
            (&first.writer, first.counter),
            (&first.writer, first.clock),
            &edits,
        )
        .map_err(fail)?;
    first.clock += ops.iter().map(Op::minted).sum::<u64>();
    log.push(Row {
        writer: first.writer,
        counter: first.counter,
        stamp: 1,
        frontier,
        ops,
    });
    let view = first.fold.value(None).map_err(fail)?;
    let items: Vec<Id> = view
        .get("items")
        .and_then(Value::as_array)
        .unwrap_or_default()
        .iter()
        .filter_map(|item| item.get("_id").and_then(Value::as_str).and_then(Id::parse))
        .collect();
    first
        .fold
        .settle(&first.writer, first.counter, 1)
        .map_err(fail)?;
    first.seen = 1;
    for device in &mut devices[1..] {
        read(device, log, &items)?;
    }
    Ok(items)
}

pub(super) fn history(
    records: u64,
    writers: usize,
    shape: Shape,
) -> Result<(Vec<Row>, Vec<Device>), Fail> {
    let marks = shape == Shape::Marks;
    let mut random = Random(0x5EA1 + records + writers as u64);
    let mut devices: Vec<Device> = (0..writers)
        .map(|at| Device {
            writer: Writer::replica(&format!("resident {at}")),
            fold: Fold::new(shape.kind(), Fold::TOP),
            counter: 0,
            clock: 1,
            length: 0,
            cursor: 0,
            unpushed: Vec::new(),
            seen: 0,
            lens: vec![0; ITEMS],
        })
        .collect();
    let mut log: Vec<Row> = Vec::new();
    let items = if shape == Shape::Items {
        place(&mut devices, &mut log)?
    } else {
        Vec::new()
    };
    let (mut stamp, mut pushes, mut authored) = (u64::from(shape == Shape::Items), 0u64, 0u64);
    while authored < records || devices.iter().any(|device| !device.unpushed.is_empty()) {
        let at = usize::try_from(random.below(writers as u64)).unwrap_or(0);
        let done = authored >= records;
        let device = &mut devices[at];
        if (done || random.below(3) == 0) && read(device, &log, &items)? && random.below(8) == 0 {
            let value = device.fold.value(None).map_err(fail)?;
            if let Some(Value::String(text)) = value.get("text") {
                device.length = u32::try_from(text.chars().count()).unwrap_or(0);
            }
        }
        if !done {
            let frontier = device.fold.frontier();
            let edits = if shape == Shape::Items {
                [item_edit(&mut random, device, &items)]
            } else {
                [Edit {
                    path: Vec::new(),
                    change: edit(&mut random, device, marks),
                }]
            };
            device.counter += 1;
            let ops = device
                .fold
                .author(
                    None,
                    (&device.writer, device.counter),
                    (&device.writer, device.clock),
                    &edits,
                )
                .map_err(fail)?;
            device.clock += ops.iter().map(Op::minted).sum::<u64>();
            let (inserted, deleted) = chars(&ops);
            device.length = (device.length + inserted).saturating_sub(deleted);
            device.unpushed.push(Row {
                writer: device.writer,
                counter: device.counter,
                stamp: PENDING,
                frontier,
                ops,
            });
            authored += 1;
        }
        if !device.unpushed.is_empty()
            && (done || random.below(2) == 0 || device.unpushed.len() >= 8)
        {
            pushes += 1;
            if pushes % 2 == 1 {
                stamp += 1;
            }
            for mut row in device.unpushed.drain(..) {
                row.stamp = stamp;
                log.push(row);
            }
        }
    }
    for device in &mut devices {
        read(device, &log, &items)?;
    }
    Ok((log, devices))
}

fn digest(bytes: &[u8]) -> String {
    let mut hasher = FxHasher::default();
    hasher.write(bytes);
    format!("{:016x}:{}", hasher.finish(), bytes.len())
}

pub(super) fn viewed(fold: &mut Fold) -> Result<(Vec<u8>, Vec<u8>), Fail> {
    Ok((
        fold.value(None).map_err(fail)?.encode(),
        fold.encode().map_err(fail)?,
    ))
}

pub(super) fn per(total: u64, rows: usize) -> f64 {
    #[expect(clippy::cast_precision_loss, reason = "a report's ratio")]
    let ratio = total as f64 / rows.max(1) as f64;
    (ratio * 10.0).round() / 10.0
}

fn case(records: u64, writers: usize, shape: Shape) -> Result<bool, Fail> {
    let (log, mut devices) = history(records, writers, shape)?;
    let (usage, fold) = crate::HEAP.measure(|| -> Result<Fold, Fail> {
        let mut fold = Fold::new(shape.kind(), Fold::TOP);
        for row in &log {
            fold.apply(row).map_err(fail)?;
        }
        Ok(fold)
    });
    let mut fold = fold?;
    let (value, seed) = viewed(&mut fold)?;
    let mut one = true;
    for device in &mut devices {
        let (held, sown) = viewed(&mut device.fold)?;
        one &= held == value && sown == seed;
    }
    let rows = log.len();
    let mut held: std::collections::BTreeMap<&'static str, u64> = std::collections::BTreeMap::new();
    let mut before = crate::HEAP.thread().live;
    fold.shed(&mut |part| {
        let now = crate::HEAP.thread().live;
        *held.entry(part).or_insert(0u64) += u64::try_from(before - now).unwrap_or(0);
        before = now;
    });
    let parts: serde_json::Map<String, serde_json::Value> = held
        .into_iter()
        .map(|(part, bytes)| (part.to_owned(), json!(per(bytes, rows))))
        .collect();
    let live = u64::try_from(usage.live).unwrap_or(0);
    println!(
        "{}",
        json!({
            "case": shape.name(),
            "writers": writers,
            "rows": rows,
            "live": live,
            "live a row": per(live, rows),
            "blocks a row": per(usage.blocks, rows),
            "allocated a row": per(usage.allocated, rows),
            "parts a row": parts,
            "value": digest(&value),
            "seed": digest(&seed),
            "one view": one,
        })
    );
    Ok(one)
}

pub(crate) fn run(args: &[String]) -> Result<(), String> {
    let records: u64 = args
        .first()
        .and_then(|records| records.parse().ok())
        .ok_or("usage: bench merge resident <records> [marks|typing|items]")?;
    let only = args.get(1);
    let mut one = true;
    for shape in [Shape::Marks, Shape::Typing, Shape::Items] {
        if only.is_some_and(|name| name != shape.name()) {
            continue;
        }
        for writers in [2, 8] {
            for scale in [records, records * 10] {
                one &= case(scale, writers, shape).map_err(|error| error.to_string())?;
            }
        }
    }
    if one {
        Ok(())
    } else {
        Err("a replayed fold parts from its writers' view".to_owned())
    }
}
