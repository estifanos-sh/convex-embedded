//! Wave 3's cost gates on the v2 engine (architecture v2 §11):
//!
//! - `marks` (G18): marks over rich texts of 1k and 100k characters already holding a stretch
//!   every hundred; the mark view pages written and digested a mark, at most those at 1k plus
//!   2·Δh at 100k, and the order's descents a mark, which no whole-text scan would keep flat.
//! - `lists` (G19): appends to lists of plain values and of maps (each item a container, with a
//!   nested count); an append near item 100 and near item 8,192 writes at most one path through
//!   each tree it touches (the list's order and view, and the field's directory) and the sibling a
//!   leaf split adds, and bytes at most that many of its largest page. Near item 100 the list's
//!   trees live in its directory entry, so the base differs from the bound at 8,192 by the trees
//!   that took rows of their own, not by 2·Δh.
//! - `trees` (G20): the pages hashed by a move of a node with a 1-node and with a 1,000-node
//!   subtree, equal and at most depth + 6; the pages written by retracting either beyond one path
//!   through the field's directory, equal (the 1,000-node subtree's containers make the directory
//!   a level taller, which the retraction's one directory path crosses); and a view holding a
//!   cycle, which every walk ends on, each node rendered once.
//! - `churn` (G21): texts typed to 10k and 100k characters at random places, deleted back to 1k
//!   and collected; the order's height, the pages a persist of it writes and the descents a
//!   keystroke takes after it, the same whatever the history, since the tree's leaves and nodes
//!   follow what it holds.

use std::collections::HashSet;
use std::sync::Arc;

use sequence::v2::{
    Edit, EditForm, Field, Hashes, Interval, Key, ListEdit, MarkOp, Memory, Mint, Nodes, OpForm,
    Page, Placing, Range, Tag, Text, TextOp, FOLD,
};
use sequence::{Id, Kind, Writer};
use value::{Object, Value};

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound.max(1)
    }
}

pub(crate) fn id(clock: u64) -> Id {
    Id {
        writer: Writer::replica("costs typist"),
        clock,
    }
}

pub(crate) fn mark(
    text: &mut Text,
    from: u64,
    to: u64,
    key: &str,
    value: Option<Value>,
) -> Result<(), String> {
    let at = |rank: u64| -> Result<Id, String> {
        Ok(text
            .order
            .seek_visible(rank)
            .map_err(|error| error.to_string())?
            .ok_or("a rank past the text")?
            .id())
    };
    let op = OpForm::Mark(MarkOp {
        interval: Interval {
            first: at(from)?,
            last: at(to - 1)?,
        },
        key: key.to_owned(),
        value,
    });
    text.apply(&op, Tag::new(1, 0), None)
        .map_err(|error| error.to_string())
}

/// G18 at one size: (mean and max pages written a mark, mean pages digested, mean descents, the
/// mark view's height).
fn marks_at(size: u64, marks: u64) -> Result<(f64, u64, f64, f64, u8), String> {
    let mut text = Text::rich(0);
    let body: String = (0..size)
        .map(|at| char::from(b'a' + u8::try_from(at % 26).unwrap_or(0)))
        .collect();
    text.apply(
        &OpForm::Text(TextOp::Insert {
            left: None,
            first: id(0),
            text: body,
        }),
        Tag::new(1, 0),
        None,
    )
    .map_err(|error| error.to_string())?;
    let mut at = 0;
    while at + 20 < size {
        mark(&mut text, at, at + 20, "bold", Some(Value::Boolean(true)))?;
        at += 100;
    }
    let mut memory = Memory::new();
    let mut version = 1;
    memory.stamp(version);
    text.persist(&mut memory, &mut Hashes::default())
        .map_err(|error| error.to_string())?;
    let mut random = Random(0x5eed ^ size);
    let (mut written, mut most, mut digested, mut steps) = (0u64, 0u64, 0u64, 0u64);
    for _ in 0..marks {
        let len = 1 + random.below(30);
        let from = random.below(size - len);
        let key = if random.below(2) == 0 {
            "bold"
        } else {
            "italic"
        };
        let value = match random.below(3) {
            0 => None,
            1 => Some(Value::Boolean(true)),
            _ => Some(Value::String("x".to_owned())),
        };
        let before = text.order.reads();
        mark(&mut text, from, from + len, key, value)?;
        steps += text.order.reads() - before;
        version += 1;
        memory.stamp(version);
        let (_, writes) = memory.counts();
        let mut hashes = Hashes::default();
        text.persist(&mut memory, &mut hashes)
            .map_err(|error| error.to_string())?;
        let pages = memory.counts().1 - writes;
        written += pages;
        most = most.max(pages);
        digested += hashes.pages;
    }
    let height = text.rich.as_ref().map_or(0, |rich| rich.view.height());
    let count = marks.max(1) as f64;
    Ok((
        written as f64 / count,
        most,
        digested as f64 / count,
        steps as f64 / count,
        height,
    ))
}

