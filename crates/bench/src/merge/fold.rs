//! Design D's fold (`sequence::fold`) held to its laws (`packages/embedded/bench/run.ts --race
//! merge`):
//!
//! - `fold gate <steps> <writers>...` runs a history of `steps` events at each writer count:
//!   devices author positional edits at their views and push them in overlapping batches, halved
//!   past a batch's bound, some rejected and some written otherwise by the handler (Head); one
//!   device is offline through the middle of the run, one mints from clock 1, and the field's
//!   item bound refuses what would cross it. It prints one JSON line per history: whether every
//!   causal order of the applied rows folds to one structure, whether the filter at each sampled
//!   frontier equals the fold of exactly that frontier, whether the refused set is the closure of
//!   its roots, whether every device ends on the head, and the work counted per op;
//! - `fold typing <n>` counts typing at a text's and a list's end and front at `n` and `10n`;
//! - `fold trace <seed> <steps> <writers> <out.json>` writes a history's calls on every fold;
//! - `fold replay <trace.json>...` replays them, one line per call; `bench/walker.ts fold replay`
//!   prints the same lines from the TypeScript port.
use std::collections::{BTreeMap, HashMap, VecDeque};

use sequence::fold::{seat, Fold, Form, Frontier, Op, Row, Side, Work, PENDING};
use sequence::{Change, Edit, Id, Kind, Step, Values, Writer};
use serde_json::{json, Value as Json};
use value::{Object, Value};

use super::sim::short;

type Fail = Box<dyn std::error::Error>;

const WRITES: u64 = 64;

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

    fn index(&mut self, len: usize) -> usize {
        usize::try_from(self.below(len as u64)).unwrap_or(0)
    }

    fn rank(&mut self, bound: usize) -> u32 {
        u32::try_from(self.below(bound as u64)).unwrap_or(0)
    }
}

fn schema() -> Kind {
    Kind::Map(vec![
        ("body".to_owned(), Kind::Rich),
        ("ids".to_owned(), Kind::List(Box::new(Kind::Value))),
        (
            "items".to_owned(),
            Kind::List(Box::new(Kind::Map(vec![("n".to_owned(), Kind::Count)]))),
        ),
        ("likes".to_owned(), Kind::Count),
        (
            "nodes".to_owned(),
            Kind::Tree(Box::new(Kind::Map(Vec::new()))),
        ),
        ("state".to_owned(), Kind::Cell),
        ("tags".to_owned(), Kind::Set),
    ])
}

const FIELDS: [&str; 8] = [
    "body", "ids", "items", "likes", "nodes", "state", "tags", "title",
];

const BATCH: u64 = 8;

fn key(name: &str) -> Step {
    Step::Key(name.to_owned())
}

fn word(random: &mut Random) -> String {
    const LETTERS: [char; 6] = ['a', 'b', 'c', 'd', 'e', 'é'];
    (0..=random.below(3))
        .map(|_| LETTERS[random.index(LETTERS.len())])
        .collect()
}

fn ids(value: Option<&Value>) -> Vec<Id> {
    value
        .and_then(Value::as_array)
        .unwrap_or_default()
        .iter()
        .filter_map(|item| item.get("_id").and_then(Value::as_str).and_then(Id::parse))
        .collect()
}

fn nodes(
    value: Option<&Value>,
    parent: Option<Id>,
    out: &mut Vec<(Id, Option<Id>)>,
    children: &mut HashMap<Option<Id>, usize>,
) {
    let held = value.and_then(Value::as_array).unwrap_or_default();
    children.insert(parent, held.len());
    for node in held {
        let Some(id) = node.get("_id").and_then(Value::as_str).and_then(Id::parse) else {
            continue;
        };
        out.push((id, parent));
        nodes(node.get("children"), Some(id), out, children);
    }
}

#[expect(clippy::too_many_lines, reason = "one generator per field")]
fn edit(random: &mut Random, view: &Value, field: &str) -> Option<Edit> {
    let path = vec![key(field)];
    let roll = random.below(100);
    let change = match field {
        "body" => {
            let len = view
                .get("body")
                .and_then(|body| body.get("text"))
                .and_then(Value::as_str)
                .map_or(0, |text| text.chars().count());
            if roll < 50 || len == 0 {
                Change::Insert {
                    rank: random.rank(len + 1),
                    text: word(random),
                }
            } else if roll < 75 {
                let rank = random.index(len);
                Change::Delete {
                    rank: u32::try_from(rank).ok()?,
                    len: 1 + random.rank(3.min(len - rank)),
                }
            } else {
                let from = random.index(len);
                Change::Mark {
                    from: u32::try_from(from).ok()?,
                    to: u32::try_from(from + 1).ok()? + random.rank(4.min(len - from)),
                    key: ["b", "i"][random.index(2)].to_owned(),
                    value: (random.below(4) > 0).then_some(Value::Boolean(true)),
                    covers: Vec::new(),
                }
            }
        }
        "ids" => {
            let len = view
                .get("ids")
                .and_then(Value::as_array)
                .map_or(0, <[_]>::len);
            Change::Place {
                parent: None,
                rank: random.rank(len + 1),
                values: (0..=random.below(2))
                    .map(|at| {
                        if at % 2 == 0 {
                            Value::Float64(f64::from(random.rank(100)))
                        } else {
                            Value::String(word(random))
                        }
                    })
                    .collect(),
            }
        }
        "items" => {
            let held = ids(view.get("items"));
            let len = held.len();
            if roll < 40 || len == 0 {
                let mut fields = Object::new();
                fields.insert("t", Value::String(word(random)));
                Change::Place {
                    parent: None,
                    rank: random.rank(len + 1),
                    values: vec![Value::Object(fields); 1 + random.index(2)],
                }
            } else {
                let at = random.index(len);
                let id = held[at];
                let rank = u32::try_from(at).ok()?;
                if roll < 55 {
                    Change::Retract {
                        parent: None,
                        rank,
                        id,
                    }
                } else if roll < 70 {
                    Change::Move {
                        from: None,
                        at: rank,
                        to: None,
                        rank: random.rank(len),
                        id,
                    }
                } else if roll < 85 {
                    return Some(Edit {
                        path: vec![key(field), Step::Item(id)],
                        change: Change::Assign {
                            key: "t".to_owned(),
                            value: Value::String(word(random)),
                        },
                    });
                } else {
                    return Some(Edit {
                        path: vec![key(field), Step::Item(id), key("n")],
                        change: Change::Count {
                            delta: i64::from(random.rank(5)) - 2,
                        },
                    });
                }
            }
        }
        "nodes" => {
            let mut held = Vec::new();
            let mut children = HashMap::new();
            nodes(view.get("nodes"), None, &mut held, &mut children);
            let parent = |random: &mut Random| match random.index(held.len() + 1) {
                0 => None,
                at => Some(held[at - 1].0),
            };
            if roll < 40 || held.is_empty() {
                let under = parent(random);
                let count = children.get(&under).copied().unwrap_or(0);
                Change::Place {
                    parent: under,
                    rank: random.rank(count + 1),
                    values: vec![Value::Object(Object::new()); 1 + random.index(2)],
                }
            } else {
                let (id, from) = held[random.index(held.len())];
                let at = 0;
                if roll < 60 {
                    Change::Retract {
                        parent: from,
                        rank: at,
                        id,
                    }
                } else {
                    let to = parent(random);
                    let count = children.get(&to).copied().unwrap_or(0);
                    let room = if to == from { count } else { count + 1 };
                    Change::Move {
                        from,
                        at,
                        to,
                        rank: random.rank(room),
                        id,
                    }
                }
            }
        }
        "likes" => Change::Count {
            delta: if roll < 5 {
                (1 << 53) - 1 - i64::from(random.rank(3))
            } else if roll < 10 {
                1 - (1 << 53)
            } else {
                i64::from(random.rank(11)) - 5
            },
        },
        "state" if roll < 25 => Change::Clear,
        "state" => Change::Cell {
            value: Value::Float64(f64::from(random.rank(1000))),
        },
        "tags" => {
            let tag = Value::String(["x", "y", "z", "w"][random.index(4)].to_owned());
            if roll < 65 {
                Change::Add { value: tag }
            } else {
                Change::Remove { value: tag }
            }
        }
        _ if roll < 25 => {
            return Some(Edit {
                path: Vec::new(),
                change: Change::Unset {
                    key: "title".to_owned(),
                },
            })
        }
        _ => {
            return Some(Edit {
                path: Vec::new(),
                change: Change::Assign {
                    key: "title".to_owned(),
                    value: Value::String(word(random)),
                },
            })
        }
    };
    Some(Edit { path, change })
}

