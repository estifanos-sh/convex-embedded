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

use sequence::fold::{Fold, Form, Frontier, Op, PENDING, Placed, Row, Side, Work};
use sequence::{Change, Edit, Id, Kind, Step, Values, Writer};
use serde_json::{Value as Json, json};
use value::{Limits, Object, Value};

use super::apps::mutate;
use super::kinds::named;
use super::kinds::short;

mod laws;
mod marks;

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

struct Standing {
    name: &'static str,
    held: Vec<Change>,
    replaced: Vec<Change>,
    on: Vec<Change>,
    then: Vec<Change>,
    reheld: u64,
}

fn typed(rank: u32, text: &str) -> Change {
    Change::Insert {
        rank,
        text: text.to_owned(),
    }
}

fn cut(rank: u32, len: u32) -> Change {
    Change::Delete { rank, len }
}

fn marked(from: u32, to: u32) -> Change {
    Change::Mark {
        from,
        to,
        key: "b".to_owned(),
        value: Some(Value::Boolean(true)),
        covers: Vec::new(),
    }
}

/// docs/spec/fields/merge.yaml, Dependents
#[expect(clippy::too_many_lines, reason = "one table of what stands on a row")]
fn dependents(out: Option<&String>) -> Result<bool, Fail> {
    let standings = [
        Standing {
            name: "a delete across an insert",
            held: vec![typed(2, "XX")],
            replaced: vec![typed(2, "XYZ")],
            on: vec![cut(1, 4)],
            then: Vec::new(),
            reheld: 1,
        },
        Standing {
            name: "a mark across an insert",
            held: vec![typed(2, "XX")],
            replaced: vec![typed(2, "XYZ")],
            on: vec![marked(1, 5)],
            then: Vec::new(),
            reheld: 1,
        },
        Standing {
            name: "a mark across a delete",
            held: vec![cut(2, 1)],
            replaced: vec![cut(1, 1)],
            on: vec![marked(0, 3)],
            then: Vec::new(),
            reheld: 0,
        },
        Standing {
            name: "a mark over what the answer deletes",
            held: vec![cut(2, 1)],
            replaced: vec![cut(1, 1)],
            on: vec![marked(0, 2)],
            then: Vec::new(),
            reheld: 0,
        },
        Standing {
            name: "a mark naming a delete, both across an insert",
            held: vec![typed(2, "XX")],
            replaced: vec![typed(2, "XYZ")],
            on: vec![cut(1, 4)],
            then: vec![marked(0, 2)],
            reheld: 1,
        },
        Standing {
            name: "a mark and a delete in one row across an insert",
            held: vec![typed(2, "XX")],
            replaced: vec![typed(2, "XYZ")],
            on: vec![marked(1, 5), cut(1, 4)],
            then: Vec::new(),
            reheld: 1,
        },
        Standing {
            name: "an insert on a minted scalar",
            held: vec![typed(2, "XX")],
            replaced: vec![typed(2, "XYZ")],
            on: vec![typed(3, "q")],
            then: Vec::new(),
            reheld: 2,
        },
        Standing {
            name: "a row that only knows",
            held: vec![typed(2, "XX")],
            replaced: vec![typed(2, "XYZ")],
            on: vec![typed(0, "q")],
            then: Vec::new(),
            reheld: 1,
        },
    ];
    let (other, writer) = (Writer::replica("fold other"), Writer::replica("fold own"));
    let edits = |changes: &[Change]| -> Vec<Edit> {
        changes
            .iter()
            .map(|change| Edit {
                path: vec![key("body")],
                change: change.clone(),
            })
            .collect()
    };
    let mut folds = Folds {
        all: (0..standings.len() * 2)
            .map(|_| Fold::new(schema(), Fold::TOP))
            .collect(),
        trace: out.map(|_| Trace::default()),
        seats: Seats::default(),
        seated: false,
        reads: Work::default(),
        read: 0,
        oracle: Oracle::default(),
    };
    let mut agreed = true;
    for (at, standing) in standings.iter().enumerate() {
        let (device, fresh) = (at * 2, at * 2 + 1);
        let mut origin = Fold::new(schema(), Fold::TOP);
        let ops = origin
            .author(
                None,
                (&other, 1),
                (&other, 1000),
                &edits(&[typed(0, "abcd")]),
            )
            .map_err(|error| format!("{error:?}"))?;
        let base = Row {
            writer: other,
            counter: 1,
            stamp: 1,
            frontier: Frontier::default(),
            ops,
        };
        let row =
            |changes: &[Change], counter: u64, clock: u64, on: &[&Row]| -> Result<Row, Fail> {
                let mut view = Fold::new(schema(), Fold::TOP);
                view.apply(&base).map_err(|error| format!("{error:?}"))?;
                for held in on {
                    view.hold(held).map_err(|error| format!("{error:?}"))?;
                }
                let frontier = view.frontier();
                let ops = view
                    .author(
                        Some(&frontier),
                        (&writer, counter),
                        (&writer, clock),
                        &edits(changes),
                    )
                    .map_err(|error| format!("{error:?}"))?;
                Ok(Row {
                    writer,
                    counter,
                    stamp: PENDING,
                    frontier,
                    ops,
                })
            };
        let held = row(&standing.held, 1, 1, &[])?;
        let replaced = row(&standing.replaced, 1, 1, &[])?;
        let on = row(&standing.on, 2, 50, &[&held])?;
        let then = (!standing.then.is_empty())
            .then(|| row(&standing.then, 3, 90, &[&held, &on]))
            .transpose()?;
        let mut ok = folds.apply(device, &base)
            && folds.hold(device, &held)
            && folds.hold(device, &on)
            && folds.apply(fresh, &base)
            && folds.hold(fresh, &replaced)
            && folds.hold(fresh, &on);
        if let Some(then) = &then {
            ok &= folds.hold(device, then) && folds.hold(fresh, then);
        }
        let before = folds.all[device].work;
        ok &= folds.replace(device, &writer, 1, Some(&replaced));
        let work = less(&folds.all[device].work, &before);
        let same = folds.value(device, None).encode() == folds.value(fresh, None).encode()
            && folds.all[device].shape() == folds.all[fresh].shape();
        let counted = work.reheld == standing.reheld;
        agreed &= ok && same && counted;
        println!(
            "{}",
            json!({
                "dependents": standing.name,
                "replaced": ok,
                "equal": same,
                "reheld": work.reheld,
                "counted": counted,
            })
        );
    }
    if let (Some(out), Some(trace)) = (out, folds.trace.take()) {
        let json = json!({
            "folds": standings.len() * 2,
            "writers": trace.writers.iter().map(|writer| hex(&writer.0)).collect::<Vec<_>>(),
            "rows": trace.rows,
            "events": trace.events,
        });
        std::fs::write(out, json.to_string())?;
    }
    Ok(agreed)
}

fn scripted(
    kind: &Kind,
    known: &[&Row],
    dot: (Writer, u64, u64),
    mint: Option<Writer>,
    change: &dyn Fn(&mut Object),
) -> Result<Row, Fail> {
    let (writer, counter, stamp) = dot;
    let mut fold = Fold::new(kind.clone(), Fold::TOP);
    for row in known {
        fold.apply(row).map_err(|error| format!("{error:?}"))?;
    }
    let frontier = fold.frontier();
    let mut root = match fold.value(None) {
        Ok(Value::Object(root)) => root,
        _ => Object::new(),
    };
    change(&mut root);
    let (minter, clock) = mint.map_or((writer, counter * 1000 + 7), |minter| (minter, 0));
    let ops = fold
        .write(
            Some(&frontier),
            (&writer, counter),
            (&minter, clock),
            &Value::Object(root),
        )
        .map_err(|error| format!("{error:?}"))?;
    Ok(Row {
        writer,
        counter,
        stamp,
        frontier,
        ops,
    })
}

/// docs/spec/fields/merge.yaml, Ready
fn readings() -> Result<bool, Fail> {
    let kind = schema();
    let (other, device) = (
        Writer::replica("fold reader other"),
        Writer::replica("fold reader own"),
    );
    let body = |text: &'static str| {
        move |root: &mut Object| {
            root.insert(
                "body",
                object(&[
                    ("marks", Value::Array(Vec::new())),
                    ("text", Value::String(text.to_owned())),
                ]),
            );
        }
    };
    let base = scripted(&kind, &[], (other, 1, 1), None, &|root| {
        root.insert("title", Value::String("o".to_owned()));
        body("ab")(root);
    })?;
    let held = scripted(&kind, &[&base], (device, 1, PENDING), None, &body("aXb"))?;
    let mut agreed = true;
    for (answer, mint) in [
        ("re-resolved", None),
        ("re-minted", Some(Writer::head(device, 1))),
    ] {
        let mut committed = scripted(&kind, &[&base], (device, 1, 3), mint, &body("abX"))?;
        committed.frontier = held.frontier.clone();
        let theirs = scripted(
            &kind,
            &[&base, &committed],
            (other, 2, 4),
            None,
            &body("abXY"),
        )?;
        let mut deployment = Fold::new(schema(), Fold::TOP);
        for row in [&base, &committed, &theirs] {
            deployment
                .apply(row)
                .map_err(|error| format!("{error:?}"))?;
        }
        let wanted = deployment
            .value(None)
            .map_err(|error| format!("{error:?}"))?;
        for order in [[device, other], [other, device]] {
            let mut fold = Fold::new(schema(), Fold::TOP);
            fold.apply(&base).map_err(|error| format!("{error:?}"))?;
            fold.hold(&held).map_err(|error| format!("{error:?}"))?;
            let mut log: VecDeque<&Row> = order
                .iter()
                .flat_map(|writer| {
                    [&committed, &theirs]
                        .into_iter()
                        .filter(move |row| row.writer == *writer)
                })
                .collect();
            let (mut errors, mut waits) = (Vec::new(), 0);
            while let Some(row) = log.pop_front() {
                if row.writer == device {
                    let mut answer = row.clone();
                    answer.stamp = PENDING;
                    if let Err(error) = fold.replace(&device, 1, Some(&answer)) {
                        errors.push(format!("replace {error:?}"));
                    }
                    if let Err(error) = fold.settle(&device, 1, row.stamp) {
                        errors.push(format!("settle {error:?}"));
                    }
                    continue;
                }
                match fold.apply(row) {
                    Ok(()) => {}
                    Err(sequence::Error::Missing(_)) if !log.is_empty() => {
                        waits += 1;
                        log.push_back(row);
                    }
                    Err(error) => errors.push(format!("apply {error:?}")),
                }
            }
            let value = fold.value(None).map_err(|error| format!("{error:?}"))?;
            let equal = value.encode() == wanted.encode() && errors.is_empty();
            agreed &= equal;
            println!(
                "{}",
                json!({
                    "reads": answer,
                    "first": if order[0] == device { "own" } else { "other" },
                    "waits": waits,
                    "errors": errors,
                    "equal": equal,
                })
            );
        }
    }
    Ok(agreed)
}

/// docs/spec/fields/conflicts.yaml, Cycle
#[expect(clippy::too_many_lines, reason = "one shape, moved k times")]
#[expect(
    clippy::cast_precision_loss,
    reason = "a ratio of counts far below 2^52"
)]
fn cycled() -> Result<bool, Fail> {
    let fail = |error: sequence::Error| -> Fail { format!("{error:?}").into() };
    let kind = schema();
    let (mover, other) = (
        Writer::replica("fold cycled mover"),
        Writer::replica("fold cycled other"),
    );
    let step = |fold: &mut Fold, (writer, counter, stamp): (Writer, u64, u64), edit: Edit| {
        let frontier = fold.frontier();
        let ops = fold
            .author(
                Some(&frontier),
                (&writer, counter),
                (&writer, counter * 1000),
                &[edit],
            )
            .map_err(fail)?;
        fold.settle(&writer, counter, stamp).map_err(fail)?;
        Ok::<Row, Fail>(Row {
            writer,
            counter,
            stamp,
            frontier,
            ops,
        })
    };
    let node = |root: &mut Object| {
        let empty = || object(&[]);
        root.insert("nodes", Value::Array(vec![empty(), empty(), empty()]));
    };
    let mut rounds: Vec<f64> = Vec::new();
    for moves in [100u64, 1000] {
        let placed = scripted(&kind, &[], (other, 1, 1), None, &node)?;
        let mut theirs = Fold::new(kind.clone(), Fold::TOP);
        theirs.apply(&placed).map_err(fail)?;
        let tree = ids(theirs.value(None).map_err(fail)?.get("nodes"));
        let (a, b, d) = (tree[0], tree[1], tree[2]);
        let nodes = || vec![key("nodes")];
        let nested = step(
            &mut theirs,
            (other, 2, 2),
            Edit {
                path: nodes(),
                change: Change::Move {
                    from: None,
                    at: 1,
                    to: Some(a),
                    rank: 0,
                    id: b,
                },
            },
        )?;
        let mut mine = Fold::new(kind.clone(), Fold::TOP);
        mine.apply(&placed).map_err(fail)?;
        let mut head = Fold::new(kind.clone(), Fold::TOP);
        for row in [&placed, &nested] {
            head.apply(row).map_err(fail)?;
        }
        for counter in 1..=moves {
            let from = if counter == 1 {
                (None, 0)
            } else {
                (Some(b), 0)
            };
            let row = step(
                &mut mine,
                (mover, counter, 2 + counter),
                Edit {
                    path: nodes(),
                    change: Change::Move {
                        from: from.0,
                        at: from.1,
                        to: Some(b),
                        rank: 0,
                        id: a,
                    },
                },
            )?;
            head.apply(&row).map_err(fail)?;
            theirs.apply(&row).map_err(fail)?;
        }
        let before = head.work;
        for counter in 3..moves + 3 {
            let change = if counter % 2 == 1 {
                Change::Move {
                    from: None,
                    at: 1,
                    to: Some(b),
                    rank: 0,
                    id: d,
                }
            } else {
                Change::Move {
                    from: Some(b),
                    at: 0,
                    to: None,
                    rank: 1,
                    id: d,
                }
            };
            let row = step(
                &mut theirs,
                (other, counter, 2 + moves + counter),
                Edit {
                    path: nodes(),
                    change,
                },
            )?;
            head.apply(&row).map_err(fail)?;
        }
        let climbed = (head.work.climbed - before.climbed) as f64 / moves as f64;
        println!(
            "{}",
            json!({ "cycled": moves, "climbed": (climbed * 100.0).round() / 100.0, "redone": head.work.redone - before.redone })
        );
        rounds.push(climbed);
    }
    Ok(rounds[1] <= 3.0 * rounds[0].max(1.0))
}

