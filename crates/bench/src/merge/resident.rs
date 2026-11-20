//! `resident <records>`: what a device holds for one rich text it folds by replaying its stored
//! log, as `fields_build` (`crates/storage/src/store/fields.rs`) does at every reopen, on the
//! counting allocator. Writers type at their own views and push in batches; 78% of edits are
//! keystrokes, 12% marks and 10% deletes (`marks`), or 90% keystrokes and 10% deletes
//! (`typing`), at 2 and 8 writers, at `records` and ten times it. Each history prints one JSON
//! line: the live bytes, blocks and bytes allocated a row of the replayed fold, the live bytes
//! each of its structures frees when dropped in turn, and a digest of its value's and seed's
//! bytes. It holds one view: every writer's fold and the replay end on the same value and seed.
use std::hash::Hasher;

use rustc_hash::FxHasher;
use sequence::fold::{Fold, Form, Op, PENDING, Row};
use sequence::{Change, Edit, Kind, Writer};
use serde_json::json;
use value::Value;

type Fail = Box<dyn std::error::Error>;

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

struct Device {
    writer: Writer,
    fold: Fold,
    counter: u64,
    clock: u64,
    length: u32,
    cursor: u32,
    unpushed: Vec<Row>,
    seen: usize,
}

fn fail(error: impl std::fmt::Debug) -> Fail {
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

/// Every row a device reads from the log: its own settle, another's fold.
fn read(device: &mut Device, log: &[Row]) -> Result<bool, Fail> {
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
            let (inserted, removed) = chars(&row.ops);
            device.length = (device.length + inserted).saturating_sub(removed);
            deleted |= removed > 0;
        }
    }
    Ok(deleted)
}

fn history(records: u64, writers: usize, marks: bool) -> Result<(Vec<Row>, Vec<Device>), Fail> {
    let mut random = Random(0x5EA1 + records + writers as u64);
    let mut devices: Vec<Device> = (0..writers)
        .map(|at| Device {
            writer: Writer::replica(&format!("resident {at}")),
            fold: Fold::new(Kind::Rich, Fold::TOP),
            counter: 0,
            clock: 1,
            length: 0,
            cursor: 0,
            unpushed: Vec::new(),
            seen: 0,
        })
        .collect();
    let mut log: Vec<Row> = Vec::new();
    let (mut stamp, mut pushes, mut authored) = (0u64, 0u64, 0u64);
    while authored < records || devices.iter().any(|device| !device.unpushed.is_empty()) {
        let at = usize::try_from(random.below(writers as u64)).unwrap_or(0);
        let done = authored >= records;
        let device = &mut devices[at];
        if (done || random.below(3) == 0) && read(device, &log)? && random.below(8) == 0 {
            let value = device.fold.value(None).map_err(fail)?;
            if let Some(Value::String(text)) = value.get("text") {
                device.length = u32::try_from(text.chars().count()).unwrap_or(0);
            }
        }
        if !done {
            let change = edit(&mut random, device, marks);
            let frontier = device.fold.frontier();
            device.counter += 1;
            let edits = [Edit {
                path: Vec::new(),
                change,
            }];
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
        read(device, &log)?;
    }
    Ok((log, devices))
}

fn digest(bytes: &[u8]) -> String {
    let mut hasher = FxHasher::default();
    hasher.write(bytes);
    format!("{:016x}:{}", hasher.finish(), bytes.len())
}

fn viewed(fold: &mut Fold) -> Result<(Vec<u8>, Vec<u8>), Fail> {
    Ok((
        fold.value(None).map_err(fail)?.encode(),
        fold.encode().map_err(fail)?,
    ))
}

fn per(total: u64, rows: usize) -> f64 {
    #[expect(clippy::cast_precision_loss, reason = "a report's ratio")]
    let ratio = total as f64 / rows.max(1) as f64;
    (ratio * 10.0).round() / 10.0
}

fn case(records: u64, writers: usize, marks: bool) -> Result<bool, Fail> {
    let (log, mut devices) = history(records, writers, marks)?;
    let (usage, fold) = crate::HEAP.measure(|| -> Result<Fold, Fail> {
        let mut fold = Fold::new(Kind::Rich, Fold::TOP);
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
    let mut parts = serde_json::Map::new();
    let mut before = crate::HEAP.thread().live;
    fold.shed(&mut |part| {
        let now = crate::HEAP.thread().live;
        parts.insert(
            part.to_owned(),
            json!(per(u64::try_from(before - now).unwrap_or(0), rows)),
        );
        before = now;
    });
    let live = u64::try_from(usage.live).unwrap_or(0);
    println!(
        "{}",
        json!({
            "case": if marks { "marks" } else { "typing" },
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
        .ok_or("usage: bench merge resident <records>")?;
    let mut one = true;
    for marks in [true, false] {
        for writers in [2, 8] {
            for scale in [records, records * 10] {
                one &= case(scale, writers, marks).map_err(|error| error.to_string())?;
            }
        }
    }
    if one {
        Ok(())
    } else {
        Err("a replayed fold parts from its writers' view".to_owned())
    }
}