fn rearranged(random: &mut Random, items: &mut Vec<Value>, fresh: Value) {
    match random.below(3) {
        0 if !items.is_empty() => {
            items.remove(random.index(items.len()));
        }
        1 if items.len() > 1 => {
            let (a, b) = (random.index(items.len()), random.index(items.len()));
            items.swap(a, b);
        }
        _ => {
            let at = random.index(items.len() + 1);
            items.insert(at, fresh);
        }
    }
}

fn rewritten(random: &mut Random, view: &Value) -> Value {
    let Value::Object(fields) = view else {
        return view.clone();
    };
    let mut out = fields.clone();
    for _ in 0..=random.below(3) {
        match random.below(8) {
            0 => {
                let held = out.get("body").map_or("", |body| {
                    body.get("text").and_then(Value::as_str).unwrap_or_default()
                });
                let scalars: Vec<char> = held.chars().collect();
                let from = random.index(scalars.len() + 1);
                let to = from + random.index(scalars.len() - from + 1).min(4);
                let text: String = scalars[..from]
                    .iter()
                    .copied()
                    .chain(word(random).chars())
                    .chain(scalars[to..].iter().copied())
                    .collect();
                let mut body = Object::with_capacity(2);
                let mut marks = Vec::new();
                if random.below(2) == 0 {
                    let mut mark = Object::with_capacity(4);
                    mark.insert("from", Value::Float64(0.0));
                    mark.insert("key", Value::String("b".to_owned()));
                    mark.insert("to", Value::Float64(1.0));
                    mark.insert("value", Value::Boolean(true));
                    marks.push(Value::Object(mark));
                }
                body.insert("marks", Value::Array(marks));
                body.insert("text", Value::String(text));
                out.insert("body", Value::Object(body));
            }
            1 => {
                if let Some(Value::Array(items)) = out.get_mut("ids") {
                    let fresh = Value::Float64(f64::from(random.rank(5)));
                    rearranged(random, items, fresh);
                }
            }
            2 => {
                if let Some(Value::Array(items)) = out.get_mut("items") {
                    let mut fresh = Object::with_capacity(1);
                    fresh.insert("n", Value::Float64(f64::from(random.rank(5))));
                    rearranged(random, items, Value::Object(fresh));
                }
            }
            3 => {
                let held = out.get("likes").map_or(0.0, |likes| match likes {
                    Value::Float64(held) => *held,
                    _ => 0.0,
                });
                if held.abs() < 1e15 {
                    out.insert(
                        "likes",
                        Value::Float64(held + f64::from(random.rank(5)) - 2.0),
                    );
                }
            }
            4 => {
                if let Some(Value::Array(items)) = out.get_mut("nodes") {
                    let mut fresh = Object::with_capacity(1);
                    fresh.insert("children", Value::Array(Vec::new()));
                    if random.below(2) == 0 && items.len() > 1 {
                        let moved = items.remove(random.index(items.len()));
                        let to = random.index(items.len());
                        if let Some(Value::Array(children)) = items[to].get_mut("children") {
                            children.push(moved);
                        }
                    } else {
                        rearranged(random, items, Value::Object(fresh));
                    }
                }
            }
            5 if random.below(4) == 0 => {
                out.remove("state");
            }
            5 => {
                out.insert("state", Value::Float64(f64::from(random.rank(1000))));
            }
            6 => {
                if let Some(Value::Array(tags)) = out.get_mut("tags") {
                    let tag = Value::String(["x", "y", "z", "w"][random.index(4)].to_owned());
                    if let Some(at) = tags.iter().position(|held| Values::same(held, &tag)) {
                        tags.remove(at);
                    } else {
                        tags.push(tag);
                    }
                    tags.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
                }
            }
            _ if random.below(4) == 0 => {
                out.remove("title");
            }
            _ => {
                out.insert("title", Value::String(word(random)));
            }
        }
    }
    Value::Object(out)
}

