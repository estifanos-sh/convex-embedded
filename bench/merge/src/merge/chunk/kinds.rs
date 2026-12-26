//! The kinds' gate through a field's render and diff (`fold::render`, `fold::diff`): a deployment
//! holding one field of each kind as its containers (a root, and an object's nested text, rich
//! text, list and tree each a container of its own, and each item's text and rich text in a list of
//! texts and a tree of notes, and the list or tree each item of a list holds,
//! docs/spec/fields/kinds.yaml, Composed), and writers that each round
//! read the field's value, change it as an application would and write it whole: `fold::diff`
//! against the round's views, rows read back from their bytes, then every container folded in a
//! shuffled commit order, the field rendered through each fold's view after every record
//! (`Fold::view`), the last such render the one after its finish. A lone writer's every write must
//! render back as it was written, its marks painted and its new items' `_id`s aside.

use std::collections::HashMap;

use sequence::Kind;
use sequence::chunk::codec::Chunk;
use sequence::chunk::fold::{self, Bound, Chunks, Content, Edited, Fold, Split, View};
use sequence::chunk::items::{Ids, Index, ItemId, Items};
use sequence::chunk::key::{Author, Inc, Tie, Who};
use sequence::chunk::keyed::{Directory, Slots};
use sequence::chunk::list;
use sequence::chunk::map::Maps;
use sequence::chunk::op::{Op, Row};
use sequence::chunk::router::{Entry, Router};
use sequence::chunk::text::Text;
use sequence::chunk::values::{Valued, Values};
use serde_json::json;
use value::{Object, Value};

use super::world::{Out, Random, TIE, fault};

/// Small, so chunks re-key and split and keyed chunks split.
const BOUND: Bound = Bound {
    bytes: 160,
    chars: 24,
    runs: Bound::RUNS,
};

/// The tallest tree the gate writes at a document's top key.
const LEVELS: usize = 7;

const ALPHABET: [&str; 5] = ["a", "b", "c", "é", "😀"];

const DEPLOYMENT: Author = Author::deployment(Who::Index(0));

#[derive(Clone, Copy)]
enum Name {
    Text,
    Rich,
    List,
    Values,
    Tree,
    Object,
    Texts,
    Notes,
    Sublists,
    Subtrees,
}

impl Name {
    const fn label(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Rich => "rich",
            Self::List => "list",
            Self::Values => "values",
            Self::Tree => "tree",
            Self::Object => "object",
            Self::Texts => "texts",
            Self::Notes => "notes",
            Self::Sublists => "sublists",
            Self::Subtrees => "subtrees",
        }
    }

    fn kind(self) -> Kind {
        let object = || Kind::Map(Vec::new());
        match self {
            Self::Text => Kind::Text,
            Self::Rich => Kind::Rich,
            Self::List => Kind::List(Box::new(object())),
            Self::Values => Kind::List(Box::new(Kind::Value)),
            Self::Tree => Kind::Tree(Box::new(object())),
            Self::Object => Kind::Map(vec![
                ("body".to_owned(), Kind::Rich),
                ("items".to_owned(), Kind::List(Box::new(object()))),
                (
                    "meta".to_owned(),
                    Kind::Map(vec![
                        ("note".to_owned(), Kind::Text),
                        ("votes".to_owned(), Kind::Count),
                    ]),
                ),
                ("n".to_owned(), Kind::Count),
                ("outline".to_owned(), Kind::Tree(Box::new(object()))),
                ("tags".to_owned(), Kind::Set),
                ("title".to_owned(), Kind::Text),
            ]),
            Self::Texts => Kind::List(Box::new(Kind::Map(vec![("t".to_owned(), Kind::Text)]))),
            Self::Notes => Kind::Tree(Box::new(Kind::Map(vec![
                ("body".to_owned(), Kind::Rich),
                ("t".to_owned(), Kind::Text),
            ]))),
            Self::Sublists => Kind::List(Box::new(Kind::Map(vec![(
                "sub".to_owned(),
                Kind::List(Box::new(object())),
            )]))),
            Self::Subtrees => Kind::List(Box::new(Kind::Map(vec![(
                "o".to_owned(),
                Kind::Map(vec![("tree".to_owned(), Kind::Tree(Box::new(object())))]),
            )]))),
        }
    }
}

const NAMES: [Name; 10] = [
    Name::Text,
    Name::Rich,
    Name::List,
    Name::Values,
    Name::Tree,
    Name::Object,
    Name::Texts,
    Name::Notes,
    Name::Sublists,
    Name::Subtrees,
];

const SHAPES: [(usize, usize); 3] = [(1, 30), (4, 20), (16, 8)];

fn num(n: usize) -> Value {
    Value::Float64(f64::from(u32::try_from(n).unwrap_or(u32::MAX)))
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a char offset the harness wrote, a small nonnegative integer"
)]
fn offset(value: Option<&Value>) -> usize {
    match value {
        Some(Value::Float64(at)) => *at as usize,
        _ => 0,
    }
}

fn object(fields: Vec<(&str, Value)>) -> Value {
    let mut out = Object::new();
    for (key, value) in fields {
        out.insert(key, value);
    }
    Value::Object(out)
}

fn items(value: Option<&Value>) -> Vec<Value> {
    match value {
        Some(Value::Array(items)) => items.clone(),
        _ => Vec::new(),
    }
}

fn text(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        _ => String::new(),
    }
}

fn fields(value: Option<&Value>) -> Object {
    match value {
        Some(Value::Object(fields)) => fields.clone(),
        _ => Object::new(),
    }
}

