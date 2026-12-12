//! The engine's cost laws on the old fold (`sequence::fold`), which runs rich text and lists and
//! trees of objects with declared fields: each operation counted at `n` and `10n` in the
//! allocator's blocks and bytes and the fold's own work (`Work`, every counter summed), and
//! printed as the `gate` lines `run.ts --race scale` reads.
//!
//! - `keys` (12): a keystroke into a rich text 20,000 long holding a stretch of five under each of
//!   `n` keys, typed where no stretch meets it: flat.
//! - `rich` (13): the write law's compile of a keystroke into a rich text `n` long holding 100
//!   marks over three keys, a character in the middle and every mark past it moved along: flat in
//!   allocations, as no mark map is built a character.
//! - `scans` (19): a list of `n` maps each holding a count, one item's count changed: the record's
//!   placement and its settle, each flat. The same change written as the whole value is a report,
//!   the write law's floor (docs/spec/fields/kinds.yaml, Diff).
//! - `chains` (G9): a text 1,000 long with a chain of 1,000 and 10,000 deleted runs after one
//!   char, each placed and deleted by a record of its own: a keystroke placed after that char,
//!   flat in the chain's length.
//! - `overlaps` (M1): `n` stretches under `n` keys over a rich text `2n` long, each overlapping
//!   every other, assigned one record each: within `n log n`.
//! - `reopened` (M2): that text encoded, decoded and typed into at rank `n`, inside every stretch:
//!   within `n log n`.
//! - `mark` (Q10): a mark whose value is `n` and `10n` bytes: what its record allocates and peaks
//!   at more for the larger value is at most twice the encoding's growth, in as many allocations.
//! - `appends` (G19): one map placed at the end of a list of 99 and of 8,191 maps each holding a
//!   count: flat.
//! - `purged` (Q6): a rich text whose `n` records each deleted a char and marked a stretch under a
//!   key of their own, and a list of `n` maps each placed by a record, all purged, then one more
//!   such record purged: flat in `n`, as a purge touches what its newly covered rows wrote.
//! - `lagging` (Q11): a rich text `n` long typed one key a record, seeded, then marked by 50
//!   records whose frontier names its writer one counter short: flat, as a mark finds the scalars
//!   its frontier misses by counter arithmetic within each seeded run.
//! - `links` (Q12): `n` marks under one key, each over a stretch of its own with a value of its
//!   own, each record purged: within `n log n`, as a purge sweeps only the kept marks a new one
//!   meets.
//! - `pending` (Q13): `n` records each marking a stretch, held, then a purge that covers none of
//!   them: flat, as a purge reads only the marks it has not met.
//! - `gap` (Seat): a text `ab`, then the records of 100 and 1,000 writers each inserting a char
//!   between `a` and `b` knowing only `ab`, received one at a time: flat, as a seat finds the first
//!   sibling of larger id by its id instead of ranking every sibling. `fold laws gap` runs it
//!   alone.
//! - `stale` (Pass): the same room, each writer authoring at the frontier naming `ab` alone: the
//!   places passed per unknown sibling, flat. Its lens's exclusions and searches an author, and a
//!   fresh keystroke's searches after it, are reported: a fold journals what it changes and no
//!   lens reads the journal until its writer authors again. `fold laws stale` runs it alone.
#![expect(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "a measurement harness: its ranks, sizes and counts stay far below 2^32"
)]

use sequence::fold::{Fold, Frontier, Op, Row, Work};
use sequence::{Change, Edit, Id, Kind, Step, Writer};
use serde_json::json;
use value::{Object, Value};

use super::{Fail, counters, key, less, shifted};
use crate::HEAP;

/// What an operation cost: the allocator's blocks and bytes, its peak, and the fold's work.
#[derive(Clone, Copy, Default)]
struct Cost {
    blocks: u64,
    bytes: u64,
    peak: u64,
    work: u64,
}

impl Cost {
    fn add(&mut self, usage: &heap::Usage, before: &Work, after: &Work) {
        self.blocks += usage.blocks;
        self.bytes += usage.allocated;
        self.peak = self.peak.max(usage.peak);
        self.work += counters(&less(after, before)).iter().sum::<u64>();
    }

