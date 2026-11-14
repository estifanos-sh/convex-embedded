//! A text's seed as a view (docs/spec/fields/merge.yaml, Seed), measured and held to its law
//! (`packages/embedded/bench/run.ts --race merge`):
//!
//! - `seed bytes [stamped <offset> <dir>] <log>...` folds each log (`kind` and `row <hex>` lines)
//!   and counts its seed in round 3's codec (live text and value marks) and in the view, with its
//!   counter runs, mark stretches and distinct marks; `stamped` first raises every stamp by
//!   `offset` and writes the raised log to `dir`;
//! - `seed install <n>...` types `n` keys after a pasted base, forward and fragmented, and counts
//!   the seed's bytes, its install and the rows it holds against round 3's seed and a replay;
//! - `seed gate <seeds> <n> [<dir>]` holds the law on review4's adversarial logs (seven writers at
//!   random lags, two first seen late, one-key and backward runs, marks in rich): at every cut the
//!   seeded fold, re-seeded mid-tail, folds the rest to the whole fold's bytes and renders as it
//!   does at every later row's frontier it can reach; round 3's seed, the control, must part on
//!   some cut; a pending device writes and settles below the seed beside a replayed fold; `<dir>`
//!   gets traces whose `renew` carries Rust's seed, which `fold replay` runs in both ports;
//! - `seed nested` writes 1,000 texts of 20 glyphs, then five glyphs into the middle of each in a
//!   write of its own, once as a list of texts and once as one text, and counts each seed against
//!   round 3's (docs/spec/fields/log.yaml, Sown: a nested text keeps the floor).
use std::collections::{BTreeMap, VecDeque};

use sequence::fold::{Fold, Frontier, Op, Row, Sown};
use sequence::{Kind, Writer};
use serde_json::{json, Value as Json};
use value::{Object, Value};

use super::fold::{hex, unhex};
use crate::HEAP;

type Fail = Box<dyn std::error::Error>;

const BASE: usize = 2_000;

fn glyph(nth: usize) -> char {
    let point = if nth < 20_000 {
        0x4E00 + nth
    } else {
        0xAC00 + (nth - 20_000)
    };
    u32::try_from(point)
        .ok()
        .and_then(char::from_u32)
        .unwrap_or('?')
}

fn live(fold: &mut Fold) -> Result<usize, Fail> {
    Ok(match fold.value(None)? {
        Value::String(text) => text.chars().count(),
        Value::Object(held) => match held.get("text") {
            Some(Value::String(text)) => text.chars().count(),
            _ => 0,
        },
        _ => 0,
    })
}

struct Typist {
    writer: Writer,
    counter: u64,
    clock: u64,
    cursor: usize,
    seed: u64,
    keys: usize,
    forward: bool,
}

impl Typist {
    const fn new(writer: u8, seed: u64, forward: bool) -> Self {
        Self {
            writer: Writer([writer; sequence::WRITER]),
            counter: 0,
            clock: 0,
            cursor: 0,
            seed,
            keys: 0,
            forward,
        }
    }

    fn draw(&mut self) -> usize {
        self.seed = self
            .seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(self.seed >> 33).unwrap_or(0)
    }

    fn key(&mut self, text: &mut Vec<char>, next: &mut usize) {
        if self.forward {
            text.push(glyph(*next));
            *next += 1;
            return;
        }
        if self.keys % 16 == 0 {
            self.cursor = self.draw() % (text.len() + 1);
        }
        self.cursor = self.cursor.min(text.len());
        self.keys += 1;
        if self.keys % 8 == 0 && !text.is_empty() {
            self.cursor = self.draw() % text.len();
            text.remove(self.cursor);
        } else {
            text.insert(self.cursor, glyph(*next));
            *next += 1;
            self.cursor += 1;
        }
    }

    fn write(&mut self, fold: &mut Fold, stamp: u64, text: &[char]) -> Result<Row, Fail> {
        self.put(fold, stamp, &Value::String(text.iter().collect()))
    }