/// The kind at an address, an item's segment (`$` and its id) stepping into its list's or tree's
/// item.
fn kind_at<'a>(kind: &'a Kind, address: &[String]) -> Out<&'a Kind> {
    address
        .iter()
        .try_fold(kind, |at, key| {
            if key.starts_with('$') {
                at.item()
            } else {
                at.field(key)
            }
        })
        .ok_or_else(|| "kinds: an address its kind lacks".to_owned())
}

fn itemized(address: &[String]) -> bool {
    address.iter().any(|key| key.starts_with('$'))
}

#[derive(Default)]
struct Store {
    chunks: HashMap<Inc, Chunk>,
    ids: HashMap<Inc, Ids>,
    slotted: HashMap<Inc, Slots>,
    values: HashMap<Inc, Values>,
}

impl Chunks for Store {
    fn read(&mut self, inc: Inc) -> Result<Chunk, sequence::Error> {
        self.chunks
            .get(&inc)
            .cloned()
            .ok_or_else(|| sequence::Error::missing(format!("kinds: chunk {inc}")))
    }

    fn ids(&mut self, number: Inc) -> Result<Ids, sequence::Error> {
        self.ids
            .get(&number)
            .cloned()
            .ok_or_else(|| sequence::Error::missing(format!("kinds: index chunk {number}")))
    }

    fn slots(&mut self, number: Inc) -> Result<Slots, sequence::Error> {
        self.slotted
            .get(&number)
            .cloned()
            .ok_or_else(|| sequence::Error::missing(format!("kinds: keyed chunk {number}")))
    }

    fn values(&mut self, number: Inc) -> Result<Values, sequence::Error> {
        self.values
            .get(&number)
            .cloned()
            .ok_or_else(|| sequence::Error::missing(format!("kinds: value chunk {number}")))
    }
}

/// One container of the field on the deployment.
struct Container {
    kind: Kind,
    content: Content,
    router: Router,
    index: Index,
    directory: Directory,
    valued: Valued,
    store: Store,
    maps: Maps,
    next: Inc,
    version: u32,
    refused: usize,
    /// Records an op of which did not take effect whole (docs/spec/fields/log.yaml, Keeps).
    partial: usize,
}

/// A container's chunks, index chunks and keyed chunks as its view reads them.
struct Held<'a> {
    router: &'a Router,
    maps: &'a Maps,
    chunks: Vec<&'a Chunk>,
    ids: Vec<&'a Ids>,
    slots: Vec<&'a Slots>,
    values: Vec<&'a Values>,
}

impl Container {
    fn new(kind: Kind) -> Out<Self> {
        let content = Content::of(&kind).map_err(fault)?;
        let keyed = content == Content::Keyed;
        let mut out = Self {
            kind,
            content,
            router: if keyed {
                Router::default()
            } else {
                Router::new(vec![Entry {
                    inc: 1,
                    version: 0,
                    chars: 0,
                }])
            },
            index: Index::default(),
            directory: Directory::empty(1),
            valued: Valued::default(),
            store: Store::default(),
            maps: Maps::default(),
            next: 1,
            version: 1,
            refused: 0,
            partial: 0,
        };
        match content {
            Content::Text => {
                out.store.chunks.insert(1, Chunk::new(1, Text::default()));
            }
            Content::Marks => {
                out.store.chunks.insert(1, Chunk::new(1, Text::default()));
                out.next += 1;
                out.valued = Valued::empty(out.next);
                out.store.values.insert(out.next, Values::new(out.next));
            }
            Content::List | Content::Tree => {
                out.store
                    .chunks
                    .insert(1, Chunk::list(1, Text::default(), Items::default()));
                let (index, ids) = list::index(
                    Vec::new(),
                    &BOUND,
                    &mut out.next,
                    0,
                    ItemId {
                        author: DEPLOYMENT,
                        counter: 0,
                    },
                )
                .map_err(fault)?;
                out.index = index;
                for each in ids {
                    out.store.ids.insert(each.number, each);
                }
            }
            Content::Keyed => {
                out.store.slotted.insert(1, Slots::new(1, Vec::new()));
            }
        }
        Ok(out)
    }