    const fn per(self, ops: u64) -> Self {
        let ops = if ops == 0 { 1 } else { ops };
        Self {
            blocks: self.blocks / ops,
            bytes: self.bytes / ops,
            peak: self.peak,
            work: self.work / ops,
        }
    }
}

/// One writer's records on one fold, each settled as the sequencer settles it.
struct Typist {
    fold: Fold,
    writer: Writer,
    counter: u64,
    clock: u64,
}

impl Typist {
    fn new(kind: Kind) -> Self {
        Self {
            fold: Fold::new(kind, Fold::TOP),
            writer: Writer::replica("fold laws"),
            counter: 0,
            clock: 0,
        }
    }

    /// The id the writer's next minted scalar or item takes, `at` past it.
    const fn next(&self, at: u64) -> Id {
        Id {
            writer: self.writer,
            clock: self.clock + at,
        }
    }

    /// One record of `edits`, placed and settled: what each cost.
    fn record(&mut self, edits: &[Edit]) -> Result<(Cost, Cost), Fail> {
        self.counter += 1;
        let (writer, counter, clock) = (self.writer, self.counter, self.clock);
        let (mut placed, mut settled) = (Cost::default(), Cost::default());
        let start = self.fold.work;
        let (usage, ops) = HEAP.measure(|| {
            self.fold
                .author(None, (&writer, counter), (&writer, clock), edits)
        });
        let ops = ops.map_err(|error| error.to_string())?;
        placed.add(&usage, &start, &self.fold.work);
        self.clock += ops.iter().map(Op::minted).sum::<u64>();
        let start = self.fold.work;
        let (usage, done) = HEAP.measure(|| self.fold.settle(&writer, counter, counter));
        done.map_err(|error| error.to_string())?;
        settled.add(&usage, &start, &self.fold.work);
        Ok((placed, settled))
    }

    /// One record of `edits` at `frontier`, placed and held: what it cost.
    fn held(&mut self, frontier: Option<&Frontier>, edits: &[Edit]) -> Result<Cost, Fail> {
        self.counter += 1;
        let (writer, counter, clock) = (self.writer, self.counter, self.clock);
        let start = self.fold.work;
        let (usage, ops) = HEAP.measure(|| {
            self.fold
                .author(frontier, (&writer, counter), (&writer, clock), edits)
        });
        let ops = ops.map_err(|error| error.to_string())?;
        let mut cost = Cost::default();
        cost.add(&usage, &start, &self.fold.work);
        self.clock += ops.iter().map(Op::minted).sum::<u64>();
        Ok(cost)
    }

    /// One record of `edits`, its placement and settle summed.
    fn put(&mut self, edits: &[Edit]) -> Result<Cost, Fail> {
        let (mut placed, settled) = self.record(edits)?;
        placed.blocks += settled.blocks;
        placed.bytes += settled.bytes;
        placed.peak = placed.peak.max(settled.peak);
        placed.work += settled.work;
        Ok(placed)
    }
}

fn root(change: Change) -> Vec<Edit> {
    vec![Edit {
        path: Vec::new(),
        change,
    }]
}

fn insert(rank: u64, text: &str) -> Vec<Edit> {
    root(Change::Insert {
        rank: rank as u32,
        text: text.to_owned(),
    })
}

fn mark(from: u64, to: u64, key: &str, value: Value) -> Vec<Edit> {
    root(Change::Mark {
        from: from as u32,
        to: to as u32,
        key: key.to_owned(),
        value: Some(value),
        covers: Vec::new(),
    })
}

/// A rich text of `size` characters, one record.
fn rich_text(size: u64) -> Result<Typist, Fail> {
    let mut typist = Typist::new(Kind::Rich);
    typist.put(&insert(0, &"a".repeat(size as usize)))?;
    Ok(typist)
}

/// The mean of 200 keystrokes over the second half of a rich text 20,000 long holding a stretch
/// of five under each of `n` keys over its first half.
fn keys(n: u64) -> Result<Cost, Fail> {
    const SIZE: u64 = 20_000;
    let mut typist = rich_text(SIZE)?;
    for key in 0..n {
        let from = (key * 7_919) % (SIZE / 2 - 5);
        typist.put(&mark(
            from,
            from + 5,
            &format!("k{key}"),
            Value::Boolean(true),
        ))?;
    }
    let mut total = Cost::default();
    for at in 0..200u64 {
        let cost = typist.put(&insert(SIZE / 2 + (at * 104_729) % (SIZE / 2), "k"))?;
        total.blocks += cost.blocks;
        total.bytes += cost.bytes;
        total.work += cost.work;
    }
    Ok(total.per(200))
}