/// docs/spec/fields/conflicts.yaml, Reflowed
fn restood() -> Result<(), Fail> {
    let fail = |error: sequence::Error| -> Fail { format!("{error:?}").into() };
    let kind = schema();
    let (mover, other, late) = (
        Writer::replica("fold restood mover"),
        Writer::replica("fold restood other"),
        Writer::replica("fold restood late"),
    );
    let step = |fold: &mut Fold, (writer, counter, stamp): (Writer, u64, u64), edit: Edit| {
        let frontier = fold.frontier();
        let ops = fold
            .author(
                Some(&frontier),
                (&writer, counter),
                (&writer, counter * 1000),
                &[edit],
            )
            .map_err(fail)?;
        fold.settle(&writer, counter, stamp).map_err(fail)?;
        Ok::<Row, Fail>(Row {
            writer,
            counter,
            stamp,
            frontier,
            ops,
        })
    };
    let node = |root: &mut Object| {
        let empty = || object(&[]);
        root.insert("nodes", Value::Array(vec![empty(), empty(), empty()]));
    };
    let hop = |from: Option<Id>, at: u32, to: Option<Id>, rank: u32, id: Id| Edit {
        path: vec![key("nodes")],
        change: Change::Move {
            from,
            at,
            to,
            rank,
            id,
        },
    };
    let mut rounds: Vec<f64> = Vec::new();
    for moves in [100u64, 1000] {
        let placed = scripted(&kind, &[], (other, 1, 1), None, &node)?;
        let mut theirs = Fold::new(kind.clone(), Fold::TOP);
        theirs.apply(&placed).map_err(fail)?;
        let tree = ids(theirs.value(None).map_err(fail)?.get("nodes"));
        let (a, b, d) = (tree[0], tree[1], tree[2]);
        let nested = step(&mut theirs, (other, 2, 2), hop(None, 1, Some(a), 0, b))?;
        let shifted = step(
            &mut theirs,
            (late, 1, 10 * (moves / 2) + 5),
            hop(None, 1, Some(a), 1, d),
        )?;
        let mut mine = Fold::new(kind.clone(), Fold::TOP);
        mine.apply(&placed).map_err(fail)?;
        let mut head = Fold::new(kind.clone(), Fold::TOP);
        for row in [&placed, &nested] {
            head.apply(row).map_err(fail)?;
        }
        for counter in 1..=moves {
            let from = if counter == 1 { None } else { Some(b) };
            let row = step(
                &mut mine,
                (mover, counter, 10 * (counter + 1)),
                hop(from, 0, Some(b), 0, a),
            )?;
            head.apply(&row).map_err(fail)?;
        }
        let before = head.work;
        head.apply(&shifted).map_err(fail)?;
        let climbed = head.work.climbed - before.climbed;
        let redone = head.work.redone - before.redone;
        #[expect(clippy::cast_precision_loss, reason = "a report's ratio")]
        let per = climbed as f64 / moves as f64;
        println!(
            "{}",
            json!({ "restood": moves, "climbed": climbed, "redone": redone, "per": (per * 100.0).round() / 100.0 })
        );
        rounds.push(per);
    }
    println!(
        "{}",
        json!({ "restood": "a late move under a node moved k times", "grown": rounds[1] > 3.0 * rounds[0].max(1.0) })
    );
    Ok(())
}

/// docs/spec/fields/conflicts.yaml, Reflowed
fn swept() -> Result<bool, Fail> {
    let fail = |error: sequence::Error| -> Fail { format!("{error:?}").into() };
    let kind = schema();
    let writers = [
        Writer::replica("fold swept a"),
        Writer::replica("fold swept b"),
        Writer::replica("fold swept c"),
    ];
    let builder = Writer::replica("fold swept builder");
    let placed = scripted(&kind, &[], (builder, 1, 1), None, &|root: &mut Object| {
        let empty = || object(&[]);
        root.insert("nodes", Value::Array(vec![empty(), empty(), empty()]));
    })?;
    let mut fold = Fold::new(kind, Fold::TOP);
    fold.apply(&placed).map_err(fail)?;
    let tree = ids(fold.value(None).map_err(fail)?.get("nodes"));
    let [x, y, z] = tree[..] else {
        return Err("three nodes".into());
    };
    let frontier = fold.frontier();
    let moves = [(1, x, 0, Some(y)), (0, y, 1, Some(x)), (2, z, 2, None)];
    for (writer, id, at, to) in moves {
        let edit = Edit {
            path: vec![key("nodes")],
            change: Change::Move {
                from: None,
                at,
                to,
                rank: 0,
                id,
            },
        };
        fold.author(
            Some(&frontier),
            (&writers[writer], 1),
            (&writers[writer], 1000),
            &[edit],
        )
        .map_err(fail)?;
    }
    let before = fold.work;
    for (writer, stamp) in [(1, 6), (2, 7), (0, 5)] {
        fold.settle(&writers[writer], 1, stamp).map_err(fail)?;
    }
    let (mut stood, mut children) = (Vec::new(), HashMap::new());
    nodes(
        outline(&fold.value(None).map_err(fail)?).as_ref(),
        None,
        &mut stood,
        &mut children,
    );
    let parent = |id: Id| stood.iter().find(|node| node.0 == id).map(|node| node.1);
    let agreed = fold.audit() && parent(x) == Some(None) && parent(y) == Some(Some(x));
    println!(
        "{}",
        json!({ "swept": "a cycle settled out of stamp order", "redone": fold.work.redone - before.redone, "climbed": fold.work.climbed - before.climbed, "agreed": agreed })
    );
    Ok(agreed)
}

/// docs/spec/fields/kinds.yaml, Unwritten
fn cleared(out: Option<&String>) -> Result<bool, Fail> {
    let writer = Writer::replica("fold cleared cell");
    let mut folds = Folds {
        all: vec![Fold::new(schema(), Fold::TOP)],
        trace: out.map(|_| Trace::default()),
        seats: Seats::default(),
        seated: false,
        reads: Work::default(),
        read: 0,
        oracle: Oracle::default(),
    };
    let mut agreed = true;
    let cells = [
        object(&[("meta", object(&[("c", Value::Float64(1.0))]))]),
        object(&[("meta", object(&[]))]),
        object(&[(
            "meta",
            object(&[("c", Value::Float64(2.0)), ("n", Value::Float64(3.0))]),
        )]),
        object(&[("meta", object(&[("n", Value::Float64(3.0))]))]),
        object(&[("meta", object(&[]))]),
    ];
    for (counter, written) in (1..).zip(&cells) {
        let frontier = folds.all[0].frontier();
        let wrote = folds
            .write(0, &frontier, (&writer, counter, 100 * counter), written)
            .is_ok()
            && folds.settle(0, &writer, counter, counter);
        let read = folds.value(0, None);
        let equal = wrote && plain(&read).encode() == plain(written).encode();
        agreed &= equal;
        println!(
            "{}",
            json!({ "cleared": counter, "read": format!("{:?}", plain(&read)), "equal": equal })
        );
    }
    if let (Some(out), Some(trace)) = (out, folds.trace.take()) {
        let json = json!({
            "folds": 1,
            "writers": trace.writers.iter().map(|writer| hex(&writer.0)).collect::<Vec<_>>(),
            "rows": trace.rows,
            "events": trace.events,
        });
        std::fs::write(out, json.to_string())?;
    }
    Ok(agreed)
}

/// docs/spec/fields/log.yaml, Removed
fn emptied(out: Option<&String>) -> Result<bool, Fail> {
    const CASES: [&str; 4] = ["unstated", "cleared", "removed", "standing"];
    let names = [
        "count", "set", "map", "text", "rich", "list", "tree", "doc", "ids", "optional",
    ];
    let mut kinds = Vec::new();
    let mut all = Vec::new();
    for name in &names {
        for _ in CASES {
            kinds.push(*name);
            all.push(Fold::new(named(name).ok_or("a root kind")?, Fold::TOP));
        }
    }
    let mut folds = Folds {
        all,
        trace: out.map(|_| Trace::default()),
        seats: Seats::default(),
        seated: false,
        reads: Work::default(),
        read: 0,
        oracle: Oracle::default(),
    };
    let writer = Writer::replica("fold emptied root");
    let mut agreed = true;
    for (at, name) in names.iter().enumerate() {
        let empty = named(name)
            .and_then(|kind| kind.empty())
            .ok_or("a root kind")?;
        let held = (0..64)
            .map(|seed| mutate(name, &empty, [seed, seed + 1, seed + 2, seed + 3]))
            .find(|value| !Values::same(value, &empty))
            .ok_or("a root kind's non-empty value")?;
        for (case, label) in CASES.into_iter().enumerate() {
            let fold = at * CASES.len() + case;
            let steps: Vec<&Value> = match label {
                "unstated" => vec![&empty],
                "cleared" => vec![&Value::Null, &empty],
                "removed" => vec![&held, &Value::Null, &empty],
                _ => vec![&held, &empty],
            };
            let mut cells = Vec::new();
            let mut wrote = true;
            for (counter, value) in (1..).zip(steps) {
                let frontier = folds.all[fold].frontier();
                let ops = folds.write(fold, &frontier, (&writer, counter, 100 * counter), value);
                wrote &= match ops {
                    Ok(ops) => {
                        cells.push(ops.iter().any(|op| {
                            op.path == Step::presence() && matches!(op.form, Form::Cell { .. })
                        }));
                        folds.settle(fold, &writer, counter, counter)
                    }
                    Err(_) => false,
                };
            }
            let read = folds.value(fold, None);
            let last = cells.last().copied().unwrap_or(false);
            let want = label != "standing";
            let equal = wrote && plain(&read).encode() == plain(&empty).encode();
            let ok = equal && last == want;
            agreed &= ok;
            println!(
                "{}",
                json!({ "emptied": name, "case": label, "cell": last, "equal": equal, "agreed": ok })
            );
        }
    }
    if let (Some(out), Some(trace)) = (out, folds.trace.take()) {
        let json = json!({
            "folds": names.len() * CASES.len(),
            "kinds": kinds,
            "writers": trace.writers.iter().map(|writer| hex(&writer.0)).collect::<Vec<_>>(),
            "rows": trace.rows,
            "events": trace.events,
        });
        std::fs::write(out, json.to_string())?;
    }
    Ok(agreed)
}

/// docs/spec/fields/merge.yaml, Ready: a row held out at a reopen returns behind its writer's
/// later row whose range encloses it, and renders as every other fold does.
#[expect(
    clippy::too_many_lines,
    reason = "one scripted reopen, live and replayed"
)]
fn enclosed(out: Option<&String>) -> Result<bool, Fail> {
    let fail = |error: sequence::Error| -> Fail { format!("{error:?}").into() };
    let (other, gone, own) = (
        Writer::replica("fold enclosed other"),
        Writer::replica("fold enclosed gone"),
        Writer::replica("fold enclosed own"),
    );
    let body = |change: Change| {
        vec![Edit {
            path: vec![key("body")],
            change,
        }]
    };
    let mut scratch = Fold::new(schema(), Fold::TOP);
    let row = |scratch: &mut Fold, (writer, counter, stamp): (Writer, u64, u64), change: Change| {
        let frontier = scratch.frontier();
        let ops = scratch
            .author(
                Some(&frontier),
                (&writer, counter),
                (&writer, counter * 1000),
                &body(change),
            )
            .map_err(fail)?;
        scratch.settle(&writer, counter, stamp).map_err(fail)?;
        Ok::<Row, Fail>(Row {
            writer,
            counter,
            stamp,
            frontier,
            ops,
        })
    };
    let base = row(&mut scratch, (other, 1, 1), typed(0, "abcd"))?;
    let carried = row(&mut scratch, (gone, 1, 2), typed(2, "Z"))?;
    let mut folds = Folds {
        all: (0..3).map(|_| Fold::new(schema(), Fold::TOP)).collect(),
        trace: out.map(|_| Trace::default()),
        seats: Seats::default(),
        seated: false,
        reads: Work::default(),
        read: 0,
        oracle: Oracle::default(),
    };
    let (head, live, reopened) = (0, 1, 2);
    let mut agreed = folds.apply(live, &base) && folds.hold(live, &carried);
    let authored = |folds: &mut Folds, (counter, change): (u64, Change)| {
        let frontier = folds.all[live].frontier();
        let edits = body(change);
        let ops = folds
            .author(
                live,
                &frontier,
                (&own, counter),
                (&own, counter * 1000),
                &edits,
            )
            .ok()?;
        Some((
            Row {
                writer: own,
                counter,
                stamp: PENDING,
                frontier,
                ops,
            },
            edits,
        ))
    };
    let (Some((inside, edits)), Some((enclosing, _))) = (
        authored(&mut folds, (1, typed(3, "XX"))),
        authored(&mut folds, (2, cut(0, 7))),
    ) else {
        return Err("a device could not author".into());
    };
    agreed &= folds.apply(head, &base) && folds.spend(head, &gone, 1);
    let Ok(ops) = folds.author(head, &inside.frontier, (&own, 1), (&own, 1000), &edits) else {
        return Err("the head could not resolve the inside row".into());
    };
    let answer = Row {
        stamp: 3,
        ops,
        ..inside.clone()
    };
    agreed &= folds.settle(head, &own, 1, 3);
    agreed &= folds.hold(head, &enclosing) && folds.settle(head, &own, 2, 4);
    agreed &= folds.replace(live, &gone, 1, None) && folds.spend(live, &gone, 1);
    agreed &= folds.apply(reopened, &base)
        && folds.spend(reopened, &gone, 1)
        && folds.restore(reopened, &inside, &own)
        && folds.restore(reopened, &enclosing, &own)
        && folds.refold(reopened);
    let withheld = (
        folds.all[reopened].pending(&own, 1),
        folds.all[reopened].holds(&own, 1),
    );
    let mut values = Vec::new();
    for fold in [live, reopened] {
        agreed &= folds.replace(fold, &own, 1, Some(&answer));
        values.push(folds.value(fold, None).encode());
        agreed &= folds.settle(fold, &own, 1, 3) && folds.settle(fold, &own, 2, 4);
    }
    let answered = values[0] == values[1];
    let rendered = folds.value(head, None);
    let settled = [live, reopened]
        .iter()
        .all(|fold| folds.value(*fold, None).encode() == rendered.encode());
    let agreed = agreed && withheld == (true, false) && answered && settled;
    println!(
        "{}",
        json!({ "enclosed": "a row held out at a reopen, inside its writer's later delete", "withheld": [withheld.0, withheld.1], "answered": answered, "settled": settled, "read": format!("{:?}", plain(&rendered)), "agreed": agreed })
    );
    if let (Some(out), Some(trace)) = (out, folds.trace.take()) {
        let json = json!({
            "folds": 3,
            "writers": trace.writers.iter().map(|writer| hex(&writer.0)).collect::<Vec<_>>(),
            "rows": trace.rows,
            "events": trace.events,
        });
        std::fs::write(out, json.to_string())?;
    }
    Ok(agreed)
}