    fn held(&self) -> Held<'_> {
        Held {
            router: &self.router,
            maps: &self.maps,
            chunks: self
                .router
                .entries()
                .iter()
                .filter_map(|entry| self.store.chunks.get(&entry.inc))
                .collect(),
            ids: self
                .index
                .shelves()
                .iter()
                .filter_map(|shelf| self.store.ids.get(&shelf.number))
                .collect(),
            slots: self
                .directory
                .shelves()
                .iter()
                .filter_map(|shelf| self.store.slotted.get(&shelf.number))
                .collect(),
            values: self
                .valued
                .shelves
                .iter()
                .filter_map(|shelf| self.store.values.get(&shelf.number))
                .collect(),
        }
    }

    /// Folds `records`, the field rendered through the fold's view after each, `shown` on it;
    /// answers the last such render.
    fn fold(
        &mut self,
        records: &[(u32, Vec<Op>)],
        shown: &mut dyn FnMut(View<'_>) -> Out<Vec<u8>>,
    ) -> Out<Option<Vec<u8>>> {
        let keyed = self.content == Content::Keyed;
        let router = if keyed {
            Router::default()
        } else {
            self.router.clone()
        };
        let mut fold = Fold::new(self.content, router, &self.maps, &mut self.store)
            .indexed(self.index.clone())
            .keyed(self.directory.clone(), &self.kind)
            .valued(self.valued.clone());
        fold.following();
        let (mut refused, mut partial) = (0, 0);
        let mut last = None;
        for (own, ops) in records {
            if fold.record(ops, &[*own]).map_err(fault)?.is_some() {
                refused += 1;
            }
            partial += usize::from(fold.applied().is_some_and(|applied| !applied.whole));
            let seen = fold.view().map_err(fault)?;
            last = Some(shown(seen.view())?);
        }
        let mut folded = fold
            .finish(&BOUND, &mut self.next, self.version)
            .map_err(fault)?;
        let mut entered: HashMap<Inc, Values> = folded
            .values
            .drain(..)
            .map(|values| (values.number, values))
            .collect();
        let store = &mut self.store;
        let applied = folded
            .valued
            .apply(
                &folded.counts,
                &mut |number| match entered.remove(&number) {
                    Some(values) => Ok(values),
                    None => store.values(number),
                },
                &mut Split::Past {
                    bound: &BOUND,
                    next: &mut self.next,
                },
                self.version,
            )
            .map_err(fault)?;
        for number in applied.dropped {
            self.store.values.remove(&number);
        }
        for values in entered.into_values().chain(applied.written) {
            self.store.values.insert(values.number, values);
        }
        self.valued = folded.valued;
        self.refused += refused;
        self.partial += partial;
        for chunk in folded.chunks {
            self.store.chunks.insert(chunk.inc, chunk);
        }
        for map in folded.maps {
            self.store.chunks.remove(&map.inc);
            self.maps.insert(map);
        }
        for ids in folded.ids {
            self.store.ids.insert(ids.number, ids);
        }
        for slots in folded.slots {
            self.store.slotted.insert(slots.number, slots);
        }
        self.index = folded.index;
        self.directory = folded.directory;
        if !keyed {
            self.router = folded.router;
        }
        self.version += 1;
        Ok(last)
    }

    /// The router's, the indexes' and every chunk's bytes, FNV-1a; answers the chunk bytes.
    fn digest(&self, hash: &mut u32) -> Out<usize> {
        let mut out = value::Writer::new();
        self.router.write(&mut out);
        fnv(hash, &out.finish());
        let held = self.held();
        let mut parts = Vec::new();
        for chunk in &held.chunks {
            parts.push(chunk.encode().map_err(fault)?);
        }
        for ids in &held.ids {
            parts.push(ids.encode().map_err(fault)?);
        }
        parts.extend(held.slots.iter().map(|slots| slots.encode()));
        parts.extend(held.values.iter().map(|values| values.encode()));
        let mut bytes = 0;
        for part in parts {
            bytes += part.len();
            fnv(hash, &part);
        }
        Ok(bytes)
    }
}

fn fnv(hash: &mut u32, bytes: &[u8]) {
    for byte in bytes {
        *hash = (*hash ^ u32::from(*byte)).wrapping_mul(0x0100_0193);
    }
}

/// The field: a container an address, in `fold::addresses` order, then each item's containers in
/// the order its list's or tree's renders made them; and an empty text, rich text, list and tree,
/// which an item put by a record not folded yet reads as its containers.
struct Field {
    kind: Kind,
    containers: Vec<(Vec<String>, Container)>,
    blank: [Container; 4],
}

/// The containers a render reads, an item's the field holds none of yet read empty.
struct Through<'a> {
    kind: &'a Kind,
    held: Vec<(Vec<String>, View<'a>)>,
    blank: [View<'a>; 4],
}

impl fold::Views for Through<'_> {
    fn view(&self, address: &[String]) -> Result<View<'_>, sequence::Error> {
        if let Some((_, view)) = self.held.iter().find(|(at, _)| at.as_slice() == address) {
            return Ok(*view);
        }
        match kind_at(self.kind, address) {
            Ok(Kind::Text) if itemized(address) => Ok(self.blank[0]),
            Ok(Kind::Rich) if itemized(address) => Ok(self.blank[1]),
            Ok(Kind::List(_)) if itemized(address) => Ok(self.blank[2]),
            Ok(Kind::Tree(_)) if itemized(address) => Ok(self.blank[3]),
            _ => Err(sequence::Error::mismatch("kinds: a container it lacks")),
        }
    }
}

fn viewed<'a>(held: &'a Held<'a>) -> View<'a> {
    View {
        router: held.router,
        maps: held.maps,
        chunks: &held.chunks,
        ids: &held.ids,
        slots: &held.slots,
        values: &held.values,
    }
}

impl Field {
    fn new(kind: Kind) -> Out<Self> {
        let mut containers = Vec::new();
        for address in fold::addresses(&kind) {
            let inner = kind_at(&kind, &address)?.clone();
            containers.push((address, Container::new(inner)?));
        }
        Ok(Self {
            kind,
            containers,
            blank: [
                Container::new(Kind::Text)?,
                Container::new(Kind::Rich)?,
                Container::new(Kind::List(Box::new(Kind::Map(Vec::new()))))?,
                Container::new(Kind::Tree(Box::new(Kind::Map(Vec::new()))))?,
            ],
        })
    }