/// The compile and placement of one character written in the middle of a rich text `n` long
/// holding 100 marks over three keys.
fn rich(n: u64) -> Result<Cost, Fail> {
    let mut typist = rich_text(n)?;
    for at in 0..100u64 {
        let from = (at * 7_919) % (n - 5);
        let key = ["b", "i", "u"][(at % 3) as usize];
        typist.put(&mark(from, from + 3, key, Value::Boolean(true)))?;
    }
    let held = typist.fold.value(None).map_err(|error| error.to_string())?;
    let caret = (n / 2) as usize;
    let mut text: Vec<char> = n_chars(&held);
    text.insert(caret, 'k');
    let mut written = Object::with_capacity(2);
    let marks = held
        .get("marks")
        .cloned()
        .unwrap_or(Value::Array(Vec::new()));
    written.insert("marks", shifted(&marks, caret));
    written.insert("text", Value::String(text.into_iter().collect()));
    let written = Value::Object(written);
    typist.counter += 1;
    let (writer, counter, clock) = (typist.writer, typist.counter, typist.clock);
    let start = typist.fold.work;
    let (usage, ops) = HEAP.measure(|| {
        typist
            .fold
            .write(None, (&writer, counter), (&writer, clock), &written)
    });
    ops.map_err(|error| error.to_string())?;
    let mut cost = Cost::default();
    cost.add(&usage, &start, &typist.fold.work);
    Ok(cost)
}

fn n_chars(held: &Value) -> Vec<char> {
    match held.get("text") {
        Some(Value::String(text)) => text.chars().collect(),
        _ => Vec::new(),
    }
}

fn counted(at: u64) -> Value {
    Value::Object(Object::from([("n", Value::Float64(at as f64))]))
}

fn counts() -> Kind {
    Kind::List(Box::new(Kind::Map(vec![("n".to_owned(), Kind::Count)])))
}

/// A list of `n` maps each holding a count, each placed by a record of its own, then one item's
/// count changed by a record: its placement, its settle, and the same change written whole.
fn scans(n: u64) -> Result<(Cost, Cost, Cost), Fail> {
    let mut typist = Typist::new(counts());
    let mut ids = Vec::with_capacity(n as usize);
    for at in 0..n {
        ids.push(typist.next(0));
        typist.put(&root(Change::Place {
            parent: None,
            rank: at as u32,
            values: vec![counted(1)],
        }))?;
    }
    let item = ids.get((n / 2) as usize).copied().ok_or("an item")?;
    let (placed, settled) = typist.record(&[Edit {
        path: vec![Step::Item(item), Step::Key("n".to_owned())],
        change: Change::Count { delta: 1 },
    }])?;
    let mut written = typist.fold.value(None).map_err(|error| error.to_string())?;
    if let Value::Array(items) = &mut written
        && let Some(slot) = items.get_mut((n / 2) as usize)
    {
        *slot = counted(3);
    }
    typist.counter += 1;
    let (writer, counter, clock) = (typist.writer, typist.counter, typist.clock);
    let start = typist.fold.work;
    let (usage, ops) = HEAP.measure(|| {
        typist
            .fold
            .write(None, (&writer, counter), (&writer, clock), &written)
    });
    ops.map_err(|error| error.to_string())?;
    let mut whole = Cost::default();
    whole.add(&usage, &start, &typist.fold.work);
    Ok((placed, settled, whole))
}

/// A text 1,000 long with `len` runs after its 500th char, each placed and then deleted by a
/// record of its own: a keystroke placed after that char.
fn chains(len: u64) -> Result<Cost, Fail> {
    let mut typist = Typist::new(Kind::Text);
    typist.put(&insert(0, &"a".repeat(1_000)))?;
    for _ in 0..len {
        typist.put(&insert(500, "x"))?;
        typist.put(&root(Change::Delete { rank: 500, len: 1 }))?;
    }
    typist.put(&insert(500, "k"))
}