/// docs/spec/fields/conflicts.yaml, Seat
#[expect(clippy::too_many_lines, reason = "one scripted history")]
fn inverted(out: Option<&String>) -> Result<bool, Fail> {
    let mut writers = [
        Writer::replica("fold inverted one"),
        Writer::replica("fold inverted two"),
    ];
    writers.sort();
    let [other, own] = writers;
    let id = |writer: Writer, clock: u64| Id { writer, clock };
    let (end, anchor, crossing) = (id(other, 1), id(other, 2), id(other, 3));
    let (origin, sibling, dependent) = (id(own, 1001), id(own, 1002), id(own, 1003));
    let row = |(writer, counter, stamp): (Writer, u64, u64),
               known: &[(Writer, u64)],
               (left, right, side, first): (Option<Id>, Option<Id>, Side, Id)| Row {
        writer,
        counter,
        stamp,
        frontier: Frontier::new(known.to_vec()),
        ops: vec![Op {
            path: vec![key("nodes")],
            form: Form::Place {
                parent: None,
                left,
                right,
                side,
                first,
                values: vec![Value::Object(Object::new())],
            },
        }],
    };
    let base = [
        row((other, 1, 1), &[], (None, None, Side::Right, end)),
        row(
            (other, 2, 2),
            &[(other, 1)],
            (None, Some(end), Side::Left, anchor),
        ),
    ];
    let crossed = row(
        (other, 3, 3),
        &[(other, 2)],
        (Some(anchor), Some(end), Side::Right, crossing),
    );
    let held = [
        row(
            (own, 1, PENDING),
            &[(other, 2)],
            (Some(anchor), Some(end), Side::Right, origin),
        ),
        row(
            (own, 2, PENDING),
            &[(other, 2), (own, 1)],
            (Some(end), None, Side::Right, sibling),
        ),
        row(
            (own, 3, PENDING),
            &[(other, 2), (own, 2)],
            (Some(anchor), Some(origin), Side::Right, dependent),
        ),
    ];
    let answers = [
        row(
            (own, 1, PENDING),
            &[(other, 2)],
            (None, Some(anchor), Side::Left, origin),
        ),
        row(
            (own, 2, PENDING),
            &[(other, 2), (own, 1)],
            (Some(anchor), Some(end), Side::Right, sibling),
        ),
        row(
            (own, 3, PENDING),
            &[(other, 2), (own, 2)],
            (Some(anchor), Some(end), Side::Right, dependent),
        ),
    ];
    let mut folds = Folds {
        all: vec![
            Fold::new(schema(), Fold::TOP),
            Fold::new(schema(), Fold::TOP),
        ],
        trace: out.map(|_| Trace::default()),
        seats: Seats::default(),
        seated: false,
        reads: Work::default(),
        read: 0,
        oracle: Oracle::default(),
    };
    let (device, fresh) = (0, 1);
    let mut agreed = true;
    for row in &base {
        agreed &= folds.apply(device, row) && folds.apply(fresh, row);
    }
    for row in &held {
        agreed &= folds.hold(device, row);
    }
    agreed &= folds.apply(device, &crossed) && folds.apply(fresh, &crossed);
    for (answer, stamp) in answers.iter().zip(4..) {
        agreed &= folds.replace(device, &own, answer.counter, Some(answer));
        agreed &= folds.apply(
            fresh,
            &Row {
                stamp,
                ..answer.clone()
            },
        );
    }
    for (answer, stamp) in answers.iter().zip(4..) {
        agreed &= folds.settle(device, &own, answer.counter, stamp);
    }
    let rendered = folds.value(fresh, None);
    let equal = folds.value(device, None).encode() == rendered.encode()
        && folds.all[device].shape() == folds.all[fresh].shape();
    let agreed = agreed && equal;
    println!(
        "{}",
        json!({ "inverted": "an answer that reseats a held row's right origin before its left", "equal": equal, "agreed": agreed })
    );
    if let (Some(out), Some(trace)) = (out, folds.trace.take()) {
        let json = json!({
            "folds": 2,
            "writers": trace.writers.iter().map(|writer| hex(&writer.0)).collect::<Vec<_>>(),
            "rows": trace.rows,
            "events": trace.events,
        });
        std::fs::write(out, json.to_string())?;
    }
    Ok(agreed)
}

/// docs/spec/fields/conflicts.yaml, Seat
fn crossed(out: Option<&String>) -> Result<bool, Fail> {
    let kind = schema();
    let (base, one, two) = (
        Writer::replica("fold crossed base"),
        Writer::replica("fold crossed placer"),
        Writer::replica("fold crossed mover"),
    );
    let node = || object(&[]);
    let first = scripted(&kind, &[], (base, 1, 1), None, &|root| {
        root.insert(
            "nodes".to_owned(),
            Value::Array(vec![node(), node(), node()]),
        );
    })?;
    let nodes = |root: &Object| -> Vec<Value> {
        root.get("nodes")
            .and_then(Value::as_array)
            .unwrap_or_default()
            .to_vec()
    };
    let placed = scripted(&kind, &[&first], (one, 1, 2), None, &|root| {
        let mut held = nodes(root);
        held.insert(1, node());
        root.insert("nodes".to_owned(), Value::Array(held));
    })?;
    let moved = scripted(&kind, &[&first], (two, 1, 3), None, &|root| {
        let mut held = nodes(root);
        let origin = held.remove(1);
        held.insert(0, origin);
        root.insert("nodes".to_owned(), Value::Array(held));
    })?;
    let mut folds = Folds {
        all: vec![
            Fold::new(kind.clone(), Fold::TOP),
            Fold::new(kind, Fold::TOP),
        ],
        trace: out.map(|_| Trace::default()),
        seats: Seats::default(),
        seated: true,
        reads: Work::default(),
        read: 0,
        oracle: Oracle::default(),
    };
    let mut agreed = true;
    for (fold, rows) in [
        (0, [&first, &placed, &moved]),
        (1, [&first, &moved, &placed]),
    ] {
        for row in rows {
            agreed &= folds.apply(fold, row);
        }
    }
    let value = folds.value(0, None);
    let mut start = Fold::new(schema(), Fold::TOP);
    let made = start.apply(&first).is_ok();
    let three = ids(start
        .value(None)
        .ok()
        .as_ref()
        .and_then(|root| root.get("nodes")));
    let order = ids(value.get("nodes"));
    let fourth = order.iter().find(|id| !three.contains(id)).copied();
    let landed = made
        && three.len() == 3
        && fourth.is_some_and(|x| order == [three[1], three[0], x, three[2]]);
    let equal = value.encode() == folds.value(1, None).encode()
        && folds.all[0].shape() == folds.all[1].shape();
    let seated = folds.seats.checked > 0 && folds.seats.failed == 0;
    let agreed = agreed && equal && seated && landed;
    println!(
        "{}",
        json!({ "crossed": "a placement concurrent with a move of its right origin", "equal": equal, "landed": landed, "seats": format!("{}/{}", folds.seats.checked - folds.seats.failed, folds.seats.checked), "agreed": agreed })
    );
    if let (Some(out), Some(trace)) = (out, folds.trace.take()) {
        let json = json!({
            "folds": 2,
            "writers": trace.writers.iter().map(|writer| hex(&writer.0)).collect::<Vec<_>>(),
            "rows": trace.rows,
            "events": trace.events,
        });
        std::fs::write(out, json.to_string())?;
    }
    Ok(agreed)
}

/// docs/spec/fields/merge.yaml, Ready
#[expect(clippy::too_many_lines, reason = "two held-out tables")]
fn heldout() -> Result<bool, Fail> {
    let fail = |error: sequence::Error| -> Fail { format!("{error:?}").into() };
    let (w, o) = (
        Writer::replica("fold held out w"),
        Writer::replica("fold held out o"),
    );
    let place = Edit {
        path: vec![key("items")],
        change: Change::Place {
            parent: None,
            rank: 0,
            values: vec![Value::Object(Object::new())],
        },
    };
    let cell = |name: &str, at: f64| Edit {
        path: vec![key("meta"), key(name)],
        change: Change::Cell {
            value: Value::Float64(at),
        },
    };
    let row = |scratch: &mut Fold, writer: Writer, counter: u64, edits: &[Edit]| {
        let frontier = scratch.frontier();
        let ops = scratch
            .author(
                Some(&frontier),
                (&writer, counter),
                (&writer, counter * 1000),
                edits,
            )
            .map_err(fail)?;
        scratch.settle(&writer, counter, counter).map_err(fail)?;
        Ok::<Row, Fail>(Row {
            writer,
            counter,
            stamp: counter,
            frontier,
            ops,
        })
    };
    let item = |scratch: &mut Fold| -> Result<Id, Fail> {
        ids(scratch.value(None).map_err(fail)?.get("items"))
            .first()
            .copied()
            .ok_or_else(|| "an item".into())
    };
    let count = |item: Id| Edit {
        path: vec![key("items"), Step::Item(item), key("n")],
        change: Change::Count { delta: 2 },
    };
    let state = |fold: &Fold, writer: &Writer, counter: u64| {
        (fold.pending(writer, counter), fold.holds(writer, counter))
    };
    let settled = |head: &mut Fold, row: &Row| -> Result<bool, Fail> {
        let (pending, folded) = state(head, &row.writer, row.counter);
        if pending && folded {
            return Ok(head.settle(&row.writer, row.counter, row.stamp).is_ok());
        }
        if pending {
            head.remove(&row.writer, row.counter).map_err(fail)?;
        }
        let applied = head.apply(row).is_ok();
        if !applied {
            head.spend(&row.writer, row.counter).map_err(fail)?;
        }
        Ok(applied)
    };
    let fresh = |rows: &[&Row], spent: &Row| -> Result<Value, Fail> {
        let mut fold = Fold::new(schema(), Fold::TOP);
        fold.spend(&spent.writer, spent.counter).map_err(fail)?;
        for row in rows {
            if fold.apply(row).is_err() {
                fold.spend(&row.writer, row.counter).map_err(fail)?;
            }
        }
        fold.value(None).map_err(fail)
    };

    let mut scratch = Fold::new(schema(), Fold::TOP);
    let w1 = row(&mut scratch, w, 1, std::slice::from_ref(&place))?;
    let placed = count(item(&mut scratch)?);
    let o1 = row(&mut scratch, o, 1, &[placed])?;
    let w2 = row(&mut scratch, w, 2, &[cell("c", 2.0)])?;
    let w3 = row(&mut scratch, w, 3, &[cell("c", 3.0)])?;
    let mut head = Fold::new(schema(), Fold::TOP);
    for held in [&w1, &o1, &w2] {
        head.hold(held).map_err(fail)?;
    }
    head.spend(&w, 1).map_err(fail)?;
    head.replace(&w, 1, None).map_err(fail)?;
    let knower = state(&head, &w, 2);
    head.spend(&o, 1).map_err(fail)?;
    let returned = state(&head, &w, 2);
    head.hold(&w3).map_err(fail)?;
    let refused = !settled(&mut head, &o1)?;
    let applied = settled(&mut head, &w2)? && settled(&mut head, &w3)?;
    let equal = head.value(None).map_err(fail)?.encode() == fresh(&[&o1, &w2, &w3], &w1)?.encode();
    let knows = knower == (true, false) && returned == (true, true) && refused && applied && equal;
    println!(
        "{}",
        json!({ "heldout": "a row knowing a held-out row", "knower": [knower.0, knower.1], "returned": [returned.0, returned.1], "refused": refused, "applied": applied, "equal": equal, "agreed": knows })
    );

    let mut scratch = Fold::new(schema(), Fold::TOP);
    let w1 = row(&mut scratch, w, 1, std::slice::from_ref(&place))?;
    let placed = count(item(&mut scratch)?);
    let w2 = row(&mut scratch, w, 2, &[placed])?;
    let w3 = row(&mut scratch, w, 3, &[cell("c", 3.0)])?;
    let w4 = row(&mut scratch, w, 4, &[cell("c", 4.0)])?;
    let mut head = Fold::new(schema(), Fold::TOP);
    for held in [&w1, &w2, &w3] {
        head.hold(held).map_err(fail)?;
    }
    head.spend(&w, 1).map_err(fail)?;
    head.replace(&w, 1, None).map_err(fail)?;
    let later = state(&head, &w, 3);
    head.hold(&w4).map_err(fail)?;
    let pushed = state(&head, &w, 4);
    let refused = !settled(&mut head, &w2)?;
    let returned = (state(&head, &w, 3), state(&head, &w, 4));
    let applied = settled(&mut head, &w3)? && settled(&mut head, &w4)?;
    let equal = head.value(None).map_err(fail)?.encode() == fresh(&[&w2, &w3, &w4], &w1)?.encode();
    let ordered = later == (true, false)
        && pushed == (true, false)
        && refused
        && returned == ((true, true), (true, true))
        && applied
        && equal;
    println!(
        "{}",
        json!({ "heldout": "a writer's rows after its held-out row", "later": [later.0, later.1], "pushed": [pushed.0, pushed.1], "refused": refused, "returned": [returned.0.1, returned.1.1], "applied": applied, "equal": equal, "agreed": ordered })
    );
    Ok(knows && ordered)
}

/// docs/spec/fields/merge.yaml, Withheld
fn woken() -> Result<bool, Fail> {
    let fail = |error: sequence::Error| -> Fail { format!("{error:?}").into() };
    let (w, s) = (
        Writer::replica("fold woken w"),
        Writer::replica("fold woken s"),
    );
    let cell = |name: &str, at: f64| Edit {
        path: vec![key("meta"), key(name)],
        change: Change::Cell {
            value: Value::Float64(at),
        },
    };
    let row = |scratch: &mut Fold, counter: u64, edits: &[Edit]| {
        let frontier = scratch.frontier();
        let ops = scratch
            .author(Some(&frontier), (&w, counter), (&w, counter * 1000), edits)
            .map_err(fail)?;
        scratch.settle(&w, counter, counter).map_err(fail)?;
        Ok::<Row, Fail>(Row {
            writer: w,
            counter,
            stamp: counter,
            frontier,
            ops,
        })
    };
    let mut scratch = Fold::new(schema(), Fold::TOP);
    let w1 = row(
        &mut scratch,
        1,
        &[Edit {
            path: vec![key("items")],
            change: Change::Place {
                parent: None,
                rank: 0,
                values: vec![Value::Object(Object::new())],
            },
        }],
    )?;
    let item = ids(scratch.value(None).map_err(fail)?.get("items"))
        .first()
        .copied()
        .ok_or("an item")?;
    let w2 = row(
        &mut scratch,
        2,
        &[Edit {
            path: vec![key("items"), Step::Item(item), key("n")],
            change: Change::Count { delta: 2 },
        }],
    )?;
    let w3 = row(&mut scratch, 3, &[cell("c", 3.0)])?;
    let mut head = Fold::new(schema(), Fold::TOP);
    head.hold(&w1).map_err(fail)?;
    head.hold(&w2).map_err(fail)?;
    let frontier = head.frontier();
    let liked = Edit {
        path: vec![key("likes")],
        change: Change::Count { delta: 1 },
    };
    head.author(Some(&frontier), (&s, 1), (&s, 1000), &[liked])
        .map_err(fail)?;
    head.hold(&w3).map_err(fail)?;
    head.spend(&w, 1).map_err(fail)?;
    head.replace(&w, 1, None).map_err(fail)?;
    let state = |head: &Fold| (head.pending(&w, 3), head.holds(&w, 3));
    let withheld = state(&head);
    head.settle(&s, 1, 4).map_err(fail)?;
    let answered = state(&head);
    let agreed = withheld == (true, false) && answered == (true, true);
    println!(
        "{}",
        json!({ "woken": "a withheld row once what held it out is answered", "withheld": [withheld.0, withheld.1], "answered": [answered.0, answered.1], "agreed": agreed })
    );

    let mut head = Fold::new(schema(), Fold::TOP);
    for held in [&w1, &w2, &w3] {
        head.hold(held).map_err(fail)?;
    }
    head.spend(&w, 1).map_err(fail)?;
    head.replace(&w, 1, None).map_err(fail)?;
    head.remove(&w, 2).map_err(fail)?;
    let removed = state(&head);
    let refused = head.apply(&w2).is_err();
    head.spend(&w, 2).map_err(fail)?;
    let spent = state(&head);
    let ordered = removed == (true, false) && refused && spent == (true, true);
    println!(
        "{}",
        json!({ "woken": "a withheld row waits on its removed blocker's apply or spend", "removed": [removed.0, removed.1], "refused": refused, "spent": [spent.0, spent.1], "agreed": ordered })
    );
    Ok(agreed && ordered)
}

