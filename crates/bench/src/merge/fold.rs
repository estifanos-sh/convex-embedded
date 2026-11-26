//! Design D's fold (`sequence::fold`) held to its laws (`packages/embedded/bench/run.ts --race
//! merge`):
//!
//! - `fold gate <steps> <writers>...` runs a history of `steps` events at each writer count:
//!   devices author positional edits at their views and push them in overlapping batches, halved
//!   past a batch's bound, some rejected and some written otherwise by the handler (Head); one
//!   device is offline through the middle of the run, one mints from clock 1, and the field's
//!   item bound refuses what would cross it. Each history runs again with its folds purged at
//!   three points, and must author the same rows and end on the same values. It prints one JSON
//!   line per history: whether every
//!   causal order of the applied rows folds to one structure, whether the filter at each sampled
//!   frontier equals the fold of exactly that frontier, whether the refused set is the closure of
//!   its roots, whether every device ends on the head, and the work counted per op;
//! - `fold typing <n>` counts typing at a text's and a list's end and front at `n` and `10n`;
//! - `fold write <bytes>...` counts one keystroke's `Fold::write` allocations in a text of `bytes`;
//! - `fold laws` counts the engine's cost laws at `n` and `10n` as `gate` lines (`fold/laws.rs`);
//! - `fold dependents [out.json]` replaces a held row under each form of what stands on it, and
//!   compares the device with a fold that held the replacement from the start;
//! - `fold unwritten [out.json]` walks each nested field from unwritten through reached and emptied,
//!   at older frontiers, purged, dropped and replaced;
//! - `fold enclosed [out.json]` holds a row out at a reopen inside its writer's later delete;
//! - `fold inverted [out.json]` answers a held row's right origin to before its left origin;
//! - `fold crossed [out.json]` folds a placement and a move of its right origin in both orders;
//! - `fold marks [out.json]` marks a seeded text from a lagging frontier, a placed tree item at
//!   each depth, and a seed's mark overlaid and purged (`fold/marks.rs`);
//! - `fold sweep <writers> <seed> [purged] [cycles] [seeded] [grouped <steps>] [deep] [out.json]`
//!   runs one seed of the gate's sweeps and prints its failures;
//! - `fold trace <seed> <steps> <writers> <out.json> [purged|cycles|seeded|grouped|reopened]` writes a history's calls on
//!   every fold; `cycles` is the gate's second sweep, eight nodes and nearly every row a move;
//!   `seeded` reloads every fold from a snapshot at its seed floor, and must author its plain twin;
//!   `reopened` rebuilds a device's fold now and then as its store does, restoring its held rows;
//! - `fold seed <writers>...` counts finding a seed floor at each writer count and at 10x;
//! - `fold snapshot <n>` counts a snapshot's bytes against the live value at `n` and `10n`;
//! - `fold lag <writers>...` counts the rows between a seed floor and the plain floor at typing rates;
//! - `fold replay <trace.json>...` replays them, one line per call; `bench/walker.ts fold replay`
//!   prints the same lines from the TypeScript port.
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::rc::Rc;

use sequence::fold::{Fold, Frontier, Op, PENDING, Row, Work};
use sequence::{Change, Edit, Id, Kind, Step, Values, Writer};
use serde_json::{Value as Json, json};
use value::{Limits, Object, Value};

use super::kinds::named;

mod laws;
mod marks;

mod checks;
mod held;
mod sweeps;
mod traces;
use checks::{
    cleared, crossed, cut, cycled, dependents, emptied, enclosed, inverted, readings, restood,
    scripted, swept, typed,
};
use held::{
    carried, crowded, deepest, heldout, nested, object, outnamed, restored, retirings, tombstone,
    unheld, waited, woken,
};
use sweeps::{gate, grown, seed_floors, seed_lag, snapshots, swept_one, unwritten};
use traces::{drain, replay, seatings, shifted, trace, typing, writes};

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
            "meta".to_owned(),
            Kind::Map(vec![
                ("c".to_owned(), Kind::Cell),
                ("n".to_owned(), Kind::Count),
            ]),
        ),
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

const SWEPT: u64 = 8;

const SWEEP: u64 = 600;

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