/// A text `ab` settled, then a room of `n` writers each inserting one char between `a` and `b` on
/// that frontier alone, so every insert is concurrent with every other in one gap
/// (docs/spec/fields/conflicts.yaml, Seat): a fold receiving their records settled, one at a time,
/// an insert's cost.
fn gap(n: u64) -> Result<Cost, Fail> {
    let mut typist = Typist::new(Kind::Text);
    typist.put(&insert(0, "ab"))?;
    let frontier = Frontier::new(vec![(typist.writer, typist.counter)]);
    let mut total = Cost::default();
    for at in 0..n {
        let writer = Writer::replica(&format!("gap {at}"));
        let mut own = Typist::new(Kind::Text);
        own.put(&insert(0, "ab"))?;
        let ops = own
            .fold
            .author(None, (&writer, 1), (&writer, 0), &insert(1, "x"))
            .map_err(|error| error.to_string())?;
        let row = Row {
            writer,
            counter: 1,
            stamp: at + 2,
            frontier: frontier.clone(),
            ops,
        };
        let fold = &mut typist.fold;
        let start = fold.work;
        let (usage, done) = HEAP.measure(|| fold.apply(&row));
        done.map_err(|error| error.to_string())?;
        total.add(&usage, &start, &fold.work);
    }
    Ok(total.per(n))
}

/// What the `stale` rows count: the places a stale author passed per unknown sibling, the lens's
/// exclusions and searches an author, and a fresh keystroke's searches after those authors.
struct Stale {
    passed: u64,
    lens: u64,
    fresh: u64,
}

/// A text `ab`, then `n` writers each authoring a char between `a` and `b` at the frontier naming
/// `ab` alone, each settled before the next: every author passes the siblings it did not know
/// (docs/spec/fields/conflicts.yaml, Pass). Then one keystroke knowing every row.
fn stale(n: u64) -> Result<Stale, Fail> {
    let mut typist = Typist::new(Kind::Text);
    typist.put(&insert(0, "ab"))?;
    let frontier = Frontier::new(vec![(typist.writer, typist.counter)]);
    let fold = &mut typist.fold;
    let start = fold.work;
    for at in 0..n {
        let writer = Writer::replica(&format!("stale {at}"));
        fold.author(Some(&frontier), (&writer, 1), (&writer, 0), &insert(1, "x"))
            .map_err(|error| error.to_string())?;
        fold.settle(&writer, 1, at + 2)
            .map_err(|error| error.to_string())?;
    }
    let spent = less(&fold.work, &start);
    let unknown = (n * (n - 1) / 2).max(1);
    let start = fold.work;
    let writer = typist.writer;
    fold.author(None, (&writer, 2), (&writer, 2), &insert(0, "k"))
        .map_err(|error| error.to_string())?;
    fold.settle(&writer, 2, n + 2)
        .map_err(|error| error.to_string())?;
    Ok(Stale {
        passed: spent.passed.div_ceil(unknown),
        lens: (spent.excluded + spent.sought) / n,
        fresh: less(&fold.work, &start).sought,
    })
}

fn stale_lines() -> Result<Vec<String>, Fail> {
    let (small, large) = (stale(100)?, stale(1_000)?);
    println!(
        "{}",
        json!({
            "report": "fold stale lens",
            "n": 100,
            "m": 1_000,
            "exclusions and searches an author": [small.lens, large.lens],
            "a fresh keystroke's searches": [small.fresh, large.fresh],
        })
    );
    Ok(vec![crate::scale::gate(
        "Pass",
        "fold stale gap",
        "passed an unknown sibling",
        (100, 1_000),
        (small.passed, large.passed),
        "<= 2x",
        large.passed <= 2 * small.passed.max(1),
    )])
}

/// A rich text `2n` long with the stretch of key `k` over ranks `k..k + n`.
fn overlapping(n: u64) -> Result<(Typist, Cost), Fail> {
    let mut typist = rich_text(2 * n)?;
    let mut total = Cost::default();
    for key in 0..n {
        let cost = typist.put(&mark(
            key,
            key + n,
            &format!("k{key}"),
            Value::Boolean(true),
        ))?;
        total.blocks += cost.blocks;
        total.bytes += cost.bytes;
        total.work += cost.work;
        total.peak = total.peak.max(cost.peak);
    }
    Ok((typist, total))
}