pub(crate) fn marks(count: u64) -> Result<Vec<String>, String> {
    let small = marks_at(1_000, count)?;
    let large = marks_at(100_000, count)?;
    let dh = f64::from(large.4.saturating_sub(small.4));
    let mut out = Vec::new();
    for (size, held) in [(1_000, small), (100_000, large)] {
        out.push(format!(
            "g18 chars={size} pages-written-a-mark mean={:.2} max={} pages-digested-a-mark mean={:.2} order-descents-a-mark mean={:.1} mark-view-height={}",
            held.0, held.1, held.2, held.3, held.4
        ));
    }
    out.push(format!(
        "g18 pages at 100k ({:.2}) <= pages at 1k ({:.2}) + 2*dh ({dh}): {}; whole-text scans 0 (descents a mark {:.1} -> {:.1})",
        large.0,
        small.0,
        large.0 <= small.0 + 2.0 * dh,
        small.3,
        large.3
    ));
    Ok(out)
}

/// A page store that counts the bytes written.
#[derive(Default)]
struct Counted {
    memory: Memory,
    bytes: u64,
    pages: u64,
    /// The largest page written.
    most: u64,
}

impl Nodes for Counted {
    fn read(&self, key: &Key) -> Result<Arc<Page>, sequence::Error> {
        self.memory.read(key)
    }

    fn write(&mut self, page: Page) -> Result<Key, sequence::Error> {
        let bytes = page.encode().len() as u64;
        self.bytes += bytes;
        self.most = self.most.max(bytes);
        self.pages += 1;
        self.memory.write(page)
    }

    fn retire(&mut self, key: &Key) -> Result<(), sequence::Error> {
        self.memory.retire(key)
    }
}

pub(crate) fn typist() -> Writer {
    Writer::replica("costs typist")
}

/// One writer's record placed at the head as the sequencer places it, at `seq`.
pub(crate) fn place(field: &mut Field, seq: u64, clock: u64, edits: &[Edit]) -> Result<(), String> {
    let placing = Placing {
        writer: typist(),
        base: seq - 1,
        pin: seq - 1,
        seq,
        own: true,
        names: true,
    };
    field
        .place(edits, &placing, &mut Mint::new(typist(), clock))
        .map(|_| ())
        .map_err(|error| error.to_string())
}

pub(crate) fn edit(path: Vec<sequence::Step>, form: ListEdit) -> Vec<Edit> {
    vec![Edit {
        path,
        form: EditForm::List(form),
    }]
}

/// An append near one length: its pages and bytes written, the mean of ten, the most pages one
/// wrote, and its bound: one path through each tree it touches, and a split's sibling.
type Append = (f64, f64, u64, u64);