    fn put(&mut self, fold: &mut Fold, stamp: u64, written: &Value) -> Result<Row, Fail> {
        self.counter += 1;
        let frontier = fold.frontier();
        let ops = fold.write(
            None,
            (&self.writer, self.counter),
            (&self.writer, self.clock),
            written,
        )?;
        self.clock += ops.iter().map(Op::minted).sum::<u64>();
        fold.settle(&self.writer, self.counter, stamp)?;
        Ok(Row {
            writer: self.writer,
            counter: self.counter,
            stamp,
            frontier,
            ops,
        })
    }
}

fn typed(n: usize, forward: bool) -> Result<(Fold, Vec<Row>), Fail> {
    let mut next = 0;
    let base: Vec<char> = (0..BASE)
        .map(|_| {
            next += 1;
            glyph(next - 1)
        })
        .collect();
    let mut log = Fold::new(Kind::Text, Fold::TOP);
    let (mut paster, mut typist) = (Typist::new(1, 1, false), Typist::new(7, 11, forward));
    let mut rows = vec![paster.write(&mut log, 1, &base)?];
    for stamp in 2..n as u64 + 2 {
        let mut text = match log.value(None)? {
            Value::String(text) => text.chars().collect(),
            _ => Vec::new(),
        };
        typist.key(&mut text, &mut next);
        rows.push(typist.write(&mut log, stamp, &text)?);
    }
    Ok((log, rows))
}

fn replay(kind: &Kind, rows: &[Row]) -> Result<Fold, Fail> {
    let mut fold = Fold::new(kind.clone(), Fold::TOP);
    for row in rows {
        fold.apply(row)?;
    }
    Ok(fold)
}

fn bytes(args: &[String]) -> Result<bool, Fail> {
    let (offset, out, logs) = match args {
        [flag, offset, dir, logs @ ..] if flag == "stamped" => (offset.parse()?, Some(dir), logs),
        logs => (0, None, logs),
    };
    for path in logs {
        let text = std::fs::read_to_string(path)?;
        let mut kind = Kind::Text;
        let (mut rows, mut log) = (0, String::new());
        let mut fold = None;
        for line in text.lines() {
            let fold = fold.get_or_insert_with(|| Fold::new(kind.clone(), Fold::TOP));
            match line.split_once(' ') {
                Some(("kind", "rich")) => {
                    kind = Kind::Rich;
                    *fold = Fold::new(Kind::Rich, Fold::TOP);
                }
                Some(("row", row)) => {
                    let mut row = Row::decode(&unhex(row)?)?;
                    row.stamp += offset;
                    fold.apply(&row)?;
                    rows += 1;
                    log.extend(["row ", &hex(&row.encode()), "\n"]);
                }
                Some(("spend", spent)) => {
                    let (writer, counter) = spent.split_once(' ').ok_or("a spend's counter")?;
                    let writer: [u8; sequence::WRITER] =
                        unhex(writer)?.try_into().map_err(|_| "a writer's bytes")?;
                    fold.spend(&Writer(writer), counter.parse()?)?;
                    log.extend([line, "\n"]);
                }
                _ => {}
            }
        }
        let name = std::path::Path::new(path)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        if let Some(dir) = out {
            let kind = if matches!(kind, Kind::Rich) {
                "rich"
            } else {
                "text"
            };
            std::fs::write(format!("{dir}/{name}"), format!("kind {kind}\n{log}"))?;
        }
        let mut fold = fold.ok_or("an empty log")?;
        let Sown {
            runs,
            stretches,
            marks,
        } = fold.sown();
        println!(
            "{{\"log\":\"{name}\",\"offset\":{offset},\"rows\":{rows},\"live\":{},\"round3\":{},\"seed\":{},\"runs\":{runs},\"stretches\":{stretches},\"marks\":{marks}}}",
            live(&mut fold)?,
            fold.encode_plain()?.len(),
            fold.encode()?.len(),
        );
    }
    Ok(true)
}