fn overlaps(n: u64) -> Result<Cost, Fail> {
    Ok(overlapping(n)?.1)
}

/// `overlaps`' text encoded, decoded and typed into at rank `n`, inside every stretch.
fn reopened(n: u64) -> Result<Cost, Fail> {
    let (typist, _) = overlapping(n)?;
    let seed = typist.fold.encode().map_err(|error| error.to_string())?;
    let (usage, opened) = HEAP.measure(|| Fold::decode(Kind::Rich, Fold::TOP, &seed));
    let fold = opened.map_err(|error| error.to_string())?;
    let mut cost = Cost::default();
    cost.add(&usage, &fold.work, &fold.work);
    let mut opened = Typist { fold, ..typist };
    let typed = opened.put(&insert(n, "k"))?;
    cost.blocks += typed.blocks;
    cost.bytes += typed.bytes;
    cost.peak = cost.peak.max(typed.peak);
    cost.work += typed.work;
    Ok(cost)
}

/// A mark over a rich text 100 long whose value is `n` bytes: its record's cost, and the
/// encoding's size.
fn marked(n: u64) -> Result<(Cost, u64), Fail> {
    let value = Value::Bytes(vec![7; n as usize]);
    let size = value.encode().len() as u64;
    let mut typist = rich_text(100)?;
    Ok((typist.put(&mark(10, 20, "k", value))?, size))
}

/// One map placed at the end of a list of `n` maps each holding a count.
fn appends(n: u64) -> Result<Cost, Fail> {
    let mut typist = Typist::new(counts());
    typist.put(&root(Change::Place {
        parent: None,
        rank: 0,
        values: (0..n).map(counted).collect(),
    }))?;
    typist.put(&root(Change::Place {
        parent: None,
        rank: n as u32,
        values: vec![counted(n)],
    }))
}

/// What a field's value is made of in the retention rows: a list or a tree of 100 maps, or a rich
/// text of 100 chars, whatever the number of records that moved or marked them.
#[derive(Clone, Copy)]
enum Retained {
    List,
    Tree,
    Marks,
    Keys,
    Retracts,
    Churn,
}

/// A field of 100 live items or chars that `n` records each move one item or mark one stretch
/// again, its seed's bytes as the product writes it (nothing purges a seed) and purged at the
/// floor of every settled row.
#[expect(clippy::too_many_lines, reason = "one arm for each shape")]
fn retained(shape: Retained, n: u64) -> Result<(u64, u64, usize), Fail> {
    const LIVE: u64 = 100;
    let mut typist = match shape {
        Retained::Marks => {
            let mut typist = rich_text(LIVE)?;
            for at in 0..n {
                typist.put(&mark(0, 5, "b", Value::Boolean(at % 2 == 0)))?;
            }
            typist
        }
        Retained::Keys => {
            let mut typist = Typist::new(Kind::Map(vec![
                ("c".to_owned(), Kind::Cell),
                ("n".to_owned(), Kind::Count),
            ]));
            for at in 0..n {
                typist.put(&[
                    Edit {
                        path: vec![key("c")],
                        change: Change::Cell {
                            value: Value::Float64(at as f64),
                        },
                    },
                    Edit {
                        path: vec![key("n")],
                        change: Change::Count { delta: 1 },
                    },
                ])?;
            }
            typist
        }
        Retained::Retracts => {
            let mut typist = Typist::new(counts());
            for at in 0..LIVE {
                typist.put(&root(Change::Place {
                    parent: None,
                    rank: at as u32,
                    values: vec![counted(at)],
                }))?;
            }
            for at in 0..n {
                let id = typist.next(0);
                typist.put(&root(Change::Place {
                    parent: None,
                    rank: 0,
                    values: vec![counted(at)],
                }))?;
                typist.put(&root(Change::Retract {
                    parent: None,
                    rank: 0,
                    id,
                }))?;
            }
            typist
        }
        Retained::Churn => {
            let mut typist = rich_text(LIVE)?;
            for _ in 0..n {
                typist.put(&insert(0, "x"))?;
                typist.put(&root(Change::Delete { rank: 0, len: 1 }))?;
            }
            typist
        }
        Retained::List | Retained::Tree => {
            let tree = matches!(shape, Retained::Tree);
            let mut typist = Typist::new(if tree {
                Kind::Tree(Box::new(Kind::Map(Vec::new())))
            } else {
                counts()
            });
            let mut order = std::collections::VecDeque::new();
            for at in 0..LIVE {
                order.push_back(typist.next(0));
                let value = if tree {
                    Value::Object(Object::with_capacity(0))
                } else {
                    counted(at)
                };
                typist.put(&root(Change::Place {
                    parent: None,
                    rank: at as u32,
                    values: vec![value],
                }))?;
            }
            let last = (LIVE - 1) as u32;
            let (first, mover) = (order[0], order[LIVE as usize - 1]);
            for at in 0..n {
                let change = if tree && at % 2 == 0 {
                    Change::Move {
                        from: None,
                        at: last,
                        to: Some(first),
                        rank: 0,
                        id: mover,
                    }
                } else if tree {
                    Change::Move {
                        from: Some(first),
                        at: 0,
                        to: None,
                        rank: last,
                        id: mover,
                    }
                } else {
                    let id = order.pop_front().ok_or("a list of no items")?;
                    order.push_back(id);
                    Change::Move {
                        from: None,
                        at: 0,
                        to: None,
                        rank: last,
                        id,
                    }
                };
                typist.put(&root(change))?;
            }
            typist
        }
    };
    let bytes = |typist: &Typist| -> Result<u64, Fail> {
        Ok(typist
            .fold
            .encode()
            .map_err(|error| error.to_string())?
            .len() as u64)
    };
    let seed = bytes(&typist)?;
    let slots = typist.fold.slots()[0];
    purge(&mut typist);
    Ok((seed, bytes(&typist)?, slots))
}

