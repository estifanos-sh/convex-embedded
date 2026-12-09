//! The edit histories the merge harnesses replay (`named.rs`, `reach.rs`): writers typing at their
//! own views and pushing in batches, 78% of edits keystrokes, 12% marks and 10% deletes
//! (`Marks`), or 90% keystrokes and 10% deletes (`Keystrokes`), or, as `Items`, 88% keystrokes and
//! 12% marks over a list of `ITEMS` items each holding a rich text.

use sequence::fold::{Fold, Form, Op, PENDING, Row};
use sequence::{Change, Edit, Id, Kind, Step, Writer};
use value::Value;

type Fail = Box<dyn std::error::Error>;

const ITEMS: usize = 50;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Shape {
    Marks,
    Keystrokes,
    Items,
}

impl Shape {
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