fn plain(value: &Value) -> Value {
    match value {
        Value::Array(items) => Value::Array(items.iter().map(plain).collect()),
        Value::Object(fields) => {
            let mut out = Object::with_capacity(fields.len());
            for (key, field) in fields.iter() {
                if key != "_id" {
                    out.insert(key, plain(field));
                }
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

fn written(random: &mut Random, view: &Value) -> Vec<Edit> {
    let mut fields: Vec<&str> = FIELDS.to_vec();
    let mut out = Vec::new();
    for _ in 0..=random.below(3) {
        let field = fields.swap_remove(random.index(fields.len()));
        out.extend(edit(random, view, field));
    }
    out
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from_digit(u32::from(byte >> 4), 16).unwrap_or('0'));
        out.push(char::from_digit(u32::from(byte & 15), 16).unwrap_or('0'));
    }
    out
}

fn unhex(text: &str) -> Result<Vec<u8>, Fail> {
    (0..text.len())
        .step_by(2)
        .map(|at| {
            text.get(at..at + 2)
                .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                .ok_or_else(|| Fail::from("a hex string"))
        })
        .collect()
}

const COUNTERS: [&str; 12] = [
    "compares",
    "steps",
    "passed",
    "walked",
    "undone",
    "redone",
    "replayed",
    "climbed",
    "sought",
    "corrected",
    "rendered",
    "excluded",
];

fn counters(work: &Work) -> [u64; 12] {
    [
        work.compares,
        work.steps,
        work.passed,
        work.walked,
        work.undone,
        work.redone,
        work.replayed,
        work.climbed,
        work.sought,
        work.corrected,
        work.rendered,
        work.excluded,
    ]
}

fn work(counts: [u64; 12]) -> Work {
    let [compares, steps, passed, walked, undone, redone, replayed, climbed, sought, corrected, rendered, excluded] =
        counts;
    Work {
        compares,
        steps,
        passed,
        walked,
        undone,
        redone,
        replayed,
        climbed,
        sought,
        corrected,
        rendered,
        excluded,
    }
}

fn plus(total: &mut Work, by: &Work) {
    let (mut sum, by) = (counters(total), counters(by));
    for (held, more) in sum.iter_mut().zip(by) {
        *held += more;
    }
    *total = work(sum);
}

fn less(after: &Work, before: &Work) -> Work {
    let (mut sum, by) = (counters(after), counters(before));
    for (held, less) in sum.iter_mut().zip(by) {
        *held -= less;
    }
    work(sum)
}

fn per(work: &Work, ops: u64) -> Json {
    #[expect(clippy::cast_precision_loss, reason = "a report's ratio")]
    let ratio = |count: u64| (count as f64 / ops.max(1) as f64 * 100.0).round() / 100.0;
    Json::Object(
        COUNTERS
            .iter()
            .zip(counters(work))
            .map(|(name, count)| ((*name).to_owned(), json!(ratio(count))))
            .collect(),
    )
}

#[derive(Default)]
struct Trace {
    writers: Vec<Writer>,
    rows: Vec<String>,
    found: HashMap<Vec<u8>, usize>,
    events: Vec<Json>,
}

impl Trace {
    fn writer(&mut self, writer: &Writer) -> usize {
        if let Some(at) = self.writers.iter().position(|held| held == writer) {
            return at;
        }
        self.writers.push(*writer);
        self.writers.len() - 1
    }

    fn frontier(&mut self, frontier: Option<&Frontier>) -> Json {
        frontier.map_or(Json::Null, |frontier| {
            Json::Array(
                frontier
                    .entries()
                    .iter()
                    .map(|(writer, counter)| json!([self.writer(writer), counter]))
                    .collect(),
            )
        })
    }

    fn row(&mut self, row: &Row) -> usize {
        let bytes = row.encode();
        if let Some(at) = self.found.get(&bytes) {
            return *at;
        }
        self.rows.push(hex(&bytes));
        self.found.insert(bytes, self.rows.len() - 1);
        self.rows.len() - 1
    }
}

struct Folds {
    all: Vec<Fold>,
    trace: Option<Trace>,
    seats: Seats,
}

#[derive(Default)]
struct Seats {
    checked: u64,
    failed: u64,
    left: u64,
    right: u64,
}

struct Seating {
    path: Vec<Step>,
    parent: Option<Id>,
    first: Id,
    seat: Option<usize>,
    between: bool,
    left: bool,
}

impl Folds {
    fn record(&mut self, event: &dyn Fn(&mut Trace) -> Json) {
        if let Some(trace) = &mut self.trace {
            let event = event(trace);
            trace.events.push(event);
        }
    }

    fn apply(&mut self, fold: usize, row: &Row) -> bool {
        self.record(&|trace| json!(["apply", fold, trace.row(row)]));
        let seatings = if fold == 0 {
            seatings(&self.all[0], row)
        } else {
            Vec::new()
        };
        let applied = self.all[fold].apply(row).is_ok();
        if applied {
            for seating in &seatings {
                let walk = self.all[0].walk(&seating.path, seating.parent.as_ref());
                let landed = walk.iter().position(|placed| placed.id == seating.first);
                self.seats.checked += 1;
                if seating.left {
                    self.seats.left += 1;
                } else {
                    self.seats.right += 1;
                }
                if !seating.between || seating.seat.is_none() || landed != seating.seat {
                    self.seats.failed += 1;
                }
            }
        }
        applied
    }

    fn spend(&mut self, fold: usize, writer: &Writer, counter: u64) {
        self.record(&|trace| json!(["spend", fold, trace.writer(writer), counter]));
        self.all[fold].spend(writer, counter);
    }

    fn hold(&mut self, fold: usize, row: &Row) -> bool {
        self.record(&|trace| json!(["hold", fold, trace.row(row)]));
        self.all[fold].hold(row).is_ok()
    }

    fn author(
        &mut self,
        fold: usize,
        frontier: &Frontier,
        dot: (&Writer, u64),
        mint: (&Writer, u64),
        edits: &[Edit],
    ) -> Option<Vec<Op>> {
        self.record(&|trace| {
            json!([
                "author",
                fold,
                trace.frontier(Some(frontier)),
                trace.writer(dot.0),
                dot.1,
                trace.writer(mint.0),
                mint.1,
                hex(&Edit::bytes(edits))
            ])
        });
        self.all[fold].author(Some(frontier), dot, mint, edits).ok()
    }

    fn write(
        &mut self,
        fold: usize,
        frontier: &Frontier,
        (writer, counter, clock): (&Writer, u64, u64),
        written: &Value,
    ) -> Option<Vec<Op>> {
        self.record(&|trace| {
            json!([
                "write",
                fold,
                trace.frontier(Some(frontier)),
                trace.writer(writer),
                counter,
                clock,
                hex(&written.encode())
            ])
        });
        self.all[fold]
            .write(Some(frontier), (writer, counter), (writer, clock), written)
            .ok()
    }

    fn purge(&mut self, fold: usize, floor: &Frontier) {
        self.record(&|trace| json!(["purge", fold, trace.frontier(Some(floor))]));
        self.all[fold].purge(floor);
    }

    fn settle(&mut self, fold: usize, writer: &Writer, counter: u64, stamp: u64) -> bool {
        self.record(&|trace| json!(["settle", fold, trace.writer(writer), counter, stamp]));
        self.all[fold].settle(writer, counter, stamp).is_ok()
    }

    fn remove(&mut self, fold: usize, writer: &Writer, counter: u64) -> bool {
        self.record(&|trace| json!(["remove", fold, trace.writer(writer), counter]));
        self.all[fold].remove(writer, counter).is_ok()
    }

    fn value(&mut self, fold: usize, frontier: Option<&Frontier>) -> Value {
        self.record(&|trace| json!(["value", fold, trace.frontier(frontier)]));
        self.all[fold].value(frontier).unwrap_or(Value::Null)
    }
}

struct Own {
    counter: u64,
    clock: u64,
    frontier: Frontier,
    edits: Vec<Edit>,
    ops: Vec<Op>,
    held: bool,
    refused: bool,
    view: Vec<(u64, Option<Vec<u8>>)>,
}

struct Device {
    writer: Writer,
    counter: u64,
    clock: u64,
    online: bool,
    own: Vec<Own>,
    pushed: usize,
    busy: bool,
    learned: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Root {
    Reject,
    Unresolved,
    Bound,
    Halve,
}

struct Committed {
    row: Row,
    root: Option<Root>,
    applied: Option<bool>,
}

#[derive(Default)]
struct Tally {
    rows: u64,
    ops: u64,
    edits: u64,
    pushes: u64,
    halved: u64,
    heads: u64,
    matched: u64,
    differed: u64,
    untainted: u64,
    unheld: u64,
    waited: u64,
    unwinds: u64,
    reheld: u64,
    failures: Vec<String>,
    checked: u64,
    resolve: Work,
}

struct History {
    random: Random,
    folds: Folds,
    devices: Vec<Device>,
    log: Vec<Committed>,
    settled: usize,
    stamp: u64,
    flight: Vec<(usize, Vec<Committed>)>,
    bound: usize,
    stride: u64,
    tally: Tally,
}

impl History {
    fn new(seed: u64, steps: u64, writers: usize, traced: bool) -> Self {
        let devices = (0..writers)
            .map(|at| Device {
                writer: Writer::replica(&format!("fold replica-{at}")),
                counter: 0,
                clock: if at == 0 {
                    1
                } else {
                    1 + 1_000_003 * at as u64
                },
                online: true,
                own: Vec::new(),
                pushed: 0,
                busy: false,
                learned: 0,
            })
            .collect();
        Self {
            random: Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1),
            folds: Folds {
                all: (0..=writers).map(|_| Fold::new(schema())).collect(),
                trace: traced.then(Trace::default),
                seats: Seats::default(),
            },
            devices,
            log: Vec::new(),
            settled: 0,
            stamp: 0,
            flight: Vec::new(),
            bound: usize::try_from(steps * 3 / 8).unwrap_or(usize::MAX),
            stride: (steps / 400).max(1),
            tally: Tally::default(),
        }
    }

    fn run(&mut self, steps: u64) {
        let writers = self.devices.len();
        let offline = (writers > 1).then_some(writers - 1);
        for step in 0..steps {
            if let Some(device) = offline {
                self.devices[device].online = !(steps / 5..steps * 4 / 5).contains(&step);
            }
            let device = self.random.index(writers);
            match self.random.below(100) {
                0..40 => self.author(device),
                40..58 => self.begin(device),
                58..72 => self.commit(),
                72..86 => {
                    let slice = 1 + self.random.index(4);
                    self.settle(slice);
                }
                _ => self.learn(device),
            }
        }
        for device in &mut self.devices {
            device.online = true;
        }
        while self.devices.iter().any(|device| !device.own.is_empty())
            || !self.flight.is_empty()
            || self.settled < self.log.len()
        {
            for device in 0..writers {
                while self.devices[device].pushed < self.devices[device].own.len() {
                    self.begin(device);
                    while !self.flight.is_empty() {
                        self.commit();
                    }
                }
            }
            self.settle(self.log.len() - self.settled);
            for device in 0..writers {
                self.learn(device);
            }
        }
    }

    fn fail(&mut self, failure: String) {
        if self.tally.failures.len() < 8 {
            self.tally.failures.push(failure);
        }
    }

    fn author(&mut self, at: usize) {
        let view = self.folds.value(at + 1, None);
        let edits = written(&mut self.random, &view);
        let skip = u64::from(self.random.below(8) == 0);
        let device = &mut self.devices[at];
        let counter = device.counter + 1 + skip;
        let (writer, clock) = (device.writer, device.clock);
        let frontier = self.folds.all[at + 1].frontier();
        let view: Vec<(u64, Option<Vec<u8>>)> = device
            .own
            .iter()
            .map(|own| (own.counter, own.held.then(|| Op::bytes(&own.ops))))
            .collect();
        let Some(ops) = self.folds.author(
            at + 1,
            &frontier,
            (&writer, counter),
            (&writer, clock),
            &edits,
        ) else {
            self.fail(format!("device {at} could not author at its own view"));
            return;
        };
        let device = &mut self.devices[at];
        device.counter = counter;
        device.clock += ops.iter().map(Op::minted).sum::<u64>();
        device.own.push(Own {
            counter,
            clock,
            frontier,
            edits,
            ops,
            held: true,
            refused: false,
            view,
        });
    }

    fn closure(&self, frontier: &Frontier) -> Frontier {
        let mut closed = frontier.clone();
        loop {
            let mut raised = false;
            for entry in &self.log {
                if entry.applied != Some(true) || entry.row.counter > closed.get(&entry.row.writer)
                {
                    continue;
                }
                for (writer, counter) in entry.row.frontier.entries() {
                    if closed.get(writer) < *counter {
                        closed.raise(*writer, *counter);
                        raised = true;
                    }
                }
            }
            if !raised {
                return closed;
            }
        }
    }

    fn exactly(&self, frontier: &Frontier, built: &[Committed]) -> Value {
        let mut fold = Fold::new(schema());
        let known = |row: &Row| row.counter <= frontier.get(&row.writer);
        for (at, entry) in self.log.iter().enumerate() {
            if at < self.settled && entry.applied != Some(true) {
                fold.spend(&entry.row.writer, entry.row.counter);
                continue;
            }
            if !known(&entry.row) {
                continue;
            }
            if at < self.settled {
                fold.apply(&entry.row).ok();
            } else if entry.root.is_none() {
                fold.hold(&entry.row).ok();
            }
        }
        for entry in built {
            if known(&entry.row) && entry.root.is_none() {
                fold.hold(&entry.row).ok();
            }
        }
        fold.value(None).unwrap_or(Value::Null)
    }

    #[expect(clippy::too_many_lines, reason = "one push, begun")]
    fn begin(&mut self, at: usize) {
        let device = &self.devices[at];
        if !device.online || device.busy || device.pushed == device.own.len() {
            return;
        }
        let mut take = (1 + self.random.index(6)).min(device.own.len() - device.pushed);
        let minted = |take: usize| {
            device.own[device.pushed..device.pushed + take]
                .iter()
                .flat_map(|own| &own.ops)
                .map(Op::minted)
                .sum::<u64>()
        };
        while take > 1 && minted(take) > BATCH {
            take /= 2;
            self.tally.halved += 1;
        }
        let writer = device.writer;
        let stamp = self.stamp + 1;
        let mut holds = Vec::new();
        let mut blocked: Vec<Writer> = Vec::new();
        for index in self.settled..self.log.len() {
            let entry = &self.log[index];
            if entry.root.is_none() && !blocked.contains(&entry.row.writer) {
                let row = entry.row.clone();
                if self.folds.hold(0, &row) {
                    holds.push((row.writer, row.counter));
                } else {
                    blocked.push(row.writer);
                    self.tally.unheld += 1;
                }
            }
        }
        let mut built: Vec<Committed> = Vec::new();
        for offset in 0..take {
            let own = &self.devices[at].own[self.devices[at].pushed + offset];
            let (counter, clock) = (own.counter, own.clock);
            let (frontier, edits, device_ops) =
                (own.frontier.clone(), own.edits.clone(), Op::bytes(&own.ops));
            let view = own.view.clone();
            let roll = self.random.below(100);
            if roll < 5 {
                let frontier = self.folds.all[0].frontier();
                let value = self.folds.value(0, Some(&frontier));
                if self.tally.heads.is_multiple_of(self.stride) {
                    self.tally.checked += 1;
                    if value.encode() != self.exactly(&frontier, &built).encode() {
                        self.fail(format!(
                            "B(F) of a Head of {at}/{counter} is not the fold of F"
                        ));
                    }
                }
                let edits = written(&mut self.random, &value);
                let before = self.folds.all[0].work;
                let ops = self.folds.author(
                    0,
                    &frontier,
                    (&writer, counter),
                    (&Writer::head(writer, counter), 0),
                    &edits,
                );
                plus(
                    &mut self.tally.resolve,
                    &less(&self.folds.all[0].work, &before),
                );
                self.tally.edits += edits.len() as u64;
                let Some(ops) = ops else {
                    self.fail(format!(
                        "a Head of {at}/{counter} did not author at the head"
                    ));
                    continue;
                };
                self.tally.heads += 1;
                built.push(Committed {
                    row: Row {
                        writer,
                        counter,
                        stamp,
                        frontier,
                        ops,
                    },
                    root: None,
                    applied: None,
                });
                continue;
            }
            let tainted = self.tainted(&writer, &view, &built);
            if !tainted {
                self.tally.untainted += 1;
            }
            if !tainted && self.tally.untainted.is_multiple_of(self.stride) {
                self.tally.checked += 1;
                let filtered = self.folds.value(0, Some(&frontier)).encode();
                if filtered != self.exactly(&frontier, &built).encode() {
                    self.fail(format!("B(F) of {at}/{counter} is not the fold of F"));
                }
            }
            let before = self.folds.all[0].work;
            let ops = self
                .folds
                .author(0, &frontier, (&writer, counter), (&writer, clock), &edits);
            plus(
                &mut self.tally.resolve,
                &less(&self.folds.all[0].work, &before),
            );
            self.tally.edits += edits.len() as u64;
            let (ops, root) = match ops {
                Some(ops) if Op::bytes(&ops) == device_ops => {
                    self.tally.matched += 1;
                    (ops, None)
                }
                resolved => {
                    self.tally.differed += 1;
                    if !tainted {
                        self.fail(format!("{at}/{counter} resolved apart from an equal view"));
                    }
                    if let Some(ops) = resolved {
                        (ops, None)
                    } else {
                        let own = &self.devices[at].own[self.devices[at].pushed + offset];
                        (own.ops.clone(), Some(Root::Unresolved))
                    }
                }
            };
            let root = root.or_else(|| (roll < 8).then_some(Root::Reject));
            if root == Some(Root::Reject) && !self.folds.remove(0, &writer, counter) {
                self.fail("a rejected row would not leave the head's fold".to_owned());
            }
            built.push(Committed {
                row: Row {
                    writer,
                    counter,
                    stamp,
                    frontier,
                    ops,
                },
                root,
                applied: None,
            });
        }
        for entry in built.iter().rev() {
            if self.folds.all[0].holds(&entry.row.writer, entry.row.counter)
                && !self.folds.remove(0, &entry.row.writer, entry.row.counter)
            {
                self.fail("a push's row would not leave the head's fold".to_owned());
            }
        }
        for (writer, counter) in holds.iter().rev() {
            if !self.folds.remove(0, writer, *counter) {
                self.fail("a held row would not leave the head's fold".to_owned());
            }
        }
        self.tally.pushes += 1;
        let device = &mut self.devices[at];
        device.pushed += take;
        device.busy = true;
        self.flight.push((at, built));
    }

    fn tainted(
        &self,
        writer: &Writer,
        view: &[(u64, Option<Vec<u8>>)],
        built: &[Committed],
    ) -> bool {
        view.iter().any(|(counter, mine)| {
            let head = self.folds.all[0]
                .holds(writer, *counter)
                .then(|| {
                    self.log
                        .iter()
                        .chain(built)
                        .find(|entry| entry.row.writer == *writer && entry.row.counter == *counter)
                        .map(|entry| Op::bytes(&entry.row.ops))
                })
                .flatten();
            head != *mine
        })
    }

    fn commit(&mut self) {
        if self.flight.is_empty() {
            return;
        }
        let (at, built) = self
            .flight
            .swap_remove(self.random.index(self.flight.len()));
        self.reply(at, &built);
        for entry in built {
            self.stamp = self.stamp.max(entry.row.stamp);
            self.log.push(entry);
        }
        self.devices[at].busy = false;
    }

    fn reply(&mut self, at: usize, built: &[Committed]) {
        let device = &self.devices[at];
        let differs = built.iter().any(|entry| {
            device
                .own
                .iter()
                .find(|own| own.counter == entry.row.counter)
                .is_some_and(|own| match entry.root {
                    Some(_) => own.held,
                    None => !own.held || Op::bytes(&own.ops) != Op::bytes(&entry.row.ops),
                })
        });
        if !differs {
            return;
        }
        self.catch(at);
        self.unwind(at);
        for entry in built {
            let Some(own) = self.devices[at]
                .own
                .iter_mut()
                .find(|own| own.counter == entry.row.counter)
            else {
                continue;
            };
            if entry.root.is_some() {
                own.refused = true;
            } else {
                own.ops.clone_from(&entry.row.ops);
                own.frontier.clone_from(&entry.row.frontier);
            }
        }
        self.rehold(at);
    }

    fn settle(&mut self, slice: usize) {
        let end = (self.settled + slice).min(self.log.len());
        for at in self.settled..end {
            let row = self.log[at].row.clone();
            let minted = row.ops.iter().map(Op::minted).sum::<u64>();
            let fits =
                self.folds.all[0].items() + usize::try_from(minted).unwrap_or(0) <= self.bound;
            if self.log[at].root.is_none() && !fits {
                self.log[at].root = Some(Root::Bound);
            }
            if self.log[at].root.is_none() && self.random.below(100) == 0 {
                self.log[at].root = Some(Root::Halve);
            }
            let applied = self.log[at].root.is_none() && self.folds.apply(0, &row);
            self.log[at].applied = Some(applied);
            if !applied {
                self.folds.spend(0, &row.writer, row.counter);
            }
            if applied {
                self.tally.rows += 1;
                self.tally.ops += row.ops.len() as u64;
            }
        }
        self.settled = end;
    }

    fn unwind(&mut self, at: usize) {
        let writer = self.devices[at].writer;
        let held: Vec<u64> = self.devices[at]
            .own
            .iter()
            .filter(|own| own.held)
            .map(|own| own.counter)
            .collect();
        for counter in held.iter().rev() {
            if !self.folds.remove(at + 1, &writer, *counter) {
                self.fail(format!("device {at} could not remove its row {counter}"));
            }
        }
    }

    fn rehold(&mut self, at: usize) {
        let writer = self.devices[at].writer;
        self.tally.unwinds += 1;
        self.tally.reheld += self.devices[at].own.len() as u64;
        for index in 0..self.devices[at].own.len() {
            let own = &self.devices[at].own[index];
            if own.refused {
                self.devices[at].own[index].held = false;
                continue;
            }
            let row = Row {
                writer,
                counter: own.counter,
                stamp: PENDING,
                frontier: own.frontier.clone(),
                ops: own.ops.clone(),
            };
            if !self.folds.all[at + 1].ready(&row) {
                self.tally.waited += 1;
                self.devices[at].own[index].held = false;
                continue;
            }
            let held = self.folds.hold(at + 1, &row);
            self.devices[at].own[index].held = held;
        }
    }

    fn learn(&mut self, at: usize) {
        if self.devices[at].online {
            self.catch(at);
        }
    }

    fn catch(&mut self, at: usize) {
        if self.devices[at].learned == self.settled {
            return;
        }
        let writer = self.devices[at].writer;
        let range = self.devices[at].learned..self.settled;
        let mut own = self.devices[at].own.iter();
        let unwound = self.log[range.clone()]
            .iter()
            .filter(|entry| entry.row.writer == writer)
            .any(|entry| {
                own.next().is_none_or(|held| {
                    held.counter != entry.row.counter
                        || if entry.applied == Some(true) {
                            !held.held || Op::bytes(&held.ops) != Op::bytes(&entry.row.ops)
                        } else {
                            held.held
                        }
                })
            });
        if unwound {
            self.unwind(at);
        }
        for index in range {
            let (row, applied) = (
                self.log[index].row.clone(),
                self.log[index].applied == Some(true),
            );
            if row.writer == writer {
                if self.devices[at].own.first().map(|own| own.counter) != Some(row.counter) {
                    self.fail(format!("device {at} learned {} out of order", row.counter));
                    continue;
                }
                let device = &mut self.devices[at];
                device.own.remove(0);
                device.pushed -= 1;
                if !unwound {
                    if applied && !self.folds.settle(at + 1, &writer, row.counter, row.stamp) {
                        self.fail(format!("device {at} could not settle {}", row.counter));
                    }
                    continue;
                }
            }
            if !applied {
                self.folds.spend(at + 1, &row.writer, row.counter);
            } else if !self.folds.apply(at + 1, &row) {
                self.fail(format!("device {at} could not apply a settled row"));
            }
        }
        self.devices[at].learned = self.settled;
        if unwound {
            self.rehold(at);
        }
    }

    fn order(&mut self, rows: &[Row]) -> Option<Vec<usize>> {
        let mut queues: BTreeMap<Writer, Vec<usize>> = BTreeMap::new();
        for (at, row) in rows.iter().enumerate() {
            queues.entry(row.writer).or_default().push(at);
        }
        for queue in queues.values_mut() {
            queue.sort_by_key(|at| rows[*at].counter);
            queue.reverse();
        }
        let mut out = Vec::with_capacity(rows.len());
        while out.len() < rows.len() {
            let ready: Vec<Writer> = queues
                .iter()
                .filter(|(_, queue)| {
                    queue.last().is_some_and(|next| {
                        rows[*next]
                            .frontier
                            .entries()
                            .iter()
                            .all(|(writer, counter)| {
                                queues
                                    .get(writer)
                                    .and_then(|queue| queue.last())
                                    .is_none_or(|pending| {
                                        rows[*pending].counter > *counter || pending == next
                                    })
                            })
                    })
                })
                .map(|(writer, _)| *writer)
                .collect();
            if ready.is_empty() {
                return None;
            }
            let writer = ready[self.random.index(ready.len())];
            out.extend(queues.get_mut(&writer).and_then(Vec::pop));
        }
        Some(out)
    }

    fn arrive(&mut self, settled: &[(Row, bool)], head: &[u8]) -> (bool, usize) {
        let rows: Vec<Row> = settled.iter().map(|(row, _)| row.clone()).collect();
        let mut queues: BTreeMap<Writer, Vec<usize>> = BTreeMap::new();
        for (at, row) in rows.iter().enumerate() {
            queues.entry(row.writer).or_default().push(at);
        }
        for queue in queues.values_mut() {
            queue.sort_by_key(|at| std::cmp::Reverse(rows[*at].counter));
        }
        let index = self.folds.all.len();
        let mut fold = Fold::new(schema());
        let pending = Writer::replica("fold pending");
        let edits = written(&mut self.random, &Value::Null);
        let authored = fold
            .author(
                Some(&Frontier::default()),
                (&pending, 1),
                (&pending, 1),
                &edits,
            )
            .is_ok();
        let mut waiting: Vec<(Writer, VecDeque<(usize, bool)>)> = Vec::new();
        let (mut early, mut errors) = (0, 0);
        while !queues.is_empty() {
            let writers: Vec<Writer> = queues.keys().copied().collect();
            let writer = writers[self.random.index(writers.len())];
            let Some(at) = queues.get_mut(&writer).and_then(Vec::pop) else {
                break;
            };
            if queues.get(&writer).is_some_and(Vec::is_empty) {
                queues.remove(&writer);
            }
            let (row, applied) = (&rows[at], settled[at].1);
            self.folds
                .record(&|trace| json!(["arrive", index, trace.row(row), applied]));
            match waiting.iter_mut().find(|(held, _)| *held == writer) {
                Some((_, queue)) => queue.push_back((at, applied)),
                None => waiting.push((writer, VecDeque::from([(at, applied)]))),
            }
            if drain(&mut fold, &mut waiting, &rows, &mut errors) == 0 {
                early += 1;
            }
        }
        let removed = !authored || fold.remove(&pending, 1).is_ok();
        let done = waiting.iter().all(|(_, queue)| queue.is_empty())
            && errors == 0
            && removed
            && fold.shape() == head;
        (done, early)
    }

    fn closing(&mut self, applied: &[Row]) -> Json {
        let stride = (applied.len() / 16).max(1);
        let mut views: Vec<Frontier> = applied[applied.len() / 2..]
            .iter()
            .step_by(stride)
            .map(|row| self.closure(&row.frontier))
            .collect();
        views.push(self.folds.all[0].frontier());
        let floor = Frontier::meet(&views);
        let before: Vec<Vec<u8>> = views
            .iter()
            .map(|view| self.folds.value(0, Some(view)).encode())
            .collect();
        self.folds.purge(0, &floor);
        let after: Vec<Vec<u8>> = views
            .iter()
            .map(|view| self.folds.value(0, Some(view)).encode())
            .collect();
        if before != after {
            self.fail("a purge changed what a view above its floor reads".to_owned());
        }
        let writer = Writer::replica("fold write");
        let (mut clock, mut wrote) = (1, 0);
        for counter in 1..=WRITES {
            let mut view = views[self.random.index(views.len())].clone();
            view.raise(writer, counter - 1);
            let held = self.folds.value(0, Some(&view));
            let target = rewritten(&mut self.random, &held);
            let Some(ops) = self
                .folds
                .write(0, &view, (&writer, counter, clock), &target)
            else {
                self.fail(format!("a written value refused at write {counter}"));
                continue;
            };
            clock += ops.iter().map(Op::minted).sum::<u64>();
            self.folds
                .settle(0, &writer, counter, PENDING - 1 - WRITES + counter);
            view.raise(writer, counter);
            let shown = self.folds.value(0, Some(&view));
            if plain(&shown).encode() == plain(&target).encode() {
                wrote += 1;
            } else {
                let parted: Vec<String> = [
                    "body", "ids", "items", "likes", "nodes", "state", "tags", "title",
                ]
                .iter()
                .filter_map(|field| {
                    let (held, wanted) =
                        (shown.get(field).map(plain), target.get(field).map(plain));
                    (held != wanted).then(|| format!("{field}: {held:?} is not {wanted:?}"))
                })
                .collect();
                self.fail(format!("write {counter} parts at {}", parted.join("; ")));
            }
        }
        json!({
            "floor": floor.entries().iter().map(|(_, counter)| *counter).sum::<u64>(),
            "views": views.len(),
            "writes": format!("{wrote}/{WRITES}"),
        })
    }

    #[expect(
        clippy::too_many_lines,
        reason = "every law the gate holds, checked once"
    )]
    fn checks(&mut self, orders: usize) -> Json {
        let head = self.folds.all[0].shape();
        let value = self.folds.value(0, None).encode();
        let mut converged = 0;
        for at in 0..self.devices.len() {
            let fold = &mut self.folds.all[at + 1];
            if fold.shape() == head
                && fold.value(None).ok().map(|value| value.encode()) == Some(value.clone())
            {
                converged += 1;
            } else {
                self.fail(format!("device {at} parts from the head"));
            }
        }
        let applied: Vec<Row> = self
            .log
            .iter()
            .filter(|entry| entry.applied == Some(true))
            .map(|entry| entry.row.clone())
            .collect();
        let settled: Vec<(Row, bool)> = self.log[..self.settled]
            .iter()
            .map(|entry| (entry.row.clone(), entry.applied == Some(true)))
            .collect();
        let rows: Vec<Row> = settled.iter().map(|(row, _)| row.clone()).collect();
        let mut folded = 0;
        let mut apply = Work::default();
        for round in 0..orders {
            let Some(order) = self.order(&rows) else {
                self.fail("the applied rows have no causal order".to_owned());
                continue;
            };
            let mut fold = Fold::new(schema());
            let errors = order
                .iter()
                .filter(|at| {
                    let (row, applied) = &settled[**at];
                    if *applied {
                        return fold.apply(row).is_err();
                    }
                    fold.spend(&row.writer, row.counter);
                    false
                })
                .count();
            if round == 0 {
                apply = fold.work;
            }
            if errors == 0 && fold.shape() == head {
                folded += 1;
            } else {
                self.fail(format!("a causal order folds apart ({errors} refused)"));
            }
        }
        let (arrived, early) = self.arrive(&settled, &head);
        if !arrived {
            self.fail("rows read in key order fold apart".to_owned());
        }
        let seats = &self.folds.seats;
        if seats.failed > 0 {
            let failed = seats.failed;
            self.fail(format!("{failed} placements landed off their seat"));
        }
        let mut closed = 0;
        let stride = (applied.len() / 40).max(1);
        for row in applied.iter().step_by(stride) {
            let frontier = self.closure(&row.frontier);
            let filtered = self.folds.value(0, Some(&frontier)).encode();
            if filtered == self.exactly(&frontier, &[]).encode() {
                closed += 1;
            } else {
                self.fail("a filter at a closed frontier is not the fold of it".to_owned());
            }
        }
        let candidates: Vec<(Row, bool)> = self
            .log
            .iter()
            .map(|entry| (entry.row.clone(), entry.root.is_none()))
            .collect();
        let logged: Vec<Row> = candidates.iter().map(|(row, _)| row.clone()).collect();
        let refused: Vec<(Writer, u64)> = self
            .log
            .iter()
            .filter(|entry| entry.applied != Some(true))
            .map(|entry| (entry.row.writer, entry.row.counter))
            .collect();
        let roots = |root: Root| {
            self.log
                .iter()
                .filter(|entry| entry.root == Some(root))
                .count()
        };
        let roots = json!({
            "rejected": roots(Root::Reject),
            "unresolved": roots(Root::Unresolved),
            "bound": roots(Root::Bound),
            "halve": roots(Root::Halve),
        });
        let closure = self.order(&logged).is_some_and(|order| {
            let mut fold = Fold::new(schema());
            let mut cascaded: Vec<(Writer, u64)> = order
                .iter()
                .filter(|at| {
                    let (row, candidate) = &candidates[**at];
                    let refused = !candidate || fold.apply(row).is_err();
                    if refused {
                        fold.spend(&row.writer, row.counter);
                    }
                    *candidate && refused
                })
                .map(|at| (candidates[*at].0.writer, candidates[*at].0.counter))
                .collect();
            cascaded.extend(
                self.log
                    .iter()
                    .filter(|entry| entry.root.is_some())
                    .map(|entry| (entry.row.writer, entry.row.counter)),
            );
            cascaded.sort_unstable();
            let mut expected = refused.clone();
            expected.sort_unstable();
            cascaded == expected
        });
        if !closure {
            self.fail("the refused set is not the closure of its roots".to_owned());
        }
        let closing = self.closing(&applied);
        let tally = &self.tally;
        let mut devices = Work::default();
        let mut slots = [0; 4];
        for fold in &self.folds.all[1..] {
            plus(&mut devices, &fold.work);
            for (total, held) in slots.iter_mut().zip(fold.slots()) {
                *total += held;
            }
        }
        json!({
            "rows": tally.rows,
            "ops": tally.ops,
            "items": self.folds.all[0].items(),
            "refused": refused.len(),
            "roots": roots,
            "pushes": tally.pushes,
            "halved": tally.halved,
            "heads": tally.heads,
            "matched": tally.matched,
            "differed": tally.differed,
            "untainted": tally.untainted,
            "waited": tally.waited,
            "unwinds": tally.unwinds,
            "reheld": tally.reheld,
            "unheld": tally.unheld,
            "slots": { "nodes": slots[0], "live": slots[1], "rows": slots[2], "held": slots[3] },
            "closing": closing,
            "filters": tally.checked,
            "closed": format!("{closed}/{}", applied.len().div_ceil(stride)),
            "orders": format!("{folded}/{orders}"),
            "arrived": arrived,
            "early": early,
            "seats": format!("{}/{}", self.folds.seats.checked - self.folds.seats.failed, self.folds.seats.checked),
            "sides": { "left": self.folds.seats.left, "right": self.folds.seats.right },
            "closure": closure,
            "converged": format!("{converged}/{}", self.devices.len()),
            "apply": per(&apply, tally.ops),
            "resolve": per(&tally.resolve, tally.edits),
            "touched": per(&tally.resolve, tally.edits + tally.resolve.excluded),
            "devices": per(&devices, tally.ops * self.devices.len() as u64),
            "failures": tally.failures,
        })
    }
}