/// The seed bytes of each shape after 100, 1,000 and 10,000 records over a live value of 100,
/// printed as a size report: the product's seed, and the seed after a purge at the floor of every
/// settled row, and the position slots the fold holds (hidden ones are the tombstones a move left,
/// which stay: docs/spec/fields/merge.yaml, Purged). Size is reported, never gated.
fn retained_report() -> Result<Vec<String>, Fail> {
    const SIZES: [u64; 3] = [100, 1_000, 10_000];
    for (name, shape) in [
        ("list moves", Retained::List),
        ("tree moves", Retained::Tree),
        ("marks", Retained::Marks),
        ("keys", Retained::Keys),
        ("list retracts", Retained::Retracts),
        ("text churn", Retained::Churn),
    ] {
        let mut seeds = Vec::new();
        for n in SIZES {
            seeds.push(retained(shape, n)?);
        }
        println!(
            "{}",
            json!({
                "report": format!("fold retained {name}"),
                "live": 100,
                "records": SIZES,
                "seed bytes": seeds.iter().map(|seed| seed.0).collect::<Vec<_>>(),
                "seed bytes purged": seeds.iter().map(|seed| seed.1).collect::<Vec<_>>(),
                "position slots": seeds.iter().map(|seed| seed.2).collect::<Vec<_>>(),
            })
        );
    }
    Ok(Vec::new())
}

/// A floor at every settled row, the purge it runs.
fn purge(typist: &mut Typist) -> Cost {
    let floor = typist.fold.frontier();
    let start = typist.fold.work;
    let (usage, ()) = HEAP.measure(|| typist.fold.purge(&floor));
    let mut cost = Cost::default();
    cost.add(&usage, &start, &typist.fold.work);
    cost
}

/// A rich text `2n` long, `n` records each deleting its first char and marking its first two
/// under a key of their own, purged: then one more such record under the first key, purged.
fn purged_text(n: u64) -> Result<Cost, Fail> {
    let mut typist = rich_text(2 * n)?;
    let struck = |key: u64| {
        [
            root(Change::Delete { rank: 0, len: 1 }),
            mark(0, 2, &format!("k{key}"), Value::Boolean(true)),
        ]
        .concat()
    };
    for key in 0..n {
        typist.put(&struck(key))?;
    }
    purge(&mut typist);
    typist.put(&struck(0))?;
    Ok(purge(&mut typist))
}

/// A list of `n` maps each placed by a record of its own, purged: then one more, purged.
fn purged_list(n: u64) -> Result<Cost, Fail> {
    let mut typist = Typist::new(counts());
    for at in 0..=n {
        typist.put(&root(Change::Place {
            parent: None,
            rank: at as u32,
            values: vec![counted(at)],
        }))?;
        if at + 1 == n {
            purge(&mut typist);
        }
    }
    Ok(purge(&mut typist))
}