/// docs/spec/fields/merge.yaml, Withheld
fn carried() -> Result<bool, Fail> {
    let fail = |error: sequence::Error| -> Fail { format!("{error:?}").into() };
    let (other, own, third) = (
        Writer::replica("fold carried other"),
        Writer::replica("fold carried own"),
        Writer::replica("fold carried third"),
    );
    let body = |change: Change| {
        vec![Edit {
            path: vec![key("body")],
            change,
        }]
    };
    let authored = |fold: &mut Fold, (writer, counter): (Writer, u64), change: Change| {
        let frontier = fold.frontier();
        let ops = fold
            .author(
                Some(&frontier),
                (&writer, counter),
                (&writer, counter * 1000),
                &body(change),
            )
            .map_err(fail)?;
        Ok::<Row, Fail>(Row {
            writer,
            counter,
            stamp: PENDING,
            frontier,
            ops,
        })
    };
    let mut origin = Fold::new(schema(), Fold::TOP);
    let mut base = authored(&mut origin, (other, 1), typed(0, "abcd"))?;
    base.stamp = 1;
    let mut view = Fold::new(schema(), Fold::TOP);
    view.apply(&base).map_err(fail)?;
    let w1 = authored(&mut view, (own, 1), typed(2, "XX"))?;
    let w2 = authored(&mut view, (own, 2), typed(3, "Y"))?;
    let mut x = authored(&mut view, (third, 1), typed(0, "Q"))?;
    x.stamp = 2;
    let mut device = Fold::new(schema(), Fold::TOP);
    device.apply(&base).map_err(fail)?;
    device.restore(&w1, &own).map_err(fail)?;
    device.restore(&w2, &own).map_err(fail)?;
    device.replace(&own, 1, None).map_err(fail)?;
    device.restore(&x, &own).map_err(fail)?;
    let state = |device: &Fold| (device.pending(&third, 1), device.holds(&third, 1));
    let withheld = state(&device);
    device.spend(&own, 2).map_err(fail)?;
    let spent = state(&device);
    let agreed = withheld == (true, false) && spent == (true, true);
    println!(
        "{}",
        json!({ "carried": "another writer's restored row naming its reader's held-out row", "withheld": [withheld.0, withheld.1], "spent": [spent.0, spent.1], "agreed": agreed })
    );
    Ok(agreed)
}

/// docs/spec/fields/merge.yaml, Replaced
fn restored() -> Result<bool, Fail> {
    let fail = |error: sequence::Error| -> Fail { format!("{error:?}").into() };
    let (other, gone, own) = (
        Writer::replica("fold restored other"),
        Writer::replica("fold restored gone"),
        Writer::replica("fold restored own"),
    );
    let authored = |fold: &mut Fold, (writer, counter): (Writer, u64), changes: Vec<Change>| {
        let frontier = fold.frontier();
        let edits: Vec<Edit> = changes
            .into_iter()
            .map(|change| Edit {
                path: vec![key("body")],
                change,
            })
            .collect();
        let ops = fold
            .author(
                Some(&frontier),
                (&writer, counter),
                (&writer, counter * 1000),
                &edits,
            )
            .map_err(fail)?;
        Ok::<Row, Fail>(Row {
            writer,
            counter,
            stamp: PENDING,
            frontier,
            ops,
        })
    };
    let mut view = Fold::new(schema(), Fold::TOP);
    let mut base = authored(&mut view, (other, 1), vec![typed(0, "abcd")])?;
    base.stamp = 1;
    view.settle(&other, 1, 1).map_err(fail)?;
    let mut lost = authored(&mut view, (gone, 1), vec![typed(2, "Z")])?;
    lost.stamp = 2;
    view.settle(&gone, 1, 2).map_err(fail)?;
    let w1 = authored(&mut view, (own, 1), vec![typed(1, "XX"), cut(2, 3)])?;
    let mut device = Fold::new(schema(), Fold::TOP);
    device.apply(&base).map_err(fail)?;
    device.spend(&gone, 1).map_err(fail)?;
    let named = device.restore(&w1, &own).is_ok();
    let withheld = (device.pending(&own, 1), device.holds(&own, 1));
    let mut clashing = Fold::new(schema(), Fold::TOP);
    clashing.apply(&base).map_err(fail)?;
    let clash = Row {
        writer: own,
        counter: 1,
        stamp: PENDING,
        frontier: base.frontier.clone(),
        ops: base.ops.clone(),
    };
    let raised = clashing.restore(&clash, &own).is_err();
    let agreed = named && withheld == (true, false) && raised;
    println!(
        "{}",
        json!({ "restored": "an own row naming its own and a gone id, and one whose kind the field refuses", "named": named, "withheld": [withheld.0, withheld.1], "raised": raised, "agreed": agreed })
    );
    Ok(agreed)
}

/// An answer whose frontier names a held-out row holds its row out as a reopened fold does.
/// docs/spec/fields/merge.yaml, Withheld
#[expect(
    clippy::too_many_lines,
    reason = "one scripted history, held and authored"
)]
fn outnamed(out: Option<&String>) -> Result<bool, Fail> {
    let fail = |error: sequence::Error| -> Fail { format!("{error:?}").into() };
    let (other, gone, holder, own) = (
        Writer::replica("fold outnamed other"),
        Writer::replica("fold outnamed gone"),
        Writer::replica("fold outnamed holder"),
        Writer::replica("fold outnamed own"),
    );
    let row = |scratch: &mut Fold, (writer, counter, stamp): (Writer, u64, u64), change: Change| {
        let frontier = scratch.frontier();
        let ops = scratch
            .author(
                Some(&frontier),
                (&writer, counter),
                (&writer, counter * 1000),
                &[Edit {
                    path: vec![key("body")],
                    change,
                }],
            )
            .map_err(fail)?;
        scratch.settle(&writer, counter, stamp).map_err(fail)?;
        Ok::<Row, Fail>(Row {
            writer,
            counter,
            stamp,
            frontier,
            ops,
        })
    };
    let mut named = Fold::new(schema(), Fold::TOP);
    let base = row(&mut named, (other, 1, 1), typed(0, "abcd"))?;
    let lost = row(&mut named, (gone, 1, 2), typed(2, "Z"))?;
    let behind = row(&mut named, (gone, 2, 3), typed(3, "Y"))?;
    let mut apart = Fold::new(schema(), Fold::TOP);
    apart.apply(&base).map_err(fail)?;
    let carried = row(&mut apart, (holder, 1, 4), typed(0, "Q"))?;
    let answer = Row {
        frontier: named.frontier(),
        ..carried.clone()
    };
    let mut folds = Folds {
        all: (0..4).map(|_| Fold::new(schema(), Fold::TOP)).collect(),
        trace: out.map(|_| Trace::default()),
        seats: Seats::default(),
        seated: false,
        reads: Work::default(),
        read: 0,
        oracle: Oracle::default(),
    };
    let mut agreed = true;
    for authored in [false, true] {
        let (reader, live, reopened) = if authored {
            (holder, 2, 3)
        } else {
            (own, 0, 1)
        };
        let mut ok = folds.apply(live, &base);
        if authored {
            let edits = [Edit {
                path: vec![key("body")],
                change: typed(0, "Q"),
            }];
            let ops = folds
                .author(
                    live,
                    &carried.frontier,
                    (&holder, 1),
                    (&holder, 1000),
                    &edits,
                )
                .map_err(fail)?;
            ok &= ops == carried.ops;
        } else {
            ok &= folds.hold(live, &carried);
        }
        ok &= folds.hold(live, &lost)
            && folds.hold(live, &behind)
            && folds.replace(live, &gone, 1, None)
            && folds.spend(live, &gone, 1);
        let held = folds.all[live].pending(&gone, 2) && !folds.all[live].holds(&gone, 2);
        ok &= folds.replace(live, &holder, 1, Some(&answer))
            && folds.apply(reopened, &base)
            && folds.spend(reopened, &gone, 1)
            && folds.restore(reopened, &behind, &reader)
            && folds.restore(reopened, &answer, &reader)
            && folds.refold(reopened);
        let withheld = [live, reopened]
            .map(|fold| folds.all[fold].pending(&holder, 1) && !folds.all[fold].holds(&holder, 1));
        let equal = folds.value(live, None).encode() == folds.value(reopened, None).encode();
        let ok = ok && held && withheld == [!authored; 2] && equal;
        agreed &= ok;
        println!(
            "{}",
            json!({ "outnamed": "an answer whose frontier names a held-out row, then a reopen", "authored": authored, "held": held, "withheld": withheld, "equal": equal, "agreed": ok })
        );
    }
    if let (Some(path), Some(trace)) = (out, folds.trace.take()) {
        let json = json!({
            "folds": 4,
            "writers": trace.writers.iter().map(|writer| hex(&writer.0)).collect::<Vec<_>>(),
            "rows": trace.rows,
            "events": trace.events,
        });
        std::fs::write(path, json.to_string())?;
    }
    Ok(agreed)
}

/// docs/spec/fields/kinds.yaml, Commands
fn crowded() -> bool {
    let writer = Writer::replica("fold crowded");
    let tags = (0..300)
        .map(|at| Value::String(format!("tag {at}")))
        .collect();
    let written = object(&[("tags", Value::Array(tags))]);
    let mut fold = Fold::new(schema(), Fold::TOP);
    let edits = fold.write(None, (&writer, 1), (&writer, 1), &written);
    let compiled = edits.as_ref().map_or_default(Vec::len);
    let agreed = compiled > 256;
    println!("{}", json!({ "crowded": compiled, "agreed": agreed }));
    agreed
}

/// docs/spec/fields/merge.yaml, Seed
fn tombstone() -> Result<bool, Fail> {
    let fail = |error: sequence::Error| -> Fail { format!("{error:?}").into() };
    let (w, v) = (
        Writer::replica("fold tombstone w"),
        Writer::replica("fold tombstone v"),
    );
    let mut plain = Fold::new(schema(), Fold::TOP);
    let row = |fold: &mut Fold, writer: Writer, counter: u64, edits: &[Edit]| {
        let frontier = fold.frontier();
        let ops = fold
            .author(
                Some(&frontier),
                (&writer, counter),
                (&writer, counter * 1000),
                edits,
            )
            .map_err(fail)?;
        fold.settle(&writer, counter, counter).map_err(fail)?;
        Ok::<Vec<Op>, Fail>(ops)
    };
    let objects = vec![Value::Object(Object::new()), Value::Object(Object::new())];
    row(
        &mut plain,
        w,
        1,
        &[Edit {
            path: vec![key("items")],
            change: Change::Place {
                parent: None,
                rank: 0,
                values: objects,
            },
        }],
    )?;
    let first = ids(plain.value(None).map_err(fail)?.get("items"))
        .first()
        .copied()
        .ok_or("an item")?;
    let moved = |at: u32, rank: u32| Edit {
        path: vec![key("items")],
        change: Change::Move {
            from: None,
            at,
            to: None,
            rank,
            id: first,
        },
    };
    let tomb = row(&mut plain, w, 2, &[moved(0, 1)])?
        .iter()
        .find_map(|op| match &op.form {
            Form::Move { key, .. } => Some(*key),
            _ => None,
        })
        .ok_or("a move")?;
    row(&mut plain, w, 3, &[moved(1, 0)])?;
    let mut seeded =
        Fold::decode(schema(), Fold::TOP, &plain.encode().map_err(fail)?).map_err(fail)?;
    let mut scratch = Fold::new(schema(), Fold::TOP);
    let mut ops = row(
        &mut scratch,
        v,
        1,
        &[Edit {
            path: vec![key("items")],
            change: Change::Place {
                parent: None,
                rank: 0,
                values: vec![Value::Object(Object::new())],
            },
        }],
    )?;
    if let Some(Form::Place { first: minted, .. }) = ops.first_mut().map(|op| &mut op.form) {
        *minted = tomb;
    }
    let minting = Row {
        writer: v,
        counter: 1,
        stamp: 4,
        frontier: plain.frontier(),
        ops,
    };
    let refused = (
        plain.apply(&minting).is_err(),
        seeded.apply(&minting).is_err(),
    );
    let agreed = refused == (true, true);
    println!(
        "{}",
        json!({ "tombstone": "a minted id equal to a moved item's old key", "refused": [refused.0, refused.1], "agreed": agreed })
    );
    Ok(agreed)
}

/// docs/spec/fields/kinds.yaml, Unwritten
fn nested() -> bool {
    const DEPTH: usize = 3;
    const TEXT: usize = 200;
    let writer = Writer::replica("fold nested");
    let mut kind = Kind::Map(vec![("t".to_owned(), Kind::Text)]);
    let mut written = object(&[("t", Value::String("x".repeat(TEXT)))]);
    for name in ["c", "b", "a"].into_iter().take(DEPTH) {
        kind = Kind::Map(vec![(name.to_owned(), kind)]);
        written = object(&[(name, written)]);
    }
    let mut fold = Fold::new(kind, Fold::TOP);
    let wrote = fold
        .write(None, (&writer, 1), (&writer, 1), &written)
        .is_ok();
    let before = fold.work.rendered;
    let value = fold.value(Some(&Frontier::default()));
    let rendered = fold.work.rendered - before;
    let agreed = wrote
        && value.is_ok_and(|value| value == Value::Object(Object::new()))
        && rendered <= TEXT as u64;
    println!(
        "{}",
        json!({ "nested": DEPTH, "text": TEXT, "rendered": rendered, "agreed": agreed })
    );
    agreed
}

/// docs/spec/runtime/limits/fields.yaml, Depth: a tree's nodes stand at one nesting however tall
/// the tree, so a chain far past Convex's 16 levels is written, moved and read whole.
fn deepest() -> Result<bool, Fail> {
    let tree = || Kind::Tree(Box::new(Kind::Map(Vec::new())));
    let top = deep(tree(), None, 64, Fold::TOP)?;
    let mapped = deep(schema(), Some("nodes"), 64, Fold::TOP)?;
    let routed = deep(tree(), None, 64, Fold::TOP + 1)?;
    Ok(top && mapped && routed)
}