fn gate(args: &[String]) -> Result<bool, Fail> {
    let (steps, writers) = args
        .split_first()
        .ok_or("usage: fold gate <steps> <writers>...")?;
    let steps: u64 = steps.parse()?;
    let mut agreed = true;
    for writers in writers {
        let writers: usize = writers.parse()?;
        let mut lines = Vec::new();
        for scale in [1, 10] {
            let mut history = History::new(7 + writers as u64, steps * scale, writers, false);
            history.run(steps * scale);
            let mut line = history.checks(10);
            agreed &= history.tally.failures.is_empty();
            if let Json::Object(fields) = &mut line {
                fields.insert("steps".to_owned(), json!(steps * scale));
                fields.insert("writers".to_owned(), json!(writers));
            }
            println!("{line}");
            lines.push(line);
        }
        let held = grown(&lines[0], &lines[1], &["apply", "touched"]);
        let missed = grown(&lines[0], &lines[1], &["devices"]);
        println!(
            "{}",
            json!({ "writers": writers, "grown": held, "missed": missed })
        );
        agreed &= held.is_empty();
    }
    Ok(agreed)
}

/// A log factor and a random history's spread stay under three times from n to 10n; a linear walk
/// grows tenfold. `rendered` is the harness's own reads and `excluded` the unit `touched` divides by.
fn grown(small: &Json, large: &Json, groups: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    for group in groups {
        for name in COUNTERS {
            if matches!(name, "rendered" | "excluded") {
                continue;
            }
            let at = |line: &Json| line[group][name].as_f64().unwrap_or(0.0);
            let (from, to) = (at(small), at(large));
            if to > 3.0 * from.max(1.0) {
                out.push(format!("{group}.{name} {from} -> {to}"));
            }
        }
    }
    out
}