fn summed(total: &mut Cost, cost: Cost) {
    total.blocks += cost.blocks;
    total.bytes += cost.bytes;
    total.work += cost.work;
    total.peak = total.peak.max(cost.peak);
}

/// A rich text `n` long typed one key a record, seeded, then marked over three scalars by each of
/// 50 records whose frontier names the writer one counter short of the seed.
fn lagging(n: u64) -> Result<Cost, Fail> {
    let mut typist = Typist::new(Kind::Rich);
    for at in 0..n {
        typist.put(&insert(at, "a"))?;
    }
    let seed = typist.fold.encode().map_err(|error| error.to_string())?;
    let fold = Fold::decode(Kind::Rich, Fold::TOP, &seed).map_err(|error| error.to_string())?;
    let mut seeded = Typist { fold, ..typist };
    let behind = Frontier::new(vec![(seeded.writer, n - 1)]);
    let mut total = Cost::default();
    for at in 0..50u64 {
        let from = (at * 7_919) % (n - 3);
        let cost = seeded.held(
            Some(&behind),
            &mark(from, from + 3, "b", Value::Boolean(true)),
        )?;
        let (writer, counter) = (seeded.writer, seeded.counter);
        seeded
            .fold
            .settle(&writer, counter, counter)
            .map_err(|error| error.to_string())?;
        summed(&mut total, cost);
    }
    Ok(total.per(50))
}

/// A rich text `2n` long, `n` records each marking a char of its own under one key with a value of
/// its own, each record purged: their total.
fn links(n: u64) -> Result<Cost, Fail> {
    let mut typist = rich_text(2 * n)?;
    let mut total = Cost::default();
    for at in 0..n {
        let from = (at * 7_919) % n * 2;
        let cost = typist.put(&mark(
            from,
            from + 1,
            "link",
            Value::String(format!("l{at}")),
        ))?;
        summed(&mut total, cost);
        summed(&mut total, purge(&mut typist));
    }
    Ok(total)
}

/// A rich text 2,000 long, `n` records each marking a stretch, held: then a purge covering none.
fn pending(n: u64) -> Result<Cost, Fail> {
    let mut typist = rich_text(2_000)?;
    let floor = typist.fold.frontier();
    typist.fold.purge(&floor);
    for at in 0..n {
        let from = (at * 7_919) % 1_990;
        typist.held(
            Some(&floor),
            &mark(from, from + 5, "b", Value::Boolean(true)),
        )?;
    }
    let start = typist.fold.work;
    let (usage, ()) = HEAP.measure(|| typist.fold.purge(&floor));
    let mut cost = Cost::default();
    cost.add(&usage, &start, &typist.fold.work);
    Ok(cost)
}

/// A gate's lines: one for each of `units` counted, each within `times` its count at `n` at `m`.
fn lines(
    item: &str,
    name: &str,
    units: &[&str],
    (n, m): (u64, u64),
    (small, large): (Cost, Cost),
    times: u64,
) -> Vec<String> {
    [
        ("allocations", small.blocks, large.blocks),
        ("bytes allocated", small.bytes, large.bytes),
        ("fold work", small.work, large.work),
    ]
    .into_iter()
    .filter(|(unit, at, at_m)| units.contains(unit) && (*at > 0 || *at_m > 0))
    .map(|(unit, at, at_m)| {
        crate::scale::gate(
            item,
            name,
            unit,
            (n, m),
            (at, at_m),
            &format!("<= {times}x"),
            at_m <= times * at.max(1),
        )
    })
    .collect()
}

fn mark_lines(n: u64) -> Result<Vec<String>, Fail> {
    let ((small, small_size), (large, large_size)) = (marked(n)?, marked(10 * n)?);
    let grown = large_size.saturating_sub(small_size);
    let bound = "<= 2x the encoding's growth";
    Ok(vec![
        crate::scale::gate(
            "Q10",
            "fold mark",
            "bytes allocated",
            (n, 10 * n),
            (small.bytes, large.bytes),
            bound,
            large.bytes.saturating_sub(small.bytes) <= 2 * grown,
        ),
        crate::scale::gate(
            "Q10",
            "fold mark",
            "peak bytes",
            (n, 10 * n),
            (small.peak, large.peak),
            bound,
            large.peak.saturating_sub(small.peak) <= 2 * grown,
        ),
        crate::scale::gate(
            "Q10",
            "fold mark",
            "allocations",
            (n, 10 * n),
            (small.blocks, large.blocks),
            "equal",
            small.blocks == large.blocks,
        ),
    ])
}