fn deep(kind: Kind, under: Option<&str>, levels: usize, level: usize) -> Result<bool, Fail> {
    let fail = |error: sequence::Error| -> Fail { format!("{error:?}").into() };
    let writer = Writer::replica("fold deepest");
    let empty = || object(&[]);
    let nodes = Value::Array((0..levels).map(|_| empty()).collect());
    let (written, path) = match under {
        Some(name) => (object(&[(name, nodes)]), vec![key(name)]),
        None => (nodes, Vec::new()),
    };
    let mut fold = Fold::new(kind, level);
    fold.write(None, (&writer, 1), (&writer, 7), &written)
        .map_err(fail)?;
    fold.settle(&writer, 1, 1).map_err(fail)?;
    let flat = fold.value(None).map_err(fail)?;
    let tree = ids(under.map_or(Some(&flat), |name| flat.get(name)));
    let mut counter = 1;
    let mut moved = 0;
    for pair in tree.windows(2) {
        counter += 1;
        let frontier = fold.frontier();
        let hopped = fold.author(
            Some(&frontier),
            (&writer, counter),
            (&writer, counter * 1000),
            &[Edit {
                path: path.clone(),
                change: Change::Move {
                    from: None,
                    at: 1,
                    to: Some(pair[0]),
                    rank: 0,
                    id: pair[1],
                },
            }],
        );
        if hopped.is_ok() {
            fold.settle(&writer, counter, counter).map_err(fail)?;
            moved += 1;
        }
    }
    let chained = fold.value(None).map_err(fail)?;
    let read = under.map_or(Some(&chained), |name| chained.get(name));
    let parented = matches!(read, Some(Value::Array(nodes)) if nodes.len() == levels
    && nodes.iter().zip(&tree).enumerate().all(|(at, (node, id))| {
        node.get("_id") == Some(&Value::String(id.text()))
            && node.get("parent")
                == at.checked_sub(1).and_then(|above| tree.get(above)).map(|above| Value::String(above.text())).as_ref()
    }));
    let nesting = (flat.nesting(), chained.nesting());
    let agreed = moved == levels - 1 && parented && nesting.0 == nesting.1;
    println!(
        "{}",
        json!({ "deepest": levels, "under": under, "level": level, "moved": moved, "parented": parented, "nesting": [nesting.0, nesting.1], "agreed": agreed })
    );
    Ok(agreed)
}

/// docs/spec/fields/merge.yaml, Seed
#[expect(clippy::too_many_lines, reason = "one table of retired rows")]
fn retirings() -> Result<bool, Fail> {
    let kind = schema();
    let fail = |error: sequence::Error| -> Fail { format!("{error:?}").into() };
    let (author, device) = (
        Writer::replica("fold retire author"),
        Writer::replica("fold retire device"),
    );
    let node = |id: Option<&Id>, children: Vec<Value>| {
        let mut out = Object::new();
        if let Some(id) = id {
            out.insert("_id", Value::String(id.text()));
        }
        out.insert("children", Value::Array(children));
        Value::Object(out)
    };
    let placed = scripted(&kind, &[], (author, 1, 1), None, &|root| {
        root.insert(
            "items",
            Value::Array(vec![object(&[("n", Value::Float64(1.0))])]),
        );
        root.insert(
            "nodes",
            crate::nested::flat(&Value::Array(vec![
                node(None, Vec::new()),
                node(None, Vec::new()),
            ])),
        );
    })?;
    let mut seen = Fold::new(kind.clone(), Fold::TOP);
    seen.apply(&placed).map_err(fail)?;
    let value = seen.value(None).map_err(fail)?;
    let (item, tree) = (ids(value.get("items"))[0], ids(value.get("nodes")));
    let (parent, child) = (tree[0], tree[1]);
    let nested = scripted(&kind, &[&placed], (author, 2, 2), None, &|root| {
        root.insert(
            "nodes",
            crate::nested::flat(&Value::Array(vec![node(
                Some(&parent),
                vec![node(Some(&child), Vec::new())],
            )])),
        );
    })?;
    let retired = scripted(&kind, &[&placed, &nested], (author, 3, 3), None, &|root| {
        root.insert("items", Value::Array(Vec::new()));
        root.insert("nodes", Value::Array(Vec::new()));
    })?;
    let floor = [&placed, &nested, &retired];
    let cases = [
        (
            "an edit of a retracted item",
            Edit {
                path: vec![key("items"), Step::Item(item), key("n")],
                change: Change::Count { delta: 1 },
            },
        ),
        (
            "a move of a node hidden under a retracted one",
            Edit {
                path: vec![key("nodes")],
                change: Change::Move {
                    from: Some(parent),
                    at: 0,
                    to: None,
                    rank: 0,
                    id: child,
                },
            },
        ),
    ];
    let mut agreed = true;
    for (case, edit) in cases {
        let mut head = Fold::new(kind.clone(), Fold::TOP);
        for row in floor {
            head.apply(row).map_err(fail)?;
        }
        let at = head.frontier();
        let snapshot = head.encode().map_err(fail)?;
        let ops = head.author(
            Some(&at),
            (&device, 1),
            (&device, 7),
            std::slice::from_ref(&edit),
        );
        let row = match ops {
            Ok(ops) => Row {
                writer: device,
                counter: 1,
                stamp: 4,
                frontier: at,
                ops,
            },
            Err(error) => {
                println!(
                    "{}",
                    json!({ "retired": case, "resolved": format!("{error:?}") })
                );
                continue;
            }
        };
        let mut seeded = Fold::decode(kind.clone(), Fold::TOP, &snapshot).map_err(fail)?;
        let mut head = Fold::new(kind.clone(), Fold::TOP);
        for row in floor {
            head.apply(row).map_err(fail)?;
        }
        let replayed = head.apply(&row).map_err(|error| format!("{error:?}"));
        let folded = seeded.apply(&row).map_err(|error| format!("{error:?}"));
        let (wanted, loaded) = (
            head.value(None).map_err(fail)?,
            seeded.value(None).map_err(fail)?,
        );
        let equal = replayed.is_ok() && folded.is_ok() && wanted.encode() == loaded.encode();
        agreed &= equal;
        println!(
            "{}",
            json!({
                "retired": case,
                "ops": row.ops.len(),
                "snapshot": snapshot.len(),
                "replayed": format!("{replayed:?}"),
                "seeded": format!("{folded:?}"),
                "equal": equal,
            })
        );
    }
    let mut floored = Fold::new(kind.clone(), Fold::TOP);
    for row in floor {
        floored.apply(row).map_err(fail)?;
    }
    let mut seeded =
        Fold::decode(kind.clone(), Fold::TOP, &floored.encode().map_err(fail)?).map_err(fail)?;
    let tied = scripted(&kind, &floor, (device, 1, retired.stamp), None, &|root| {
        root.insert("title", Value::String("tied".to_owned()));
    })?;
    let refused = seeded.apply(&tied).is_err();
    agreed &= refused;
    println!(
        "{}",
        json!({ "retired": "a row at the floor's stamp", "refused": refused })
    );
    Ok(agreed)
}

/// docs/spec/fields/merge.yaml, Unheld
fn unheld(fold: &Fold, writer: &Writer, counter: u64, frontier: &Frontier) -> Vec<(Writer, u64)> {
    let folded = fold.frontier();
    let out = |writer: &Writer, counter: u64| {
        fold.pending(writer, counter) && !fold.holds(writer, counter)
    };
    let mut spent: Vec<(Writer, u64)> = (folded.get(writer) + 1..counter)
        .filter(|counter| out(writer, *counter))
        .map(|counter| (*writer, counter))
        .collect();
    for (named, through) in frontier.entries() {
        if named != writer {
            spent.extend(
                (folded.get(named) + 1..=*through)
                    .filter(|counter| out(named, *counter))
                    .map(|counter| (*named, counter)),
            );
        }
    }
    spent
}

fn waited(fold: &mut Fold, queue: &mut Vec<(&Row, bool)>) -> Result<(), sequence::Error> {
    let mut at = 0;
    while at < queue.len() {
        let (row, applied) = queue[at];
        if queue[..at]
            .iter()
            .all(|(held, _)| held.writer != row.writer)
            && fold.ready(row)
        {
            queue.remove(at);
            for (writer, counter) in unheld(fold, &row.writer, row.counter, &row.frontier) {
                fold.spend(&writer, counter)?;
            }
            let held = if applied {
                fold.apply(row).is_ok()
            } else {
                fold.hold(row).is_ok()
            };
            if !held {
                fold.spend(&row.writer, row.counter)?;
            }
            at = 0;
        } else {
            at += 1;
        }
    }
    Ok(())
}

fn object(fields: &[(&str, Value)]) -> Value {
    let mut out = Object::new();
    for (name, value) in fields {
        out.insert(*name, value.clone());
    }
    Value::Object(out)
}

/// docs/spec/fields/kinds.yaml, Unwritten
#[expect(clippy::too_many_lines, reason = "one table of what reaches a field")]
fn unwritten(out: Option<&String>) -> Result<bool, Fail> {
    const FOLDS: usize = 9;
    let text = |text: &str| {
        object(&[
            ("marks", Value::Array(Vec::new())),
            ("text", Value::String(text.to_owned())),
        ])
    };
    let table = [
        ("body", text("hi"), Some(text("")), text("hi!")),
        (
            "ids",
            Value::Array(vec![Value::String("a".to_owned())]),
            Some(Value::Array(Vec::new())),
            Value::Array(vec![
                Value::String("a".to_owned()),
                Value::String("b".to_owned()),
            ]),
        ),
        (
            "items",
            Value::Array(vec![object(&[("n", Value::Float64(2.0))])]),
            Some(Value::Array(Vec::new())),
            Value::Array(vec![
                object(&[("n", Value::Float64(2.0))]),
                object(&[("n", Value::Float64(5.0))]),
            ]),
        ),
        (
            "likes",
            Value::Float64(3.0),
            Some(Value::Float64(0.0)),
            Value::Float64(5.0),
        ),
        (
            "meta",
            object(&[("n", Value::Float64(2.0))]),
            Some(object(&[("n", Value::Float64(0.0))])),
            object(&[("n", Value::Float64(5.0))]),
        ),
        (
            "nodes",
            Value::Array(vec![object(&[])]),
            Some(Value::Array(Vec::new())),
            Value::Array(vec![object(&[]), object(&[])]),
        ),
        (
            "state",
            Value::String("s".to_owned()),
            None,
            Value::String("t".to_owned()),
        ),
        (
            "tags",
            Value::Array(vec![Value::String("x".to_owned())]),
            Some(Value::Array(Vec::new())),
            Value::Array(vec![
                Value::String("x".to_owned()),
                Value::String("y".to_owned()),
            ]),
        ),
    ];
    let mut folds = Folds {
        all: (0..table.len() * FOLDS)
            .map(|_| Fold::new(schema(), Fold::TOP))
            .collect(),
        trace: out.map(|_| Trace::default()),
        seats: Seats::default(),
        seated: false,
        reads: Work::default(),
        read: 0,
        oracle: Oracle::default(),
    };
    let writer = Writer::replica("fold unwritten");
    let note = |other: &str| ("note", Value::String(other.to_owned()));
    let mut agreed = true;
    for (at, (field, written, empty, more)) in table.iter().enumerate() {
        let (full, purged, dropped, replaced, fresh, wrote) = (
            at * FOLDS,
            at * FOLDS + 1,
            at * FOLDS + 2,
            at * FOLDS + 3,
            at * FOLDS + 4,
            at * FOLDS + 5,
        );
        let landed = |folds: &mut Folds,
                      fold: usize,
                      counter: u64,
                      value: &Value|
         -> Result<(Row, Frontier), Fail> {
            let frontier = folds.all[fold].frontier();
            let ops = folds
                .write(fold, &frontier, (&writer, counter, 100 * counter), value)
                .map_err(|_| "a table's write refused")?;
            let row = Row {
                writer,
                counter,
                stamp: counter,
                frontier,
                ops,
            };
            if !folds.settle(fold, &writer, counter, counter) {
                return Err("a table's row refused".into());
            }
            Ok((row, folds.all[fold].frontier()))
        };
        let holds = |value: &Value| Values::get(value, field).cloned();
        let nothing = holds(&folds.value(full, None)).is_none();
        let (first, unreached) = landed(&mut folds, full, 1, &object(&[note("x")]))?;
        let (second, reaching) = landed(
            &mut folds,
            full,
            2,
            &object(&[note("x"), (field, written.clone())]),
        )?;
        let mut fields = vec![note("x")];
        if let Some(empty) = empty {
            fields.push((field, empty.clone()));
        }
        let (third, emptying) = landed(&mut folds, full, 3, &object(&fields))?;
        let after = folds.value(full, None).encode();
        let before = holds(&folds.value(full, Some(&unreached))).is_none();
        let reached = holds(&folds.value(full, Some(&reaching))).is_some();
        let emptied = empty.as_ref().is_none_or(|empty| {
            holds(&folds.value(full, Some(&emptying)))
                .is_some_and(|held| held.encode() == empty.encode())
        });

        let mut applied = true;
        for row in [&first, &second, &third] {
            applied &= folds.apply(purged, row);
        }
        folds.purge(purged, &emptying);
        let survives = folds.value(purged, None).encode() == after
            && holds(&folds.value(purged, Some(&emptying))).is_some() == empty.is_some();

        let spare = Row {
            writer,
            counter: 2,
            stamp: PENDING,
            frontier: unreached.clone(),
            ops: second.ops.clone(),
        };
        let alone = {
            applied &= folds.apply(dropped, &first) && folds.hold(dropped, &spare);
            let held = holds(&folds.value(dropped, None)).is_some();
            let older = holds(&folds.value(dropped, Some(&unreached))).is_none();
            applied &= folds.remove(dropped, &writer, 2);
            held && older && holds(&folds.value(dropped, None)).is_none()
        };

        let other = Row {
            writer,
            counter: 2,
            stamp: PENDING,
            frontier: unreached.clone(),
            ops: Fold::new(schema(), Fold::TOP)
                .write(None, (&writer, 2), (&writer, 200), &object(&[note("y")]))
                .map_err(|error| format!("{error:?}"))?,
        };
        applied &= folds.apply(replaced, &first)
            && folds.hold(replaced, &spare)
            && folds.replace(replaced, &writer, 2, Some(&other))
            && folds.apply(fresh, &first)
            && folds.hold(fresh, &other);
        let swapped = folds.value(replaced, None).encode() == folds.value(fresh, None).encode()
            && folds.all[replaced].shape() == folds.all[fresh].shape()
            && holds(&folds.value(replaced, None)).is_none();

        let mut ops = Vec::new();
        let mut law = true;
        if let (Some(bare), Some(empty)) = (schema().field(field).and_then(Kind::empty), empty) {
            applied &= folds.apply(wrote, &first);
            let with = |value: &Value| object(&[note("x"), (field, value.clone())]);
            let omit = object(&[note("x")]);
            let steps: [(Value, Option<Value>); 11] = [
                (with(&bare), Some(bare.clone())),
                (with(&bare), Some(bare.clone())),
                (omit.clone(), None),
                (with(&bare), Some(bare.clone())),
                (with(written), Some(written.clone())),
                (with(empty), Some(empty.clone())),
                (with(written), Some(written.clone())),
                (omit.clone(), None),
                (omit.clone(), None),
                (with(&bare), Some(bare.clone())),
                (with(written), Some(written.clone())),
            ];
            for (step, (value, wanted)) in steps.iter().enumerate() {
                let (row, _) = landed(&mut folds, wrote, step as u64 + 2, value)?;
                ops.push(row.ops.len());
                let shown = folds.value(wrote, None);
                let held = holds(&shown).map(|held| plain(&held).encode());
                law &= held == wanted.as_ref().map(|wanted| plain(wanted).encode());
            }
            law &= holds(&folds.value(wrote, Some(&unreached))).is_none();
            law &= ops[0] == 1 && ops[1] == 0 && ops[2] == 1 && ops[3] == 1;
            law &= ops[7] >= 2 && ops[8] == 0 && ops[9] == 1;
            let (_, emptied) = landed(&mut folds, wrote, 13, &with(&bare))?;
            landed(&mut folds, wrote, 14, &omit)?;
            law &= holds(&folds.value(wrote, None)).is_none();
            let other = Writer::replica("fold unwritten concurrent");
            let concurrent = Row {
                writer: other,
                counter: 1,
                stamp: 1500,
                ops: folds
                    .write(wrote, &emptied, (&other, 1, 100), &with(written))
                    .map_err(|_| "a concurrent write refused")?,
                frontier: emptied,
            };
            applied &= folds.apply(wrote, &concurrent);
            law &= holds(&folds.value(wrote, None)).map(|held| plain(&held).encode())
                == Some(plain(written).encode());
        }
        let mut beside = true;
        if let Some(empty) = empty {
            let (omitted, cleared, reversed) = (at * FOLDS + 6, at * FOLDS + 7, at * FOLDS + 8);
            let with = |value: &Value| object(&[note("x"), (field, value.clone())]);
            let (first, after) = landed(&mut folds, omitted, 1, &with(written))?;
            applied &= folds.apply(cleared, &first) && folds.apply(reversed, &first);
            let other = Writer::replica("fold unwritten beside");
            let mut beneath = Fold::new(schema(), Fold::TOP);
            beneath
                .apply(&first)
                .map_err(|error| format!("{error:?}"))?;
            let theirs = Row {
                writer: other,
                counter: 1,
                stamp: 1500,
                ops: beneath
                    .write(Some(&after), (&other, 1), (&other, 100), &with(more))
                    .map_err(|error| format!("{error:?}"))?,
                frontier: after,
            };
            let (omit, _) = landed(&mut folds, omitted, 2, &object(&[note("x")]))?;
            landed(&mut folds, cleared, 2, &with(empty))?;
            applied &= folds.apply(omitted, &theirs)
                && folds.apply(cleared, &theirs)
                && folds.apply(reversed, &theirs)
                && folds.apply(reversed, &omit);
            let shown = |folds: &mut Folds, fold: usize| {
                holds(&folds.value(fold, None)).map(|held| plain(&held).encode())
            };
            let kept = shown(&mut folds, omitted);
            beside = kept.is_some()
                && kept != Some(plain(empty).encode())
                && kept == shown(&mut folds, cleared)
                && kept == shown(&mut folds, reversed);
        }
        let ok = nothing
            && before
            && reached
            && emptied
            && applied
            && survives
            && alone
            && swapped
            && law
            && beside;
        agreed &= ok;
        println!(
            "{}",
            json!({
                "unwritten": field,
                "nothing": nothing,
                "before": before,
                "reached": reached,
                "emptied": emptied,
                "purged": survives,
                "dropped": alone,
                "replaced": swapped,
                "written": law,
                "beside": beside,
                "ops": ops,
                "agreed": ok,
            })
        );
    }
    if let (Some(out), Some(trace)) = (out, folds.trace.take()) {
        let json = json!({
            "folds": table.len() * FOLDS,
            "writers": trace.writers.iter().map(|writer| hex(&writer.0)).collect::<Vec<_>>(),
            "rows": trace.rows,
            "events": trace.events,
        });
        std::fs::write(out, json.to_string())?;
    }
    Ok(agreed)
}