    /// The field rendered, the container at `at` read through `view` when one is given.
    fn through(&self, at: Option<(&[String], View<'_>)>) -> Out<Value> {
        let held: Vec<(Vec<String>, Held<'_>)> = self
            .containers
            .iter()
            .map(|(address, container)| (address.clone(), container.held()))
            .collect();
        let blank = self.blank.each_ref().map(Container::held);
        let mut views: Vec<(Vec<String>, View<'_>)> = held
            .iter()
            .filter(|(address, _)| at.is_none_or(|(key, _)| key != address.as_slice()))
            .map(|(address, each)| (address.clone(), viewed(each)))
            .collect();
        if let Some((key, view)) = at {
            views.push((key.to_vec(), view));
        }
        let through = Through {
            kind: &self.kind,
            held: views,
            blank: blank.each_ref().map(viewed),
        };
        fold::render(&self.kind, &through).map_err(fault)
    }

    fn render(&self) -> Out<Value> {
        self.through(None)
    }

    fn diff(&self, written: &Value, author: (Author, Tie), counter: &mut i64) -> Out<Vec<Edited>> {
        let held: Vec<(Vec<String>, Held<'_>)> = self
            .containers
            .iter()
            .map(|(address, container)| (address.clone(), container.held()))
            .collect();
        let views = views(&held);
        fold::diff(&self.kind, &views, written, author, counter, false).map_err(fault)
    }

    /// Each standing item's containers held, in its list's or tree's render order, and every
    /// dropped item's let go (docs/spec/fields/kinds.yaml, Composed).
    fn sync(&mut self) -> Out<()> {
        let now = self.render()?;
        let mut wanted = Vec::new();
        for address in fold::addresses(&self.kind) {
            let (Kind::List(item) | Kind::Tree(item)) = kind_at(&self.kind, &address)? else {
                continue;
            };
            let contained = fold::contained(item);
            if contained.is_empty() {
                continue;
            }
            let at = address.iter().try_fold(&now, |at, key| at.get(key));
            for each in items(at) {
                let Some(Value::String(id)) = each.get("_id") else {
                    return Err("kinds: an item rendered without its _id".to_owned());
                };
                for path in &contained {
                    let mut out = address.clone();
                    out.push(format!("${id}"));
                    out.extend(path.iter().cloned());
                    wanted.push(out);
                }
            }
        }
        self.containers
            .retain(|(address, _)| !itemized(address) || wanted.contains(address));
        for address in wanted {
            if !self.containers.iter().any(|(at, _)| *at == address) {
                let inner = kind_at(&self.kind, &address)?.clone();
                self.containers.push((address, Container::new(inner)?));
            }
        }
        Ok(())
    }
}

fn views<'a>(held: &'a [(Vec<String>, Held<'a>)]) -> Vec<(Vec<String>, View<'a>)> {
    held.iter()
        .map(|(address, each)| {
            (
                address.clone(),
                View {
                    router: each.router,
                    maps: each.maps,
                    chunks: &each.chunks,
                    ids: &each.ids,
                    slots: &each.slots,
                    values: &each.values,
                },
            )
        })
        .collect()
}

/// Where a text's edit moved the chars after it: `n` chars inserted at `at`, or removed from it.
#[derive(Clone, Copy)]
enum Shift {
    Inserted(usize, usize),
    Removed(usize, usize),
}

impl Shift {
    /// Where char boundary `at` stands after the edit, a mark's `to` when `end`: an insert at a
    /// mark's start goes before it, one inside it extends it, one at its end stays outside.
    const fn moved(self, at: usize, end: bool) -> usize {
        match self {
            Self::Inserted(from, n) if at > from || (at == from && !end) => at + n,
            Self::Inserted(..) => at,
            Self::Removed(from, _) if at <= from => at,
            Self::Removed(from, n) if at <= from + n => from,
            Self::Removed(_, n) => at - n,
        }
    }
}

/// A text with one run of chars deleted or inserted.
fn edited(random: &mut Random, text: &str) -> String {
    shifted(random, text).0
}

/// A text with one run of chars deleted or inserted, and where the edit moved the rest.
fn shifted(random: &mut Random, text: &str) -> (String, Shift) {
    let mut chars: Vec<String> = text.chars().map(String::from).collect();
    let shift = if !chars.is_empty() && random.next() < 0.3 {
        let at = random.below(chars.len());
        let n = 1 + random.below(4.min(chars.len() - at));
        chars.drain(at..at + n);
        Shift::Removed(at, n)
    } else {
        let at = random.below(chars.len() + 1);
        let n = 1 + random.below(3);
        let added: Vec<String> = (0..n)
            .map(|_| {
                ALPHABET
                    .get(random.below(ALPHABET.len()))
                    .copied()
                    .unwrap_or("a")
                    .to_owned()
            })
            .collect();
        chars.splice(at..at, added);
        Shift::Inserted(at, n)
    };
    (chars.concat(), shift)
}

/// A rich text edited, its marks moved with the chars they cover, one maybe dropped and one
/// maybe added.
fn enriched(random: &mut Random, value: Option<&Value>) -> Value {
    let (text, shift) = shifted(random, &text(value.and_then(|value| value.get("text"))));
    let chars = text.chars().count();
    let mut marks = Vec::new();
    for mark in items(value.and_then(|value| value.get("marks"))) {
        let from = shift.moved(offset(mark.get("from")), false);
        let to = shift.moved(offset(mark.get("to")), true).min(chars);
        if from < to {
            marks.push(object(vec![
                ("from", num(from)),
                (
                    "key",
                    mark.get("key")
                        .cloned()
                        .unwrap_or_else(|| Value::String(String::new())),
                ),
                ("to", num(to)),
                ("value", mark.get("value").cloned().unwrap_or(Value::Null)),
            ]));
        }
    }
    if !marks.is_empty() && random.next() < 0.2 {
        marks.remove(random.below(marks.len()));
    }
    if random.next() < 0.4 {
        let from = random.below(chars + 1);
        let to = from + random.below(chars - from + 1);
        let key = if random.below(2) == 0 { "b" } else { "i" };
        let mark = random.below(3);
        if from < to {
            marks.push(object(vec![
                ("from", num(from)),
                ("key", Value::String(key.to_owned())),
                ("to", num(to)),
                ("value", if mark == 0 { Value::Null } else { num(mark) }),
            ]));
        }
    }
    object(vec![
        ("marks", Value::Array(marks)),
        ("text", Value::String(text)),
    ])
}

fn set_a(item: Option<&Value>, a: usize) -> Value {
    let mut out = fields(item);
    out.insert("a", num(a));
    Value::Object(out)
}

/// A list of objects with one item put, dropped, moved or set.
fn listed(random: &mut Random, value: Option<&Value>, fresh: &mut usize) -> Value {
    let mut out = items(value);
    let r = random.next();
    if out.is_empty() || r < 0.35 {
        let at = random.below(out.len() + 1);
        *fresh += 1;
        out.insert(at, object(vec![("a", num(0)), ("n", num(*fresh))]));
    } else if r < 0.55 {
        out.remove(random.below(out.len()));
    } else if r < 0.8 {
        let moved = out.remove(random.below(out.len()));
        out.insert(random.below(out.len() + 1), moved);
    } else {
        let at = random.below(out.len());
        let a = random.below(5);
        if let Some(item) = out.get_mut(at) {
            *item = set_a(Some(item), a);
        }
    }
    Value::Array(out)
}

/// A list of plain values, some held twice, with one put, dropped, moved or replaced.
fn valued(random: &mut Random, value: Option<&Value>) -> Value {
    let mut out = items(value);
    let r = random.next();
    if out.is_empty() || r < 0.35 {
        let at = random.below(out.len() + 1);
        out.insert(at, num(random.below(6)));
    } else if r < 0.55 {
        out.remove(random.below(out.len()));
    } else if r < 0.8 {
        let moved = out.remove(random.below(out.len()));
        out.insert(random.below(out.len() + 1), moved);
    } else {
        let at = random.below(out.len());
        let now = num(random.below(6));
        if let Some(item) = out.get_mut(at) {
            *item = now;
        }
    }
    Value::Array(out)
}

/// Every node's path in pre-order, each a step a level.
fn paths(nodes: &[Value], prefix: &[usize], out: &mut Vec<Vec<usize>>) {
    for (at, node) in nodes.iter().enumerate() {
        let mut path = prefix.to_vec();
        path.push(at);
        out.push(path.clone());
        paths(&items(node.get("children")), &path, out);
    }
}

fn height(node: &Value) -> usize {
    1 + items(node.get("children"))
        .iter()
        .map(height)
        .max()
        .unwrap_or(0)
}

/// The sibling array a path's node holds its children in, the roots for none.
fn siblings<'a>(roots: &'a mut Vec<Value>, path: &[usize]) -> Out<&'a mut Vec<Value>> {
    let mut at = roots;
    for step in path {
        let node = at.get_mut(*step).ok_or("kinds: a node's path")?;
        let Some(Value::Array(children)) = node.get_mut("children") else {
            return Err("kinds: a node's children".to_owned());
        };
        at = children;
    }
    Ok(at)
}

/// `node` put under a parent the tree's `levels` leave room for, at a random place.
fn hung(random: &mut Random, roots: &mut Vec<Value>, node: Value, levels: usize) -> Out<()> {
    let mut all = Vec::new();
    paths(roots, &[], &mut all);
    let tall = height(&node);
    let room: Vec<Vec<usize>> = all
        .into_iter()
        .filter(|path| path.len() + tall <= levels)
        .collect();
    let pick = random.below(room.len() + 1);
    let path = if pick == 0 {
        Vec::new()
    } else {
        room.get(pick - 1).cloned().unwrap_or_default()
    };
    let under = siblings(roots, &path)?;
    let at = random.below(under.len() + 1);
    under.insert(at, node);
    Ok(())
}

/// A tree with one node put, dropped, moved or set.
fn treed(
    random: &mut Random,
    value: Option<&Value>,
    levels: usize,
    fresh: &mut usize,
) -> Out<Value> {
    let mut roots = items(value.map(crate::nested::nested).as_ref());
    let mut all = Vec::new();
    paths(&roots, &[], &mut all);
    let r = random.next();
    if all.is_empty() || r < 0.35 {
        *fresh += 1;
        let node = object(vec![
            ("a", num(0)),
            ("children", Value::Array(Vec::new())),
            ("n", num(*fresh)),
        ]);
        hung(random, &mut roots, node, levels)?;
        return Ok(crate::nested::flat(&Value::Array(roots)));
    }
    let path = all
        .get(random.below(all.len()))
        .cloned()
        .unwrap_or_default();
    let (at, parent) = path.split_last().ok_or("kinds: a node's path")?;
    let under = siblings(&mut roots, parent)?;
    if r < 0.55 {
        under.remove(*at);
    } else if r < 0.8 {
        let node = under.remove(*at);
        hung(random, &mut roots, node, levels)?;
    } else {
        let a = random.below(5);
        if let Some(node) = under.get_mut(*at) {
            *node = set_a(Some(node), a);
        }
    }
    Ok(crate::nested::flat(&Value::Array(roots)))
}

/// An object with one of its keys changed, a nested container's key omitted or written again.
fn changed(random: &mut Random, value: &Value, fresh: &mut usize) -> Out<Value> {
    let mut out = fields(Some(value));
    let r = random.next();
    if r < 0.1 {
        if out.contains_key("title") {
            out.remove("title");
        } else {
            out.insert("title", Value::String(String::new()));
        }
    } else if r < 0.25 {
        let title = edited(random, &text(out.get("title")));
        out.insert("title", Value::String(title));
    } else if r < 0.4 {
        let body = enriched(random, out.get("body"));
        out.insert("body", body);
    } else if r < 0.55 {
        let items = listed(random, out.get("items"), fresh);
        out.insert("items", items);
    } else if r < 0.7 {
        let outline = treed(random, out.get("outline"), LEVELS - 1, fresh)?;
        out.insert("outline", outline);
    } else if r < 0.8 {
        let n = match out.get("n") {
            Some(Value::Float64(n)) => *n,
            _ => 0.0,
        };
        let step = f64::from(u32::try_from(random.below(3)).unwrap_or(0)) - 1.0;
        out.insert("n", Value::Float64(n + step));
    } else if r < 0.9 {
        let member = ["x", "y", "z"]
            .get(random.below(3))
            .copied()
            .unwrap_or("x")
            .to_owned();
        let mut tags: Vec<String> = items(out.get("tags"))
            .into_iter()
            .filter_map(|tag| match tag {
                Value::String(tag) => Some(tag),
                _ => None,
            })
            .collect();
        if tags.contains(&member) {
            tags.retain(|tag| *tag != member);
        } else {
            tags.push(member);
            tags.sort();
        }
        out.insert(
            "tags",
            Value::Array(tags.into_iter().map(Value::String).collect()),
        );
    } else if !out.contains_key("meta") {
        out.insert(
            "meta",
            object(vec![
                ("note", Value::String(String::new())),
                ("votes", num(0)),
            ]),
        );
    } else if random.next() < 0.3 {
        out.remove("meta");
    } else {
        let meta = fields(out.get("meta"));
        let note = edited(random, &text(meta.get("note")));
        let votes = match meta.get("votes") {
            Some(Value::Float64(votes)) => *votes,
            _ => 0.0,
        };
        out.insert(
            "meta",
            object(vec![
                ("note", Value::String(note)),
                ("votes", Value::Float64(votes + 1.0)),
            ]),
        );
    }
    Ok(Value::Object(out))
}

/// A text edited, now and then grown past a chunk, so that an item's text re-keys.
fn grown(random: &mut Random, text: &str) -> String {
    let mut out = edited(random, text);
    if random.next() < 0.2 {
        let at = random.below(ALPHABET.len());
        out.push_str(&ALPHABET.get(at).copied().unwrap_or("a").repeat(BOUND.chars));
    }
    out
}

/// A list of texts with one item put, dropped, moved or its text edited.
fn texted(random: &mut Random, value: Option<&Value>) -> Value {
    let mut out = items(value);
    let r = random.next();
    if out.is_empty() || r < 0.3 {
        let at = random.below(out.len() + 1);
        let t = edited(random, "");
        out.insert(at, object(vec![("t", Value::String(t))]));
    } else if r < 0.45 {
        out.remove(random.below(out.len()));
    } else if r < 0.6 {
        let moved = out.remove(random.below(out.len()));
        out.insert(random.below(out.len() + 1), moved);
    } else {
        let at = random.below(out.len());
        if let Some(item) = out.get_mut(at) {
            let t = grown(random, &text(item.get("t")));
            let mut fields = fields(Some(item));
            fields.insert("t", Value::String(t));
            *item = Value::Object(fields);
        }
    }
    Value::Array(out)
}

/// A tree of notes with one node put, dropped, moved, or its text or rich body edited.
fn noted(random: &mut Random, value: Option<&Value>) -> Out<Value> {
    let mut roots = items(value.map(crate::nested::nested).as_ref());
    let mut all = Vec::new();
    paths(&roots, &[], &mut all);
    let r = random.next();
    if all.is_empty() || r < 0.3 {
        let t = edited(random, "");
        let body = enriched(random, None);
        let node = object(vec![
            ("body", body),
            ("children", Value::Array(Vec::new())),
            ("t", Value::String(t)),
        ]);
        hung(random, &mut roots, node, LEVELS)?;
        return Ok(crate::nested::flat(&Value::Array(roots)));
    }
    let path = all
        .get(random.below(all.len()))
        .cloned()
        .unwrap_or_default();
    let (at, parent) = path.split_last().ok_or("kinds: a node's path")?;
    let under = siblings(&mut roots, parent)?;
    if r < 0.45 {
        under.remove(*at);
    } else if r < 0.6 {
        let node = under.remove(*at);
        hung(random, &mut roots, node, LEVELS)?;
    } else if let Some(node) = under.get_mut(*at) {
        let mut fields = fields(Some(node));
        if r < 0.8 {
            let t = grown(random, &text(fields.get("t")));
            fields.insert("t", Value::String(t));
        } else {
            let body = enriched(random, fields.get("body"));
            fields.insert("body", body);
        }
        *node = Value::Object(fields);
    }
    Ok(crate::nested::flat(&Value::Array(roots)))
}

/// A list of items each holding a container, with one item put, dropped, moved or its container
/// edited by `change`, which also fills a new item's.
fn housed(
    random: &mut Random,
    value: Option<&Value>,
    change: &mut dyn FnMut(&mut Random, Object) -> Out<Object>,
) -> Out<Value> {
    let mut out = items(value);
    let r = random.next();
    if out.is_empty() || r < 0.3 {
        let at = random.below(out.len() + 1);
        out.insert(at, Value::Object(change(random, Object::new())?));
    } else if r < 0.45 {
        out.remove(random.below(out.len()));
    } else if r < 0.6 {
        let moved = out.remove(random.below(out.len()));
        out.insert(random.below(out.len() + 1), moved);
    } else {
        let at = random.below(out.len());
        if let Some(item) = out.get_mut(at) {
            *item = Value::Object(change(random, fields(Some(item)))?);
        }
    }
    Ok(Value::Array(out))
}

fn write(name: Name, random: &mut Random, value: &Value, fresh: &mut usize) -> Out<Value> {
    Ok(match name {
        Name::Text => Value::String(edited(random, &text(Some(value)))),
        Name::Rich => enriched(random, Some(value)),
        Name::List => listed(random, Some(value), fresh),
        Name::Values => valued(random, Some(value)),
        Name::Tree => treed(random, Some(value), LEVELS, fresh)?,
        Name::Object => changed(random, value, fresh)?,
        Name::Texts => texted(random, Some(value)),
        Name::Notes => noted(random, Some(value))?,
        Name::Sublists => housed(random, Some(value), &mut |random, mut item| {
            let sub = listed(random, item.get("sub"), fresh);
            item.insert("sub", sub);
            Ok(item)
        })?,
        Name::Subtrees => housed(random, Some(value), &mut |random, mut item| {
            let mut o = fields(item.get("o"));
            let tree = treed(random, o.get("tree"), LEVELS - 3, fresh)?;
            o.insert("tree", tree);
            item.insert("o", Value::Object(o));
            Ok(item)
        })?,
    })
}

/// A rich text's marks painted per char, the latest over an earlier, as maximal runs by `from`,
/// then key.
fn painted(value: &Value) -> Value {
    let text = text(value.get("text"));
    let chars = text.chars().count();
    let mut keyed: Vec<(String, Vec<Option<Value>>)> = Vec::new();
    for mark in items(value.get("marks")) {
        let key = self::text(mark.get("key"));
        let at = if let Some(at) = keyed.iter().position(|(held, _)| *held == key) {
            at
        } else {
            keyed.push((key, vec![None; chars]));
            keyed.len() - 1
        };
        let to = offset(mark.get("to")).min(chars);
        if let Some((_, held)) = keyed.get_mut(at) {
            for slot in held.iter_mut().take(to).skip(offset(mark.get("from"))) {
                *slot = Some(mark.get("value").cloned().unwrap_or(Value::Null));
            }
        }
    }
    let mut marks: Vec<(usize, String, usize, Value)> = Vec::new();
    for (key, held) in keyed {
        let mut at = 0;
        while at < chars {
            let mark = held.get(at).cloned().flatten();
            let mut end = at + 1;
            while end < chars && held.get(end).cloned().flatten() == mark {
                end += 1;
            }
            if let Some(mark) = mark {
                marks.push((at, key.clone(), end, mark));
            }
            at = end;
        }
    }
    marks.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let marks = marks
        .into_iter()
        .map(|(from, key, to, value)| {
            object(vec![
                ("from", num(from)),
                ("key", Value::String(key)),
                ("to", num(to)),
                ("value", value),
            ])
        })
        .collect();
    object(vec![
        ("marks", Value::Array(marks)),
        ("text", Value::String(text)),
    ])
}

/// An item as it must render back: its `_id` aside, its children's the same, and each declared
/// key's value as [`shown`] gives it.
fn item_shown(item: &Kind, value: &Value) -> Value {
    let Value::Object(fields) = value else {
        return value.clone();
    };
    let mut out = Object::new();
    for (key, held) in fields.iter() {
        if key == "_id" {
            continue;
        }
        let held = if key == "children" {
            Value::Array(
                items(Some(held))
                    .iter()
                    .map(|each| item_shown(item, each))
                    .collect(),
            )
        } else {
            item.field(key)
                .map_or_else(|| held.clone(), |inner| shown(inner, held))
        };
        out.insert(key, held);
    }
    Value::Object(out)
}

/// A value as it must render back: its rich texts painted and every `_id` aside.
fn shown(kind: &Kind, value: &Value) -> Value {
    match kind {
        Kind::Rich => painted(value),
        Kind::Map(_) => {
            let mut out = Object::new();
            for (key, held) in fields(Some(value)).iter() {
                let each = kind
                    .field(key)
                    .map_or_else(|| held.clone(), |inner| shown(inner, held));
                out.insert(key, each);
            }
            Value::Object(out)
        }
        Kind::List(item) => Value::Array(
            items(Some(value))
                .iter()
                .map(|each| item_shown(item, each))
                .collect(),
        ),
        Kind::Tree(item) => Value::Array(
            items(Some(&crate::nested::nested(value)))
                .iter()
                .map(|each| item_shown(item, each))
                .collect(),
        ),
        _ => value.clone(),
    }
}

/// Folds each record's ops of every container, the field's own when `items` is false and its
/// items' when true, in `order`, the field rendered through each fold's view after every record.
fn fold_all(
    field: &mut Field,
    records: &[(u32, Vec<Edited>, Value)],
    order: &[usize],
    tally: &mut Tally,
    items: bool,
) -> Out<()> {
    let mut at = 0;
    while at < field.containers.len() {
        if field
            .containers
            .get(at)
            .is_none_or(|(address, _)| itemized(address) != items)
        {
            at += 1;
            continue;
        }
        let (address, mut container) = field.containers.remove(at);
        let mut folded = Vec::new();
        for each in order {
            let Some((own, edited, _)) = records.get(*each) else {
                continue;
            };
            for each in edited.iter().filter(|each| each.address == address) {
                let bytes = Row {
                    ops: each.ops.clone(),
                }
                .encode(Row::OWN, Some(TIE))
                .map_err(fault)?;
                fnv(&mut tally.hash, &bytes);
                tally.rows += bytes.len();
                let again =
                    Row::decode(&bytes, Row::OWN, Some(TIE)).map_err(|error| error.to_string())?;
                if again.encode(Row::OWN, Some(TIE)).map_err(fault)? != bytes {
                    return Err("a row read apart".to_owned());
                }
                tally.ops += again.ops.len();
                folded.push((*own, again.ops));
            }
        }
        let hash = &mut tally.hash;
        let shown = &*field;
        let last = container.fold(&folded, &mut |view| {
            let bytes = shown.through(Some((&address, view)))?.encode();
            fnv(hash, &bytes);
            Ok(bytes)
        });
        field.containers.insert(at, (address, container));
        if let Some(last) = last?
            && last != field.render()?.encode()
        {
            return Err("a fold's view rendered apart from its finish".to_owned());
        }
        at += 1;
    }
    Ok(())
}

/// One seed's rounds: a lone writer's render apart from its write, when one is.
fn rounds(
    name: Name,
    writers: usize,
    count: usize,
    field: &mut Field,
    random: &mut Random,
    tally: &mut Tally,
) -> Out<Option<String>> {
    let kind = name.kind();
    let mut counters = vec![0_i64; writers];
    let mut fresh = 0;
    // The last writer's record folds a round late, so it is keyed before that round's re-keys.
    let mut late: Vec<(u32, Vec<Edited>, Value)> = Vec::new();
    for round in 0..count {
        let head = field.render()?;
        let mut records: Vec<(u32, Vec<Edited>, Value)> = Vec::with_capacity(writers);
        for (writer, counter) in counters.iter_mut().enumerate() {
            let written = write(name, random, &head, &mut fresh)?;
            let own = u32::try_from(writer + 1).unwrap_or(u32::MAX);
            let edited = field.diff(
                &written,
                (Author::device(Who::Index(own)), TIE ^ u64::from(own)),
                counter,
            )?;
            tally.edits += 1;
            records.push((own, edited, written));
        }
        if writers > 1 {
            let lagging = records.pop();
            records.append(&mut late);
            late.extend(lagging);
        }
        let mut order: Vec<usize> = (0..records.len()).collect();
        for at in (1..order.len()).rev() {
            let swap = random.below(at + 1);
            order.swap(at, swap);
        }
        fold_all(field, &records, &order, tally, false)?;
        field.sync()?;
        fold_all(field, &records, &order, tally, true)?;
        let now = field.render()?;
        let bytes = now.encode();
        tally.rendered += bytes.len();
        fnv(&mut tally.hash, &bytes);
        if writers == 1 {
            let written = records
                .first()
                .map_or(Value::Null, |record| record.2.clone());
            let (want, got) = (shown(&kind, &written), shown(&kind, &now));
            if want.encode() != got.encode() {
                return Ok(Some(format!(
                    "round {round}: wrote {want:?}, rendered {got:?}"
                )));
            }
        }
    }
    Ok(None)
}

#[derive(Default)]
struct Tally {
    hash: u32,
    edits: usize,
    ops: usize,
    rows: usize,
    rendered: usize,
}

fn search(name: Name, writers: usize, count: usize, seeds: u32) -> serde_json::Value {
    let mut tally = Tally {
        hash: 0x811c_9dc5,
        ..Tally::default()
    };
    let (mut failures, mut refused, mut partial, mut chunks) = (0, 0, 0, 0);
    let mut first: Option<String> = None;
    for seed in 1..=seeds {
        let writers32 = u32::try_from(writers).unwrap_or(u32::MAX);
        let mut random = Random::new(seed.wrapping_mul(7919).wrapping_add(writers32));
        let mut field = match Field::new(name.kind()) {
            Ok(field) => field,
            Err(error) => {
                failures += 1;
                first.get_or_insert_with(|| format!("seed {seed}: {error}"));
                continue;
            }
        };
        match rounds(name, writers, count, &mut field, &mut random, &mut tally) {
            Err(error) => {
                failures += 1;
                first.get_or_insert_with(|| format!("seed {seed}: {error}"));
                continue;
            }
            Ok(Some(apart)) => {
                failures += 1;
                first.get_or_insert_with(|| format!("seed {seed} {apart}"));
            }
            Ok(None) => {}
        }
        for (_, container) in &field.containers {
            match container.digest(&mut tally.hash) {
                Ok(bytes) => chunks += bytes,
                Err(error) => {
                    failures += 1;
                    first.get_or_insert(error);
                }
            }
            refused += container.refused;
            partial += container.partial;
        }
    }
    json!({
        "kinds": name.label(),
        "writers": writers,
        "rounds": count,
        "seeds": seeds,
        "edits": tally.edits,
        "ops": tally.ops,
        "refused": refused,
        "partial": partial,
        "rowBytes": tally.rows,
        "renderBytes": tally.rendered,
        "chunkBytes": chunks,
        "digest": format!("{:08x}", tally.hash),
        "failures": failures,
        "first": first,
    })
}

/// Prints a line a config; red when a lone writer's write rendered apart or a run failed.
pub(super) fn run(seeds: u32) -> Out<()> {
    let mut failed = 0;
    for name in NAMES {
        for (writers, count) in SHAPES {
            let line = search(name, writers, count, seeds);
            failed += line
                .get("failures")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(1);
            println!("{line}");
        }
    }
    if failed == 0 {
        Ok(())
    } else {
        Err(format!("chunk kinds: {failed} failing runs"))
    }
}