fn typing(args: &[String]) -> Result<bool, Fail> {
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
            let mut fold = Fold::new(kind.clone());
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
        let grown = grown(&lines[0], &lines[1], &["author", "settle"]);
        println!("{}", json!({ "case": name, "grown": grown }));
        agreed &= grown.is_empty();
    }
    Ok(agreed)
}

fn trace(args: &[String]) -> Result<bool, Fail> {
    let [seed, steps, writers, out] = args else {
        return Err("usage: fold trace <seed> <steps> <writers> <out.json>".into());
    };
    let (seed, steps, writers): (u64, u64, usize) =
        (seed.parse()?, steps.parse()?, writers.parse()?);
    let mut history = History::new(seed, steps, writers, true);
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

fn drain(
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
                    fold.spend(&row.writer, row.counter);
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

fn seatings(fold: &Fold, row: &Row) -> Vec<Seating> {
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

fn frontier(json: &Json, writers: &[Writer]) -> Result<Option<Frontier>, Fail> {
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

type Waiting = Vec<(Writer, VecDeque<(usize, bool)>)>;

#[expect(clippy::too_many_lines, reason = "one line per event kind")]
fn replay(path: &str) -> Result<Vec<String>, Fail> {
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
    let mut folds: Vec<Fold> = (0..count).map(|_| Fold::new(schema())).collect();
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
                match (applied, seatings.len()) {
                    (true, 0) | (false, _) => format!("apply {}", ok(applied)),
                    (true, all) => format!("apply ok seated={seated}/{all}"),
                }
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
                fold.spend(writer(&event[2])?, event[3].as_u64().ok_or("a counter")?);
                "spend".to_owned()
            }
            "hold" => {
                let row = rows.get(number(&event[2])?).ok_or("an event's row")?;
                format!("hold {}", ok(fold.hold(row).is_ok()))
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
                let removed =
                    fold.remove(writer(&event[2])?, event[3].as_u64().ok_or("a counter")?);
                format!("remove {}", ok(removed.is_ok()))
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
        let work = counters(&fold.work)
            .map(|count| count.to_string())
            .join(",");
        lines.push(format!(
            "fold {at} items={} shape={shape} work={work}",
            fold.items()
        ));
    }
    lines.push(format!(
        "end events={}",
        json["events"].as_array().map_or(0, Vec::len)
    ));
    Ok(lines)
}

pub(crate) fn run(args: &[String]) -> Result<(), String> {
    let result = match args.split_first() {
        Some((command, rest)) if command == "gate" => gate(rest),
        Some((command, rest)) if command == "typing" => typing(rest),
        Some((command, rest)) if command == "trace" => trace(rest),
        Some((command, rest)) if command == "replay" => rest.iter().try_fold(true, |agreed, path| {
            for line in replay(path)? {
                println!("{path} {line}");
            }
            Ok(agreed)
        }),
        _ => Err("usage: bench merge fold gate <steps> <writers>... | typing <n> | trace <seed> <steps> <writers> <out.json> | replay <trace.json>...".into()),
    };
    match result {
        Ok(true) => Ok(()),
        Ok(false) => Err("the fold parts from its laws".to_owned()),
        Err(error) => Err(error.to_string()),
    }
}