#[expect(clippy::too_many_lines, reason = "every sweep of the gate")]
fn gate(args: &[String]) -> Result<bool, Fail> {
    let (steps, writers) = args
        .split_first()
        .ok_or("usage: fold gate <steps> <writers>...")?;
    let steps: u64 = steps.parse()?;
    let mut agreed = dependents(None)?;
    agreed &= unwritten(None)?;
    agreed &= readings()?;
    agreed &= retirings()?;
    agreed &= cleared(None)?;
    agreed &= cycled()?;
    agreed &= swept()?;
    restood()?;
    agreed &= crowded();
    agreed &= heldout()?;
    agreed &= woken()?;
    agreed &= carried()?;
    agreed &= restored()?;
    agreed &= outnamed(None)?;
    agreed &= enclosed(None)?;
    agreed &= inverted(None)?;
    agreed &= crossed(None)?;
    agreed &= nested();
    agreed &= deepest()?;
    agreed &= tombstone()?;
    for writers in writers {
        let writers: usize = writers.parse()?;
        for purged in [false, true] {
            let mut lines = Vec::new();
            for scale in [1, 10] {
                let seed = 7 + writers as u64;
                let mut history = History::new(seed, steps * scale, writers, false, purged);
                history.tree = DEEP;
                history.run(steps * scale);
                if purged {
                    agreed &= twin(&mut history, seed, steps * scale, writers);
                }
                let mut line = history.checks(10);
                agreed &= history.tally.failures.is_empty();
                if let Json::Object(fields) = &mut line {
                    fields.insert("steps".to_owned(), json!(steps * scale));
                    fields.insert("writers".to_owned(), json!(writers));
                }
                println!("{line}");
                lines.push(line);
            }
            let (grown, floored) = grown(
                &lines[0],
                &lines[1],
                &["apply", "resolve", "settle", "devices"],
            );
            println!(
                "{}",
                json!({ "writers": writers, "purged": purged, "grown": grown, "floored": floored })
            );
            agreed &= grown.is_empty();
            for (cycles, seeded) in [(false, false), (true, false), (false, true), (true, true)] {
                if purged && seeded {
                    continue;
                }
                let (mut failed, mut equal, mut stale) = (Vec::new(), 0, 0);
                let (mut reopened, mut apart) = (0, 0);
                let mut seeds = Vec::new();
                for seed in 1..=SWEPT {
                    let mut history = sweep(seed, writers, (purged, cycles, seeded), false, TREE);
                    history.checks(10);
                    agreed &= history.tally.failures.is_empty();
                    failed.extend(
                        history
                            .tally
                            .failures
                            .iter()
                            .map(|failure| format!("{seed}: {failure}")),
                    );
                    equal += history.tally.equal;
                    stale += history.tally.stale;
                    reopened += history.tally.reopened;
                    apart += history.tally.apart;
                    seeds.extend(history.seeds.iter().map(|at| {
                        json!({
                            "logged": at.logged,
                            "floored": at.floored,
                            "named": at.named,
                            "bytes": at.bytes,
                            "value": at.value,
                            "reads": at.reads,
                            "meets": at.meets,
                        })
                    }));
                }
                println!(
                    "{}",
                    json!({
                        "writers": writers,
                        "purged": purged,
                        "cycles": cycles,
                        "seeded": seeded,
                        "seeds": SWEPT,
                        "steps": SWEEP,
                        "failed": failed,
                        "rebuilt": { "equal": equal, "stale": stale },
                        "reopened": { "times": reopened, "apart": apart },
                        "snapshots": seeds,
                    })
                );
            }
            if !purged {
                let mut failed = Vec::new();
                for seed in 1..=SWEPT {
                    let mut history = grouping(seed, steps, writers, false, TREE);
                    history.checks(10);
                    agreed &= history.tally.failures.is_empty();
                    failed.extend(
                        history
                            .tally
                            .failures
                            .iter()
                            .map(|failure| format!("{seed}: {failure}")),
                    );
                }
                println!(
                    "{}",
                    json!({ "writers": writers, "grouped": true, "seeds": SWEPT, "steps": steps, "failed": failed })
                );
            }
        }
        if writers <= 3 {
            let failed = widened(writers);
            agreed &= failed.is_empty();
            println!(
                "{}",
                json!({ "writers": writers, "widened": WIDENED, "tree": DEEP, "grouped": [200, 300, 400], "cycles": SWEEP, "failed": failed })
            );
        }
    }
    Ok(agreed)
}

const WIDENED: u64 = 300;

