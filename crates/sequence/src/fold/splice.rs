//! docs/spec/fields/log.yaml, Named

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use rustc_hash::FxHashMap;
use value::{Object, Value};

use super::window::{composed, entries, id_of, shown as marked};
use super::{Fold, Loaded, Shelves, Stop, Wanted, unheld};
use crate::chunk::ChosenSet;
use crate::chunk::codec::Chunk;
use crate::chunk::fold::{self as chunked, Content, kind_at, lodge, reached, value_of};
use crate::chunk::items::{Item, ItemId, Node};
use crate::chunk::key::{Inc, Key};
use crate::chunk::keyed::{self, Slot, Slots};
use crate::chunk::list;
use crate::chunk::marks::{self, Stretches};
use crate::chunk::text::Span;
use crate::chunk::values::lookup;
use crate::doc::{Address, Doc, DocId, Found};
use crate::error::Error;
use crate::schema::Kind;

/// docs/spec/fields/log.yaml, Named
pub(crate) struct Before {
    /// docs/spec/fields/conflicts.yaml, Retracted
    stored: BTreeMap<Address, BTreeMap<Inc, Chunk>>,
    /// docs/spec/fields/kinds.yaml, Composed
    touched: BTreeSet<Vec<String>>,
    /// docs/spec/fields/log.yaml, Named
    unkept: BTreeSet<Address>,
}