fn install(args: &[String]) -> Result<bool, Fail> {
    let mut held = true;
    for n in args {
        let n: usize = n.parse()?;
        for forward in [true, false] {
            let (mut log, rows) = typed(n, forward)?;
            let seed = log.encode()?;
            let plain = log.encode_plain()?;
            let (sown, loaded) = HEAP.measure(|| Fold::decode(Kind::Text, Fold::TOP, &seed));
            let loaded = loaded?;
            let (floored, _) = HEAP.measure(|| Fold::decode_plain(Kind::Text, Fold::TOP, &plain));
            let (replayed, _) = HEAP.measure(|| replay(&Kind::Text, &rows));
            let Sown { runs, .. } = log.sown();
            let equal = loaded.encode()? == seed;
            held &= equal;
            println!(
                "{{\"shape\":\"{}\",\"n\":{n},\"live\":{},\"seed\":{},\"round3\":{},\"runs\":{runs},\"rows\":{},\"install\":[{},{},{},{}],\"round3Install\":[{},{},{},{}],\"replay\":[{},{},{},{}],\"equal\":{equal}}}",
                if forward { "forward" } else { "fragmented" },
                live(&mut log)?,
                seed.len(),
                plain.len(),
                loaded.slots()[2],
                sown.blocks,
                sown.allocated,
                sown.live,
                sown.peak,
                floored.blocks,
                floored.allocated,
                floored.live,
                floored.peak,
                replayed.blocks,
                replayed.allocated,
                replayed.live,
                replayed.peak,
            );
        }
    }
    Ok(held)
}

fn nested() -> Result<bool, Fail> {
    const TEXTS: usize = 1_000;
    let (base, typed) = (20, 5);
    let item = Kind::Map(vec![("body".to_owned(), Kind::Text)]);
    for (name, kind) in [("nested", Kind::List(Box::new(item))), ("flat", Kind::Text)] {
        let mut next = 0;
        let mut bodies: Vec<Vec<char>> = (0..TEXTS)
            .map(|_| {
                (0..base)
                    .map(|_| {
                        next += 1;
                        glyph(next - 1)
                    })
                    .collect()
            })
            .collect();
        let mut fold = Fold::new(kind.clone(), Fold::TOP);
        let (mut paster, mut typist) = (Typist::new(1, 1, true), Typist::new(7, 11, true));
        let mut written = whole(&kind, &bodies);
        paster.put(&mut fold, 1, &written)?;
        for at in 0..TEXTS {
            let body = &mut bodies[at];
            for offset in 0..typed {
                body.insert(base / 2 + offset, glyph(next));
                next += 1;
            }
            written = match fold.value(None)? {
                Value::Array(mut items) => {
                    if let Some(Value::Object(held)) = items.get_mut(at) {
                        held.insert("body", Value::String(body.iter().collect()));
                    }
                    Value::Array(items)
                }
                _ => whole(&kind, &bodies),
            };
            typist.put(&mut fold, at as u64 + 2, &written)?;
        }
        let Sown { runs, .. } = fold.sown();
        let (seed, plain) = (fold.encode()?, fold.encode_plain()?);
        let (viewed, loaded) = HEAP.measure(|| Fold::decode(kind.clone(), Fold::TOP, &seed));
        loaded?;
        let (floored, loaded) =
            HEAP.measure(|| Fold::decode_plain(kind.clone(), Fold::TOP, &plain));
        loaded?;
        println!(
            "{{\"case\":\"{name}\",\"glyphs\":{},\"runs\":{runs},\"round3\":{},\"seed\":{},\"round3Decode\":[{},{},{},{}],\"decode\":[{},{},{},{}]}}",
            bodies.iter().map(Vec::len).sum::<usize>(),
            plain.len(),
            seed.len(),
            floored.blocks,
            floored.allocated,
            floored.live,
            floored.peak,
            viewed.blocks,
            viewed.allocated,
            viewed.live,
            viewed.peak,
        );
    }
    Ok(true)
}