/// G19 at one list: appends near item 100 and near item 8,192, and the largest page written.
fn appends(kind: &Kind, value: &Value) -> Result<([Append; 2], u64), String> {
    let mut field = Field::new(kind).map_err(|error| error.to_string())?;
    let mut store = Counted::default();
    let mut out = [(0.0, 0.0, 0, 0); 2];
    let mut last: Option<Id> = None;
    for at in 0..8_200u64 {
        let seq = at + 1;
        place(
            &mut field,
            seq,
            at,
            &edit(
                Vec::new(),
                ListEdit::Place {
                    parent: None,
                    left: last,
                    right: None,
                    values: vec![value.clone()],
                },
            ),
        )?;
        last = Some(Id {
            writer: typist(),
            clock: at,
        });
        store.memory.stamp(seq);
        let (pages, bytes) = (store.pages, store.bytes);
        field
            .persist(&mut store, &mut Hashes::default())
            .map_err(|error| error.to_string())?;
        let slot = match at {
            100..110 => 0,
            8_190..8_200 => 1,
            _ => continue,
        };
        let held = field.list(&[]).map_err(|error| error.to_string())?;
        let sibling = held.list(None).ok_or("no root list")?;
        let paths = sibling.order.height() + sibling.view.height() + field.height();
        let written = store.pages - pages;
        out[slot].0 += written as f64 / 10.0;
        out[slot].1 += (store.bytes - bytes) as f64 / 10.0;
        out[slot].2 = out[slot].2.max(written);
        out[slot].3 = out[slot].3.max(u64::from(paths) + 1);
    }
    Ok((out, store.most))
}

pub(crate) fn lists() -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let item = Kind::Map(vec![("n".to_owned(), Kind::Count)]);
    for (name, kind, value) in [
        (
            "plain",
            Kind::List(Box::new(Kind::Value)),
            Value::String("b0".to_owned()),
        ),
        (
            "maps",
            Kind::List(Box::new(item)),
            Value::Object(Object::from([("v", Value::Float64(7.0))])),
        ),
    ] {
        let ([small, large], most) = appends(&kind, &value)?;
        let paths = small.2 <= small.3 && large.2 <= large.3;
        let bytes = small.1 <= (small.3 * most) as f64 && large.1 <= (large.3 * most) as f64;
        out.push(super::scale::gate(
            "G19",
            &format!("appends {name}"),
            "most pages an append writes",
            (100, 8_192),
            (small.2 as f64, large.2 as f64),
            "one path, bytes <= path x page",
            paths && bytes,
        ));
        out.push(format!(
            "g19 {name}: an append at item 100 writes {:.1} pages / {:.0} bytes (most {}, bound {}), at item 8192 {:.1} pages / {:.0} bytes (most {}, bound {}); one path a tree: {}; bytes <= bound x largest page {most}: {}",
            small.0,
            small.1,
            small.2,
            small.3,
            large.0,
            large.1,
            large.2,
            large.3,
            paths,
            bytes,
        ));
    }
    Ok(out)
}

/// A tree of nodes with no fields: a spine of `depth` nodes, under its last two nodes `a` and
/// `b`, beside it another spine of `depth` nodes ending in `c`, then under `b` a chain of
/// `subtree - 1` nodes: every node but the chain's has the same id whatever `subtree` is.
struct Forest {
    field: Field,
    seq: u64,
    clock: u64,
    a: Id,
    b: Id,
    c: Id,
}

impl Forest {
    fn new(depth: u64, subtree: u64) -> Result<Self, String> {
        let kind = Kind::Tree(Box::new(Kind::Map(Vec::new())));
        let mut forest = Self {
            field: Field::new(&kind).map_err(|error| error.to_string())?,
            seq: 0,
            clock: 0,
            a: Self::id(0),
            b: Self::id(0),
            c: Self::id(0),
        };
        let mut parent = None;
        for _ in 0..depth {
            parent = Some(forest.add(parent)?);
        }
        forest.a = forest.add(parent)?;
        forest.b = forest.add(parent)?;
        let mut parent = None;
        for _ in 1..depth {
            parent = Some(forest.add(parent)?);
        }
        forest.c = forest.add(parent)?;
        let mut under = forest.b;
        for _ in 1..subtree {
            under = forest.add(Some(under))?;
        }
        Ok(forest)
    }

    fn id(clock: u64) -> Id {
        Id {
            writer: typist(),
            clock,
        }
    }

    fn add(&mut self, parent: Option<Id>) -> Result<Id, String> {
        self.seq += 1;
        let id = Self::id(self.clock);
        place(
            &mut self.field,
            self.seq,
            self.clock,
            &edit(
                Vec::new(),
                ListEdit::Place {
                    parent,
                    left: None,
                    right: None,
                    values: vec![Value::Object(Object::new())],
                },
            ),
        )?;
        self.clock += 1;
        Ok(id)
    }

