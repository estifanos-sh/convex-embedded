//! A text's seed as a view (docs/spec/fields/merge.yaml, Seed), measured and held to its law
//! (`packages/embedded/bench/run.ts --race merge`):
//!
//! - `seed bytes [stamped <offset> <dir>] <log>...` folds each log (`kind` and `row <hex>` lines)
//!   and counts its seed in round 3's codec (live text and value marks) and in the view, with its
//!   counter runs, mark stretches and distinct marks; `stamped` first raises every stamp by
//!   `offset` and writes the raised log to `dir`;
//! - `seed install <n>...` types `n` keys after a pasted base, forward and fragmented, and counts
//!   the seed's bytes, its install and the rows it holds against round 3's seed and a replay;
//! - `seed nested` writes 1,000 texts of 20 glyphs, then five glyphs into the middle of each in a
//!   write of its own, once as a list of texts and once as one text, and counts each seed against
//!   round 3's (docs/spec/fields/log.yaml, Sown: a nested text keeps the floor).
use sequence::fold::{Fold, Op, Row};
use sequence::{Kind, Writer};
use value::{Object, Value};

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

fn unhex(text: &str) -> Result<Vec<u8>, Fail> {
    (0..text.len() / 2)
        .map(|at| Ok(u8::from_str_radix(&text[2 * at..2 * at + 2], 16)?))
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from_digit(u32::from(byte >> 4), 16).unwrap_or('0'));
        out.push(char::from_digit(u32::from(byte & 15), 16).unwrap_or('0'));
    }
    out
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
        let [runs, stretches, marks] = fold.sown();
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
            let [runs, ..] = log.sown();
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
        let [runs, ..] = fold.sown();
        println!(
            "{{\"case\":\"{name}\",\"glyphs\":{},\"runs\":{runs},\"round3\":{},\"seed\":{}}}",
            bodies.iter().map(Vec::len).sum::<usize>(),
            fold.encode_plain()?.len(),
            fold.encode()?.len(),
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

pub(crate) fn run(args: &[String]) -> Result<(), String> {
    let result = match args.split_first() {
        Some((command, rest)) if command == "bytes" => bytes(rest),
        Some((command, rest)) if command == "install" => install(rest),
        Some((command, [])) if command == "nested" => nested(),
        _ => Err(
            "usage: bench merge seed bytes [stamped <offset> <dir>] <log>... | install <n>... | nested"
                .into(),
        ),
    };
    match result {
        Ok(true) => Ok(()),
        Ok(false) => Err("a seed parts from its fold".to_owned()),
        Err(error) => Err(error.to_string()),
    }
}