/// docs/spec/fields/log.yaml, Named
#[derive(Clone, Copy)]
pub(crate) enum Splice<'v> {
    Spliced(&'v Value),
    /// docs/spec/fields/kinds.yaml, Diff
    Shown {
        opened: &'v Value,
        whole: bool,
        raw: bool,
    },
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unread() -> Error {
    Error::mismatch("chunked: a chunk neither read nor in the row's value")
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unvalued() -> Error {
    Error::mismatch("chunked: a rich text's value chunk")
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unindexed() -> Error {
    Error::mismatch("chunked: a tree's node the index does not hold")
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unshaped(what: &str) -> Error {
    Error::invalid(what.to_owned())
}

/// docs/spec/fields/log.yaml, Named
enum Piece {
    Held(Rc<Doc>),
    Old(usize, usize),
}

impl Piece {
    fn chunk(&self) -> Option<&Chunk> {
        match self {
            Self::Held(doc) => match &**doc {
                Doc::Chunk(chunk) => Some(chunk),
                _ => None,
            },
            Self::Old(..) => None,
        }
    }
}

/// docs/spec/fields/kinds.yaml, Composed
enum Listed<'o> {
    Old(&'o Value),
    New(Value),
}

impl Listed<'_> {
    fn value(&self) -> &Value {
        match self {
            Self::Old(value) => value,
            Self::New(value) => value,
        }
    }
}

impl Fold<'_> {
    /// docs/spec/fields/log.yaml, Named; docs/spec/principles.yaml, Cost
    pub(crate) fn spliced(
        &mut self,
        splice: Splice<'_>,
        (originals, unkept): (BTreeMap<Address, BTreeMap<Inc, Chunk>>, BTreeSet<Address>),
        handed: BTreeSet<Address>,
    ) -> Result<Vec<Value>, Stop> {
        self.open.lacking.stop()?;
        let before = self.loaded.before(originals, unkept, handed);
        self.loaded.spliced(splice, &before)
    }
}

/// docs/spec/fields/kinds.yaml, Composed; docs/spec/storage/component/rendered.md, Json
fn flat(item: &Item, declared: &Kind) -> Result<Value, Error> {
    let Value::Object(fields) = &item.value else {
        return Err(Error::mismatch(
            "sequence: an object list's item that is not an object",
        ));
    };
    let mut out = fields.clone();
    if let Some(keyed) = &item.keyed
        && let Value::Object(nested) = keyed::render(declared, &[&**keyed])?
    {
        for (key, value) in nested.iter() {
            out.insert(key, value.clone());
        }
    }
    out.insert("_id", Value::String(item.id.text()));
    Ok(Value::Object(out))
}

/// docs/spec/fields/kinds.yaml, Composed
fn placed(kind: &Kind, each: Vec<Value>) -> Result<Value, Error> {
    let addresses = chunked::addresses(kind);
    let mut values = each.into_iter();
    let mut root = values.next().ok_or_else(unheld)?;
    for (address, value) in addresses.iter().skip(1).zip(values) {
        let shown = kind_at(kind, address)?.empty().as_ref() != Some(&value);
        lodge(&mut root, address, value, shown)?;
    }
    Ok(root)
}

/// docs/spec/fields/log.yaml, Named
fn joined(old: &str, pieces: &[Piece]) -> (String, Vec<(usize, usize, usize)>) {
    let units: Vec<usize> = old.char_indices().map(|(at, _)| at).collect();
    let unit = |scalar: usize| units.get(scalar).copied().unwrap_or(old.len());
    let (mut out, mut olds) = (String::new(), Vec::new());
    let (mut base, mut scalar, mut at) = (0, 0, 0);
    for piece in pieces {
        match piece {
            Piece::Old(from, to) => {
                at = (at + from.saturating_sub(scalar)).min(units.len());
                let end = (at + to.saturating_sub(*from)).min(units.len());
                out.push_str(old.get(unit(at)..unit(end)).unwrap_or_default());
                at = end;
                scalar = *to;
                olds.push((*from, *to, base));
                base += to.saturating_sub(*from);
            }
            Piece::Held(_) => {
                if let Some(chunk) = piece.chunk() {
                    out.push_str(&chunk.text.render());
                    base += chunk.text.chars();
                }
            }
        }
    }
    (out, olds)
}

fn ordered(a: &Span, b: &Span) -> bool {
    a.off == b.off && a.run == b.run
}

/// docs/spec/fields/merge.yaml, Last
enum Placed {
    Absent,
    Unplaced,
    Stood(Span, Option<Node>),
}

/// docs/spec/fields/conflicts.yaml, Retracted
struct Branch {
    id: String,
    shown: Object,
    children: Vec<usize>,
}

/// docs/spec/fields/conflicts.yaml, Retracted
struct Forest {
    branches: Vec<Branch>,
    by: FxHashMap<String, usize>,
    parents: FxHashMap<usize, usize>,
}

const ROOT: usize = 0;

impl Forest {
    fn new(old: &[Value]) -> Result<Self, Error> {
        let mut forest = Self {
            branches: vec![Branch {
                id: String::new(),
                shown: Object::new(),
                children: Vec::new(),
            }],
            by: FxHashMap::default(),
            parents: FxHashMap::default(),
        };
        for value in old {
            let (Value::Object(fields), Some(id)) = (value, id_of(value)) else {
                return Err(unshaped("a tree's node is an object with its _id"));
            };
            let parent = match fields.get("parent") {
                Some(Value::String(named)) => forest.by.get(named.as_str()).copied(),
                _ => Some(ROOT),
            }
            .ok_or_else(|| unshaped("a tree's node rendered before its parent"))?;
            let mut shown = fields.clone();
            shown.remove("parent");
            let at = forest.branches.len();
            forest.branches.push(Branch {
                id: id.to_owned(),
                shown,
                children: Vec::new(),
            });
            forest.by.insert(id.to_owned(), at);
            forest.parents.insert(at, parent);
            forest.branches[parent].children.push(at);
        }
        Ok(forest)
    }

    fn standing(&self, branch: usize) -> bool {
        let mut at = branch;
        while at != ROOT {
            match self.parents.get(&at) {
                Some(&parent) => at = parent,
                None => return false,
            }
        }
        true
    }

    fn emit(&self, branch: usize, parent: usize, out: &mut Vec<Value>) {
        let held = &self.branches[branch];
        let mut shown = held.shown.clone();
        if parent != ROOT {
            shown.insert("parent", Value::String(self.branches[parent].id.clone()));
        }
        out.push(Value::Object(shown));
        for &child in &held.children {
            self.emit(child, branch, out);
        }
    }
}

impl Loaded<'_> {
    /// docs/spec/fields/log.yaml, Named; docs/spec/fields/conflicts.yaml, Retracted
    fn before(
        &self,
        mut stored: BTreeMap<Address, BTreeMap<Inc, Chunk>>,
        unkept: BTreeSet<Address>,
        mut handed: BTreeSet<Address>,
    ) -> Before {
        for (address, container) in &self.containers {
            let chunks = container.lent.values().filter_map(|doc| match &**doc {
                Doc::Chunk(chunk) => Some(chunk),
                _ => None,
            });
            for chunk in chunks {
                handed.insert(address.clone());
                if container.content == Content::Tree {
                    let held = stored.entry(address.clone()).or_default();
                    held.entry(chunk.inc).or_insert_with(|| chunk.clone());
                }
            }
        }
        let touched = handed
            .iter()
            .flat_map(|address| {
                (1..=address.steps().len()).map(|depth| address.prefix(depth).spelled())
            })
            .collect();
        Before {
            stored,
            touched,
            unkept,
        }
    }

    /// docs/spec/fields/log.yaml, Named; docs/spec/principles.yaml, Cost
    fn spliced(&mut self, splice: Splice<'_>, before: &Before) -> Result<Vec<Value>, Stop> {
        let mut wanted = Wanted::new();
        let kind = self.kind;
        let (opened, whole) = match splice {
            Splice::Spliced(opened) => {
                self.presence(&mut wanted)?;
                (opened, None)
            }
            Splice::Shown { opened, whole, raw } => (opened, Some(whole || raw && composed(kind)?)),
        };
        let keyed = whole.is_some() && composed(kind)?;
        let mut each = Vec::new();
        let mut held = true;
        for address in chunked::addresses(kind) {
            let inner = kind_at(kind, &address)?;
            let old = reached(opened, &address)
                .cloned()
                .unwrap_or_else(|| inner.empty().unwrap_or(Value::Null));
            let entire = whole == Some(true) || (keyed && Content::of(inner)? == Content::Keyed);
            let value = if entire {
                self.entire(&address, &mut wanted)?
            } else {
                self.replaced(&address, Some(&old), before, &mut wanted)?
            };
            match value {
                Some(value) => each.push(value),
                None => held = false,
            }
        }
        wanted.stop()?;
        if !held {
            return Err(unheld().into());
        }
        if whole.is_some() {
            return Ok(each);
        }
        Ok(vec![placed(kind, each)?])
    }

    /// docs/spec/fields/kinds.yaml, Composed
    fn presence(&mut self, wanted: &mut Wanted) -> Result<(), Error> {
        let root = Address::decode(&[])?;
        if !self.opened(&root, wanted)? {
            return Ok(());
        }
        let container = self.containers.get(&root).ok_or_else(unheld)?;
        if container.content != Content::Keyed {
            return Ok(());
        }
        let mut numbers = BTreeSet::new();
        for address in chunked::addresses(self.kind).iter().skip(1) {
            for depth in 1..=address.len() {
                let name = keyed::name(&address[..depth]);
                numbers.insert(container.shelves.directory.find(&name[..])?);
            }
        }
        for number in numbers {
            self.lend(&root, DocId::Slots(number), wanted)?;
        }
        Ok(())
    }

    /// docs/spec/principles.yaml, Cost
    fn entire(&mut self, address: &[String], wanted: &mut Wanted) -> Result<Option<Value>, Error> {
        let mut filled = Vec::new();
        self.fill(&Address::decode(address)?, &mut filled, wanted)?;
        if wanted.stop().is_err() {
            return Ok(None);
        }
        for at in &filled {
            let container = self.containers.get(at).ok_or_else(unheld)?;
            let whole = container.shelves.docs(-1);
            if whole.iter().any(|&id| container.doc(id).is_none()) {
                return Ok(None);
            }
        }
        if filled.is_empty() {
            return Ok(None);
        }
        let inner = kind_at(self.kind, address)?;
        Ok(Some(self.shown(&filled, &mut |shown| {
            value_of(inner, address, shown)
        })?))
    }

    /// docs/spec/fields/log.yaml, Named
    fn handed(&mut self, place: &Address, id: DocId) -> Result<Option<Rc<Doc>>, Error> {
        let held = self.containers.get(place).and_then(|container| {
            let current = container.current.get(&id);
            current.or_else(|| container.lent.get(&id))
        });
        if let Some(doc) = held {
            return Ok(Some(Rc::clone(doc)));
        }
        Ok(match self.docs.get(place, id)? {
            Found::Held(doc) => Some(doc),
            Found::Absent | Found::Unlent => None,
        })
    }

    /// docs/spec/principles.yaml, Cost
    fn borrowed(
        &mut self,
        place: &Address,
        id: DocId,
        wanted: &mut Wanted,
    ) -> Result<Option<Doc>, Error> {
        self.lend(place, id, wanted)?;
        let container = self.containers.get(place).ok_or_else(unheld)?;
        Ok(container.doc(id).cloned())
    }

    /// docs/spec/fields/kinds.yaml, Composed
    fn replaced(
        &mut self,
        address: &[String],
        old: Option<&Value>,
        before: &Before,
        wanted: &mut Wanted,
    ) -> Result<Option<Value>, Error> {
        let place = Address::decode(address)?;
        let Some(old) = old.filter(|_| !before.unkept.contains(&place)) else {
            return self.entire(address, wanted);
        };
        if !self.opened(&place, wanted)? {
            return Ok(None);
        }
        let container = self.containers.get(&place).ok_or_else(unheld)?;
        let (kind, content) = (container.kind.clone(), container.content);
        let listed = match content {
            Content::Text => {
                let Value::String(old) = old else {
                    return Err(unshaped("a text field's value is a string"));
                };
                let pieces = self.pieces(&place)?;
                return Ok(Some(Value::String(joined(old, &pieces).0)));
            }
            Content::Marks => return self.marks(&place, old, wanted),
            Content::Keyed => return self.keyed(&place, &kind, old).map(Some),
            Content::List => self.list(&place, &kind, old)?,
            Content::Tree => match self.tree(&place, &kind, old, before, wanted)? {
                Some(nodes) => nodes.into_iter().map(Listed::New).collect(),
                None => return Ok(None),
            },
        };
        let (Kind::List(item) | Kind::Tree(item)) = &kind else {
            return Err(unheld());
        };
        let paths = chunked::contained(item);
        if paths.is_empty() {
            return Ok(Some(Value::Array(
                listed
                    .into_iter()
                    .map(|each| each.value().clone())
                    .collect(),
            )));
        }
        let held: FxHashMap<&str, &Value> = match old {
            Value::Array(old) => old
                .iter()
                .filter_map(|each| id_of(each).map(|id| (id, each)))
                .collect(),
            _ => FxHashMap::default(),
        };
        let mut out = Vec::with_capacity(listed.len());
        let mut whole = true;
        for each in listed {
            let id = id_of(each.value())
                .ok_or_else(|| Error::mismatch("chunked: an object item without its _id"))?
                .to_owned();
            let mut at = address.to_vec();
            at.push(format!("${id}"));
            let was = held.get(id.as_str()).copied();
            let unmoved = matches!((&each, was), (Listed::Old(value), Some(was)) if std::ptr::eq(*value, was));
            // docs/spec/fields/kinds.yaml, Composed
            if unmoved && !before.touched.contains(&at) || ItemId::decode(&id).is_none() {
                out.push(each.value().clone());
                continue;
            }
            let mut next = each.value().clone();
            for path in &paths {
                let mut nested = at.clone();
                nested.extend(path.iter().cloned());
                let inner = was.and_then(|was| reached(was, path));
                let value = match inner {
                    Some(inner) if !before.touched.contains(&nested) => Some(inner.clone()),
                    _ => self.replaced(&nested, inner, before, wanted)?,
                };
                match value {
                    Some(value) => lodge(&mut next, path, value, true)?,
                    None => whole = false,
                }
            }
            out.push(next);
        }
        Ok(whole.then_some(Value::Array(out)))
    }

    /// docs/spec/fields/log.yaml, Named
    fn pieces(&mut self, place: &Address) -> Result<Vec<Piece>, Error> {
        let was = match self.docs.get(place, DocId::Router)? {
            Found::Held(doc) => Some(doc),
            Found::Absent | Found::Unlent => None,
        };
        let container = self.containers.get(place).ok_or_else(unheld)?;
        let empty;
        let was = if let Some(Doc::Router(router)) = was.as_deref() {
            router
        } else {
            empty = Shelves::empty(container.content, self.floor, &self.bound)?.router;
            &empty
        };
        let mut at: FxHashMap<Inc, (usize, usize)> = FxHashMap::default();
        let mut offset = 0;
        for entry in was.entries() {
            let chars = usize::try_from(entry.chars).unwrap_or(usize::MAX);
            at.insert(entry.inc, (offset, offset + chars));
            offset += chars;
        }
        let incs: Vec<Inc> = container
            .shelves
            .router
            .entries()
            .iter()
            .map(|entry| entry.inc)
            .collect();
        let mut out = Vec::with_capacity(incs.len());
        for inc in incs {
            let piece = if let Some(doc) = self.handed(place, DocId::Chunk(inc))? {
                Piece::Held(doc)
            } else {
                let (from, to) = at.get(&inc).copied().ok_or_else(unread)?;
                Piece::Old(from, to)
            };
            out.push(piece);
        }
        Ok(out)
    }

    /// docs/spec/fields/kinds.yaml, Rich
    fn marks(
        &mut self,
        place: &Address,
        old: &Value,
        wanted: &mut Wanted,
    ) -> Result<Option<Value>, Error> {
        let (held, olds) = marked(old)?;
        let pieces = self.pieces(place)?;
        let (text, parts) = joined(held, &pieces);
        let mut keyed: BTreeMap<String, Stretches> = BTreeMap::new();
        let mut whole = true;
        let mut base = 0;
        for piece in &pieces {
            let Some(chunk) = piece.chunk() else {
                if let Piece::Old(from, to) = piece {
                    base += to.saturating_sub(*from);
                }
                continue;
            };
            for stretch in &chunk.marks.stretches {
                if stretch.len == 0 {
                    continue;
                }
                let container = self.containers.get(place).ok_or_else(unheld)?;
                let number = container
                    .shelves
                    .valued
                    .find(stretch.id)
                    .ok_or_else(unvalued)?;
                let Some(Doc::Values(values)) =
                    self.borrowed(place, DocId::Values(number), wanted)?
                else {
                    whole = false;
                    continue;
                };
                let start = base + stretch.start as usize;
                keyed.entry(stretch.key.clone()).or_default().push((
                    start,
                    start + stretch.len as usize,
                    lookup(&[&values], stretch.id)?.clone(),
                ));
            }
            base += chunk.text.chars();
        }
        for mark in &olds {
            let first = parts.partition_point(|part| part.1 <= mark.from);
            for &(from, to, base) in &parts[first..] {
                if from >= mark.to {
                    break;
                }
                let (lo, hi) = (mark.from.max(from), mark.to.min(to));
                if lo < hi {
                    keyed.entry(mark.key.to_owned()).or_default().push((
                        lo - from + base,
                        hi - from + base,
                        mark.value.clone(),
                    ));
                }
            }
        }
        if !whole {
            return Ok(None);
        }
        let mut out = Object::new();
        out.insert(
            "marks",
            Value::Array(
                marks::merged(keyed)
                    .iter()
                    .map(marks::Shown::value)
                    .collect(),
            ),
        );
        out.insert("text", Value::String(text));
        Ok(Some(Value::Object(out)))
    }

    /// docs/spec/fields/kinds.yaml, Composed
    fn list<'o>(
        &mut self,
        place: &Address,
        kind: &Kind,
        old: &'o Value,
    ) -> Result<Vec<Listed<'o>>, Error> {
        let Value::Array(olds) = old else {
            return Err(unshaped("a list's value is an array"));
        };
        let Kind::List(declared) = kind else {
            return Err(unheld());
        };
        let plain = matches!(**declared, Kind::Value);
        let mut out = Vec::new();
        for piece in self.pieces(place)? {
            if let Piece::Old(from, to) = piece {
                for at in from..to {
                    out.push(Listed::Old(olds.get(at).ok_or_else(unread)?));
                }
                continue;
            }
            for item in piece.chunk().map_or_default(|chunk| list::render(&[chunk])) {
                out.push(Listed::New(if plain {
                    item.value.clone()
                } else {
                    flat(item, declared)?
                }));
            }
        }
        Ok(out)
    }

    /// docs/spec/fields/conflicts.yaml, Keyed
    fn keyed(&mut self, place: &Address, kind: &Kind, old: &Value) -> Result<Value, Error> {
        let mut olds = Vec::new();
        entries(kind, &mut Vec::new(), old, &mut olds, false)?;
        olds.sort_by(|a: &Slot, b: &Slot| a.name.cmp(&b.name));
        let container = self.containers.get(place).ok_or_else(unheld)?;
        let shelves: Vec<(Inc, Rc<[u8]>)> = container
            .shelves
            .directory
            .shelves()
            .iter()
            .map(|shelf| (shelf.number, Rc::from(&*shelf.first)))
            .collect();
        let mut out = Vec::new();
        let mut olds = olds.into_iter().peekable();
        for (index, (number, _)) in shelves.iter().enumerate() {
            let next = shelves.get(index + 1).map(|(_, first)| first);
            let read = self.handed(place, DocId::Slots(*number))?;
            while let Some(entry) =
                olds.next_if(|entry| next.is_none_or(|next| *entry.name < **next))
            {
                if read.is_none() {
                    out.push(entry);
                }
            }
            if let Some(read) = read
                && let Doc::Slots(read) = &*read
            {
                out.extend(read.entries.iter().cloned());
            }
        }
        keyed::render(kind, &[&Slots::new(0, out)])
    }

    /// docs/spec/fields/merge.yaml, Last
    fn standing(
        &mut self,
        place: &Address,
        id: ItemId,
        wanted: &mut Wanted,
    ) -> Result<Placed, Error> {
        let container = self.containers.get(place).ok_or_else(unheld)?;
        let number = container.shelves.index.find(&id)?;
        let Some(Doc::Ids(ids)) = self.borrowed(place, DocId::Ids(number), wanted)? else {
            return Ok(Placed::Absent);
        };
        let Some(entry) = ids.get(&id) else {
            return Ok(Placed::Unplaced);
        };
        let span = Span {
            run: Rc::clone(&entry.run),
            off: entry.off,
            len: 1,
        };
        let empty = crate::chunk::map::Maps::default();
        let maps = self
            .maps
            .get(&place.housing())
            .map_or(&empty, |mapped| &mapped.maps);
        let pieces = maps.current(&span, u32::MAX, &mut ChosenSet::default())?;
        let [key] = pieces.as_slice() else {
            return Err(Error::mismatch(
                "sequence: an item's key that is not one key of the standing incarnations",
            ));
        };
        Ok(Placed::Stood(key.clone(), entry.node.clone()))
    }

    /// docs/spec/fields/conflicts.yaml, Retracted
    #[expect(
        clippy::too_many_lines,
        reason = "docs/spec/fields/conflicts.yaml, Retracted"
    )]
    fn tree(
        &mut self,
        place: &Address,
        kind: &Kind,
        old: &Value,
        before: &Before,
        wanted: &mut Wanted,
    ) -> Result<Option<Vec<Value>>, Error> {
        let Value::Array(olds) = old else {
            return Err(unshaped("a tree's nodes are an array"));
        };
        let declared = match kind {
            Kind::Tree(item) => &**item,
            _ => &Kind::Value,
        };
        let mut forest = Forest::new(olds)?;
        let container = self.containers.get(place).ok_or_else(unheld)?;
        let router = container.shelves.router.clone();
        let stored = before.stored.get(place);
        let mut was: BTreeMap<String, (Span, Item)> = BTreeMap::new();
        let mut now: BTreeMap<String, (Span, Item)> = BTreeMap::new();
        for entry in router.entries() {
            let Some(chunk) = stored.and_then(|stored| stored.get(&entry.inc)) else {
                continue;
            };
            let held = self
                .handed(place, DocId::Chunk(entry.inc))?
                .ok_or_else(unread)?;
            let Doc::Chunk(current) = &*held else {
                return Err(unread());
            };
            for (key, item) in list::forward(&[chunk], 0) {
                was.insert(item.id.text(), (key, item.clone()));
            }
            for (key, item) in list::forward(&[current], 0) {
                now.insert(item.id.text(), (key, item.clone()));
            }
        }
        let render = |item: &Item| {
            keyed::render(
                declared,
                &item.keyed.iter().map(|keyed| &**keyed).collect::<Vec<_>>(),
            )
        };
        let mut thinned = BTreeSet::new();
        for (id, (key, item)) in &was {
            let Some(at) = forest.by.get(id).copied() else {
                continue;
            };
            match now.get(id) {
                Some((held, current)) if ordered(held, key) => {
                    if (!current.value.same(&item.value) || !render(current)?.same(&render(item)?))
                        && let Value::Object(shown) = flat(current, declared)?
                    {
                        forest.branches[at].shown = shown;
                    }
                }
                _ => {
                    if let Some(parent) = forest.parents.remove(&at) {
                        thinned.insert(parent);
                    }
                }
            }
        }
        for parent in thinned {
            let children = std::mem::take(&mut forest.branches[parent].children);
            forest.branches[parent].children = children
                .into_iter()
                .filter(|child| forest.parents.contains_key(child))
                .collect();
        }
        let mut placing: Vec<(Span, Item)> = now
            .iter()
            .filter(|(id, (key, _))| !was.get(*id).is_some_and(|(held, _)| ordered(held, key)))
            .map(|(_, held)| held.clone())
            .collect();
        let mut whole = true;
        while !placing.is_empty() {
            let mut later = Vec::new();
            let count = placing.len();
            for (key, item) in placing {
                let parent = match self.standing(place, item.id, wanted)? {
                    Placed::Absent => {
                        whole = false;
                        continue;
                    }
                    Placed::Stood(
                        _,
                        Some(Node {
                            parent: Some(parent),
                        }),
                    ) => forest.by.get(&parent.text()).copied(),
                    Placed::Unplaced | Placed::Stood(..) => Some(ROOT),
                };
                let Some(parent) = parent.filter(|&parent| forest.standing(parent)) else {
                    later.push((key, item));
                    continue;
                };
                let id = item.id.text();
                let branch = if let Some(&branch) = forest.by.get(&id) {
                    branch
                } else {
                    forest.branches.push(Branch {
                        id: id.clone(),
                        shown: Object::new(),
                        children: Vec::new(),
                    });
                    let made = forest.branches.len() - 1;
                    forest.by.insert(id, made);
                    made
                };
                if let Value::Object(shown) = flat(&item, declared)? {
                    forest.branches[branch].shown = shown;
                }
                let siblings = forest.branches[parent].children.clone();
                let (mut lo, mut hi) = (0, siblings.len());
                while lo < hi {
                    let mid = usize::midpoint(lo, hi);
                    let sibling = &forest.branches[siblings[mid]].id;
                    let held = if let Some((held, _)) = now.get(sibling) {
                        Some(held.clone())
                    } else {
                        let id = ItemId::decode(sibling).ok_or_else(unindexed)?;
                        match self.standing(place, id, wanted)? {
                            Placed::Absent => None,
                            Placed::Unplaced => return Err(unindexed()),
                            Placed::Stood(held, _) => Some(held),
                        }
                    };
                    let Some(held) = held else {
                        whole = false;
                        break;
                    };
                    if router.cmp(
                        &Key::char(&held.run, held.off),
                        &Key::char(&key.run, key.off),
                    )? == std::cmp::Ordering::Greater
                    {
                        hi = mid;
                    } else {
                        lo = mid + 1;
                    }
                }
                forest.branches[parent].children.insert(lo, branch);
                forest.parents.insert(branch, parent);
            }
            if later.len() == count {
                break;
            }
            placing = later;
        }
        if !whole {
            return Ok(None);
        }
        let mut out = Vec::new();
        for &branch in &forest.branches[ROOT].children {
            forest.emit(branch, ROOT, &mut out);
        }
        Ok(Some(out))
    }
}