fn whole(kind: &Kind, bodies: &[Vec<char>]) -> Value {
    if matches!(kind, Kind::Text) {
        return Value::String(bodies.iter().flatten().collect());
    }
    Value::Array(
        bodies
            .iter()
            .map(|body| {
                let mut item = Object::with_capacity(1);
                item.insert("body", Value::String(body.iter().collect()));
                Value::Object(item)
            })
            .collect(),
    )
}

struct Draw(u64);

impl Draw {
    fn next(&mut self) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(self.0 >> 33).unwrap_or(0)
    }

    fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            self.next() % n
        }
    }

    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }
}

type Marks = BTreeMap<&'static str, Vec<u8>>;

struct Doc {
    text: Vec<char>,
    marks: Vec<Marks>,
    values: BTreeMap<Vec<u8>, Value>,
}

impl Doc {
    fn read(value: &Value, rich: bool) -> Self {
        let mut doc = Self {
            text: Vec::new(),
            marks: Vec::new(),
            values: BTreeMap::new(),
        };
        let (text, marks) = match value {
            Value::String(text) if !rich => (Some(text), None),
            Value::Object(held) if rich => (
                match held.get("text") {
                    Some(Value::String(text)) => Some(text),
                    _ => None,
                },
                held.get("marks"),
            ),
            _ => (None, None),
        };
        doc.text = text.map_or_else(Vec::new, |text| text.chars().collect());
        doc.marks = vec![Marks::new(); doc.text.len()];
        let Some(Value::Array(marks)) = marks else {
            return doc;
        };
        for mark in marks {
            let Value::Object(mark) = mark else {
                continue;
            };
            let (Some(Value::Float64(from)), Some(Value::Float64(to)), Some(Value::String(key))) =
                (mark.get("from"), mark.get("to"), mark.get("key"))
            else {
                continue;
            };
            let key = if key == "b" { "b" } else { "c" };
            let value = mark.get("value").cloned().unwrap_or(Value::Null);
            let encoded = value.encode();
            doc.values.insert(encoded.clone(), value);
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a mark's offsets"
            )]
            let (from, to) = (*from as usize, (*to as usize).min(doc.text.len()));
            for held in doc.marks.iter_mut().take(to).skip(from) {
                held.insert(key, encoded.clone());
            }
        }
        doc
    }

    fn value(&self, rich: bool) -> Value {
        let text: String = self.text.iter().collect();
        if !rich {
            return Value::String(text);
        }
        let mut marks = Vec::new();
        for key in ["b", "c"] {
            let mut at = 0;
            while at < self.text.len() {
                let Some(held) = self.marks[at].get(key) else {
                    at += 1;
                    continue;
                };
                let mut past = at + 1;
                while past < self.text.len() && self.marks[past].get(key) == Some(held) {
                    past += 1;
                }
                let mut mark = Object::with_capacity(4);
                mark.insert("from", Value::Float64(offset(at)));
                mark.insert("key", Value::String(key.to_owned()));
                mark.insert("to", Value::Float64(offset(past)));
                mark.insert(
                    "value",
                    self.values.get(held).cloned().unwrap_or(Value::Null),
                );
                marks.push(Value::Object(mark));
                at = past;
            }
        }
        let mut out = Object::with_capacity(2);
        out.insert("marks", Value::Array(marks));
        out.insert("text", Value::String(text));
        Value::Object(out)
    }

    fn insert(&mut self, at: usize, nth: usize, carried: bool) {
        let marks = if carried && at > 0 {
            self.marks[at - 1].clone()
        } else {
            Marks::new()
        };
        self.text.insert(at, glyph(nth % 20_000));
        self.marks.insert(at, marks);
    }

    fn delete(&mut self, draw: &mut Draw, most: usize) {
        let at = draw.below(self.text.len());
        let len = (1 + draw.below(most)).min(self.text.len() - at);
        self.text.drain(at..at + len);
        self.marks.drain(at..at + len);
    }

    fn mark(&mut self, draw: &mut Draw, most: usize, values: &[Option<Value>]) {
        let at = draw.below(self.text.len());
        let len = (1 + draw.below(most)).min(self.text.len() - at);
        let key = if draw.chance(50) { "b" } else { "c" };
        let value = &values[draw.below(values.len())];
        for held in &mut self.marks[at..at + len] {
            match value {
                None => {
                    held.remove(key);
                }
                Some(value) => {
                    let encoded = value.encode();
                    self.values.insert(encoded.clone(), value.clone());
                    held.insert(key, encoded);
                }
            }
        }
    }
}