    fn settle(&mut self, store: &mut Counted) -> Result<(), String> {
        store.memory.stamp(self.seq);
        self.field
            .persist(store, &mut Hashes::default())
            .map(drop)
            .map_err(|error| error.to_string())
    }

    /// Pages hashed by moving `node` under `c`.
    fn moving(&mut self, node: Id) -> Result<u64, String> {
        self.field
            .root(&mut Hashes::default())
            .map_err(|error| error.to_string())?;
        self.seq += 1;
        let leaves = node;
        place(
            &mut self.field,
            self.seq,
            self.clock,
            &edit(
                Vec::new(),
                ListEdit::Move {
                    item: node,
                    leaves,
                    parent: Some(self.c),
                    left: None,
                    right: None,
                },
            ),
        )?;
        self.clock += 1;
        let mut hashes = Hashes::default();
        self.field
            .root(&mut hashes)
            .map_err(|error| error.to_string())?;
        Ok(hashes.pages)
    }

    /// Pages written by retracting `node`.
    fn retracting(&mut self, node: Id) -> Result<u64, String> {
        let mut store = Counted::default();
        self.settle(&mut store)?;
        self.seq += 1;
        place(
            &mut self.field,
            self.seq,
            self.clock,
            &edit(
                Vec::new(),
                ListEdit::Retract(Range {
                    first: node,
                    last: node,
                    frame: 0,
                }),
            ),
        )?;
        let pages = store.pages;
        self.settle(&mut store)?;
        Ok(store.pages - pages)
    }
}

/// Every `_id` a rendered forest holds, and whether any is held twice.
fn ids(value: &Value, seen: &mut HashSet<String>) -> bool {
    let mut twice = false;
    for node in sequence::Values::items(value) {
        if let Some(Value::String(id)) = sequence::Values::get(node, "_id") {
            twice |= !seen.insert(id.clone());
        }
        if let Some(children) = sequence::Values::get(node, "children") {
            twice |= ids(children, seen);
        }
    }
    twice
}

pub(crate) fn trees() -> Result<Vec<String>, String> {
    let depth = 4;
    let mut out = Vec::new();
    let mut hashed = Vec::new();
    let mut written = Vec::new();
    for subtree in [1u64, 1_000] {
        let mut forest = Forest::new(depth, subtree)?;
        let moved = forest.moving(forest.b)?;
        hashed.push(moved);
        let mut forest = Forest::new(depth, subtree)?;
        let retracted = forest.retracting(forest.b)?;
        let directory = u64::from(forest.field.height());
        written.push(retracted.saturating_sub(directory));
        out.push(format!(
            "g20 subtree={subtree} depth={depth}: a move hashes {moved} pages, a retraction writes {retracted} pages, the directory {directory} levels tall"
        ));
    }
    let bound = depth + 6;
    let moves = hashed.windows(2).all(|pair| pair[0] == pair[1])
        && hashed.iter().all(|held| *held <= bound);
    let retractions = written.windows(2).all(|pair| pair[0] == pair[1]);
    out.push(format!(
        "g20 hashes a move equal ({hashed:?}) and <= depth + 6 ({bound}): {moves}; writes a retraction beyond its directory path equal ({written:?}): {retractions}"
    ));
    // A cycle a view keeps: `b`'s chain moved under its own last node, at a fold's seq, which no
    // cycle law reverts.
    let mut forest = Forest::new(2, 5)?;
    let bottom = Forest::id(forest.clock - 1);
    let placing = Placing {
        writer: typist(),
        base: forest.seq,
        pin: forest.seq,
        seq: FOLD + 1,
        own: true,
        names: false,
    };
    forest
        .field
        .place(
            &edit(
                Vec::new(),
                ListEdit::Move {
                    item: forest.b,
                    leaves: forest.b,
                    parent: Some(bottom),
                    left: None,
                    right: None,
                },
            ),
            &placing,
            &mut Mint::new(typist(), forest.clock),
        )
        .map_err(|error| error.to_string())?;
    let rendered = forest.field.value().map_err(|error| error.to_string())?;
    let mut seen = HashSet::new();
    let twice = ids(&rendered, &mut seen);
    forest
        .field
        .root(&mut Hashes::default())
        .map_err(|error| error.to_string())?;
    let list = forest.field.list(&[]).map_err(|error| error.to_string())?;
    let looped = list.retracted(&bottom).map_err(|error| error.to_string())?;
    out.push(format!(
        "g20 a view holding a cycle of 5 nodes of 10: render, root and an ancestor walk end; nodes rendered {} (each once: {}), the cycle's node retracted {looped:?}",
        seen.len(),
        !twice
    ));
    out.push(super::scale::gate(
        "G20",
        "tree moves",
        "pages a move hashes",
        (1, 1_000),
        (
            hashed.first().copied().unwrap_or(0) as f64,
            hashed.last().copied().unwrap_or(0) as f64,
        ),
        "equal, <= depth + 6; a cycle renders once",
        moves && retractions && !twice,
    ));
    Ok(out)
}