fn widened(writers: usize) -> Vec<String> {
    let runs: Vec<(u64, Option<u64>)> = (1..=WIDENED)
        .flat_map(|seed| [Some(200), Some(300), Some(400), None].map(|steps| (seed, steps)))
        .collect();
    let threads = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    let chunk = runs.len().div_ceil(threads);
    std::thread::scope(|scope| {
        #[expect(
            clippy::needless_collect,
            reason = "every thread spawns before any joins"
        )]
        let handles: Vec<_> = runs
            .chunks(chunk)
            .map(|part| {
                scope.spawn(move || {
                    let mut failed = Vec::new();
                    for (seed, steps) in part {
                        let mut history = match steps {
                            Some(steps) => grouping(*seed, *steps, writers, false, DEEP),
                            None => sweep(*seed, writers, (false, true, false), false, DEEP),
                        };
                        history.checks(10);
                        let run = steps.map_or_else(
                            || format!("{seed} cycles"),
                            |steps| format!("{seed} grouped {steps}"),
                        );
                        failed.extend(
                            history
                                .tally
                                .failures
                                .iter()
                                .map(|failure| format!("{run}: {failure}")),
                        );
                    }
                    failed
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|handle| {
                handle
                    .join()
                    .unwrap_or_else(|_| vec!["a widened run panicked".to_owned()])
            })
            .collect()
    })
}

fn sweep(
    seed: u64,
    writers: usize,
    (purged, cycles, seeded): (bool, bool, bool),
    traced: bool,
    tree: usize,
) -> History {
    let mut history = History::new(seed, SWEEP, writers, traced, purged);
    history.tree = tree;
    history.quiet = seed.is_multiple_of(2);
    history.cycles = cycles;
    history.seeded = seeded;
    history.paused = seeded && seed.is_multiple_of(3);
    history.reopens = !purged && !seeded && !seed.is_multiple_of(4);
    history.run(SWEEP);
    if seeded {
        let mut plain = History::new(seed, SWEEP, writers, false, false);
        plain.quiet = history.quiet;
        plain.cycles = cycles;
        plain.floors = true;
        plain.tree = tree;
        plain.paused = history.paused;
        plain.run(SWEEP);
        twinned(&mut plain, &mut history, writers);
    }
    history
}

fn grouping(seed: u64, steps: u64, writers: usize, traced: bool, tree: usize) -> History {
    let mut history = History::new(seed, steps, writers, traced, false);
    history.grouped = true;
    history.tree = tree;
    history.cycles = seed.is_multiple_of(2);
    history.seeded = seed.is_multiple_of(3);
    history.run(steps);
    if history.seeded {
        let mut plain = History::new(seed, steps, writers, false, false);
        plain.grouped = true;
        plain.cycles = history.cycles;
        plain.floors = true;
        plain.tree = tree;
        plain.run(steps);
        twinned(&mut plain, &mut history, writers);
    }
    history
}

fn swept_one(args: &[String]) -> Result<bool, Fail> {
    let [writers, seed, rest @ ..] = args else {
        return Err("usage: fold sweep <writers> <seed> [purged] [cycles] [seeded] [grouped <steps>] [deep] [out.json]".into());
    };
    let (writers, seed): (usize, u64) = (writers.parse()?, seed.parse()?);
    let has = |form: &str| rest.iter().any(|held| held == form);
    let tree = if has("deep") { DEEP } else { TREE };
    let out = rest.iter().find(|held| {
        std::path::Path::new(held)
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
    });
    let mut history = if has("grouped") {
        let steps = rest
            .iter()
            .find_map(|held| held.parse::<u64>().ok())
            .ok_or("a grouped sweep's steps")?;
        grouping(seed, steps, writers, out.is_some(), tree)
    } else {
        sweep(
            seed,
            writers,
            (has("purged"), has("cycles"), has("seeded")),
            out.is_some(),
            tree,
        )
    };
    let line = history.checks(10);
    println!(
        "{}",
        json!({ "failures": line["failures"], "roots": line["roots"] })
    );
    if let (Some(out), Some(trace)) = (out, history.folds.trace.take()) {
        let json = json!({
            "seed": seed,
            "steps": 0,
            "folds": writers + 2,
            "writers": trace.writers.iter().map(|writer| hex(&writer.0)).collect::<Vec<_>>(),
            "rows": trace.rows,
            "events": trace.events,
        });
        std::fs::write(out, json.to_string())?;
    }
    Ok(history.tally.failures.is_empty())
}

/// docs/spec/fields/merge.yaml, Purged
fn twin(purged: &mut History, seed: u64, steps: u64, writers: usize) -> bool {
    let mut plain = History::new(seed, steps, writers, false, false);
    plain.tree = purged.tree;
    plain.run(steps);
    twinned(&mut plain, purged, writers)
}

fn twinned(plain: &mut History, other: &mut History, writers: usize) -> bool {
    let rows = |history: &History| -> Vec<Vec<u8>> {
        history.log.iter().map(|entry| entry.row.encode()).collect()
    };
    let same = rows(plain) == rows(other)
        && (0..=writers).all(|fold| {
            plain.folds.value(fold, None).encode() == other.folds.value(fold, None).encode()
        });
    if !same {
        other.fail("a history parts from its twin".to_owned());
    }
    same
}

/// A log factor and a random history's spread stay under three times from n to 10n; a linear walk
/// grows tenfold.
/// docs/spec/fields/cost.yaml, Grown
fn grown(small: &Json, large: &Json, groups: &[&str]) -> (Vec<String>, Vec<String>) {
    let (mut out, mut floored) = (Vec::new(), Vec::new());
    for group in groups {
        for name in COUNTERS {
            let at = |line: &Json| line[group][name].as_f64().unwrap_or(0.0);
            let (from, to) = (at(small), at(large));
            let line = format!("{group}.{name} {from} -> {to}");
            if to > 3.0 * from.max(1.0) {
                out.push(line);
            } else if to > 3.0 * from {
                floored.push(line);
            }
        }
    }
    (out, floored)
}

#[expect(clippy::too_many_lines, reason = "one counted shape after another")]
fn seed_floors(args: &[String]) -> Result<bool, Fail> {
    let writer = |at: usize| Writer::replica(&format!("seed {at}"));
    let passes = |start: &Frontier, next: &dyn Fn(&Writer, u64) -> Option<Frontier>| {
        let mut floor = start.clone();
        let (mut passes, mut reads, mut meets) = (0_u64, 0_u64, 0_u64);
        loop {
            passes += 1;
            let mut lowered: Vec<(Writer, u64)> = Vec::new();
            for (named, counter) in floor.entries() {
                let Some(frontier) = next(named, *counter) else {
                    continue;
                };
                reads += 1;
                for (other, held) in floor.entries() {
                    meets += 1;
                    let known = frontier.get(other);
                    if other != named && known < *held {
                        lowered.push((*other, known));
                    }
                }
            }
            if lowered.is_empty() {
                return (passes, reads, meets);
            }
            let mut held: BTreeMap<Writer, u64> = floor.entries().iter().copied().collect();
            for (other, known) in lowered {
                if let Some(at) = held.get_mut(&other) {
                    *at = (*at).min(known);
                }
            }
            floor = Frontier::new(held.into_iter().filter(|(_, at)| *at > 0).collect());
        }
    };
    for count in args {
        let count: usize = count.parse()?;
        for writers in [count, count * 10] {
            let ids: Vec<Writer> = (0..writers).map(writer).collect();
            let top = 4_u64;
            let at: HashMap<Writer, usize> =
                ids.iter().enumerate().map(|(at, id)| (*id, at)).collect();
            let start = Frontier::new(ids.iter().map(|id| (*id, top)).collect());
            let chain = |named: &Writer, counter: u64| -> Option<Frontier> {
                let own = at[named];
                let row = if own == 0 { top } else { top - 1 };
                if own + 1 == writers || counter != row {
                    return None;
                }
                let next = ids[own + 1];
                Some(Frontier::new(
                    ids.iter()
                        .map(|id| (*id, if *id == next { top - 1 } else { top }))
                        .collect(),
                ))
            };
            let (floor, reads, meets) = lowered(&start, &ids, &chain);
            let (pass, pass_reads, pass_meets) = passes(&start, &chain);
            println!(
                "{}",
                json!({
                    "shape": "chain",
                    "writers": writers,
                    "worklist": { "reads": reads, "meets": meets },
                    "passes": { "passes": pass, "reads": pass_reads, "meets": pass_meets },
                    "floor": floor.entries().iter().map(|(_, counter)| *counter).sum::<u64>(),
                })
            );
        }
        for (writers, rounds) in [(count, 8), (count * 10, 8), (count, 80), (count * 10, 80)] {
            let ids: Vec<Writer> = (0..writers).map(writer).collect();
            let top = rounds + 1;
            let start = Frontier::new(ids.iter().map(|id| (*id, top)).collect());
            let band = |named: &Writer, counter: u64| -> Option<Frontier> {
                (counter < top + 1).then(|| {
                    Frontier::new(
                        ids.iter()
                            .map(|id| {
                                (
                                    *id,
                                    if id == named {
                                        counter
                                    } else {
                                        counter.saturating_sub(1)
                                    },
                                )
                            })
                            .filter(|(_, at)| *at > 0)
                            .collect(),
                    )
                })
            };
            let (floor, reads, meets) = lowered(&start, &ids, &band);
            println!(
                "{}",
                json!({
                    "shape": "band",
                    "writers": writers,
                    "rounds": rounds,
                    "worklist": { "reads": reads, "meets": meets },
                    "floor": floor.entries().iter().map(|(_, counter)| *counter).sum::<u64>(),
                })
            );
        }
        for (writers, rounds) in [(count, 8), (count * 10, 8), (count, 80), (count * 10, 80)] {
            let ids: Vec<Writer> = (0..writers).map(writer).collect();
            let top = rounds + 1;
            let at: HashMap<Writer, usize> =
                ids.iter().enumerate().map(|(at, id)| (*id, at)).collect();
            let start = Frontier::new(ids.iter().map(|id| (*id, top)).collect());
            let rotating = |named: &Writer, counter: u64| -> Option<Frontier> {
                let own = at[named];
                let next = ids[(own + 1) % writers];
                let lowered = if own == 0 {
                    counter.checked_sub(1)?
                } else {
                    counter
                };
                Some(Frontier::new(
                    ids.iter()
                        .map(|id| (*id, if *id == next { lowered } else { top + 1 }))
                        .filter(|(_, at)| *at > 0)
                        .collect(),
                ))
            };
            let (floor, reads, meets) = lowered(&start, &ids, &rotating);
            println!(
                "{}",
                json!({
                    "shape": "rotating",
                    "writers": writers,
                    "rounds": rounds,
                    "worklist": { "reads": reads, "meets": meets },
                    "floor": floor.entries().iter().map(|(_, counter)| *counter).sum::<u64>(),
                })
            );
        }
        for rounds in [count, count * 10] {
            let ids: Vec<Writer> = (0..2).map(writer).collect();
            let top = rounds as u64 + 2;
            let start = Frontier::new(ids.iter().map(|id| (*id, top)).collect());
            let lagged = |named: &Writer, counter: u64| -> Option<Frontier> {
                if counter >= top + 2 {
                    return None;
                }
                let other = if *named == ids[0] { ids[1] } else { ids[0] };
                Some(Frontier::new(
                    [(*named, counter), (other, counter.saturating_sub(1))]
                        .into_iter()
                        .filter(|(_, at)| *at > 0)
                        .collect(),
                ))
            };
            let (floor, reads, meets) = lowered(&start, &ids, &lagged);
            let (pass, pass_reads, pass_meets) = passes(&start, &lagged);
            println!(
                "{}",
                json!({
                    "shape": "lagged",
                    "rows": 2 * rounds,
                    "worklist": { "reads": reads, "meets": meets },
                    "passes": { "passes": pass, "reads": pass_reads, "meets": pass_meets },
                    "floor": floor.entries().iter().map(|(_, counter)| *counter).sum::<u64>(),
                    "plain": 2 * top,
                })
            );
        }
    }
    Ok(true)
}

/// docs/spec/fields/merge.yaml, Seed
#[expect(clippy::cast_precision_loss, reason = "a reported mean of row counts")]
fn seed_lag(args: &[String]) -> Result<bool, Fail> {
    const RUN: u64 = 600_000;
    const SAMPLE: u64 = 250;
    let writer = |at: usize| Writer::replica(&format!("lag {at}"));
    for arg in args {
        let writers: usize = arg.parse()?;
        let ids: Vec<Writer> = (0..writers).map(writer).collect();
        for latency in [50_u64, 300] {
            let mut random = Random(latency * 31 + writers as u64);
            let typed: Vec<Vec<u64>> = (0..writers)
                .map(|_| {
                    let mut times = Vec::new();
                    let mut at = random.below(5_000);
                    while at < RUN {
                        let end = at + 2_000 + random.below(18_001);
                        while at < end.min(RUN) {
                            times.push(at);
                            at += 150 + random.below(151);
                        }
                        at += 1_000 + random.below(29_001);
                    }
                    times
                })
                .collect();
            let arrived =
                |by: u64, of: usize| typed[of].partition_point(|at| *at + 2 * latency <= by) as u64;
            let frontier = |own: usize, counter: u64| {
                let at = typed[own][usize::try_from(counter - 1).unwrap_or(0)];
                Frontier::new(
                    ids.iter()
                        .enumerate()
                        .map(|(of, id)| (*id, if of == own { counter } else { arrived(at, of) }))
                        .collect(),
                )
            };
            let (mut total, mut peak, mut samples, mut behind) = (0, 0, 0, 0);
            let (mut above_peak, mut stall, mut stall_peak, mut last) = (0, 0, 0, None);
            for now in (SAMPLE..=RUN).step_by(usize::try_from(SAMPLE).unwrap_or(1)) {
                let held: Vec<u64> = (0..writers)
                    .map(|of| typed[of].partition_point(|at| *at + latency <= now) as u64)
                    .collect();
                let latest: Vec<Frontier> = (0..writers)
                    .filter(|of| held[*of] > 0)
                    .map(|of| frontier(of, held[of]))
                    .collect();
                if latest.len() < writers {
                    continue;
                }
                let plain = Frontier::meet(&latest);
                let next = |named: &Writer, counter: u64| -> Option<Frontier> {
                    let own = ids.iter().position(|id| id == named)?;
                    (counter < held[own]).then(|| frontier(own, counter + 1))
                };
                let (seed, _, _) = lowered(&plain, &ids, &next);
                let band: u64 = ids.iter().map(|id| plain.get(id) - seed.get(id)).sum();
                let above: u64 = ids
                    .iter()
                    .enumerate()
                    .map(|(of, id)| held[of] - seed.get(id))
                    .sum();
                total += band;
                peak = peak.max(band);
                above_peak = above_peak.max(above);
                samples += 1;
                behind += u64::from(band > 0);
                if last.as_ref() == Some(&seed) && above > 0 {
                    stall += SAMPLE;
                    stall_peak = stall_peak.max(stall);
                } else {
                    stall = 0;
                }
                last = Some(seed);
            }
            println!(
                "{}",
                json!({
                    "writers": writers,
                    "latency_ms": latency,
                    "rows": typed.iter().map(Vec::len).sum::<usize>(),
                    "samples": samples,
                    "mean_between_seed_and_plain": (total as f64 / f64::from(samples.max(1)) * 100.0).round() / 100.0,
                    "peak_between_seed_and_plain": peak,
                    "samples_behind": behind,
                    "peak_rows_above_seed": above_peak,
                    "longest_seed_stall_ms": stall_peak,
                })
            );
        }
    }
    Ok(true)
}

#[expect(clippy::too_many_lines, reason = "one measured form after another")]
#[expect(
    clippy::cast_precision_loss,
    reason = "a reported ratio of byte counts"
)]
fn snapshots(args: &[String]) -> Result<bool, Fail> {
    let [n] = args else {
        return Err("usage: fold snapshot <n>".into());
    };
    let n: u64 = n.parse()?;
    let writer = Writer::replica("snapshot author");
    let mut agreed = true;
    let forms: [(&str, u64); 8] = [
        ("replace", n / 250),
        ("scatter", n),
        ("typing", n),
        ("list", n),
        ("items", n),
        ("tree", n),
        ("keyed", n),
        ("live", n),
    ];
    for (form, scale) in forms {
        for rounds in [scale, scale * 10] {
            let kind = match form {
                "tree" => Kind::Tree(Box::new(Kind::Map(Vec::new()))),
                "list" | "live" => Kind::List(Box::new(Kind::Value)),
                "items" => Kind::List(Box::new(Kind::Map(vec![("n".to_owned(), Kind::Count)]))),
                "keyed" => Kind::Map(vec![
                    ("state".to_owned(), Kind::Cell),
                    ("tags".to_owned(), Kind::Set),
                    ("likes".to_owned(), Kind::Count),
                ]),
                _ => Kind::Rich,
            };
            let kind = if form == "keyed" {
                kind
            } else {
                Kind::Map(vec![("f".to_owned(), kind)])
            };
            let mut fold = Fold::new(kind.clone(), Fold::TOP);
            let mut random = Random(rounds | 1);
            let (mut counter, mut clock, mut lifetime, mut gone) =
                (0_u64, 1_u64, 0_u64, Vec::new());
            for round in 0..rounds {
                let view = field(form, &fold.value(None)?);
                counter += 1;
                let dot = (&writer, counter);
                let ops = if form == "list" {
                    let mut values = view.as_array().unwrap_or_default().to_vec();
                    if values.len() >= 100 {
                        let text = values.remove(random.index(values.len()));
                        gone.extend(
                            text.as_str()
                                .and_then(|text| text.split_once('»'))
                                .map(|(mark, _)| format!("{mark}»")),
                        );
                    } else {
                        let text = format!("«{round}» lorem ipsum dolor sit");
                        lifetime += text.len() as u64;
                        values.insert(random.index(values.len() + 1), Value::String(text));
                    }
                    fold.write(None, dot, (&writer, clock), &wrapped(values))?
                } else {
                    let edits =
                        snapshot_edits(form, round, &view, &mut random, &mut gone, &mut lifetime);
                    fold.author(None, dot, (&writer, clock), &edits)?
                };
                clock += ops.iter().map(Op::minted).sum::<u64>();
                fold.settle(&writer, counter, counter)?;
            }
            let bytes = fold.encode()?;
            let mut loaded = Fold::decode(kind, Fold::TOP, &bytes)?;
            let value = fold.value(None)?.encode();
            let mut same = loaded.value(None)?.encode() == value;
            let held: HashSet<&[u8]> = bytes
                .split(|byte| *byte == 0xC2)
                .filter_map(|piece| {
                    let end = piece.iter().position(|byte| *byte == 0xBB)?;
                    piece
                        .first()
                        .is_some_and(|byte| *byte == 0xAB)
                        .then(|| &piece[1..end])
                })
                .collect();
            let leaked = gone
                .iter()
                .filter(|text: &&String| {
                    let digits = text.trim_start_matches('«').trim_end_matches('»');
                    held.contains(digits.as_bytes())
                })
                .count();
            let view = field(form, &fold.value(None)?);
            let dot = (&writer, counter + 1);
            same &= fold.walk(&[key("f")], None) == loaded.walk(&[key("f")], None);
            if form == "list" {
                let mut values = view.as_array().unwrap_or_default().to_vec();
                values.insert(values.len() / 2, Value::String("next".to_owned()));
                let next = wrapped(values);
                same &= fold.write(None, dot, (&writer, clock), &next)?
                    == loaded.write(None, dot, (&writer, clock), &next)?;
            } else {
                let next =
                    snapshot_edits(form, rounds, &view, &mut random, &mut Vec::new(), &mut 0);
                same &= fold.author(None, dot, (&writer, clock), &next)?
                    == loaded.author(None, dot, (&writer, clock), &next)?;
            }
            same &= fold.value(None)?.encode() == loaded.value(None)?.encode();
            same &= fold.items() == loaded.items();
            agreed &= same && leaked == 0;
            println!(
                "{}",
                json!({
                    "form": form,
                    "rows": rounds,
                    "lifetime": lifetime,
                    "positions": fold.items(),
                    "value": value.len(),
                    "snapshot": bytes.len(),
                    "ratio": bytes.len() as f64 / value.len().max(1) as f64,
                    "per_position": bytes.len().saturating_sub(value.len()) as f64 / fold.items().max(1) as f64,
                    "twin": same,
                    "leaked": leaked,
                })
            );
        }
    }
    Ok(agreed)
}

fn field(form: &str, view: &Value) -> Value {
    if form == "keyed" {
        return view.clone();
    }
    view.get("f").cloned().unwrap_or(Value::Null)
}

fn wrapped(values: Vec<Value>) -> Value {
    let mut fields = Object::new();
    fields.insert("f", Value::Array(values));
    Value::Object(fields)
}