fn offset(at: usize) -> f64 {
    f64::from(u32::try_from(at).unwrap_or(u32::MAX))
}

struct Device {
    writer: Writer,
    counter: u64,
    clock: u64,
    fold: Fold,
    delivered: usize,
    cursor: usize,
    stamp: u64,
    start: usize,
    back: bool,
}

fn adversarial(seed: u64, n: usize, writers: usize, rich: bool) -> Result<Vec<Row>, Fail> {
    let kind = if rich { Kind::Rich } else { Kind::Text };
    let mut draw = Draw(seed);
    let mut devices: Vec<Device> = (0..writers)
        .map(|at| Device {
            writer: Writer([u8::try_from(at + 1).unwrap_or(u8::MAX); sequence::WRITER]),
            counter: 0,
            clock: 0,
            fold: Fold::new(kind.clone(), Fold::TOP),
            delivered: 0,
            cursor: 0,
            stamp: 0,
            start: if at + 2 >= writers {
                n / 2 + draw.below(n / 4)
            } else {
                0
            },
            back: false,
        })
        .collect();
    let values = [
        None,
        Some(Value::Boolean(true)),
        Some(Value::String("red".to_owned())),
        Some(Value::String("blue".to_owned())),
    ];
    let (mut log, mut next) = (Vec::<Row>::new(), 0);
    for _ in 0..n * 20 {
        if log.len() >= n {
            break;
        }
        let device = &mut devices[draw.below(writers)];
        if log.len() < device.start {
            continue;
        }
        let to = if draw.chance(50) {
            device.delivered + draw.below(log.len() - device.delivered + 1)
        } else {
            log.len()
        };
        for row in &log[device.delivered..to] {
            if row.writer != device.writer {
                device.fold.apply(row)?;
            }
            device.stamp = device.stamp.max(row.stamp);
        }
        device.delivered = to;
        let mut doc = Doc::read(&device.fold.value(None)?, rich);
        let len = doc.text.len();
        if device.cursor > len || draw.chance(15) {
            device.cursor = draw.below(len + 1);
            device.back = draw.chance(30);
        }
        let roll = draw.below(100);
        if roll < 40 || len < 4 {
            doc.insert(device.cursor, next, true);
            next += 1;
            if !device.back {
                device.cursor += 1;
            }
        } else if roll < 55 {
            for _ in 0..=draw.below(6) {
                doc.insert(device.cursor, next, false);
                next += 1;
                device.cursor += 1;
            }
        } else if roll < 75 || !rich {
            doc.delete(&mut draw, 12);
        } else {
            doc.mark(&mut draw, 20, &values);
        }
        let frontier = device.fold.frontier();
        let stamp = device.stamp + 1 + draw.below(3) as u64;
        device.counter += 1;
        let ops = device.fold.write(
            None,
            (&device.writer, device.counter),
            (&device.writer, device.clock),
            &doc.value(rich),
        )?;
        device.clock += ops.iter().map(Op::minted).sum::<u64>();
        device.fold.settle(&device.writer, device.counter, stamp)?;
        device.stamp = stamp;
        log.push(Row {
            writer: device.writer,
            counter: device.counter,
            stamp,
            frontier,
            ops,
        });
    }
    Ok(log)
}

#[derive(Default)]
struct Tally {
    cuts: u64,
    parted: u64,
    refused: u64,
    renders: u64,
    misrendered: u64,
    lost: u64,
    reseeded: u64,
    late: u64,
    sunk: u64,
    below: u64,
}