/// A text typed one character at a time at random places to `size` characters, every character
/// but `keep` deleted, the deletes dropped and purged: its order's height, the pages a persist
/// writes and the mean descents of 1,000 keystrokes after it.
fn churned(size: u64, keep: u64) -> Result<(u8, u64, f64), String> {
    let fail = |error: sequence::Error| error.to_string();
    let mut text = Text::new(0);
    let mut random = Random(0xc4 ^ size);
    let (mut seq, mut clock) = (0, 0);
    let insert = |text: &mut Text, rank: u64, seq: &mut u64, clock: &mut u64| {
        let left = match rank {
            0 => None,
            rank => Some(
                text.order
                    .seek_visible(rank - 1)
                    .map_err(fail)?
                    .ok_or("a rank past the text")?
                    .id(),
            ),
        };
        *seq += 1;
        *clock += 1;
        text.apply(
            &OpForm::Text(TextOp::Insert {
                left,
                first: id(*clock),
                text: "k".to_owned(),
            }),
            Tag::new(*seq, 0),
            None,
        )
        .map_err(fail)
    };
    for _ in 0..size {
        let rank = random.below(text.order.visible() + 1);
        insert(&mut text, rank, &mut seq, &mut clock)?;
    }
    let mut gone = Vec::new();
    while text.order.visible() > keep {
        let rank = random.below(text.order.visible());
        let first = text
            .order
            .seek_visible(rank)
            .map_err(fail)?
            .ok_or("a rank past the text")?
            .id();
        seq += 1;
        text.apply(
            &OpForm::Text(TextOp::Delete(Interval { first, last: first })),
            Tag::new(seq, 0),
            None,
        )
        .map_err(fail)?;
        gone.push((first, 1));
    }
    seq += 1;
    text.apply(&OpForm::Drop(gone), Tag::new(seq, 0), None)
        .map_err(fail)?;
    text.purge(seq + 1).map_err(fail)?;
    let mut memory = Memory::new();
    memory.stamp(seq + 1);
    text.persist(&mut memory, &mut Hashes::default())
        .map_err(fail)?;
    let pages = memory.counts().1;
    let height = text.order.height();
    let before = text.order.reads();
    for _ in 0..1_000 {
        let rank = random.below(text.order.visible() + 1);
        insert(&mut text, rank, &mut seq, &mut clock)?;
    }
    Ok((
        height,
        pages,
        (text.order.reads() - before) as f64 / 1_000.0,
    ))
}

pub(crate) fn churn() -> Result<Vec<String>, String> {
    let small = churned(10_000, 1_000)?;
    let large = churned(100_000, 1_000)?;
    let mut out = Vec::new();
    for (size, held) in [(10_000, small), (100_000, large)] {
        out.push(format!(
            "g21 typed {size} kept 1000: order height {} pages persisted {} descents a keystroke {:.1}",
            held.0, held.1, held.2
        ));
    }
    let flat = large.0 <= small.0 && large.1 * 2 <= small.1 * 3 && large.2 <= small.2 + 1.0;
    out.push(format!(
        "g21 after 10x the history: height {} -> {}, pages {} -> {}, descents a keystroke {:.1} -> {:.1}; flat: {flat}",
        small.0, large.0, small.1, large.1, small.2, large.2,
    ));
    out.push(super::scale::gate(
        "18",
        "churn",
        "descents a keystroke",
        (10_000, 100_000),
        (small.2, large.2),
        "<= +1, height and pages flat",
        flat,
    ));
    Ok(out)
}