const COUNTED: &[&str] = &["allocations", "fold work"];

fn gap_lines() -> Result<Vec<String>, Fail> {
    Ok(lines(
        "Seat",
        "fold gap writers",
        COUNTED,
        (100, 1_000),
        (gap(100)?, gap(1_000)?),
        2,
    ))
}
const ALL: &[&str] = &["allocations", "bytes allocated", "fold work"];

#[expect(clippy::too_many_lines, reason = "one line per gate")]
pub(super) fn run(only: Option<&str>) -> Result<bool, Fail> {
    if let Some(row) = only {
        let out = match row {
            "gap" => gap_lines()?,
            "stale" => stale_lines()?,
            "retained" => retained_report()?,
            _ => return Err(format!("fold laws: no row {row}").into()),
        };
        for line in &out {
            println!("{line}");
        }
        return Ok(out.iter().all(|line| line.ends_with("\"pass\":true}")));
    }
    let ((placed, settled, whole), (placed_m, settled_m, whole_m)) = (scans(600)?, scans(6_000)?);
    println!(
        "{}",
        json!({
            "report": "fold scans whole write",
            "n": 600,
            "m": 6_000,
            "allocations": [whole.blocks, whole_m.blocks],
            "bytes allocated": [whole.bytes, whole_m.bytes],
            "fold work": [whole.work, whole_m.work],
        })
    );
    let out = [
        retained_report()?,
        lines(
            "12",
            "fold keys",
            COUNTED,
            (20, 200),
            (keys(20)?, keys(200)?),
            2,
        ),
        lines(
            "13",
            "fold rich",
            &["allocations"],
            (20_000, 200_000),
            (rich(20_000)?, rich(200_000)?),
            2,
        ),
        lines(
            "19",
            "fold scans placed",
            COUNTED,
            (600, 6_000),
            (placed, placed_m),
            2,
        ),
        lines(
            "19",
            "fold scans settled",
            COUNTED,
            (600, 6_000),
            (settled, settled_m),
            2,
        ),
        gap_lines()?,
        stale_lines()?,
        lines(
            "G9",
            "fold chains",
            COUNTED,
            (1_000, 10_000),
            (chains(1_000)?, chains(10_000)?),
            2,
        ),
        lines(
            "M1",
            "fold overlaps",
            COUNTED,
            (50, 500),
            (overlaps(50)?, overlaps(500)?),
            20,
        ),
        lines(
            "M2",
            "fold reopened",
            COUNTED,
            (50, 500),
            (reopened(50)?, reopened(500)?),
            20,
        ),
        mark_lines(1_000)?,
        lines(
            "Q6",
            "fold purge text",
            ALL,
            (500, 5_000),
            (purged_text(500)?, purged_text(5_000)?),
            2,
        ),
        lines(
            "Q6",
            "fold purge list",
            ALL,
            (500, 5_000),
            (purged_list(500)?, purged_list(5_000)?),
            2,
        ),
        lines(
            "Q11",
            "fold marks lagging",
            COUNTED,
            (1_000, 10_000),
            (lagging(1_000)?, lagging(10_000)?),
            2,
        ),
        lines(
            "Q12",
            "fold purge links",
            COUNTED,
            (1_000, 10_000),
            (links(1_000)?, links(10_000)?),
            14,
        ),
        lines(
            "Q13",
            "fold purge pending",
            COUNTED,
            (100, 1_000),
            (pending(100)?, pending(1_000)?),
            2,
        ),
        lines(
            "G19",
            "fold appends",
            ALL,
            (100, 8_192),
            (appends(99)?, appends(8_191)?),
            2,
        ),
    ]
    .concat();
    let pass = out.iter().all(|line| line.ends_with("\"pass\":true}"));
    for line in out {
        println!("{line}");
    }
    Ok(pass)
}