fn names(frontier: &Frontier, floor: &Frontier) -> bool {
    floor
        .entries()
        .iter()
        .all(|(writer, counter)| frontier.get(writer) >= *counter)
}

fn tail(
    mut fold: Fold,
    rows: &[Row],
    (renders, whole): (&[Option<Vec<u8>>], &[u8]),
    mut floor: Frontier,
    reseed: Option<&Kind>,
    tally: &mut Tally,
) -> Result<bool, Fail> {
    let middle = rows.len() / 2;
    for (at, row) in rows.iter().enumerate() {
        if let Some(kind) = reseed.filter(|_| at == middle && at > 0) {
            floor = fold.frontier();
            fold = Fold::decode(kind.clone(), Fold::TOP, &fold.encode()?)?;
            tally.reseeded += 1;
        }
        if fold.apply(row).is_err() {
            tally.refused += 1;
            return Ok(false);
        }
    }
    let (misrendered, lost) = (tally.misrendered, tally.lost);
    for (row, render) in rows.iter().zip(renders) {
        match fold.value(Some(&row.frontier)) {
            Ok(value) => {
                tally.renders += 1;
                if render.as_deref() != Some(value.encode().as_slice()) {
                    tally.misrendered += 1;
                }
            }
            Err(_) if names(&row.frontier, &floor) => tally.lost += 1,
            Err(_) => tally.below += 1,
        }
    }
    Ok(fold.encode()? == whole && tally.misrendered == misrendered && tally.lost == lost)
}

#[derive(Default)]
struct Pending {
    runs: u64,
    steps: u64,
    parted: u64,
    errors: u64,
    both: u64,
}

impl Pending {
    fn agreed(&mut self, one: bool, other: bool) -> bool {
        match (one, other) {
            (true, true) => true,
            (false, false) => {
                self.both += 1;
                true
            }
            _ => {
                self.parted += 1;
                false
            }
        }
    }
}

fn pending(
    kind: &Kind,
    rich: bool,
    log: &[Row],
    cut: usize,
    out: &mut Pending,
) -> Result<(), Fail> {
    let mut whole = replay(kind, &log[..cut])?;
    let mut seeded = Fold::decode(kind.clone(), Fold::TOP, &whole.encode()?)?;
    let mut draw = Draw(cut as u64 * 31 + u64::from(rich));
    let writer = Writer([99; sequence::WRITER]);
    let (mut counter, mut clock, mut next) = (0, 0, 500_000);
    let mut held = VecDeque::new();
    let values = [
        None,
        Some(Value::String("red".to_owned())),
        Some(Value::String("green".to_owned())),
    ];
    out.runs += 1;
    for row in &log[cut..] {
        if draw.chance(30) {
            let value = whole.value(None)?;
            if seeded.value(None)? != value {
                out.parted += 1;
                return Ok(());
            }
            let mut doc = Doc::read(&value, rich);
            if !doc.text.is_empty() {
                let roll = draw.below(100);
                if roll < 45 || doc.text.len() < 3 {
                    let at = draw.below(doc.text.len() + 1);
                    for _ in 0..=draw.below(3) {
                        doc.insert(at, next, false);
                        next += 1;
                    }
                } else if roll < 75 || !rich {
                    doc.delete(&mut draw, 10);
                } else {
                    doc.mark(&mut draw, 15, &values);
                }
                counter += 1;
                let written = doc.value(rich);
                match (
                    whole.write(None, (&writer, counter), (&writer, clock), &written),
                    seeded.write(None, (&writer, counter), (&writer, clock), &written),
                ) {
                    (Ok(one), Ok(other)) if one == other => {
                        clock += one.iter().map(Op::minted).sum::<u64>();
                        held.push_back(counter);
                    }
                    (Err(_), Err(_)) => {
                        counter -= 1;
                        out.both += 1;
                    }
                    _ => {
                        out.parted += 1;
                        return Ok(());
                    }
                }
            }
        }
        if draw.chance(25) {
            if let Some(settled) = held.pop_front() {
                let stamp = row.stamp.saturating_sub(draw.below(4) as u64);
                let one = whole.settle(&writer, settled, stamp).is_ok();
                if !out.agreed(one, seeded.settle(&writer, settled, stamp).is_ok()) {
                    return Ok(());
                }
            }
        }
        match (whole.apply(row).is_ok(), seeded.apply(row).is_ok()) {
            (true, true) => {}
            (false, false) => {
                out.errors += 1;
                return Ok(());
            }
            _ => {
                out.parted += 1;
                return Ok(());
            }
        }
        out.steps += 1;
        if whole.value(None)? != seeded.value(None)? {
            out.parted += 1;
            return Ok(());
        }
    }
    let last = log.last().map_or(1, |row| row.stamp) + 1;
    while let Some(settled) = held.pop_front() {
        let (one, other) = (
            whole.settle(&writer, settled, last),
            seeded.settle(&writer, settled, last),
        );
        if !out.agreed(one.is_ok(), other.is_ok()) {
            return Ok(());
        }
    }
    if whole.encode()? != seeded.encode()? {
        out.parted += 1;
    }
    Ok(())
}