/// A view's tree, each node holding its children.
fn outline(view: &Value) -> Option<Value> {
    view.get("nodes").map(crate::nested::nested)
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

/// How deep a history nests `nodes` in the view it writes, inside
/// docs/spec/runtime/limits/fields.yaml, Depth, so only concurrent moves carry a tree past it.
const TREE: usize = 4;

/// The nesting the gate's scaled histories and widened sweep write, so concurrent moves carry trees
/// past the bound.
const DEEP: usize = 6;

/// The Positioned law's exact fold, with no headroom over `Fold::TOP`.
const WIDE: usize = 0;

fn levels(value: Option<&Value>, level: usize, out: &mut HashMap<Id, (usize, usize)>) -> usize {
    let mut spans = 0;
    for node in value.and_then(Value::as_array).unwrap_or_default() {
        let Some(id) = node.get("_id").and_then(Value::as_str).and_then(Id::parse) else {
            continue;
        };
        let span = 1 + levels(node.get("children"), level + 1, out);
        out.insert(id, (level, span));
        spans = spans.max(span);
    }
    spans
}

fn under(view: &Value, held: &[(Id, Option<Id>)], span: usize, tree: usize) -> Vec<Id> {
    let mut at = HashMap::new();
    levels(outline(view).as_ref(), 1, &mut at);
    held.iter()
        .map(|(id, _)| *id)
        .filter(|id| at.get(id).is_some_and(|(level, _)| level + span <= tree))
        .collect()
}

fn spanned(node: &Value) -> usize {
    let children = node.get("children").and_then(Value::as_array);
    1 + children
        .unwrap_or_default()
        .iter()
        .map(spanned)
        .max()
        .unwrap_or(0)
}

fn span(view: &Value, id: &Id) -> usize {
    let mut at = HashMap::new();
    levels(outline(view).as_ref(), 1, &mut at);
    at.get(id).map_or(1, |(_, span)| *span)
}

#[expect(clippy::too_many_lines, reason = "one generator per field")]
fn edit(random: &mut Random, view: &Value, field: &str, tree: usize) -> Option<Edit> {
    let path = vec![key(field)];
    let roll = random.below(100);
    let change = match field {
        "body" => {
            let len = view
                .get("body")
                .and_then(|body| body.get("text"))
                .and_then(Value::as_str)
                .map_or_default(|text| text.chars().count());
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
                .map_or_default(<[_]>::len);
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
            nodes(outline(view).as_ref(), None, &mut held, &mut children);
            let parent = |random: &mut Random, span: usize| {
                let nests = under(view, &held, span, tree);
                match random.index(nests.len() + 1) {
                    0 => None,
                    at => Some(nests[at - 1]),
                }
            };
            if roll < 40 || held.is_empty() {
                let under = parent(random, 1);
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
                    let to = parent(random, span(view, &id));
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
        _ if roll < 2 => {
            return Some(Edit {
                path: Step::presence(),
                change: Change::Clear,
            });
        }
        _ if roll < 3 => {
            return Some(Edit {
                path: Step::presence(),
                change: Change::Cell { value: Value::Null },
            });
        }
        _ if roll < 8 => {
            return Some(Edit {
                path: Vec::new(),
                change: Change::Unset {
                    key: ["body", "ids", "items", "likes", "meta", "nodes", "tags"]
                        [random.index(7)]
                    .to_owned(),
                },
            });
        }
        _ if roll < 25 => {
            return Some(Edit {
                path: Vec::new(),
                change: Change::Unset {
                    key: "title".to_owned(),
                },
            });
        }
        _ => {
            return Some(Edit {
                path: Vec::new(),
                change: Change::Assign {
                    key: "title".to_owned(),
                    value: Value::String(word(random)),
                },
            });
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

#[expect(clippy::too_many_lines, reason = "one rewrite per field")]
fn rewritten(random: &mut Random, view: &Value, tree: usize) -> Value {
    let Value::Object(fields) = view else {
        return view.clone();
    };
    let mut out = fields.clone();
    if let Some(nodes) = out.get("nodes").map(crate::nested::nested) {
        out.insert("nodes", nodes);
    }
    for _ in 0..=random.below(3) {
        match random.below(8) {
            0 => {
                let held = out.get("body").map_or_default(|body| {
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
                        let moved = random.index(items.len());
                        if 1 + spanned(&items[moved]) > tree {
                            continue;
                        }
                        let moved = items.remove(moved);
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
            7 if random.below(2) == 0 => {
                let mut meta = match out.get("meta") {
                    Some(Value::Object(meta)) => meta.clone(),
                    _ => Object::new(),
                };
                if random.below(2) == 0 {
                    meta.remove("c");
                } else {
                    meta.insert("c", Value::Float64(f64::from(random.rank(5))));
                }
                out.insert("meta", Value::Object(meta));
            }
            _ if random.below(4) == 0 => {
                out.remove("title");
            }
            _ => {
                out.insert("title", Value::String(word(random)));
            }
        }
    }
    if let Some(nodes) = out.get("nodes").map(crate::nested::flat) {
        out.insert("nodes", nodes);
    }
    Value::Object(out)
}

fn plain(value: &Value) -> Value {
    match value {
        Value::Array(items) => Value::Array(items.iter().map(plain).collect()),
        Value::Object(fields) => {
            let mut out = Object::with_capacity(fields.len());
            for (key, field) in fields.iter() {
                if key == "nodes" {
                    out.insert(key, plain(&crate::nested::nested(field)));
                } else if key != "_id" {
                    out.insert(key, plain(field));
                }
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

fn written(random: &mut Random, view: &Value, tree: usize) -> Vec<Edit> {
    let mut fields: Vec<&str> = FIELDS.to_vec();
    let mut out = Vec::new();
    for _ in 0..=random.below(3) {
        let field = fields.swap_remove(random.index(fields.len()));
        out.extend(edit(random, view, field, tree));
    }
    out
}

/// docs/spec/fields/conflicts.yaml, Reflowed
fn moved(random: &mut Random, view: &Value, tree: usize) -> Vec<Edit> {
    let mut held = Vec::new();
    let mut children = HashMap::new();
    nodes(outline(view).as_ref(), None, &mut held, &mut children);
    let path = vec![key("nodes")];
    let change = if held.len() < 8 {
        Change::Place {
            parent: None,
            rank: random.rank(children.get(&None).copied().unwrap_or(0) + 1),
            values: vec![Value::Object(Object::new())],
        }
    } else {
        let (id, from) = held[random.index(held.len())];
        if random.below(16) == 0 {
            Change::Retract {
                parent: from,
                rank: 0,
                id,
            }
        } else {
            let nests = under(view, &held, span(view, &id), tree);
            let to = match random.index(nests.len() + 1) {
                0 => None,
                at => Some(nests[at - 1]),
            };
            let count = children.get(&to).copied().unwrap_or(0);
            Change::Move {
                from,
                at: 0,
                to,
                rank: random.rank(if to == from { count } else { count + 1 }),
                id,
            }
        }
    };
    vec![Edit { path, change }]
}

fn treed(row: &Row) -> bool {
    row.ops.iter().any(|op| {
        matches!(Kind::at(&schema(), &op.path), Some(Kind::Tree(_)))
            && matches!(
                op.form,
                sequence::fold::Form::Place { .. } | sequence::fold::Form::Move { .. }
            )
    })
}

pub(super) fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from_digit(u32::from(byte >> 4), 16).unwrap_or('0'));
        out.push(char::from_digit(u32::from(byte & 15), 16).unwrap_or('0'));
    }
    out
}

pub(super) fn unhex(text: &str) -> Result<Vec<u8>, Fail> {
    (0..text.len())
        .step_by(2)
        .map(|at| {
            text.get(at..at + 2)
                .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                .ok_or_else(|| Fail::from("a hex string"))
        })
        .collect()
}

const COUNTERS: [&str; 14] = [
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
    "reheld",
    "reseated",
];

fn counters(work: &Work) -> [u64; 14] {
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
        work.reheld,
        work.reseated,
    ]
}

fn work(counts: [u64; 14]) -> Work {
    let [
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
        reheld,
        reseated,
    ] = counts;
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
        reheld,
        reseated,
        waited: 0,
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
    seated: bool,
    reads: Work,
    read: u64,
    oracle: Oracle,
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

    fn seated(&mut self, fold: usize, row: &Row, into: &mut dyn FnMut(&mut Fold) -> bool) -> bool {
        let seatings = if fold == 0 && self.seated {
            seatings(&self.all[0], row)
        } else {
            Vec::new()
        };
        let done = into(&mut self.all[fold]);
        if done {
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
        done
    }

    fn apply(&mut self, fold: usize, row: &Row) -> bool {
        self.applied(fold, row).is_ok()
    }

    fn applied(&mut self, fold: usize, row: &Row) -> Result<(), sequence::Error> {
        self.record(&|trace| json!(["apply", fold, trace.row(row)]));
        let mut result = Ok(());
        self.seated(fold, row, &mut |held| {
            result = held.apply(row);
            result.is_ok()
        });
        result
    }

    fn refuse(&mut self, fold: usize, writer: &Writer, counter: u64) -> bool {
        self.record(&|trace| json!(["refuse", fold, trace.writer(writer), counter]));
        self.all[fold].refuse(writer, counter).is_ok()
    }

    fn restore(&mut self, fold: usize, row: &Row, reader: &Writer) -> bool {
        self.record(&|trace| json!(["restore", fold, trace.row(row), trace.writer(reader)]));
        self.all[fold].restore(row, reader).is_ok()
    }

    fn refold(&mut self, fold: usize) -> bool {
        self.record(&|_| json!(["refold", fold]));
        self.all[fold].refold().is_ok()
    }

    fn spend(&mut self, fold: usize, writer: &Writer, counter: u64) -> bool {
        self.record(&|trace| json!(["spend", fold, trace.writer(writer), counter]));
        self.all[fold].spend(writer, counter).is_ok()
    }

    fn hold(&mut self, fold: usize, row: &Row) -> bool {
        self.record(&|trace| json!(["hold", fold, trace.row(row)]));
        self.seated(fold, row, &mut |held| held.hold(row).is_ok())
    }

    fn replace(&mut self, fold: usize, writer: &Writer, counter: u64, row: Option<&Row>) -> bool {
        self.record(&|trace| {
            let held = row.map_or(Json::Null, |row| json!(trace.row(row)));
            json!(["replace", fold, trace.writer(writer), counter, held])
        });
        self.all[fold].replace(writer, counter, row).is_ok()
    }

    fn author(
        &mut self,
        fold: usize,
        frontier: &Frontier,
        dot: (&Writer, u64),
        mint: (&Writer, u64),
        edits: &[Edit],
    ) -> Result<Vec<Op>, sequence::Error> {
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
        self.all[fold].author(Some(frontier), dot, mint, edits)
    }

    fn write(
        &mut self,
        fold: usize,
        frontier: &Frontier,
        (writer, counter, clock): (&Writer, u64, u64),
        written: &Value,
    ) -> Result<Vec<Op>, sequence::Error> {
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
        self.all[fold].write(Some(frontier), (writer, counter), (writer, clock), written)
    }

    fn purge(&mut self, fold: usize, floor: &Frontier) {
        self.record(&|trace| json!(["purge", fold, trace.frontier(Some(floor))]));
        self.all[fold].purge(floor);
    }

    /// docs/spec/fields/merge.yaml, Seed
    fn renew(&mut self, fold: usize, bytes: Option<&[u8]>) -> bool {
        self.record(&|_| json!(["renew", fold, bytes.map(hex)]));
        match bytes.map_or_else(
            || Ok(Fold::new(schema(), Fold::TOP)),
            |bytes| Fold::decode(schema(), Fold::TOP, bytes),
        ) {
            Ok(renewed) => {
                self.all[fold] = renewed;
                true
            }
            Err(_) => false,
        }
    }

    fn encode(&mut self, fold: usize) -> Option<Vec<u8>> {
        self.record(&|_| json!(["encode", fold]));
        self.all[fold].encode().ok()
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
        let read = self.read(fold, frontier);
        measured(&mut self.all[fold], frontier, read, &mut self.oracle)
    }

    /// docs/spec/fields/cost.yaml, Read
    fn read(&mut self, fold: usize, frontier: Option<&Frontier>) -> Result<Value, sequence::Error> {
        self.record(&|trace| json!(["value", fold, trace.frontier(frontier)]));
        let before = self.all[fold].work;
        let value = self.all[fold].value(frontier);
        plus(&mut self.reads, &less(&self.all[fold].work, &before));
        self.all[fold].work = before;
        self.read += 1;
        value
    }
}

/// docs/spec/runtime/limits/fields.yaml, Depth: a refusal reads as its unbounded render.
fn measured(
    fold: &mut Fold,
    frontier: Option<&Frontier>,
    read: Result<Value, sequence::Error>,
    oracle: &mut Oracle,
) -> Value {
    match read {
        Ok(value) => value,
        Err(sequence::Error::Limit(_)) => {
            let before = fold.work;
            let rendered = fold.rendered(frontier);
            fold.work = before;
            oracle.refused += 1;
            match rendered {
                Ok(value) if Fold::TOP - 1 + value.nesting() > Limits::DOCUMENT_NESTING => value,
                rendered => {
                    oracle.shallow += 1;
                    rendered.unwrap_or(Value::Null)
                }
            }
        }
        Err(_) => Value::Null,
    }
}

#[derive(Default)]
struct Oracle {
    refused: u64,
    shallow: u64,
}

type Viewed = (Writer, u64, Option<Rc<[u8]>>);

struct Own {
    counter: u64,
    clock: u64,
    frontier: Frontier,
    edits: Vec<Edit>,
    ops: Vec<Op>,
    bytes: Rc<[u8]>,
    view: Vec<Viewed>,
    reordered: bool,
    rebased: bool,
    answered: bool,
}

struct Device {
    writer: Writer,
    counter: u64,
    clock: u64,
    online: bool,
    own: VecDeque<Own>,
    pushed: usize,
    busy: bool,
    learned: usize,
    carried: Vec<Committed>,
    joined: Vec<(u64, Frontier)>,
    waiting: VecDeque<usize>,
    caught: u64,
    filed: Vec<Option<Filed>>,
    ordinals: HashMap<(Writer, u64), usize>,
}

/// One entry of a device's field log, at its ordinal as the store files it.
#[derive(Clone)]
enum Filed {
    Settled(Row),
    Held(Row),
    Spent(Writer, u64),
}

impl Filed {
    const fn writer(&self) -> Writer {
        match self {
            Self::Settled(row) | Self::Held(row) => row.writer,
            Self::Spent(writer, _) => *writer,
        }
    }
}

impl Device {
    fn file(&mut self, filed: Filed) {
        if let Filed::Held(row) = &filed {
            self.ordinals
                .insert((row.writer, row.counter), self.filed.len());
        }
        self.filed.push(Some(filed));
    }

    /// The log's answer to a row this device holds: settled or spent at the held row's ordinal.
    fn answered(&mut self, writer: Writer, counter: u64, filed: Filed) -> bool {
        let Some(ordinal) = self.ordinals.remove(&(writer, counter)) else {
            return false;
        };
        self.filed[ordinal] = Some(filed);
        true
    }

    /// A row of this device's own writer filed below its later held rows, which file again after
    /// it, as `fields_below` does.
    fn below(&mut self, filed: Filed, counter: u64) {
        let mut later: Vec<(u64, usize)> = self
            .ordinals
            .iter()
            .filter(|((writer, held), _)| *writer == self.writer && *held > counter)
            .map(|((_, held), ordinal)| (*held, *ordinal))
            .collect();
        later.sort_unstable();
        let rows: Vec<Filed> = later
            .iter()
            .filter_map(|(_, ordinal)| self.filed[*ordinal].take())
            .collect();
        self.file(filed);
        for row in rows {
            self.file(row);
        }
    }

    /// docs/spec/fields/merge.yaml, Replaced
    fn rebase(&mut self, counter: u64, replaced: &[Op]) {
        let mut minted = HashSet::new();
        for op in replaced {
            op.mints(&mut |id| {
                minted.insert(id);
            });
        }
        let stands = |op: &Op| {
            let mut named = false;
            op.names(&mut |id, _| named |= minted.contains(&id));
            named
                || replaced
                    .iter()
                    .any(|was| was.path.starts_with(&op.path) || op.path.starts_with(&was.path))
        };
        for own in &mut self.own {
            if own.counter > counter && !own.answered && own.ops.iter().any(stands) {
                own.rebased = true;
            }
        }
    }

    fn own(&self, counter: u64) -> Option<usize> {
        self.own
            .binary_search_by_key(&counter, |own| own.counter)
            .ok()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Root {
    Reject,
    Unresolved,
    Deep,
    Bound,
    Halve,
    Render,
}

#[derive(Clone)]
struct Committed {
    row: Row,
    bytes: Rc<[u8]>,
    root: Option<Root>,
    applied: Option<bool>,
    head: bool,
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
    replaced: u64,
    carried: u64,
    rebuilt: u64,
    equal: u64,
    stale: u64,
    viewed: u64,
    unverified: u64,
    purges: u64,
    failures: Vec<String>,
    checked: u64,
    resolve: Work,
    settle: Work,
    settled: u64,
    reopened: u64,
    apart: u64,
    deep: u64,
    shallow: u64,
    unread: u64,
    flipped: u64,
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "a harness run's independent forms"
)]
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
    purged: bool,
    floor: Frontier,
    committed: Frontier,
    shown: Frontier,
    rendered: HashMap<(Writer, u64), usize>,
    items: usize,
    index: HashMap<(Writer, u64), usize>,
    unheld: HashSet<(Writer, u64)>,
    quiet: bool,
    cycles: bool,
    seeded: bool,
    floors: bool,
    paused: bool,
    grouped: bool,
    tree: usize,
    ground: Option<Vec<u8>>,
    due: Vec<bool>,
    seeds: Vec<Seeded>,
    reopens: bool,
    dropped: BTreeSet<usize>,
}

struct Seeded {
    named: u64,
    floored: u64,
    logged: u64,
    bytes: usize,
    value: usize,
    reads: u64,
    meets: u64,
}

fn lowered(
    start: &Frontier,
    writers: &[Writer],
    next: &dyn Fn(&Writer, u64) -> Option<Frontier>,
) -> (Frontier, u64, u64) {
    let mut floor: BTreeMap<Writer, u64> = start.entries().iter().copied().collect();
    let mut queue: VecDeque<Writer> = writers.iter().copied().collect();
    let mut queued: HashSet<Writer> = writers.iter().copied().collect();
    let (mut reads, mut meets) = (0, 0);
    while let Some(writer) = queue.pop_front() {
        queued.remove(&writer);
        let Some(frontier) = next(&writer, floor.get(&writer).copied().unwrap_or(0)) else {
            continue;
        };
        reads += 1;
        for (named, counter) in &mut floor {
            meets += 1;
            let known = frontier.get(named);
            if *named != writer && known < *counter {
                *counter = known;
                if queued.insert(*named) {
                    queue.push_back(*named);
                }
            }
        }
    }
    let entries = floor.into_iter().filter(|(_, counter)| *counter > 0);
    (Frontier::new(entries.collect()), reads, meets)
}

impl History {
    fn new(seed: u64, steps: u64, writers: usize, traced: bool, purged: bool) -> Self {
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
                own: VecDeque::new(),
                pushed: 0,
                busy: false,
                learned: 0,
                carried: Vec::new(),
                joined: Vec::new(),
                waiting: VecDeque::new(),
                caught: 0,
                filed: Vec::new(),
                ordinals: HashMap::new(),
            })
            .collect();
        Self {
            random: Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1),
            folds: Folds {
                all: (0..=writers)
                    .map(|_| Fold::new(schema(), Fold::TOP))
                    .collect(),
                trace: traced.then(Trace::default),
                seats: Seats::default(),
                seated: !purged,
                reads: Work::default(),
                read: 0,
                oracle: Oracle::default(),
            },
            devices,
            log: Vec::new(),
            settled: 0,
            stamp: 0,
            flight: Vec::new(),
            bound: usize::try_from(steps * 3 / 8).unwrap_or(usize::MAX),
            stride: (steps / 400).max(1),
            tally: Tally::default(),
            purged,
            floor: Frontier::default(),
            committed: Frontier::default(),
            shown: Frontier::default(),
            rendered: HashMap::new(),
            items: 0,
            index: HashMap::new(),
            unheld: HashSet::new(),
            quiet: false,
            cycles: false,
            seeded: false,
            floors: false,
            paused: false,
            grouped: false,
            tree: TREE,
            ground: None,
            due: vec![false; writers + 1],
            seeds: Vec::new(),
            reopens: false,
            dropped: BTreeSet::new(),
        }
    }

    fn run(&mut self, steps: u64) {
        let writers = self.devices.len();
        let offline = (writers > 1).then_some(writers - 1);
        for step in 0..steps {
            if self.purged && [steps / 4, steps / 2, steps * 3 / 4].contains(&step) {
                self.purge();
            }
            if self.paused && [steps / 4, steps / 2, steps * 3 / 4].contains(&step) {
                self.drain();
            }
            if (self.seeded || self.floors) && [steps / 4, steps / 2, steps * 3 / 4].contains(&step)
            {
                self.seed();
            }
            if let Some(device) = offline {
                self.devices[device].online = !(steps / 5..steps * 4 / 5).contains(&step);
            }
            let device = self.random.index(writers);
            let (authors, pushes) = if self.quiet { (15, 58) } else { (40, 58) };
            match self.random.below(100) {
                roll if roll < authors => self.author(device),
                roll if roll < pushes => self.begin(device),
                // docs/spec/fields/log.yaml, Control
                58..72 => {
                    self.commit();
                    self.settle(self.log.len() - self.settled);
                }
                _ => self.learn(device),
            }
            self.restart();
            if self.reopens && self.random.below(64) == 0 {
                self.reopen(device);
            }
            if self.cycles {
                self.audit();
            }
            if self.seeded {
                self.swap();
            }
        }
        self.drain();
        if self.seeded {
            self.seed();
            self.swap();
        }
    }

    fn drain(&mut self) {
        let writers = self.devices.len();
        for device in &mut self.devices {
            device.online = true;
        }
        while self
            .devices
            .iter()
            .any(|device| !device.own.is_empty() || device.learned < self.settled)
            || !self.flight.is_empty()
            || self.settled < self.log.len()
        {
            while !self.flight.is_empty() {
                self.commit();
            }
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
            self.restart();
        }
    }

    /// `fields_fold` keeps only a fold whose work returned; one that failed is built from its log.
    fn restart(&mut self) {
        for fold in std::mem::take(&mut self.dropped) {
            if self.purged || self.seeded {
                continue;
            }
            match fold.checked_sub(1) {
                Some(at) => {
                    self.reload(at);
                }
                None => self.rehead(),
            }
        }
    }

    fn rehead(&mut self) {
        if !self.folds.renew(0, None) {
            self.fail("the head could not renew".to_owned());
            return;
        }
        for at in 0..self.log.len() {
            let row = self.log[at].row.clone();
            let replayed = if at < self.settled {
                if self.log[at].applied == Some(true) {
                    self.folds.apply(0, &row)
                } else {
                    self.folds.spend(0, &row.writer, row.counter)
                }
            } else {
                self.log[at].root.is_some()
                    || self.enter(&row)
                    || self.unheld.contains(&(row.writer, row.counter))
            };
            if !replayed {
                self.fail(format!("the head could not replay {}", row.counter));
            }
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one harness step, checked as it builds"
    )]
    fn seed(&mut self) {
        let mut latest: BTreeMap<Writer, (u64, Frontier)> = BTreeMap::new();
        for entry in self
            .log
            .iter()
            .chain(self.flight.iter().flat_map(|(_, built)| built))
        {
            let row = &entry.row;
            if entry.root.is_none()
                && latest
                    .get(&row.writer)
                    .is_none_or(|(at, _)| *at < row.counter)
            {
                let mut frontier = row.frontier.clone();
                frontier.raise(row.writer, row.counter);
                latest.insert(row.writer, (row.counter, frontier));
            }
        }
        let views: Vec<Frontier> = latest.into_values().map(|(_, frontier)| frontier).collect();
        let met = Frontier::meet(&views);
        let mut start: BTreeMap<Writer, u64> = met.entries().iter().copied().collect();
        for entry in &self.log[self.settled..] {
            if let Some(counter) = start.get_mut(&entry.row.writer) {
                *counter = (*counter).min(entry.row.counter - 1);
            }
        }
        let start = Frontier::new(start.into_iter().filter(|(_, at)| *at > 0).collect());
        let mut rows: HashMap<Writer, BTreeMap<u64, &Frontier>> = HashMap::new();
        for entry in &self.log {
            if entry.applied != Some(false) {
                rows.entry(entry.row.writer)
                    .or_default()
                    .insert(entry.row.counter, &entry.row.frontier);
            }
        }
        let writers: Vec<Writer> = rows.keys().copied().collect();
        let read: std::cell::RefCell<HashMap<Writer, u64>> = std::cell::RefCell::default();
        let (floor, reads, meets) = lowered(&start, &writers, &|writer, counter| {
            let mut read = read.borrow_mut();
            let through = read.insert(*writer, counter).unwrap_or(u64::MAX);
            let above: Vec<Frontier> = rows
                .get(writer)?
                .range(counter + 1..=through.max(counter))
                .map(|(_, frontier)| (*frontier).clone())
                .collect();
            (!above.is_empty()).then(|| Frontier::meet(&above))
        });
        let mut refused: HashMap<Writer, u64> = HashMap::new();
        for entry in &self.log {
            let run = refused
                .entry(entry.row.writer)
                .or_insert_with(|| floor.get(&entry.row.writer));
            if entry.applied == Some(false) && entry.row.counter > *run {
                let holes = rows
                    .get(&entry.row.writer)
                    .and_then(|held| held.range(*run + 1..entry.row.counter).next())
                    .is_some();
                if !holes {
                    *run = entry.row.counter;
                }
            }
        }
        let scanned = self.log.iter().all(|entry| {
            entry.applied == Some(false)
                || entry.row.counter <= floor.get(&entry.row.writer)
                || floor.entries().iter().all(|(writer, counter)| {
                    *writer == entry.row.writer || entry.row.frontier.get(writer) >= *counter
                })
        });
        if !scanned {
            self.fail("a row above the seed's floor does not name it".to_owned());
        }
        let builder = self.devices.len() + 1;
        self.folds.all.push(Fold::new(schema(), Fold::TOP));
        let ground = self.ground.clone();
        let mut built = Vec::new();
        for from in [ground.as_deref(), None] {
            if !self.folds.renew(builder, from) {
                self.fail("a snapshot does not decode".to_owned());
            }
            let below = self.folds.all[builder].frontier();
            for at in 0..self.log.len() {
                let (writer, counter) = (self.log[at].row.writer, self.log[at].row.counter);
                let through = refused.get(&writer).copied().unwrap_or(0);
                if counter > through || counter <= below.get(&writer) {
                    continue;
                }
                if self.log[at].applied == Some(true) {
                    let row = self.log[at].row.clone();
                    if !self.folds.apply(builder, &row) {
                        self.fail(format!("a seed could not fold {counter}"));
                    }
                } else if !self.folds.spend(builder, &writer, counter) {
                    self.fail("a fold could not spend a counter".to_owned());
                }
            }
            built.push(self.folds.encode(builder));
        }
        let value = self.folds.value(builder, None).encode().len();
        self.folds.all.pop();
        let [Some(bytes), Some(replayed)] =
            <[Option<Vec<u8>>; 2]>::try_from(built).unwrap_or([None, None])
        else {
            self.fail("a seed held a pending row".to_owned());
            return;
        };
        if bytes != replayed {
            self.fail("a seed's bytes part from a seed replayed from nothing".to_owned());
        }
        let named = self
            .log
            .iter()
            .filter(|entry| entry.row.counter <= floor.get(&entry.row.writer))
            .count();
        let floored = self
            .log
            .iter()
            .filter(|entry| entry.row.counter <= met.get(&entry.row.writer))
            .count();
        self.seeds.push(Seeded {
            named: named as u64,
            floored: floored as u64,
            logged: self.log.len() as u64,
            bytes: bytes.len(),
            value,
            reads,
            meets,
        });
        self.ground = Some(bytes);
        self.floor = floor;
        self.due.fill(true);
    }

    fn swap(&mut self) {
        let Some(bytes) = self.ground.clone() else {
            return;
        };
        for fold in 0..self.due.len() {
            if !self.due[fold] {
                continue;
            }
            let known = if fold == 0 {
                (self.settled == self.log.len()).then_some(self.settled)
            } else {
                let device = &self.devices[fold - 1];
                (device.own.is_empty()
                    && device.carried.is_empty()
                    && device.waiting.is_empty()
                    && !device.busy)
                    .then_some(device.learned)
            };
            let Some(known) = known else {
                continue;
            };
            self.due[fold] = false;
            let before = self.folds.value(fold, None).encode();
            let frontier = self.folds.all[fold].frontier();
            if !self.folds.renew(fold, Some(&bytes)) {
                self.fail("a snapshot does not decode".to_owned());
                continue;
            }
            let seeded = self.folds.all[fold].frontier();
            for at in 0..known {
                let (writer, counter) = (self.log[at].row.writer, self.log[at].row.counter);
                if counter <= seeded.get(&writer) {
                    continue;
                }
                if self.log[at].applied == Some(true) {
                    let row = self.log[at].row.clone();
                    if !self.folds.apply(fold, &row) {
                        self.fail(format!("fold {fold} could not fold {counter} on its seed"));
                    }
                } else if !self.folds.spend(fold, &writer, counter) {
                    self.fail("a fold could not spend a counter".to_owned());
                }
            }
            if self.folds.value(fold, None).encode() != before {
                self.fail(format!("fold {fold} parts from its seed"));
            }
            if self.folds.all[fold].frontier() != frontier {
                self.fail(format!("fold {fold} leaves its seed at another frontier"));
            }
        }
    }

    fn audit(&mut self) {
        for at in 0..self.folds.all.len() {
            if !self.folds.all[at].audit() {
                self.fail(format!("fold {at} parts from a replay of its log"));
            }
        }
    }

    fn fail(&mut self, failure: String) {
        if self.tally.failures.len() < 8 {
            self.tally.failures.push(failure);
        }
    }

    /// docs/spec/fields/merge.yaml, Purged
    fn purge(&mut self) {
        let mut views = vec![self.folds.all[0].frontier()];
        for (at, device) in self.devices.iter().enumerate() {
            views.push(self.folds.all[at + 1].frontier());
            views.extend(device.own.iter().map(|own| own.frontier.clone()));
        }
        views.extend(
            self.flight
                .iter()
                .flat_map(|(_, built)| built)
                .chain(&self.log[self.settled..])
                .map(|entry| entry.row.frontier.clone()),
        );
        let floor = Frontier::meet(&views);
        let sampled: Vec<Frontier> = views
            .iter()
            .step_by((views.len() / 8).max(1))
            .cloned()
            .collect();
        let read = |folds: &mut Folds| {
            let mut out: Vec<Vec<u8>> = (0..folds.all.len())
                .map(|fold| folds.value(fold, None).encode())
                .collect();
            out.extend(
                sampled
                    .iter()
                    .map(|view| folds.value(0, Some(view)).encode()),
            );
            out
        };
        let before = read(&mut self.folds);
        for fold in 0..self.folds.all.len() {
            self.folds.purge(fold, &floor);
        }
        if before != read(&mut self.folds) {
            self.fail("a purge changed what a fold reads above its floor".to_owned());
        }
        self.floor = floor;
        self.tally.purges += 1;
    }

    fn author(&mut self, at: usize) {
        let view = match self.folds.read(at + 1, None) {
            Ok(view) => view,
            Err(sequence::Error::Limit(_)) => {
                self.tally.unread += 1;
                return;
            }
            Err(_) => Value::Null,
        };
        let edits = if self.cycles {
            moved(&mut self.random, &view, self.tree)
        } else {
            written(&mut self.random, &view, self.tree)
        };
        let skip = u64::from(self.random.below(8) == 0);
        let device = &mut self.devices[at];
        let counter = device.counter + 1 + skip;
        let (writer, clock) = (device.writer, device.clock);
        let fold = &self.folds.all[at + 1];
        let frontier = fold.frontier();
        let view: Vec<Viewed> = device
            .own
            .iter()
            .map(|own| {
                let held = fold.holds(&writer, own.counter);
                (writer, own.counter, held.then(|| Rc::clone(&own.bytes)))
            })
            .chain(device.carried.iter().map(|entry| {
                (
                    entry.row.writer,
                    entry.row.counter,
                    Some(Rc::clone(&entry.bytes)),
                )
            }))
            .collect();
        let reordered = self.reordered(at, &frontier)
            || self.devices[at]
                .own
                .iter()
                .any(|own| own.rebased && fold.holds(&writer, own.counter));
        let ops = match self.folds.author(
            at + 1,
            &frontier,
            (&writer, counter),
            (&writer, clock),
            &edits,
        ) {
            Ok(ops) => ops,
            Err(sequence::Error::Limit(_)) => {
                self.tally.shallow += 1;
                return;
            }
            Err(_) => {
                self.fail(format!("device {at} could not author at its own view"));
                return;
            }
        };
        let device = &mut self.devices[at];
        device.counter = counter;
        device.clock += ops.iter().map(Op::minted).sum::<u64>();
        device.file(Filed::Held(Row {
            writer,
            counter,
            stamp: PENDING,
            frontier: frontier.clone(),
            ops: ops.clone(),
        }));
        let bytes = Rc::from(Op::bytes(&ops));
        device.own.push_back(Own {
            counter,
            clock,
            frontier,
            edits,
            ops,
            bytes,
            view,
            reordered,
            rebased: false,
            answered: false,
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

    fn exactly(&mut self, frontier: &Frontier, built: &[Committed]) -> Value {
        let Some(mut fold) = self.exact(frontier, built, Fold::TOP) else {
            return Value::Null;
        };
        let read = fold.value(None);
        measured(&mut fold, None, read, &mut self.folds.oracle)
    }

    /// docs/spec/fields/merge.yaml, Ready
    fn exact(&self, frontier: &Frontier, built: &[Committed], level: usize) -> Option<Fold> {
        let mut fold = Fold::new(schema(), level);
        let known = |row: &Row| row.counter <= frontier.get(&row.writer);
        let mut queue = Vec::new();
        for (at, entry) in self.log.iter().enumerate() {
            if at < self.settled && entry.applied != Some(true) {
                fold.spend(&entry.row.writer, entry.row.counter).ok()?;
            } else if known(&entry.row) && (at < self.settled || entry.root.is_none()) {
                queue.push((&entry.row, at < self.settled));
            }
            waited(&mut fold, &mut queue).ok()?;
        }
        for entry in built {
            if known(&entry.row) && entry.root.is_none() {
                queue.push((&entry.row, false));
                waited(&mut fold, &mut queue).ok()?;
            }
        }
        Some(fold)
    }

    /// docs/spec/fields/merge.yaml, Positioned
    fn viewed(
        &mut self,
        frontier: &Frontier,
        built: &[Committed],
        dot: (&Writer, u64),
        mint: (&Writer, u64),
        edits: &[Edit],
    ) -> Result<Option<Vec<u8>>, sequence::Error> {
        self.tally.viewed += 1;
        let Some(mut exact) = self.exact(frontier, built, WIDE) else {
            return Ok(None);
        };
        match exact.author(Some(frontier), dot, mint, edits) {
            Ok(ops) => Ok(Some(Op::bytes(&ops))),
            Err(error @ sequence::Error::Limit(_)) => Err(error),
            Err(_) => Ok(None),
        }
    }

    #[expect(clippy::too_many_lines, reason = "one push, begun")]
    fn begin(&mut self, at: usize) {
        let device = &self.devices[at];
        if !device.online || device.busy || device.pushed == device.own.len() {
            return;
        }
        let mut take = (1 + self.random.index(6)).min(device.own.len() - device.pushed);
        let minted = |take: usize| {
            device
                .own
                .iter()
                .skip(device.pushed)
                .take(take)
                .flat_map(|own| &own.ops)
                .map(Op::minted)
                .sum::<u64>()
        };
        while take > 1 && minted(take) > BATCH {
            take /= 2;
            self.tally.halved += 1;
        }
        let writer = device.writer;
        let mut built: Vec<Committed> = Vec::new();
        for offset in 0..take {
            let stamp = self.stamp + 1 + offset as u64;
            let own = &self.devices[at].own[self.devices[at].pushed + offset];
            let (counter, clock) = (own.counter, own.clock);
            let named = own.frontier.clone();
            let (edits, device_ops) = (own.edits.clone(), Rc::clone(&own.bytes));
            let frontier = self.closed(at, &named, &built);
            let tainted = self.tainted(&own.view, &built) || own.reordered || frontier != named;
            let roll = self.random.below(100);
            let covers = !(self.seeded || self.floors)
                || self
                    .floor
                    .entries()
                    .iter()
                    .all(|(held, counter)| *held == writer || frontier.get(held) >= *counter);
            // docs/spec/fields/log.yaml, Dead
            if roll < 5 || !covers {
                let frontier = self.folds.all[0].frontier();
                let read = self.folds.read(0, Some(&frontier));
                let value = read.as_ref().map_or(Value::Null, Clone::clone);
                let shown = measured(
                    &mut self.folds.all[0],
                    Some(&frontier),
                    read,
                    &mut self.folds.oracle,
                );
                if self.tally.heads.is_multiple_of(self.stride) {
                    self.tally.checked += 1;
                    if shown.encode() != self.exactly(&frontier, &built).encode() {
                        self.fail(format!(
                            "B(F) of a Head of {at}/{counter} is not the fold of F"
                        ));
                    }
                }
                let edits = written(&mut self.random, &value, self.tree);
                let head = Writer::head(writer, counter);
                let wanted = self.tally.heads.is_multiple_of(self.stride).then(|| {
                    self.viewed(&frontier, &built, (&writer, counter), (&head, 0), &edits)
                });
                for (named, spent) in unheld(&self.folds.all[0], &writer, counter, &frontier) {
                    if !self.folds.spend(0, &named, spent) {
                        self.fail("a fold could not spend a counter".to_owned());
                    }
                }
                let before = self.folds.all[0].work;
                let ops = self
                    .folds
                    .author(0, &frontier, (&writer, counter), (&head, 0), &edits);
                let deep = matches!(ops, Err(sequence::Error::Limit(_)));
                match wanted {
                    Some(Ok(wanted)) if !deep => {
                        if wanted != ops.as_deref().ok().map(Op::bytes) {
                            self.fail(format!("a Head of {at}/{counter} parts from the fold of F"));
                        }
                    }
                    Some(Err(_)) if !deep => self.tally.unverified += 1,
                    _ => {}
                }
                plus(
                    &mut self.tally.resolve,
                    &less(&self.folds.all[0].work, &before),
                );
                self.tally.edits += edits.len() as u64;
                if deep {
                    self.deep(
                        at,
                        &frontier,
                        &built,
                        (&writer, counter),
                        (&head, 0),
                        &edits,
                    );
                    let own = &self.devices[at].own[self.devices[at].pushed + offset];
                    built.push(Committed {
                        row: Row {
                            writer,
                            counter,
                            stamp,
                            frontier,
                            ops: own.ops.clone(),
                        },
                        bytes: Rc::clone(&own.bytes),
                        root: Some(Root::Deep),
                        applied: None,
                        head: true,
                    });
                    continue;
                }
                let Ok(ops) = ops else {
                    self.fail(format!(
                        "a Head of {at}/{counter} did not author at the head"
                    ));
                    continue;
                };
                self.tally.heads += 1;
                let bytes = Rc::from(Op::bytes(&ops));
                built.push(Committed {
                    row: Row {
                        writer,
                        counter,
                        stamp,
                        frontier,
                        ops,
                    },
                    bytes,
                    root: None,
                    applied: None,
                    head: true,
                });
                continue;
            }
            if !tainted {
                self.tally.untainted += 1;
            }
            let mut wanted = None;
            if (self.tally.matched + self.tally.differed).is_multiple_of(self.stride) {
                self.tally.checked += 1;
                let filtered = self.folds.value(0, Some(&frontier)).encode();
                if filtered != self.exactly(&frontier, &built).encode() {
                    self.fail(format!("B(F) of {at}/{counter} is not the fold of F"));
                }
                wanted = Some(self.viewed(
                    &frontier,
                    &built,
                    (&writer, counter),
                    (&writer, clock),
                    &edits,
                ));
            }
            let before = self.folds.all[0].work;
            let ops = self
                .folds
                .author(0, &frontier, (&writer, counter), (&writer, clock), &edits);
            let deep = matches!(ops, Err(sequence::Error::Limit(_)));
            match wanted {
                Some(Ok(wanted)) if !deep => {
                    if wanted != ops.as_deref().ok().map(Op::bytes) {
                        self.fail(format!("{at}/{counter} resolved apart from the fold of F"));
                    }
                }
                Some(Err(_)) if !deep => self.tally.unverified += 1,
                _ => {}
            }
            if deep {
                self.deep(
                    at,
                    &frontier,
                    &built,
                    (&writer, counter),
                    (&writer, clock),
                    &edits,
                );
            }
            plus(
                &mut self.tally.resolve,
                &less(&self.folds.all[0].work, &before),
            );
            self.tally.edits += edits.len() as u64;
            let (ops, root) = match ops {
                Ok(ops) if Op::bytes(&ops) == *device_ops => {
                    self.tally.matched += 1;
                    (ops, None)
                }
                resolved => {
                    self.tally.differed += 1;
                    if !tainted && !deep {
                        self.fail(format!("{at}/{counter} resolved apart from an equal view"));
                    }
                    if let Ok(ops) = resolved {
                        (ops, None)
                    } else {
                        let own = &self.devices[at].own[self.devices[at].pushed + offset];
                        let root = if deep { Root::Deep } else { Root::Unresolved };
                        (own.ops.clone(), Some(root))
                    }
                }
            };
            let root = root.or_else(|| (roll < 8).then_some(Root::Reject));
            if root == Some(Root::Reject) && !self.folds.remove(0, &writer, counter) {
                self.fail("a rejected row would not leave the head's fold".to_owned());
            }
            let bytes = Rc::from(Op::bytes(&ops));
            built.push(Committed {
                row: Row {
                    writer,
                    counter,
                    stamp,
                    frontier,
                    ops,
                },
                bytes,
                root,
                applied: None,
                head: false,
            });
        }
        for entry in built.iter().rev() {
            if self.folds.all[0].holds(&entry.row.writer, entry.row.counter)
                && !self.folds.remove(0, &entry.row.writer, entry.row.counter)
            {
                self.fail("a push's row would not leave the head's fold".to_owned());
            }
        }
        self.tally.pushes += 1;
        let device = &mut self.devices[at];
        device.pushed += take;
        device.busy = true;
        self.flight.push((at, built));
    }

    /// docs/spec/runtime/limits/fields.yaml, Depth, against the fold of every row the head holds.
    fn deep(
        &mut self,
        at: usize,
        frontier: &Frontier,
        built: &[Committed],
        dot: (&Writer, u64),
        mint: (&Writer, u64),
        edits: &[Edit],
    ) {
        self.tally.deep += 1;
        let mut whole = self.folds.all[0].frontier();
        for entry in built.iter().filter(|entry| entry.root.is_none()) {
            whole.raise(entry.row.writer, entry.row.counter);
        }
        let refused = self
            .exact(&whole, built, Fold::TOP)
            .is_some_and(|mut fold| {
                matches!(
                    fold.author(Some(frontier), dot, mint, edits),
                    Err(sequence::Error::Limit(_))
                )
            });
        if !refused {
            self.fail(format!(
                "{at}/{} is refused at depth by the head alone",
                dot.1
            ));
        }
    }

    /// docs/spec/fields/merge.yaml, Frontier
    fn closed(&self, at: usize, named: &Frontier, built: &[Committed]) -> Frontier {
        let device = &self.devices[at];
        let own = named.get(&device.writer);
        let mut closed = named.clone();
        let mut join = |frontier: &Frontier| {
            for (writer, counter) in frontier.entries() {
                closed.raise(*writer, *counter);
            }
        };
        let at = device
            .joined
            .partition_point(|(counter, _)| *counter <= own);
        if let Some((_, held)) = at.checked_sub(1).and_then(|at| device.joined.get(at)) {
            join(held);
        }
        for entry in built {
            if entry.root.is_none() && entry.row.counter <= own {
                join(&entry.row.frontier);
            }
        }
        closed
    }

    /// docs/spec/fields/merge.yaml, Pending
    fn reordered(&self, at: usize, frontier: &Frontier) -> bool {
        let writer = self.devices[at].writer;
        let Some(first) = self.devices[at]
            .own
            .iter()
            .filter_map(|own| self.index.get(&(writer, own.counter)))
            .min()
        else {
            return false;
        };
        self.log[first + 1..].iter().any(|entry| {
            entry.row.writer != writer && entry.row.counter <= frontier.get(&entry.row.writer)
        })
    }

    fn tainted(&self, view: &[Viewed], built: &[Committed]) -> bool {
        view.iter().any(|(writer, counter, mine)| {
            let head = self.folds.all[0].holds(writer, *counter).then(|| {
                built
                    .iter()
                    .find(|entry| entry.row.writer == *writer && entry.row.counter == *counter)
                    .or_else(|| {
                        self.index
                            .get(&(*writer, *counter))
                            .map(|at| &self.log[*at])
                    })
                    .map(|entry| &entry.bytes)
            });
            head.flatten().map(|bytes| &**bytes) != mine.as_ref().map(|bytes| &**bytes)
        })
    }

    fn enter(&mut self, row: &Row) -> bool {
        let head = self.folds.all[0].frontier();
        let mut spent = unheld(&self.folds.all[0], &row.writer, row.counter, &row.frontier);
        for (writer, counter) in row.frontier.entries() {
            if *writer != row.writer
                && head.get(writer) < *counter
                && self.index.contains_key(&(*writer, *counter))
            {
                spent.push((*writer, *counter));
            }
        }
        for (writer, counter) in spent {
            if !self.folds.spend(0, &writer, counter) {
                self.fail("a fold could not spend a counter".to_owned());
            }
        }
        self.folds.hold(0, row)
    }

    fn commit(&mut self) {
        if self.flight.is_empty() {
            return;
        }
        let (at, mut built) = self
            .flight
            .swap_remove(self.random.index(self.flight.len()));
        if !built
            .iter()
            .all(|entry| entry.root.is_some() || self.covers(&entry.row))
        {
            self.devices[at].pushed -= built.len();
            self.devices[at].busy = false;
            self.begin(at);
            return;
        }
        for entry in &mut built {
            self.stamp += 1;
            entry.row.stamp = self.stamp;
        }
        let mut committed = Vec::with_capacity(built.len());
        for mut entry in built {
            if entry.root.is_none() {
                let joined = &mut self.devices[at].joined;
                let mut join = joined
                    .last()
                    .map_or_else(Frontier::default, |(_, held)| held.clone());
                for (writer, counter) in entry.row.frontier.entries() {
                    join.raise(*writer, *counter);
                }
                joined.push((entry.row.counter, join));
            }
            if entry.root.is_none() && !self.enter(&entry.row) {
                self.tally.unheld += 1;
                self.unheld.insert((entry.row.writer, entry.row.counter));
            }
            if entry.root.is_none() && (entry.head || self.random.below(2) == 0) {
                self.render(&mut entry);
            }
            self.index
                .insert((entry.row.writer, entry.row.counter), self.log.len());
            committed.push(entry.clone());
            self.log.push(entry);
        }
        self.reply(at, &committed);
        self.devices[at].busy = false;
    }

    /// docs/spec/fields/log.yaml, Dead
    fn covers(&self, row: &Row) -> bool {
        !(self.seeded || self.floors)
            || self
                .floor
                .entries()
                .iter()
                .all(|(held, counter)| *held == row.writer || row.frontier.get(held) >= *counter)
    }

    /// docs/spec/fields/log.yaml, Judged
    fn render(&mut self, entry: &mut Committed) {
        let row = &entry.row;
        let minted = usize::try_from(row.ops.iter().map(Op::minted).sum::<u64>()).unwrap_or(0);
        let shown = self.items + self.rendered.values().sum::<usize>();
        let mut view = self.view();
        view.raise(row.writer, row.counter);
        let root = if shown + minted > self.bound {
            Some(Root::Bound)
        } else {
            self.judged(&view).then_some(Root::Render)
        };
        if let Some(root) = root {
            entry.root = Some(root);
            if self.folds.all[0].holds(&row.writer, row.counter)
                && !self.folds.remove(0, &row.writer, row.counter)
            {
                self.fail("a refused render would not leave the head's fold".to_owned());
            }
            return;
        }
        self.rendered.insert((row.writer, row.counter), minted);
        self.shown.raise(row.writer, row.counter);
    }

    fn view(&self) -> Frontier {
        let mut view = self.committed.clone();
        for (writer, counter) in self.shown.entries() {
            view.raise(*writer, *counter);
        }
        view
    }

    /// docs/spec/fields/log.yaml, Judged
    fn judged(&mut self, view: &Frontier) -> bool {
        let fold = &mut self.folds.all[0];
        let before = fold.work;
        let read = fold.value(Some(view));
        let past = match read {
            Ok(_) => false,
            Err(sequence::Error::Limit(_)) => {
                measured(fold, Some(view), read, &mut self.folds.oracle);
                true
            }
            Err(error) => {
                self.fail(format!("a render failed apart from its depth: {error:?}"));
                false
            }
        };
        self.folds.all[0].work = before;
        past
    }

    /// docs/spec/fields/merge.yaml, Answered
    fn reply(&mut self, at: usize, built: &[Committed]) {
        let (device, fold) = (&self.devices[at], &self.folds.all[at + 1]);
        let writer = device.writer;
        let differs = built.iter().any(|entry| {
            let counter = entry.row.counter;
            match entry.root {
                Some(_) => fold.pending(&writer, counter),
                None => {
                    !fold.holds(&writer, counter)
                        || device.own(counter).is_none_or(|own| {
                            let own = &device.own[own];
                            *own.bytes != *entry.bytes || own.frontier != entry.row.frontier
                        })
                }
            }
        });
        if !differs {
            return;
        }
        self.catch(at);
        self.carry(at, built);
        for entry in built {
            self.answer(at, entry);
        }
        self.rebuild(at);
    }

    /// docs/spec/fields/merge.yaml, Carried
    fn carry(&mut self, at: usize, built: &[Committed]) {
        let writer = self.devices[at].writer;
        let mut named = Frontier::default();
        let raise = |named: &mut Frontier, frontier: &Frontier| {
            for (writer, counter) in frontier.entries() {
                named.raise(*writer, *counter);
            }
        };
        for answered in built.iter().filter(|answered| answered.root.is_none()) {
            raise(&mut named, &answered.row.frontier);
        }
        for entry in self.log[self.settled..].iter().rev() {
            if entry.root.is_none() && entry.row.counter <= named.get(&entry.row.writer) {
                raise(&mut named, &entry.row.frontier);
            }
        }
        for index in self.settled..self.log.len() {
            let entry = &self.log[index];
            let (held, counter) = (entry.row.writer, entry.row.counter);
            if entry.root.is_some()
                || held == writer
                || counter > named.get(&held)
                || self.folds.all[at + 1].holds(&held, counter)
            {
                continue;
            }
            if !self.folds.all[0].holds(&held, counter) {
                if !self.folds.spend(at + 1, &held, counter) {
                    self.fail("a fold could not spend a counter".to_owned());
                }
                self.devices[at].file(Filed::Spent(held, counter));
                continue;
            }
            let entry = entry.clone();
            if !self.folds.hold(at + 1, &entry.row) {
                self.fail(format!("device {at} could not hold a carried row"));
                continue;
            }
            self.tally.carried += 1;
            self.devices[at].file(Filed::Held(entry.row.clone()));
            self.devices[at].carried.push(entry);
        }
    }

    fn answer(&mut self, at: usize, entry: &Committed) {
        let writer = self.devices[at].writer;
        let counter = entry.row.counter;
        let Some(index) = self.devices[at].own(counter) else {
            return;
        };
        if entry.root.is_some() {
            if self.folds.all[at + 1].pending(&writer, counter) {
                if !self.folds.replace(at + 1, &writer, counter, None) {
                    self.fail(format!("device {at} could not drop its refused {counter}"));
                    self.dropped.insert(at + 1);
                }
                let replaced = self.devices[at].own[index].ops.clone();
                self.devices[at].rebase(counter, &replaced);
            }
            self.devices[at].answered(writer, counter, Filed::Spent(writer, counter));
            self.tally.replaced += 1;
            return;
        }
        self.devices[at].own[index].answered = true;
        self.devices[at].own[index].rebased = false;
        let own = &self.devices[at].own[index];
        let same = *own.bytes == *entry.bytes && own.frontier == entry.row.frontier;
        if same && self.folds.all[at + 1].holds(&writer, counter) {
            return;
        }
        let row = Row {
            writer,
            counter,
            stamp: PENDING,
            frontier: entry.row.frontier.clone(),
            ops: entry.row.ops.clone(),
        };
        if !self.folds.all[at + 1].ready(&row) {
            self.tally.waited += 1;
            self.fail(format!("device {at} waits on what {counter} names"));
        }
        if !self.folds.replace(at + 1, &writer, counter, Some(&row)) {
            self.fail(format!("device {at} could not replace {counter}"));
            self.dropped.insert(at + 1);
        }
        if let Some(ordinal) = self.devices[at].ordinals.get(&(writer, counter)).copied() {
            self.devices[at].filed[ordinal] = Some(Filed::Held(row.clone()));
        }
        let mut replaced = self.devices[at].own[index].ops.clone();
        replaced.extend_from_slice(&entry.row.ops);
        self.devices[at].rebase(counter, &replaced);
        self.tally.replaced += 1;
        let own = &mut self.devices[at].own[index];
        own.ops.clone_from(&entry.row.ops);
        own.frontier.clone_from(&entry.row.frontier);
        own.bytes = Rc::clone(&entry.bytes);
    }

    /// docs/spec/fields/merge.yaml, Replaced
    fn rebuild(&mut self, at: usize) {
        if self.purged || self.seeded {
            return;
        }
        self.tally.rebuilt += 1;
        if !self.tally.rebuilt.is_multiple_of(self.stride.div_ceil(4)) {
            return;
        }
        let device = &self.devices[at];
        let writer = device.writer;
        let mut fold = Fold::new(schema(), Fold::TOP);
        let (mut failed, mut stale) = (false, false);
        for (index, entry) in self.log[..device.learned].iter().enumerate() {
            if device.waiting.contains(&index) {
                continue;
            }
            if entry.applied == Some(true) {
                failed |= fold.apply(&entry.row).is_err();
            } else {
                failed |= fold.spend(&entry.row.writer, entry.row.counter).is_err();
            }
        }
        let mut waiting: Vec<(Row, Option<&Own>)> = device
            .carried
            .iter()
            .filter(|entry| self.folds.all[at + 1].holds(&entry.row.writer, entry.row.counter))
            .map(|entry| (entry.row.clone(), None))
            .collect();
        for own in &device.own {
            if self.folds.all[at + 1].holds(&writer, own.counter) {
                let row = Row {
                    writer,
                    counter: own.counter,
                    stamp: PENDING,
                    frontier: own.frontier.clone(),
                    ops: own.ops.clone(),
                };
                waiting.push((row, (!own.answered).then_some(own)));
            }
        }
        while !waiting.is_empty() && !failed && !stale {
            let before = waiting.len();
            let mut later = Vec::new();
            let mut stuck = HashSet::new();
            for (row, own) in waiting {
                if stuck.contains(&row.writer) || !fold.ready(&row) {
                    stuck.insert(row.writer);
                    later.push((row, own));
                    continue;
                }
                match own {
                    None => failed |= fold.hold(&row).is_err(),
                    Some(own) => match fold.author(
                        Some(&row.frontier),
                        (&writer, row.counter),
                        (&writer, own.clock),
                        &own.edits,
                    ) {
                        Ok(ops) => stale |= *Op::bytes(&ops) != *own.bytes,
                        Err(_) => stale = true,
                    },
                }
                if stale {
                    break;
                }
            }
            if later.len() == before {
                let (mut spent, mut broken) = (false, false);
                for (row, _) in &later {
                    for (named, counter) in row.frontier.entries() {
                        if *named != row.writer
                            && fold.frontier().get(named) < *counter
                            && !self.folds.all[at + 1].holds(named, *counter)
                        {
                            broken |= fold.spend(named, *counter).is_err();
                            spent = true;
                        }
                    }
                }
                failed = !spent || broken;
            }
            waiting = later;
        }
        if stale {
            self.tally.stale += 1;
        } else if failed {
            self.fail(format!("device {at} holds what it cannot rebuild"));
        } else if fold.shape() != self.folds.all[at + 1].shape() {
            self.fail(format!("device {at} parts from its rebuild"));
        } else {
            self.tally.equal += 1;
        }
    }

    /// docs/spec/fields/log.yaml, Settled
    fn settle(&mut self, slice: usize) {
        let end = (self.settled + slice).min(self.log.len());
        let mut limit = end - self.settled;
        let mut decided = self.settled;
        let mut items = self.items + self.rendered.values().sum::<usize>();
        while self.settled < end {
            let to = (self.settled + limit.max(1)).min(end);
            for at in decided..to {
                let row = &self.log[at].row;
                let minted = row.ops.iter().map(Op::minted).sum::<u64>();
                let open = self.log[at].root.is_none() && self.shown.get(&row.writer) < row.counter;
                if open && items + usize::try_from(minted).unwrap_or(0) > self.bound {
                    self.log[at].root = Some(Root::Bound);
                } else if open && self.random.below(100) == 0 {
                    self.log[at].root = Some(Root::Halve);
                } else if self.log[at].root.is_none()
                    && !self.rendered.contains_key(&(row.writer, row.counter))
                {
                    items += usize::try_from(minted).unwrap_or(0);
                }
            }
            decided = decided.max(to);
            if self.deepens(self.settled, to) {
                if to - self.settled > 1 {
                    limit = (to - self.settled) / 2;
                    continue;
                }
                let row = &self.log[self.settled].row;
                if self.shown.get(&row.writer) >= row.counter {
                    self.fail(format!(
                        "a shown row {} fails its settle's render",
                        row.counter
                    ));
                } else {
                    self.log[self.settled].root = Some(Root::Render);
                    self.tally.flipped += 1;
                }
            }
            for at in self.settled..to {
                self.fold(at);
            }
            if self.deepens(to, to) {
                self.fail(format!(
                    "a settle through {} commits a render past its depth",
                    self.log[to - 1].row.counter
                ));
            }
            self.settled = to;
            limit = limit.max(1) * 2;
        }
    }

    /// docs/spec/fields/log.yaml, Judged
    fn deepens(&mut self, from: usize, to: usize) -> bool {
        let mut view = self.view();
        let mut out: Vec<(Writer, u64)> = Vec::new();
        let mut treed_any = from == to;
        for entry in &self.log[from..to] {
            let row = &entry.row;
            let names = |(writer, counter): &(Writer, u64)| {
                *writer != row.writer && row.frontier.get(writer) >= *counter
            };
            if entry.root.is_some()
                || !self.folds.all[0].holds(&row.writer, row.counter)
                || out.iter().any(names)
            {
                out.push((row.writer, row.counter));
                continue;
            }
            treed_any |= treed(row);
            view.raise(row.writer, row.counter);
        }
        treed_any && self.judged(&view)
    }

    fn fold(&mut self, at: usize) {
        let row = self.log[at].row.clone();
        self.rendered.remove(&(row.writer, row.counter));
        let minted = row.ops.iter().map(Op::minted).sum::<u64>();
        let before = self.folds.all[0].work;
        let applied = self.finish(at, &row);
        plus(
            &mut self.tally.settle,
            &less(&self.folds.all[0].work, &before),
        );
        self.tally.settled += 1;
        self.log[at].applied = Some(applied);
        self.committed.raise(row.writer, row.counter);
        if applied {
            self.items += usize::try_from(minted).unwrap_or(0);
            self.tally.rows += 1;
            self.tally.ops += row.ops.len() as u64;
        }
        if applied && self.unheld.contains(&(row.writer, row.counter)) {
            self.fail(format!(
                "{}/{} applied though refused a hold",
                self.index[&(row.writer, row.counter)],
                row.counter
            ));
        }
    }

    fn finish(&mut self, at: usize, row: &Row) -> bool {
        let (writer, counter) = (row.writer, row.counter);
        let pending = self.folds.all[0].pending(&writer, counter);
        if self.log[at].root.is_some() {
            if pending {
                if !self.folds.refuse(0, &writer, counter) {
                    self.fail(format!("the head could not refuse {counter}"));
                    self.dropped.insert(0);
                }
            } else if !self.folds.spend(0, &writer, counter) {
                self.fail("a fold could not spend a counter".to_owned());
            }
            self.unhold(at + 1);
            return false;
        }
        if pending && self.folds.all[0].holds(&writer, counter) {
            if !self.folds.settle(0, &writer, counter, row.stamp) {
                self.fail(format!("the head could not settle {counter}"));
            }
            return true;
        }
        if pending && !self.folds.remove(0, &writer, counter) {
            self.fail(format!("the head could not drop an unheld {counter}"));
        }
        match self.folds.applied(0, row) {
            Ok(()) => true,
            Err(error) => {
                if !pending && !self.unheld.contains(&(writer, counter)) {
                    self.fail(format!("the head could not fold {counter}: {error:?}"));
                }
                if !self.folds.spend(0, &writer, counter) {
                    self.fail("a fold could not spend a counter".to_owned());
                }
                false
            }
        }
    }

    /// docs/spec/fields/merge.yaml, Unheld
    fn unhold(&mut self, from: usize) {
        for at in from..self.log.len() {
            let (writer, counter) = (self.log[at].row.writer, self.log[at].row.counter);
            let head = &self.folds.all[0];
            if head.pending(&writer, counter)
                && !head.holds(&writer, counter)
                && !head.withheld(&writer, counter)
                && !self.folds.spend(0, &writer, counter)
            {
                self.fail("a fold could not spend a counter".to_owned());
            }
        }
    }

    /// docs/spec/fields/merge.yaml, Replaced: device `at` reopens, its fold built again from
    /// what it filed in the order `fields_fold` replays it, its held rows restored by its writer,
    /// and reads as it did.
    fn reopen(&mut self, at: usize) {
        if self.purged || self.seeded {
            return;
        }
        self.tally.reopened += 1;
        let before = self.folds.value(at + 1, None).encode();
        if self.reload(at) && self.folds.value(at + 1, None).encode() != before {
            self.tally.apart += 1;
            self.fail(format!("device {at} reads apart once it reopens"));
        }
    }

    fn reload(&mut self, at: usize) -> bool {
        let fold = at + 1;
        let writer = self.devices[at].writer;
        let filed: Vec<Filed> = self.devices[at].filed.iter().flatten().cloned().collect();
        if !self.folds.renew(fold, None) {
            self.fail(format!("device {at} could not reopen"));
            return false;
        }
        let (mut waiting, mut held) = (Vec::new(), Vec::new());
        for logged in filed {
            match logged {
                Filed::Held(_) => held.push(logged),
                logged => self.replay(fold, logged, &writer, &mut waiting),
            }
        }
        while !waiting.is_empty() || !held.is_empty() {
            let before = waiting.len() + held.len();
            for logged in std::mem::take(&mut waiting) {
                self.replay(fold, logged, &writer, &mut waiting);
            }
            if waiting.len() + held.len() < before {
                continue;
            }
            for logged in std::mem::take(&mut held) {
                self.replay(fold, logged, &writer, &mut held);
            }
            if waiting.len() + held.len() == before {
                self.fail(format!("device {at} reopens a row before what it names"));
                return false;
            }
        }
        if !self.folds.refold(fold) {
            self.fail(format!("device {at} could not refold"));
            return false;
        }
        true
    }

    fn replay(&mut self, fold: usize, logged: Filed, reader: &Writer, waiting: &mut Vec<Filed>) {
        let writer = logged.writer();
        if waiting.iter().any(|earlier| earlier.writer() == writer) {
            waiting.push(logged);
            return;
        }
        let row = match &logged {
            Filed::Settled(row) | Filed::Held(row) => row,
            Filed::Spent(writer, counter) => {
                if !self.folds.spend(fold, writer, *counter) {
                    self.fail("a fold could not spend a counter".to_owned());
                }
                return;
            }
        };
        if !self.folds.all[fold].ready(row) {
            waiting.push(logged);
            return;
        }
        let replayed = match &logged {
            Filed::Held(row) => self.folds.restore(fold, row, reader),
            Filed::Settled(row) => self.folds.apply(fold, row),
            Filed::Spent(..) => true,
        };
        if !replayed {
            self.fail(format!("a reopened fold could not replay {}", row.counter));
        }
    }

    fn learn(&mut self, at: usize) {
        if self.grouped && self.random.below(8) != 0 {
            return;
        }
        if self.devices[at].online {
            self.catch(at);
        }
    }

    /// docs/spec/fields/merge.yaml, Ready
    fn catch(&mut self, at: usize) {
        let mut reading: Vec<usize> = (self.devices[at].learned..self.settled).collect();
        if self.grouped {
            let mut writers: Vec<Writer> = Vec::new();
            for index in &reading {
                if !writers.contains(&self.log[*index].row.writer) {
                    writers.push(self.log[*index].row.writer);
                }
            }
            let mut rank = self.devices[at].caught;
            self.devices[at].caught += 1;
            let mut ordered = Vec::with_capacity(writers.len());
            while !writers.is_empty() {
                let len = writers.len() as u64;
                ordered.push(writers.remove(usize::try_from(rank % len).unwrap_or(0)));
                rank /= len;
            }
            reading.sort_by_key(|index| {
                let writer = &self.log[*index].row.writer;
                (ordered.iter().position(|held| held == writer), *index)
            });
        }
        let mut waiting = std::mem::take(&mut self.devices[at].waiting);
        waiting.extend(reading);
        let mut progressed = true;
        while progressed {
            progressed = false;
            let mut later = VecDeque::new();
            let mut blocked: HashSet<Writer> = HashSet::new();
            while let Some(index) = waiting.pop_front() {
                let writer = self.log[index].row.writer;
                if blocked.contains(&writer) || !self.caught(at, index) {
                    blocked.insert(writer);
                    later.push_back(index);
                } else {
                    progressed = true;
                }
            }
            waiting = later;
        }
        self.devices[at].waiting = waiting;
        self.devices[at].learned = self.settled;
    }

    fn caught(&mut self, at: usize, index: usize) -> bool {
        let fold = at + 1;
        let writer = self.devices[at].writer;
        let (row, bytes, applied) = (
            self.log[index].row.clone(),
            Rc::clone(&self.log[index].bytes),
            self.log[index].applied == Some(true),
        );
        let (held, counter) = (row.writer, row.counter);
        if applied && !self.folds.all[fold].ready(&row) {
            return false;
        }
        let mut same = true;
        if held == writer {
            let Some(own) = self.devices[at].own.pop_front() else {
                self.fail(format!("device {at} learned {counter} it never wrote"));
                return true;
            };
            if own.counter != counter {
                self.fail(format!("device {at} learned {counter} out of order"));
            }
            same = *own.bytes == *bytes && own.frontier == row.frontier;
            self.devices[at].pushed -= 1;
        } else {
            self.devices[at]
                .carried
                .retain(|entry| entry.row.writer != held || entry.row.counter != counter);
        }
        let pending = self.folds.all[fold].pending(&held, counter);
        let filed = if applied {
            Filed::Settled(row.clone())
        } else {
            Filed::Spent(held, counter)
        };
        if !pending {
            if !applied {
                if !self.folds.spend(fold, &held, counter) {
                    self.fail("a fold could not spend a counter".to_owned());
                }
                let device = &mut self.devices[at];
                if !device.answered(held, counter, filed) && held != writer {
                    device.file(Filed::Spent(held, counter));
                }
                return true;
            }
            let known = self.folds.all[fold].holds(&held, counter);
            return match self.folds.applied(fold, &row) {
                Ok(()) => {
                    let device = &mut self.devices[at];
                    if !device.answered(held, counter, Filed::Settled(row.clone())) && !known {
                        if held == writer {
                            device.below(Filed::Settled(row), counter);
                        } else {
                            device.file(Filed::Settled(row));
                        }
                    }
                    true
                }
                Err(sequence::Error::Missing(_)) if held != writer => false,
                Err(_) => {
                    self.fail(format!("device {at} could not apply a settled row"));
                    true
                }
            };
        }
        if !applied {
            if !self.folds.spend(fold, &held, counter) {
                self.fail("a fold could not spend a counter".to_owned());
            }
            if !self.folds.replace(fold, &held, counter, None) {
                self.fail(format!("device {at} could not drop a refused row"));
                self.dropped.insert(fold);
            }
            self.devices[at].answered(held, counter, filed);
            self.tally.replaced += 1;
            return true;
        }
        if (!same || !self.folds.all[fold].holds(&held, counter))
            && !self.folds.replace(fold, &held, counter, Some(&row))
        {
            self.fail(format!("device {at} could not swap a settled row"));
            self.dropped.insert(fold);
        }
        if !self.folds.settle(fold, &held, counter, row.stamp) {
            self.fail(format!("device {at} could not settle {counter}"));
        }
        self.devices[at].answered(held, counter, filed);
        true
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
        let mut fold = Fold::new(schema(), Fold::TOP);
        let pending = Writer::replica("fold pending");
        let edits = written(&mut self.random, &Value::Null, self.tree);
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

    #[expect(
        clippy::too_many_lines,
        reason = "the closing writes and their depth verdicts"
    )]
    fn closing(&mut self, applied: &[Row]) -> Json {
        let stride = (applied.len() / 16).max(1);
        let mut views: Vec<Frontier> = applied[applied.len() / 2..]
            .iter()
            .step_by(stride)
            .map(|row| self.closure(&row.frontier))
            .filter(|view| {
                self.floor
                    .entries()
                    .iter()
                    .all(|(writer, counter)| view.get(writer) >= *counter)
            })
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
        let (mut clock, mut wrote, mut deep) = (1, 0, 0);
        let mut settled: Vec<Row> = Vec::new();
        for counter in 1..=WRITES {
            let mut view = views[self.random.index(views.len())].clone();
            view.raise(writer, counter - 1);
            let read = self.folds.read(0, Some(&view));
            let unread = matches!(read, Err(sequence::Error::Limit(_)));
            let target = rewritten(&mut self.random, &read.unwrap_or(Value::Null), self.tree);
            let written = (!unread).then(|| {
                self.folds
                    .write(0, &view, (&writer, counter, clock), &target)
            });
            let ops = match written {
                Some(Ok(ops)) => ops,
                None | Some(Err(sequence::Error::Limit(_))) => {
                    deep += 1;
                    let whole = self.folds.all[0].frontier();
                    let refused = self.exact(&whole, &[], Fold::TOP).is_some_and(|mut fold| {
                        let read = settled
                            .iter()
                            .all(|row| fold.apply(row).is_ok())
                            .then(|| fold.value(Some(&view)));
                        match read {
                            Some(Err(sequence::Error::Limit(_))) => unread,
                            Some(Ok(_)) => {
                                !unread
                                    && matches!(
                                        fold.write(
                                            Some(&view),
                                            (&writer, counter),
                                            (&writer, clock),
                                            &target
                                        ),
                                        Err(sequence::Error::Limit(_))
                                    )
                            }
                            _ => false,
                        }
                    });
                    if !refused {
                        self.fail(format!(
                            "write {counter} is refused at depth by the head alone"
                        ));
                    }
                    continue;
                }
                Some(Err(error)) => {
                    self.fail(format!(
                        "a written value refused at write {counter}: {error:?}"
                    ));
                    continue;
                }
            };
            let stamp = PENDING - 1 - WRITES + counter;
            settled.push(Row {
                writer,
                counter,
                stamp,
                frontier: view.clone(),
                ops: ops.clone(),
            });
            clock += ops.iter().map(Op::minted).sum::<u64>();
            self.folds.settle(0, &writer, counter, stamp);
            view.raise(writer, counter);
            let shown = self.folds.value(0, Some(&view));
            if plain(&shown).encode() == plain(&target).encode() {
                wrote += 1;
            } else {
                let parted: Vec<String> = [
                    "body", "ids", "items", "likes", "meta", "nodes", "state", "tags", "title",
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
            "deep": deep,
        })
    }

    #[expect(
        clippy::too_many_lines,
        reason = "every law the gate holds, checked once"
    )]
    fn checks(&mut self, orders: usize) -> Json {
        self.audit();
        let head = self.folds.all[0].shape();
        if matches!(self.folds.read(0, None), Err(sequence::Error::Limit(_))) {
            self.fail("the head ends rendered past its depth".to_owned());
        }
        let value = self.folds.value(0, None).encode();
        let mut converged = 0;
        if !self.purged && self.folds.all[0].items() != self.items {
            let items = self.folds.all[0].items();
            self.fail(format!(
                "the head holds {items} items, {} settled",
                self.items
            ));
        }
        let compact = self.purged || self.seeded;
        for at in 0..self.devices.len() {
            let agreed = self.folds.value(at + 1, None).encode() == value;
            if (compact || self.folds.all[at + 1].shape() == head) && agreed {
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
        let views: Vec<Frontier> = if compact {
            applied[applied.len() / 2..]
                .iter()
                .step_by((applied.len() / 8).max(1))
                .map(|row| self.closure(&row.frontier))
                .filter(|view| {
                    self.floor
                        .entries()
                        .iter()
                        .all(|(writer, counter)| view.get(writer) >= *counter)
                })
                .collect()
        } else {
            Vec::new()
        };
        for view in &views {
            let shown = self.folds.value(0, Some(view)).encode();
            for at in 0..self.devices.len() {
                if self.folds.value(at + 1, Some(view)).encode() != shown {
                    self.fail(format!("device {at} reads apart from the head at a view"));
                }
            }
        }
        let settled: Vec<(Row, bool)> = self.log[..self.settled]
            .iter()
            .map(|entry| (entry.row.clone(), entry.applied == Some(true)))
            .collect();
        let rows: Vec<Row> = settled.iter().map(|(row, _)| row.clone()).collect();
        let mut folded = 0;
        let mut apply = Work::default();
        let orders = if compact { 1 } else { orders };
        for round in 0..orders {
            let Some(order) = self.order(&rows) else {
                self.fail("the applied rows have no causal order".to_owned());
                continue;
            };
            let mut fold = Fold::new(schema(), Fold::TOP);
            let errors = order
                .iter()
                .filter(|at| {
                    let (row, applied) = &settled[**at];
                    if *applied {
                        return fold.apply(row).is_err();
                    }
                    fold.spend(&row.writer, row.counter).is_err()
                })
                .count();
            if round == 0 {
                apply = fold.work;
            }
            if errors == 0 && (compact || fold.shape() == head) {
                folded += 1;
            } else {
                self.fail(format!("a causal order folds apart ({errors} refused)"));
            }
        }
        let (arrived, early) = if compact {
            (true, 0)
        } else {
            self.arrive(&settled, &head)
        };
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
            if compact {
                break;
            }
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
            "deep": roots(Root::Deep),
            "shallow": self.tally.shallow,
            "unread": self.tally.unread,
            "bound": roots(Root::Bound),
            "halve": roots(Root::Halve),
            "render": roots(Root::Render),
            "flipped": self.tally.flipped,
        });
        let closure = self.order(&logged).is_some_and(|order| {
            let mut fold = Fold::new(schema(), Fold::TOP);
            let mut cascaded: Vec<(Writer, u64)> = order
                .iter()
                .filter(|at| {
                    let (row, candidate) = &candidates[**at];
                    let refused = !candidate || fold.apply(row).is_err();
                    let unspent = refused && fold.spend(&row.writer, row.counter).is_err();
                    *candidate && refused || unspent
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
        let oracle = &self.folds.oracle;
        if oracle.shallow > 0 {
            let shallow = oracle.shallow;
            self.fail(format!("{shallow} reads refused at depth render within it"));
        }
        let oracle =
            json!({ "refused": self.folds.oracle.refused, "shallow": self.folds.oracle.shallow });
        let reads = per(&self.folds.reads, self.folds.read);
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
            "replaced": tally.replaced,
            "carried": tally.carried,
            "rebuilt": { "replies": tally.rebuilt, "equal": tally.equal, "stale": tally.stale },
            "reopened": { "times": tally.reopened, "apart": tally.apart },
            "viewed": tally.viewed,
            "unverified": tally.unverified,
            "oracle": oracle,
            "purged": self.purged,
            "purges": tally.purges,
            "unheld": tally.unheld,
            "slots": { "nodes": slots[0], "live": slots[1], "rows": slots[2], "held": slots[3] },
            "closing": closing,
            "filters": tally.checked,
            "closed": format!("{closed}/{}", applied.len().div_ceil(stride)),
            "views": views.len(),
            "orders": format!("{folded}/{orders}"),
            "arrived": arrived,
            "early": early,
            "seats": format!("{}/{}", self.folds.seats.checked - self.folds.seats.failed, self.folds.seats.checked),
            "sides": { "left": self.folds.seats.left, "right": self.folds.seats.right },
            "closure": closure,
            "converged": format!("{converged}/{}", self.devices.len()),
            "apply": per(&apply, tally.ops),
            "resolve": per(&tally.resolve, tally.edits),
            "settle": per(&tally.settle, tally.settled),
            "devices": per(&devices, tally.ops * self.devices.len() as u64),
            "reads": reads,
            "failures": tally.failures,
        })
    }
}

pub(crate) fn run(args: &[String]) -> Result<(), String> {
    let result = match args.split_first() {
        Some((command, rest)) if command == "gate" => gate(rest),
        Some((command, _)) if command == "restored" => restored(),
        Some((command, rest)) if command == "outnamed" => outnamed(rest.first()),
        Some((command, _)) if command == "deepest" => deepest(),
        Some((command, rest)) if command == "typing" => typing(rest),
        Some((command, rest)) if command == "write" => writes(rest),
        Some((command, _)) if command == "laws" => laws::run(),
        Some((command, rest)) if command == "dependents" => dependents(rest.first()),
        Some((command, rest)) if command == "unwritten" => unwritten(rest.first()),
        Some((command, rest)) if command == "cleared" => cleared(rest.first()),
        Some((command, rest)) if command == "emptied" => emptied(rest.first()),
        Some((command, rest)) if command == "enclosed" => enclosed(rest.first()),
        Some((command, rest)) if command == "inverted" => inverted(rest.first()),
        Some((command, rest)) if command == "crossed" => crossed(rest.first()),
        Some((command, rest)) if command == "marks" => marks::run(rest.first()),
        Some((command, rest)) if command == "trace" => trace(rest),
        Some((command, rest)) if command == "sweep" => swept_one(rest),
        Some((command, rest)) if command == "seed" => seed_floors(rest),
        Some((command, rest)) if command == "snapshot" => snapshots(rest),
        Some((command, rest)) if command == "lag" => seed_lag(rest),
        Some((command, rest)) if command == "replay" => rest.iter().try_fold(true, |agreed, path| {
            for line in replay(path)? {
                println!("{path} {line}");
            }
            Ok(agreed)
        }),
        _ => Err("usage: bench merge fold gate <steps> <writers>... | deepest | typing <n> | write <bytes>... | laws | dependents [out.json] | unwritten [out.json] | cleared [out.json] | emptied [out.json] | enclosed [out.json] | inverted [out.json] | crossed [out.json] | marks [out.json] | outnamed [out.json] | sweep <writers> <seed> <form>... [out.json] | trace <seed> <steps> <writers> <out.json> [purged|cycles|seeded|grouped|reopened] | seed <writers>... | snapshot <n> | lag <writers>... | replay <trace.json>...".into()),
    };
    match result {
        Ok(true) => Ok(()),
        Ok(false) => Err("the fold parts from its laws".to_owned()),
        Err(error) => Err(error.to_string()),
    }
}