#[expect(clippy::too_many_lines, reason = "one edit per workload")]
fn snapshot_edits(
    form: &str,
    round: u64,
    view: &Value,
    random: &mut Random,
    gone: &mut Vec<String>,
    lifetime: &mut u64,
) -> Vec<Edit> {
    let unique = |len: usize| -> String {
        let mut out = format!("«{round}»");
        while out.len() < len {
            out.push_str("lorem ipsum dolor ");
        }
        out.truncate(out.floor_char_boundary(len));
        out
    };
    let shown = view
        .get("text")
        .and_then(Value::as_str)
        .map_or_default(|text| text.chars().count());
    let held = ids(Some(view));
    let edit = |path: Vec<Step>, change| Edit {
        path: if form == "keyed" {
            path
        } else {
            Step::child(&[], key("f")).into_iter().chain(path).collect()
        },
        change,
    };
    match form {
        "replace" => {
            let text = unique(64 << 10);
            *lifetime += text.len() as u64;
            if round > 0 {
                gone.push(format!("«{}»", round - 1));
            }
            let mut out = Vec::new();
            if shown > 0 {
                let len = u32::try_from(shown).unwrap_or(0);
                out.push(edit(Vec::new(), Change::Delete { rank: 0, len }));
            }
            out.push(edit(Vec::new(), Change::Insert { rank: 0, text }));
            out
        }
        "typing" => {
            *lifetime += 1;
            let text = "x".to_owned();
            let rank = u32::try_from(shown).unwrap_or(0);
            vec![edit(Vec::new(), Change::Insert { rank, text })]
        }
        "scatter" => {
            let roll = random.below(8);
            if shown > 64 && roll < 3 {
                let rank = random.rank(shown - 8);
                let len = 1 + random.rank(7);
                vec![edit(Vec::new(), Change::Delete { rank, len })]
            } else if shown > 64 && roll == 3 {
                let from = random.rank(shown - 8);
                vec![edit(
                    Vec::new(),
                    Change::Mark {
                        from,
                        to: from + 1 + random.rank(7),
                        key: "b".to_owned(),
                        value: Some(Value::Boolean(true)),
                        covers: Vec::new(),
                    },
                )]
            } else {
                let text = word(random);
                *lifetime += text.len() as u64;
                let rank = random.rank(shown + 1);
                vec![edit(Vec::new(), Change::Insert { rank, text })]
            }
        }
        "live" | "items" => {
            let plain = view.as_array().map_or_default(<[_]>::len);
            if form != "live" && plain >= 100 {
                let at = random.index(plain);
                let values = view.as_array().unwrap_or_default();
                let text = values[at].get("t").and_then(Value::as_str);
                gone.extend(
                    text.and_then(|text| text.split_once('»'))
                        .map(|(mark, _)| format!("{mark}»")),
                );
                return vec![edit(
                    Vec::new(),
                    Change::Retract {
                        parent: None,
                        rank: u32::try_from(at).unwrap_or(0),
                        id: held[at],
                    },
                )];
            }
            let text = unique(32);
            *lifetime += text.len() as u64;
            let value = if form == "items" {
                let mut fields = Object::new();
                fields.insert("t", Value::String(text));
                Value::Object(fields)
            } else {
                Value::String(text)
            };
            vec![edit(
                Vec::new(),
                Change::Place {
                    parent: None,
                    rank: random.rank(plain + 1),
                    values: vec![value],
                },
            )]
        }
        "tree" => {
            let mut nested = Vec::new();
            let mut children = HashMap::new();
            nodes(
                Some(&crate::nested::nested(view)),
                None,
                &mut nested,
                &mut children,
            );
            *lifetime += 1;
            if nested.len() < 100 {
                let parent = (!nested.is_empty())
                    .then(|| nested[random.index(nested.len())].0)
                    .filter(|_| random.below(2) == 0);
                let count = children.get(&parent).copied().unwrap_or(0);
                return vec![edit(
                    Vec::new(),
                    Change::Place {
                        parent,
                        rank: random.rank(count + 1),
                        values: vec![Value::Object(Object::new())],
                    },
                )];
            }
            let (id, from) = nested[random.index(nested.len())];
            let to = (random.below(2) == 0).then(|| nested[random.index(nested.len())].0);
            let count = children.get(&to).copied().unwrap_or(0);
            vec![edit(
                Vec::new(),
                Change::Move {
                    from,
                    at: 0,
                    to,
                    rank: random.rank(if to == from { count } else { count + 1 }),
                    id,
                },
            )]
        }
        _ => {
            let text = unique(32);
            *lifetime += text.len() as u64;
            let mark = format!("«{}»", round.saturating_sub(1));
            gone.extend((round > 0).then_some(mark));
            let mut out = vec![
                edit(
                    vec![key("state")],
                    Change::Cell {
                        value: Value::String(text.clone()),
                    },
                ),
                edit(
                    vec![key("tags")],
                    Change::Add {
                        value: Value::String(text),
                    },
                ),
                edit(vec![key("likes")], Change::Count { delta: 1 }),
            ];
            let tags = view
                .get("tags")
                .and_then(Value::as_array)
                .unwrap_or_default();
            out.extend(tags.iter().map(|value| {
                edit(
                    vec![key("tags")],
                    Change::Remove {
                        value: value.clone(),
                    },
                )
            }));
            out
        }
    }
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
            let mut fold = Fold::new(kind.clone(), Fold::TOP);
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
        let (grown, floored) = grown(&lines[0], &lines[1], &["author", "settle"]);
        println!(
            "{}",
            json!({ "case": name, "grown": grown, "floored": floored })
        );
        agreed &= grown.is_empty();
    }
    Ok(agreed)
}

/// docs/spec/fields/kinds.yaml, Diff
fn writes(args: &[String]) -> Result<bool, Fail> {
    const KEYS: u32 = 16;
    let writer = Writer::replica("fold write");
    for bytes in args {
        let bytes: u32 = bytes.parse()?;
        for (name, kind, marks) in [
            ("text", Kind::Text, 0),
            ("rich", Kind::Rich, 0),
            ("rich marked", Kind::Rich, 8),
        ] {
            let mut fold = Fold::new(kind.clone(), Fold::TOP);
            let rich = matches!(kind, Kind::Rich);
            let mut edits = vec![Edit {
                path: Vec::new(),
                change: Change::Insert {
                    rank: 0,
                    text: "a".repeat(bytes as usize),
                },
            }];
            edits.extend((0..marks).map(|at: u32| Edit {
                path: Vec::new(),
                change: Change::Mark {
                    from: at * (bytes / 8),
                    to: at * (bytes / 8) + 64,
                    key: "b".to_owned(),
                    value: Some(Value::Boolean(true)),
                    covers: Vec::new(),
                },
            }));
            let mut clock = 1;
            fold.author(None, (&writer, 1), (&writer, clock), &edits)
                .map_err(|error| format!("{error:?}"))?;
            fold.settle(&writer, 1, 1)
                .map_err(|error| format!("{error:?}"))?;
            clock += u64::from(bytes);
            let mut text: Vec<char> = "a".repeat(bytes as usize).chars().collect();
            let mut held = fold.value(None).map_err(|error| format!("{error:?}"))?;
            let mut total = heap::Usage::default();
            let start = fold.work;
            for key in 0..KEYS {
                let at = (bytes / 2 + key) as usize;
                text.insert(at, 'k');
                let shown: String = text.iter().collect();
                let target = if rich {
                    let mut value = Object::with_capacity(2);
                    let marks = held
                        .get("marks")
                        .cloned()
                        .unwrap_or(Value::Array(Vec::new()));
                    value.insert("marks", shifted(&marks, at));
                    value.insert("text", Value::String(shown));
                    Value::Object(value)
                } else {
                    Value::String(shown)
                };
                let counter = u64::from(key) + 2;
                let (usage, ops) = crate::HEAP
                    .measure(|| fold.write(None, (&writer, counter), (&writer, clock), &target));
                let ops = ops.map_err(|error| format!("{error:?}"))?;
                clock += ops.iter().map(Op::minted).sum::<u64>();
                total.allocated += usage.allocated;
                total.blocks += usage.blocks;
                total.peak = total.peak.max(usage.peak);
                fold.settle(&writer, counter, counter + 1)
                    .map_err(|error| format!("{error:?}"))?;
                held = target;
            }
            println!(
                "{}",
                json!({
                    "write": name,
                    "bytes": bytes,
                    "blocks": total.blocks / u64::from(KEYS),
                    "allocated": total.allocated / u64::from(KEYS),
                    "peak": total.peak,
                    "work": per(&less(&fold.work, &start), u64::from(KEYS)),
                })
            );
        }
    }
    Ok(true)
}

fn shifted(marks: &Value, at: usize) -> Value {
    let Value::Array(marks) = marks else {
        return Value::Array(Vec::new());
    };
    let moved = |value: Option<&Value>| match value {
        #[expect(
            clippy::cast_precision_loss,
            reason = "a text's ranks stay far below 2^52"
        )]
        Some(Value::Float64(rank)) if *rank > at as f64 => Value::Float64(*rank + 1.0),
        Some(held) => held.clone(),
        None => Value::Null,
    };
    Value::Array(
        marks
            .iter()
            .map(|mark| {
                let mut out = Object::with_capacity(4);
                out.insert("from", moved(mark.get("from")));
                out.insert("key", mark.get("key").cloned().unwrap_or(Value::Null));
                out.insert("to", moved(mark.get("to")));
                out.insert("value", mark.get("value").cloned().unwrap_or(Value::Null));
                Value::Object(out)
            })
            .collect(),
    )
}

fn trace(args: &[String]) -> Result<bool, Fail> {
    let ([seed, steps, writers, out] | [seed, steps, writers, out, _]) = args else {
        return Err(
            "usage: fold trace <seed> <steps> <writers> <out.json> [purged|cycles|seeded|grouped|reopened]"
                .into(),
        );
    };
    let (seed, steps, writers): (u64, u64, usize) =
        (seed.parse()?, steps.parse()?, writers.parse()?);
    let form = args.get(4).map(String::as_str);
    let mut history = History::new(seed, steps, writers, true, form == Some("purged"));
    history.grouped = form == Some("grouped");
    history.cycles = form == Some("cycles") || (history.grouped && seed.is_multiple_of(2));
    history.seeded = form == Some("seeded");
    history.paused = history.seeded;
    history.reopens = form == Some("reopened");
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
                    if fold.spend(&row.writer, row.counter).is_err() {
                        *errors += 1;
                    }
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

/// docs/spec/fields/conflicts.yaml, Seat
fn seat(between: &[Placed], anchor: Option<&Id>, side: Side, id: &Id) -> usize {
    let index: std::collections::HashMap<Id, usize> = (0..)
        .zip(between)
        .map(|(at, placed)| (placed.id, at))
        .collect();
    let sibling = |placed: &Placed| placed.anchor.as_ref() == anchor && placed.side == side;
    let mut owner: Vec<Option<Option<usize>>> = vec![None; between.len()];
    let mut chain = Vec::new();
    for start in 0..between.len() {
        let mut node = Some(start);
        let found = loop {
            let Some(at) = node else {
                break None;
            };
            if let Some(known) = owner[at] {
                break known;
            }
            chain.push(at);
            if sibling(&between[at]) {
                break Some(at);
            }
            node = between[at]
                .anchor
                .as_ref()
                .and_then(|parent| index.get(parent).copied());
        };
        for at in &chain {
            owner[*at] = Some(found);
        }
        chain.clear();
    }
    let mut last = None;
    for (at, held) in owner.iter().enumerate() {
        let Some(Some(top)) = held else {
            continue;
        };
        if between[*top].id > *id {
            return at;
        }
        last = Some(at);
    }
    match side {
        Side::Right => last.map_or_default(|last| last + 1),
        Side::Left => between.len(),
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

fn landed(fold: &Fold, seatings: &[Seating], done: bool) -> String {
    if !done {
        return "refused".to_owned();
    }
    if seatings.is_empty() {
        return "ok".to_owned();
    }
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
    format!("ok seated={seated}/{}", seatings.len())
}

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
    let kinds: Vec<Kind> = (0..count)
        .map(|at| match json["kinds"][at].as_str() {
            Some(name) => Ok(named(name).ok_or("a trace's kind")?),
            None => Ok(schema()),
        })
        .collect::<Result<_, Fail>>()?;
    let mut folds: Vec<Fold> = kinds
        .iter()
        .map(|kind| Fold::new(kind.clone(), Fold::TOP))
        .collect();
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
                format!("apply {}", landed(fold, &seatings, applied))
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
                let spent = fold.spend(writer(&event[2])?, event[3].as_u64().ok_or("a counter")?);
                format!("spend {}", ok(spent.is_ok()))
            }
            "hold" => {
                let row = rows.get(number(&event[2])?).ok_or("an event's row")?;
                let seatings = seatings(fold, row);
                let held = fold.hold(row).is_ok();
                format!("hold {}", landed(fold, &seatings, held))
            }
            "restore" => {
                let row = rows.get(number(&event[2])?).ok_or("an event's row")?;
                let restored = fold.restore(row, writer(&event[3])?);
                format!("restore {}", ok(restored.is_ok()))
            }
            "refold" => format!("refold {}", ok(fold.refold().is_ok())),
            "refuse" => {
                let refused =
                    fold.refuse(writer(&event[2])?, event[3].as_u64().ok_or("a counter")?);
                format!("refuse {}", ok(refused.is_ok()))
            }
            "replace" => {
                let row = match event[4].as_u64() {
                    Some(at) => {
                        let at = usize::try_from(at)?;
                        Some(rows.get(at).ok_or("an event's row")?)
                    }
                    None => None,
                };
                let replaced = fold.replace(
                    writer(&event[2])?,
                    event[3].as_u64().ok_or("a counter")?,
                    row,
                );
                format!("replace {}", ok(replaced.is_ok()))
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
            "renew" => {
                let kind = kinds.get(at).ok_or("an event's fold")?.clone();
                let renewed = match event[2].as_str() {
                    Some(text) => Fold::decode(kind, Fold::TOP, &unhex(text)?).ok(),
                    None => Some(Fold::new(kind, Fold::TOP)),
                };
                if let Some(renewed) = renewed {
                    *fold = renewed;
                    "renew ok".to_owned()
                } else {
                    "renew refused".to_owned()
                }
            }
            "encode" => match fold.encode() {
                Ok(bytes) => format!("encode {}", short(&bytes)),
                Err(_) => "encode refused".to_owned(),
            },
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
                fold.remove(writer(&event[2])?, event[3].as_u64().ok_or("a counter")?)
                    .map_err(|error| format!("a trace's remove refused: {error:?}"))?;
                "remove ok".to_owned()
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
        let mut work = fold.work;
        (work.corrected, work.rendered) = (0, 0);
        let work = counters(&work).map(|count| count.to_string()).join(",");
        lines.push(format!(
            "fold {at} items={} shape={shape} work={work}",
            fold.items()
        ));
    }
    lines.push(format!(
        "end events={}",
        json["events"].as_array().map_or_default(Vec::len)
    ));
    Ok(lines)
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