fn trace(kind: &str, log: &[Row], every: usize) -> Result<Json, Fail> {
    let named = if kind == "rich" {
        Kind::Rich
    } else {
        Kind::Text
    };
    let mut writers: Vec<Writer> = Vec::new();
    let mut index = |writer: &Writer| {
        writers
            .iter()
            .position(|held| held == writer)
            .unwrap_or_else(|| {
                writers.push(*writer);
                writers.len() - 1
            })
    };
    let mut frontier = |frontier: &Frontier| -> Json {
        Json::Array(
            frontier
                .entries()
                .iter()
                .map(|(writer, counter)| json!([index(writer), counter]))
                .collect(),
        )
    };
    let mut prefix = Fold::new(named, Fold::TOP);
    let mut events = Vec::new();
    for (at, row) in log.iter().enumerate() {
        prefix.apply(row)?;
        events.push(json!(["apply", 0, at]));
        if (at + 1) % every != 0 || at + 1 == log.len() {
            continue;
        }
        events.push(json!(["encode", 0]));
        events.push(json!(["renew", 1, hex(&prefix.encode()?)]));
        for (later, row) in log.iter().enumerate().skip(at + 1) {
            events.push(json!(["apply", 1, later]));
            events.push(json!(["value", 1, frontier(&row.frontier)]));
        }
        events.push(json!(["encode", 1]));
    }
    Ok(json!({
        "writers": writers.iter().map(|writer| hex(&writer.0)).collect::<Vec<_>>(),
        "rows": log.iter().map(|row| hex(&row.encode())).collect::<Vec<_>>(),
        "folds": 2,
        "kinds": [kind, kind],
        "events": events,
    }))
}

fn cuts(
    kind: &Kind,
    log: &[Row],
    (renders, bytes): (&[Option<Vec<u8>>], &[u8]),
    (viewed, control, device): (&mut Tally, &mut Tally, &mut Pending),
) -> Result<(), Fail> {
    let rich = matches!(kind, Kind::Rich);
    let mut prefix = Fold::new(kind.clone(), Fold::TOP);
    let mut ground = 0;
    for cut in 1..log.len() {
        prefix.apply(&log[cut - 1])?;
        ground = ground.max(log[cut - 1].stamp);
        let floor = prefix.frontier();
        viewed.late += log[cut..]
            .iter()
            .filter(|row| {
                floor.entries().iter().any(|(writer, counter)| {
                    *writer != row.writer && row.frontier.get(writer) < *counter
                })
            })
            .count() as u64;
        viewed.sunk += log[cut..].iter().filter(|row| row.stamp <= ground).count() as u64;
        let rest = (&renders[cut..], bytes);
        let seeded = prefix.encode()?;
        viewed.cuts += 1;
        let mut held = true;
        for reseed in [None, Some(kind)] {
            let fold = Fold::decode(kind.clone(), Fold::TOP, &seeded)?;
            held &= tail(fold, &log[cut..], rest, floor.clone(), reseed, viewed)?;
        }
        viewed.parted += u64::from(!held);
        control.cuts += 1;
        let fold = Fold::decode_plain(kind.clone(), Fold::TOP, &prefix.encode_plain()?)?;
        let held = tail(fold, &log[cut..], rest, floor, None, control)?;
        control.parted += u64::from(!held);
        if cut % 5 == 1 {
            pending(kind, rich, log, cut, device)?;
        }
    }
    Ok(())
}

fn gate(args: &[String]) -> Result<bool, Fail> {
    let (seeds, n, dir): (u64, usize, Option<&String>) = match args {
        [seeds, n, rest @ ..] => (seeds.parse()?, n.parse()?, rest.first()),
        _ => return Err("seed gate <seeds> <n> [<dir>]".into()),
    };
    let (mut viewed, mut control, mut device) =
        (Tally::default(), Tally::default(), Pending::default());
    for seed in 0..seeds {
        for rich in [false, true] {
            let kind = if rich { Kind::Rich } else { Kind::Text };
            let log = adversarial(seed * 7_919 + 13, n, 7, rich)?;
            let mut whole = replay(&kind, &log)?;
            let bytes = whole.encode()?;
            let renders = log
                .iter()
                .map(|row| {
                    whole
                        .value(Some(&row.frontier))
                        .ok()
                        .map(|value| value.encode())
                })
                .collect::<Vec<_>>();
            cuts(
                &kind,
                &log,
                (&renders, &bytes),
                (&mut viewed, &mut control, &mut device),
            )?;
            if let (Some(dir), true) = (dir, seed == 0) {
                let name = if rich { "rich" } else { "text" };
                let path = format!("{dir}/seed-{name}.json");
                std::fs::write(
                    &path,
                    trace(name, &log[..log.len().min(120)], 10)?.to_string(),
                )?;
                println!("{{\"trace\":\"{path}\"}}");
            }
        }
    }
    let held = viewed.parted == 0
        && viewed.refused == 0
        && viewed.misrendered == 0
        && viewed.lost == 0
        && control.parted > 0
        && viewed.late > 0
        && viewed.sunk > 0
        && viewed.reseeded > 0
        && viewed.renders > 0
        && device.parted == 0
        && device.errors == 0;
    println!(
        "{}",
        json!({
            "gate": "seed",
            "held": held,
            "cuts": viewed.cuts,
            "parted": viewed.parted,
            "refused": viewed.refused,
            "renders": viewed.renders,
            "misrendered": viewed.misrendered,
            "lost": viewed.lost,
            "reseeded": viewed.reseeded,
            "late": viewed.late,
            "sunk": viewed.sunk,
            "below": viewed.below,
            "control": {
                "cuts": control.cuts,
                "parted": control.parted,
                "refused": control.refused,
                "renders": control.renders,
                "misrendered": control.misrendered,
                "lost": control.lost,
                "below": control.below,
            },
            "pending": {
                "runs": device.runs,
                "steps": device.steps,
                "parted": device.parted,
                "errors": device.errors,
                "bothRefused": device.both,
            },
        })
    );
    Ok(held)
}

pub(crate) fn run(args: &[String]) -> Result<(), String> {
    let result = match args.split_first() {
        Some((command, rest)) if command == "bytes" => bytes(rest),
        Some((command, rest)) if command == "install" => install(rest),
        Some((command, [])) if command == "nested" => nested(),
        Some((command, rest)) if command == "gate" => gate(rest),
        _ => Err(
            "usage: bench merge seed bytes [stamped <offset> <dir>] <log>... | install <n>... | gate <seeds> <n> [<dir>] | nested"
                .into(),
        ),
    };
    match result {
        Ok(true) => Ok(()),
        Ok(false) => Err("a seed parts from its fold".to_owned()),
        Err(error) => Err(error.to_string()),
    }
}
