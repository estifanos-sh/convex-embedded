//! docs/spec/fields/kinds.yaml, Composed

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use value::Value;

use crate::chunk::ChosenSet;
use crate::chunk::codec::Chunk;
use crate::chunk::fold::kept::{Kept, Residue, unlent, valued};
use crate::chunk::fold::{self as chunked, Chunks, Content, View, Views, contained, kind_at};
use crate::chunk::items::{Ids, Index, ItemId, Items};
use crate::chunk::key::{Author, El, Inc, Tie, Who};
use crate::chunk::keyed::{Directory, Slots};
use crate::chunk::list;
use crate::chunk::map::{Map, Maps};
use crate::chunk::op::Op;
use crate::chunk::rank::Rank;
use crate::chunk::router::{Entry, Router};
use crate::chunk::text::{Seg, Text};
use crate::chunk::tree;
use crate::chunk::values::{Valued, Values};
use crate::component::laid::{Laid, Lay};
use crate::component::listed::{Listed, Which};
use crate::component::state::{Birth, Carried, Part, Settled, Stand, Want, Work};
use crate::doc::{Address, Doc, DocId, Docs, Found, Step};
use crate::error::Error;
use crate::schema::Kind;

pub(crate) use crate::chunk::fold::{Bound, Edited};
pub(crate) use splice::Splice;
pub(crate) use window::By;

mod admit;
mod splice;
mod window;

/// docs/spec/fields/log.yaml, Bounded
#[derive(Clone, Copy, Debug)]
pub(crate) enum Judged {
    None,
    Bytes {
        limit: Option<i64>,
    },
    Held {
        limit: Option<i64>,
    },
    /// docs/spec/sync/peers.yaml, Indexed
    Admit {
        tie: Tie,
        limit: Option<i64>,
    },
    /// docs/spec/fields/merge.yaml, Born; docs/spec/sync/peers.yaml, Indexed
    Adopt {
        tie: Tie,
    },
    /// docs/spec/fields/merge.yaml, Born
    Seeded {
        tie: Tie,
    },
}

/// docs/spec/fields/log.yaml, Bounded
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    Held,
    Over,
    /// docs/spec/sync/peers.yaml, Indexed
    Untied {
        index: u32,
        spelled: Tie,
        held: Tie,
    },
    Crowded,
    Unnamed,
    /// docs/spec/fields/merge.yaml, Born
    Collided,
    /// docs/spec/sync/peers.yaml, Indexed
    Foreign(String),
}

/// docs/spec/fields/log.yaml, Keeps
#[must_use]
#[derive(Clone, Debug)]
pub(crate) struct Applied {
    pub(crate) bytes: i64,
    pub(crate) whole: bool,
    pub(crate) floored: bool,
    pub(crate) rows: Vec<Edited>,
}

/// docs/spec/fields/kinds.yaml, Composed
pub(crate) struct Field<'a> {
    pub(crate) kind: &'a Kind,
    pub(crate) bound: Bound,
    /// docs/spec/fields/merge.yaml, Floor
    pub(crate) floor: Inc,
    /// docs/spec/fields/log.yaml, Named
    pub(crate) named: Option<&'a str>,
    /// docs/spec/fields/log.yaml, Bounded
    pub(crate) bytes: i64,
    pub(crate) work: Work,
    /// docs/spec/sync/peers.yaml, Indexed
    pub(crate) ties: &'a [(u32, Option<Tie>)],
}

/// docs/spec/fields/log.yaml, Paged, Reseeded
#[derive(Clone, Copy, Debug)]
pub(crate) struct Finish {
    pub(crate) version: u32,
    pub(crate) next: Inc,
}

/// docs/spec/principles.yaml, Cost; docs/spec/fields/log.yaml, Named
#[must_use]
#[derive(Debug)]
pub(crate) enum Stop {
    Failed(Error),
    Unlent(Vec<(Address, Want)>),
    Unnamed,
}

impl From<Error> for Stop {
    fn from(error: Error) -> Self {
        Self::Failed(error)
    }
}

/// docs/spec/principles.yaml, Cost
enum Wanted {
    Docs(BTreeSet<(Address, Want)>),
    /// docs/spec/fields/log.yaml, Named
    Unnamed,
}

impl Wanted {
    const fn new() -> Self {
        Self::Docs(BTreeSet::new())
    }

    fn doc(&mut self, at: &Address, id: DocId) {
        self.want(at, Want::Doc(id));
    }

    fn want(&mut self, at: &Address, want: Want) {
        if let Self::Docs(docs) = self {
            docs.insert((at.clone(), want));
        }
    }

    fn kept<T>(&mut self, step: Result<T, Stop>) -> Result<Option<T>, Error> {
        match step {
            Ok(value) => Ok(Some(value)),
            Err(Stop::Failed(error)) => Err(error),
            Err(Stop::Unnamed) => {
                *self = Self::Unnamed;
                Ok(None)
            }
            Err(Stop::Unlent(wanted)) => {
                if let Self::Docs(docs) = self {
                    docs.extend(wanted);
                }
                Ok(None)
            }
        }
    }

    /// docs/spec/principles.yaml, Cost
    fn past<T>(&mut self, step: Result<T, Stop>) -> Result<Option<T>, Stop> {
        match step {
            Ok(value) => Ok(Some(value)),
            Err(Stop::Failed(error)) => match self {
                Self::Docs(docs) if !docs.is_empty() => Ok(None),
                _ => Err(Stop::Failed(error)),
            },
            Err(Stop::Unnamed) => Err(Stop::Unnamed),
            Err(Stop::Unlent(wanted)) => {
                if let Self::Docs(docs) = self {
                    docs.extend(wanted);
                }
                Ok(None)
            }
        }
    }

    /// docs/spec/principles.yaml, Cost
    fn marked(&self) -> usize {
        match self {
            Self::Docs(docs) => docs.len(),
            Self::Unnamed => usize::MAX,
        }
    }

    fn stop(&self) -> Result<(), Stop> {
        match self {
            Self::Docs(docs) if docs.is_empty() => Ok(()),
            Self::Docs(docs) => Err(Stop::Unlent(docs.iter().cloned().collect())),
            Self::Unnamed => Err(Stop::Unnamed),
        }
    }
}

/// docs/spec/fields/log.yaml, Paged
struct Finished {
    maps: Vec<Map>,
    docs: Vec<DocId>,
    out: Vec<DocId>,
}

/// docs/spec/fields/log.yaml, Parted
struct Shelves {
    router: Router,
    index: Index,
    directory: Directory,
    valued: Valued,
}

/// docs/spec/fields/log.yaml, Named
enum Seeds {
    Empty,
    Named(BTreeMap<Inc, String>),
    Unnamed,
}

struct Container {
    kind: Kind,
    content: Content,
    shelves: Shelves,
    seeds: Seeds,
    lent: BTreeMap<DocId, Rc<Doc>>,
    current: BTreeMap<DocId, Rc<Doc>>,
    residue: Residue,
    stand: Stand,
    /// docs/spec/sync/peers.yaml, Indexed
    mapped: BTreeSet<Inc>,
    /// docs/spec/fields/merge.yaml, Born
    fresh: BTreeSet<DocId>,
}

/// docs/spec/fields/kinds.yaml, Composed
#[derive(Default)]
struct Mapped {
    maps: Maps,
    asked: BTreeSet<Inc>,
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn rootless() -> Error {
    Error::mismatch("a field with no root")
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn uncontrolled() -> Error {
    Error::mismatch("a nested container its control lacks")
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unstored(id: DocId) -> Error {
    Error::mismatch(format!("the container names {id:?} unstored"))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn misread() -> Error {
    Error::mismatch("a document read as another")
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unheld() -> Error {
    Error::mismatch("a container the fold did not open")
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unnamed() -> Error {
    Error::missing("a seed chunk the row's text names")
}

fn inc_of(run: &[El]) -> Option<Inc> {
    run.first().and_then(El::incarnation)
}

/// docs/spec/fields/log.yaml, Named
fn named(router: &Router, text: &str) -> BTreeMap<Inc, String> {
    let mut out = BTreeMap::new();
    let mut rest = text;
    for entry in router.entries() {
        let chars = usize::try_from(entry.chars).unwrap_or(usize::MAX);
        let cut = rest
            .char_indices()
            .nth(chars)
            .map_or(rest.len(), |(at, _)| at);
        let (head, tail) = rest.split_at(cut);
        if entry.version == 0 {
            out.insert(entry.inc, head.to_owned());
        }
        rest = tail;
    }
    out
}

impl Shelves {
    /// docs/spec/fields/kinds.yaml, Composed
    fn empty(content: Content, floor: Inc, bound: &Bound) -> Result<Self, Error> {
        let mut next = floor;
        Self::laid(content, &mut next, bound)
    }

    /// docs/spec/fields/kinds.yaml, Composed; docs/spec/fields/merge.yaml, Floor
    fn laid(content: Content, next: &mut Inc, bound: &Bound) -> Result<Self, Error> {
        *next += 1;
        let number = *next;
        let routed = || {
            Router::new(vec![Entry {
                inc: number,
                version: 0,
                chars: 0,
            }])
        };
        Ok(match content {
            Content::Keyed => Self {
                router: Router::default(),
                index: Index::default(),
                directory: Directory::empty(number),
                valued: Valued::default(),
            },
            Content::Marks => {
                *next += 1;
                Self {
                    router: routed(),
                    index: Index::default(),
                    directory: Directory::default(),
                    valued: Valued::empty(*next),
                }
            }
            Content::Text => Self {
                router: routed(),
                index: Index::default(),
                directory: Directory::default(),
                valued: Valued::default(),
            },
            Content::List | Content::Tree => {
                let empty = ItemId {
                    author: Author::deployment(Who::Index(0)),
                    counter: 0,
                };
                let (index, _) = list::index(Vec::new(), bound, next, 0, empty)?;
                Self {
                    router: routed(),
                    index,
                    directory: Directory::default(),
                    valued: Valued::default(),
                }
            }
        })
    }

    /// docs/spec/fields/kinds.yaml, Composed
    fn last(&self) -> Inc {
        let routed = self.router.entries().iter().map(|entry| entry.inc);
        let indexed = self.index.shelves().iter().map(|shelf| shelf.number);
        let valued = self.valued.shelves.iter().map(|shelf| shelf.number);
        routed.chain(indexed).chain(valued).fold(1, Inc::max)
    }

    fn state(&self, content: Content) -> Vec<(DocId, Doc)> {
        let mut out = vec![(DocId::Router, Doc::Router(self.router.clone()))];
        match content {
            Content::List | Content::Tree => {
                out.push((DocId::Index, Doc::Index(self.index.clone())));
            }
            Content::Keyed => out.push((DocId::Directory, Doc::Directory(self.directory.clone()))),
            Content::Marks => out.push((DocId::Valued, Doc::Valued(self.valued.clone()))),
            Content::Text => {}
        }
        out
    }

    /// docs/spec/fields/log.yaml, Named
    fn seed(&self, content: Content, id: DocId) -> Option<Doc> {
        let first = |shelf: Option<u32>| shelf == Some(0);
        match id {
            DocId::Chunk(inc)
                if first(
                    self.router
                        .entries()
                        .iter()
                        .find(|entry| entry.inc == inc)
                        .map(|entry| entry.version),
                ) =>
            {
                Some(Doc::Chunk(match content {
                    Content::List | Content::Tree => {
                        Chunk::list(inc, Text::default(), Items::default())
                    }
                    Content::Text | Content::Marks | Content::Keyed => {
                        Chunk::new(inc, Text::default())
                    }
                }))
            }
            DocId::Ids(number) if first(self.index.get(number).map(|shelf| shelf.version)) => {
                Some(Doc::Ids(Ids::new(number, Vec::new())))
            }
            DocId::Slots(number)
                if first(self.directory.get(number).map(|shelf| shelf.version)) =>
            {
                Some(Doc::Slots(Slots::new(number, Vec::new())))
            }
            DocId::Values(number)
                if first(
                    self.valued
                        .shelves
                        .iter()
                        .find(|shelf| shelf.number == number)
                        .map(|shelf| shelf.version),
                ) =>
            {
                Some(Doc::Values(Values::new(number)))
            }
            _ => None,
        }
    }

    /// docs/spec/fields/log.yaml, Named; docs/spec/principles.yaml, Cost
    fn docs(&self, since: i64) -> Vec<DocId> {
        let past = |version: u32| i64::from(version) > since;
        let routed = self.router.entries().iter();
        let indexed = self.index.shelves().iter();
        let listed = self.directory.shelves().iter();
        let valued = self.valued.shelves.iter();
        routed
            .filter(|entry| past(entry.version))
            .map(|entry| DocId::Chunk(entry.inc))
            .chain(
                indexed
                    .filter(|shelf| past(shelf.version))
                    .map(|shelf| DocId::Ids(shelf.number)),
            )
            .chain(
                listed
                    .filter(|shelf| past(shelf.version))
                    .map(|shelf| DocId::Slots(shelf.number)),
            )
            .chain(
                valued
                    .filter(|shelf| past(shelf.version))
                    .map(|shelf| DocId::Values(shelf.number)),
            )
            .collect()
    }
}

/// docs/spec/fields/merge.yaml, Born; docs/spec/fields/kinds.yaml, Composed
fn standing(row: &Value, kind: &Kind, address: &Address) -> Option<Value> {
    let at = address
        .steps()
        .iter()
        .try_fold(Some(row), |at, step| match step {
            Step::Key(key) => Some(at.and_then(|value| value.get(key))),
            Step::Item(id) => {
                let Some(Value::Array(items)) = at else {
                    return None;
                };
                let named = Value::String(id.text());
                items
                    .iter()
                    .rev()
                    .find(|item| item.get("_id") == Some(&named))
                    .map(Some)
            }
        })?;
    Some(at.cloned().or_else(|| kind.empty()).unwrap_or(Value::Null))
}

/// docs/spec/fields/log.yaml, Paged
struct Only(Chunk);

impl Chunks for Only {
    fn read(&mut self, _: Inc) -> Result<Chunk, Error> {
        Ok(self.0.clone())
    }
}

/// docs/spec/fields/merge.yaml, Born, Floor
pub(crate) fn laid(lay: &Lay) -> Result<Laid, Error> {
    let mut next = lay.floor;
    let root = Address::root();
    if !matches!(lay.kind, Kind::Text) {
        let mut held = Vec::new();
        for address in chunked::addresses(&lay.kind) {
            let content = Content::of(kind_at(&lay.kind, &address)?)?;
            let shelves = Shelves::laid(content, &mut next, &lay.bound)?;
            let address = Address::decode(&address)?;
            let seeded = shelves
                .docs(-1)
                .into_iter()
                .filter_map(|id| shelves.seed(content, id).map(|doc| (id, doc)));
            held.extend(
                shelves
                    .state(content)
                    .into_iter()
                    .chain(seeded)
                    .map(|(id, doc)| (address.clone(), id, Rc::new(doc))),
            );
        }
        return Ok(Laid {
            held,
            next,
            seeded: lay.kind.empty().unwrap_or(Value::Null),
        });
    }
    let text = match &lay.value {
        Value::String(text) => text.clone(),
        _ => String::new(),
    };
    next += 1;
    let inc = next;
    let segs = (!text.is_empty())
        .then(|| Seg::new(Rc::from([El::inc(inc)]), 0, text.clone()))
        .into_iter()
        .collect();
    let mut only = Only(Chunk::new(inc, Text::new(segs)));
    let shelves = Shelves {
        router: Router::new(vec![Entry {
            inc,
            version: 0,
            chars: u32::try_from(only.0.text.chars()).unwrap_or(u32::MAX),
        }]),
        index: Index::default(),
        directory: Directory::default(),
        valued: Valued::default(),
    };
    let maps = Maps::default();
    let mut fold = folding((Content::Text, &lay.kind, &shelves), &maps, &mut only);
    fold.reload(&Residue {
        chunks: vec![inc],
        ..Residue::default()
    })?;
    let mut folded = fold.finish(&lay.bound, &mut next, 0)?;
    folded
        .chunks
        .sort_by_key(|chunk| folded.router.rank(chunk.inc).ok());
    let maps = folded.maps.into_iter();
    let chunks = folded.chunks.into_iter();
    let held = std::iter::once((DocId::Router, Doc::Router(folded.router)))
        .chain(chunks.map(|chunk| (DocId::Chunk(chunk.inc), Doc::Chunk(chunk))))
        .chain(maps.map(|map| (DocId::Map(map.inc), Doc::Map(map))))
        .map(|(id, doc)| (root.clone(), id, Rc::new(doc)))
        .collect();
    Ok(Laid {
        held,
        next,
        seeded: Value::String(text),
    })
}

/// docs/spec/principles.yaml, Cost
struct Lender<'b> {
    address: &'b Address,
    kind: &'b Kind,
    content: Content,
    shelves: &'b Shelves,
    seeds: &'b Seeds,
    residue: &'b Residue,
    lent: &'b mut BTreeMap<DocId, Rc<Doc>>,
    current: &'b BTreeMap<DocId, Rc<Doc>>,
    docs: &'b mut dyn Docs,
    wanted: &'b mut Wanted,
    ids: Vec<Inc>,
}

impl Lender<'_> {
    fn doc(&mut self, id: DocId) -> Result<Doc, Error> {
        self.hold(id)?;
        self.current
            .get(&id)
            .or_else(|| self.lent.get(&id))
            .map(|doc| Doc::clone(doc))
            .ok_or_else(unheld)
    }

    /// docs/spec/principles.yaml, Cost; docs/spec/fields/log.yaml, Named
    fn hold(&mut self, id: DocId) -> Result<(), Error> {
        if self.current.contains_key(&id) || self.lent.contains_key(&id) {
            return Ok(());
        }
        let doc = match self.docs.get(self.address, id)? {
            Found::Held(doc) => Some(doc),
            Found::Absent => Some(Rc::new(self.seeded(id)?.ok_or_else(|| unstored(id))?)),
            Found::Unlent => self.seeded(id)?.map(Rc::new),
        };
        let Some(doc) = doc else {
            self.wanted.doc(self.address, id);
            return Err(unlent());
        };
        if let DocId::Ids(number) = id {
            self.ids.push(number);
        }
        self.lent.insert(id, doc);
        Ok(())
    }
}

impl Lender<'_> {
    /// docs/spec/fields/log.yaml, Named
    fn seeded(&mut self, id: DocId) -> Result<Option<Doc>, Error> {
        Ok(match (self.seeds, id) {
            (Seeds::Named(seeds), DocId::Chunk(inc)) if seeds.contains_key(&inc) => {
                seeds.get(&inc).map(|text| {
                    let segs = if text.is_empty() {
                        Vec::new()
                    } else {
                        vec![Seg::new(Rc::from([El::inc(inc)]), 0, text.clone())]
                    };
                    Doc::Chunk(Chunk::new(inc, Text::new(segs)))
                })
            }
            (Seeds::Unnamed, DocId::Chunk(_)) => {
                if self.shelves.seed(self.content, id).is_some() {
                    *self.wanted = Wanted::Unnamed;
                    return Err(unnamed());
                }
                None
            }
            (Seeds::Empty | Seeds::Named(_) | Seeds::Unnamed, _) => {
                self.shelves.seed(self.content, id)
            }
        })
    }
}

impl Chunks for Lender<'_> {
    fn read(&mut self, inc: Inc) -> Result<Chunk, Error> {
        match self.doc(DocId::Chunk(inc))? {
            Doc::Chunk(chunk) => Ok(chunk),
            _ => Err(misread()),
        }
    }

    fn ids(&mut self, number: Inc) -> Result<Ids, Error> {
        match self.doc(DocId::Ids(number))? {
            Doc::Ids(ids) => Ok(ids),
            _ => Err(misread()),
        }
    }

    fn slots(&mut self, number: Inc) -> Result<Slots, Error> {
        match self.doc(DocId::Slots(number))? {
            Doc::Slots(slots) => Ok(slots),
            _ => Err(misread()),
        }
    }

    fn values(&mut self, number: Inc) -> Result<Values, Error> {
        match self.doc(DocId::Values(number))? {
            Doc::Values(values) => Ok(values),
            _ => Err(misread()),
        }
    }
}

/// docs/spec/fields/kinds.yaml, Composed
pub(crate) struct Loaded<'a> {
    kind: &'a Kind,
    docs: &'a mut dyn Docs,
    bound: Bound,
    /// docs/spec/fields/merge.yaml, Floor
    floor: Inc,
    /// docs/spec/fields/log.yaml, Named
    named: Option<&'a str>,
    /// docs/spec/sync/peers.yaml, Indexed
    ties: &'a [(u32, Option<Tie>)],
    containers: BTreeMap<Address, Container>,
    maps: BTreeMap<Address, Mapped>,
    /// docs/engineering/shape.yaml, Engines
    parts: BTreeMap<Address, Part>,
}

/// docs/spec/fields/kinds.yaml, Composed
struct Open {
    /// docs/spec/fields/log.yaml, Bounded
    bytes: i64,
    carried: Carried,
    /// docs/spec/fields/log.yaml, Reseeded
    uses: Vec<Address>,
    /// docs/spec/principles.yaml, Cost
    lacking: Wanted,
}

/// docs/spec/fields/kinds.yaml, Composed
pub(crate) struct Fold<'a> {
    loaded: Loaded<'a>,
    open: Open,
}

/// docs/spec/fields/log.yaml, Bounded
pub(crate) enum Ran<'a> {
    Open(Fold<'a>),
    Refused(Fold<'a>, Refused),
    /// docs/spec/sync/peers.yaml, Indexed
    Unread(Vec<u32>),
}

/// docs/spec/fields/log.yaml, Paged
#[derive(Default)]
struct Ended {
    next: Inc,
    maps: Vec<(Address, Map)>,
    put: Vec<(Address, DocId)>,
    out: Vec<(Address, DocId)>,
    gone: Vec<(Address, Vec<DocId>)>,
    entries: Vec<(Inc, u32)>,
}

/// docs/spec/fields/kinds.yaml, Composed
struct Shown<'v> {
    views: Vec<(Vec<String>, View<'v>)>,
    floor: Inc,
}

impl Views for Shown<'_> {
    fn view(&self, address: &[String]) -> Result<View<'_>, Error> {
        self.views.view(address)
    }

    fn floor(&self) -> Inc {
        self.floor
    }
}

/// docs/engineering/shape.yaml, Engines
fn folding<'f>(
    (content, kind, shelves): (Content, &'f Kind, &Shelves),
    maps: &'f Maps,
    lender: &'f mut dyn Chunks,
) -> chunked::Fold<'f> {
    let fold = chunked::Fold::new(content, shelves.router.clone(), maps, lender);
    let fold = match content {
        Content::Keyed => fold.keyed(shelves.directory.clone(), kind),
        Content::Text | Content::Marks | Content::List | Content::Tree => fold.holding(kind),
    };
    fold.indexed(shelves.index.clone())
        .valued(shelves.valued.clone())
}

struct Change<'r> {
    edited: &'r Edited,
    address: Address,
    order: usize,
}

/// docs/engineering/shape.yaml, Engines
struct Saved {
    residue: Residue,
    docs: Vec<(DocId, Doc)>,
    valued: Valued,
}

fn saved(fold: &chunked::Fold<'_>, before: &Residue) -> Result<Saved, Error> {
    let mut docs = Vec::new();
    for each in fold.kept()? {
        docs.push(match each {
            Kept::Chunk(chunk) => (DocId::Chunk(chunk.inc), Doc::Chunk(chunk.clone())),
            Kept::Ids(ids) => (DocId::Ids(ids.number), Doc::Ids(ids.clone())),
            Kept::Slots(slots) => (DocId::Slots(slots.number), Doc::Slots(slots.clone())),
            Kept::Values(values) => (DocId::Values(values.number), Doc::Values(values.clone())),
        });
    }
    Ok(Saved {
        residue: fold.residue(before),
        docs,
        valued: fold.shelved().clone(),
    })
}

fn placed(op: &Op) -> &[crate::chunk::items::Item] {
    match op {
        Op::Put { items, .. } | Op::Nest { items, .. } => items,
        _ => &[],
    }
}

pub(crate) fn unwrapped(op: &Op) -> &Op {
    match op {
        Op::Ahead(inner) => inner,
        _ => op,
    }
}

/// docs/spec/principles.yaml, Cost
fn lender<'b>(
    containers: &'b mut BTreeMap<Address, Container>,
    docs: &'b mut dyn Docs,
    address: &'b Address,
    wanted: &'b mut Wanted,
) -> Result<Lender<'b>, Error> {
    let container = containers.get_mut(address).ok_or_else(unheld)?;
    Ok(Lender {
        address,
        kind: &container.kind,
        content: container.content,
        shelves: &container.shelves,
        seeds: &container.seeds,
        residue: &container.residue,
        lent: &mut container.lent,
        current: &container.current,
        docs,
        wanted,
        ids: Vec::new(),
    })
}

impl Container {
    fn doc(&self, id: DocId) -> Option<&Doc> {
        self.current
            .get(&id)
            .or_else(|| self.lent.get(&id))
            .map(Rc::as_ref)
    }

    /// docs/spec/fields/kinds.yaml, Composed
    fn contained(&self) -> Vec<Vec<String>> {
        self.kind.item().map_or_default(contained)
    }
}

impl<'a> Fold<'a> {
    pub(crate) fn new(field: Field<'a>, docs: &'a mut dyn Docs) -> Self {
        let Work { parts, carried } = field.work;
        let parts = parts
            .into_iter()
            .map(|part| (part.address.clone(), part))
            .collect();
        Self {
            loaded: Loaded {
                kind: field.kind,
                docs,
                bound: field.bound,
                floor: field.floor,
                named: field.named,
                ties: field.ties,
                containers: BTreeMap::new(),
                maps: BTreeMap::new(),
                parts,
            },
            open: Open {
                bytes: field.bytes,
                carried,
                uses: Vec::new(),
                lacking: Wanted::new(),
            },
        }
    }

    /// docs/spec/fields/kinds.yaml, Unwritten
    pub(crate) fn render(&mut self) -> Result<Value, Stop> {
        self.open.lacking.stop()?;
        self.loaded.render()
    }

    /// docs/spec/fields/log.yaml, Named; docs/spec/principles.yaml, Cost
    pub(crate) fn listed(&mut self, which: &Which, since: i64) -> Result<Vec<Listed>, Stop> {
        let addresses = match which {
            Which::Every => self.loaded.whole()?,
            Which::These(addresses) => addresses.iter().cloned().collect(),
        };
        self.loaded.listed(addresses, since)
    }
}

impl Loaded<'_> {
    fn open(&mut self, address: &Address) -> Result<(), Stop> {
        if self.containers.contains_key(address) {
            return Ok(());
        }
        let kind = kind_at(self.kind, &address.spelled())?.clone();
        let content = Content::of(&kind)?;
        let router = match self.docs.get(address, DocId::Router)? {
            Found::Held(doc) => match &*doc {
                Doc::Router(router) => Some(router.clone()),
                _ => return Err(misread().into()),
            },
            Found::Absent if address.housed() => None,
            Found::Absent if address.is_root() => return Err(rootless().into()),
            Found::Absent => return Err(uncontrolled().into()),
            Found::Unlent => {
                let router = Want::Doc(DocId::Router);
                return Err(Stop::Unlent(vec![(address.clone(), router)]));
            }
        };
        let Some(router) = router else {
            return self.unstored(address, kind, content);
        };
        let mut shelves = Shelves {
            router,
            index: Index::default(),
            directory: Directory::default(),
            valued: Valued::default(),
        };
        let shelved_as = match content {
            Content::List | Content::Tree => Some(DocId::Index),
            Content::Keyed => Some(DocId::Directory),
            Content::Marks => Some(DocId::Valued),
            Content::Text => None,
        };
        if let Some(id) = shelved_as {
            match self.docs.get(address, id)? {
                Found::Held(doc) => match &*doc {
                    Doc::Index(index) => shelves.index = index.clone(),
                    Doc::Directory(directory) => shelves.directory = directory.clone(),
                    Doc::Valued(valued) => shelves.valued = valued.clone(),
                    _ => return Err(misread().into()),
                },
                Found::Absent => {}
                Found::Unlent => {
                    return Err(Stop::Unlent(vec![(address.clone(), Want::Doc(id))]));
                }
            }
        }
        let seeds = match (address.is_root() && content == Content::Text, self.named) {
            (false, _) => Seeds::Empty,
            (true, Some(text)) => Seeds::Named(named(&shelves.router, text)),
            (true, None) => Seeds::Unnamed,
        };
        let (stand, residue, fresh) = self.parts.remove(address).map_or_default(Part::held);
        self.containers.insert(
            address.clone(),
            Container {
                kind,
                content,
                shelves,
                seeds,
                lent: BTreeMap::new(),
                current: BTreeMap::new(),
                residue,
                stand,
                mapped: BTreeSet::new(),
                fresh,
            },
        );
        Ok(())
    }

    /// docs/spec/fields/kinds.yaml, Composed; docs/spec/fields/merge.yaml, Born
    fn unstored(&mut self, address: &Address, kind: Kind, content: Content) -> Result<(), Stop> {
        let part = self.parts.remove(address);
        let birth = match part {
            Some(_) => None,
            None => match self.docs.birth()? {
                Found::Held(birth) => Some(birth),
                Found::Absent => None,
                Found::Unlent => {
                    return Err(Stop::Unlent(vec![(Address::root(), Want::Born)]));
                }
            },
        };
        let (stand, residue, fresh) = part.map_or_else(
            || (Stand::Unwritten, Residue::default(), BTreeSet::new()),
            Part::held,
        );
        let shelves = Shelves::empty(content, self.floor, &self.bound)?;
        self.containers.insert(
            address.clone(),
            Container {
                kind,
                content,
                shelves,
                seeds: Seeds::Empty,
                lent: BTreeMap::new(),
                current: BTreeMap::new(),
                residue,
                stand,
                mapped: BTreeSet::new(),
                fresh,
            },
        );
        birth.map_or(Ok(()), |birth| self.born(address, &birth))
    }

    /// docs/spec/fields/merge.yaml, Born
    fn born(&mut self, address: &Address, birth: &Birth) -> Result<(), Stop> {
        let container = self.containers.get(address).ok_or_else(unheld)?;
        let Some(value) = standing(&birth.value, &container.kind, address) else {
            return Ok(());
        };
        let index = birth.adopted.max(chunked::reserve(&container.kind, &value));
        let rows = window::born_rows(self.kind, address, &value, index, self.floor)?;
        if rows.is_empty() {
            return Ok(());
        }
        for row in &rows {
            self.run(address, &mut |fold| {
                fold.record(&row.ops, &[index])?.map_or(Ok(()), Err)
            })?;
        }
        self.finish_container(address, birth.version, 0)?;
        // docs/spec/fields/conflicts.yaml, Retracted
        let container = self.containers.get_mut(address).ok_or_else(unheld)?;
        container.lent.clone_from(&container.current);
        Ok(())
    }

    /// docs/spec/principles.yaml, Cost
    fn opened(&mut self, address: &Address, wanted: &mut Wanted) -> Result<bool, Error> {
        Ok(wanted.kept(self.open(address))?.is_some())
    }

    /// docs/spec/principles.yaml, Cost
    fn lend(&mut self, address: &Address, id: DocId, wanted: &mut Wanted) -> Result<(), Error> {
        let mut lender = lender(&mut self.containers, &mut *self.docs, address, wanted)?;
        let ids = match lender.hold(id) {
            Ok(()) => lender.ids,
            Err(Error::Absent(_)) => return Ok(()),
            Err(error) => return Err(error),
        };
        self.mapped(address, &ids, wanted).map(drop)
    }

    /// docs/spec/sync/peers.yaml, Indexed
    fn map(&mut self, address: &Address, inc: Inc, wanted: &mut Wanted) -> Result<bool, Error> {
        let housing = address.housing();
        if !address.housed() {
            for each in chunked::addresses(self.kind) {
                self.opened(&Address::decode(&each)?, wanted)?;
            }
        }
        let mut grew = false;
        let mut queue = vec![inc];
        while let Some(inc) = queue.pop() {
            let mapped = self.maps.entry(housing.clone()).or_default();
            if mapped.asked.contains(&inc) {
                continue;
            }
            let routed = if address.housed() {
                self.containers
                    .get(address)
                    .is_some_and(|container| container.shelves.router.holds(inc))
            } else {
                self.containers
                    .iter()
                    .any(|(at, container)| !at.housed() && container.shelves.router.holds(inc))
            };
            if routed {
                continue;
            }
            match self.docs.get(&housing, DocId::Map(inc))? {
                Found::Held(doc) => {
                    let Doc::Map(map) = &*doc else {
                        return Err(misread());
                    };
                    queue.extend(map.entries.iter().map(|entry| entry.inc));
                    let mapped = self.maps.entry(housing.clone()).or_default();
                    mapped.asked.insert(inc);
                    mapped.maps.insert(map.clone());
                    grew = true;
                }
                Found::Absent => {
                    self.maps
                        .entry(housing.clone())
                        .or_default()
                        .asked
                        .insert(inc);
                }
                Found::Unlent => wanted.doc(&housing, DocId::Map(inc)),
            }
        }
        Ok(grew)
    }

    /// docs/spec/sync/peers.yaml, Indexed
    fn mapped(
        &mut self,
        address: &Address,
        ids: &[Inc],
        wanted: &mut Wanted,
    ) -> Result<bool, Error> {
        let mut incs = Vec::new();
        if let Some(container) = self.containers.get_mut(address) {
            for &number in ids {
                if !container.mapped.insert(number) {
                    continue;
                }
                if let Some(Doc::Ids(held)) = container.doc(DocId::Ids(number)) {
                    incs.extend(held.entries.iter().filter_map(|entry| inc_of(&entry.run)));
                }
            }
        }
        let mut grew = false;
        for inc in incs {
            grew |= self.map(address, inc, wanted)?;
        }
        Ok(grew)
    }
}

impl Loaded<'_> {
    /// docs/spec/principles.yaml, Cost
    fn lent<'b>(
        &'b mut self,
        address: &'b Address,
        housing: &Address,
        empty: &'b Maps,
        wanted: &'b mut Wanted,
    ) -> Result<(&'b Maps, Lender<'b>), Error> {
        let maps = self.maps.get(housing).map_or(empty, |mapped| &mapped.maps);
        let lender = lender(&mut self.containers, &mut *self.docs, address, wanted)?;
        Ok((maps, lender))
    }

    /// docs/engineering/shape.yaml, Engines
    fn run<T>(
        &mut self,
        address: &Address,
        work: &mut dyn FnMut(&mut chunked::Fold<'_>) -> Result<T, Error>,
    ) -> Result<T, Stop> {
        let empty = Maps::default();
        let housing = address.housing();
        let mut wanted = Wanted::new();
        loop {
            self.open(address)?;
            let (result, kept, ids) = {
                let (maps, mut lender) = self.lent(address, &housing, &empty, &mut wanted)?;
                let (kind, shelves, residue) = (lender.kind, lender.shelves, lender.residue);
                let mut fold = folding((lender.content, kind, shelves), maps, &mut lender);
                fold.following();
                fold.resume(residue);
                let result = work(&mut fold);
                let kept = match &result {
                    Ok(_) => Some(saved(&fold, residue)?),
                    Err(_) => None,
                };
                drop(fold);
                (result, kept, lender.ids)
            };
            if self.mapped(address, &ids, &mut wanted)? {
                continue;
            }
            wanted.stop()?;
            if let Some(Saved {
                residue,
                docs,
                valued,
            }) = kept
            {
                let container = self.containers.get_mut(address).ok_or_else(unheld)?;
                container.residue = residue;
                container
                    .current
                    .extend(docs.into_iter().map(|(id, doc)| (id, Rc::new(doc))));
                container.shelves.valued = valued;
            }
            return Ok(result?);
        }
    }

    /// docs/spec/fields/log.yaml, Paged, Valued, Reseeded
    fn finish_container(
        &mut self,
        address: &Address,
        version: u32,
        next: Inc,
    ) -> Result<(Inc, Finished), Stop> {
        let empty = Maps::default();
        let housing = address.housing();
        let mut wanted = Wanted::new();
        loop {
            self.open(address)?;
            let bound = self.bound;
            let (finished, counter, shared, ids) = {
                let (maps, mut lender) = self.lent(address, &housing, &empty, &mut wanted)?;
                let (kind, shelves, residue) = (lender.kind, lender.shelves, lender.residue);
                let (mut counter, shared) = if address.housed() {
                    (shelves.last(), false)
                } else {
                    (next, true)
                };
                let finished = {
                    let mut fold = folding((lender.content, kind, shelves), maps, &mut lender);
                    fold.reload(residue)
                        .and_then(|()| fold.finish(&bound, &mut counter, version))
                };
                let finished = finished.and_then(|mut folded| {
                    let applied = valued(
                        &mut folded,
                        &mut |number| lender.values(number),
                        &bound,
                        version,
                        &mut counter,
                    )?;
                    Ok((folded, applied))
                });
                (finished, counter, shared, lender.ids)
            };
            if self.mapped(address, &ids, &mut wanted)? {
                continue;
            }
            wanted.stop()?;
            let (folded, applied) = finished?;
            let finished = self.landed(address, folded, applied)?;
            return Ok((if shared { counter } else { next }, finished));
        }
    }

    /// docs/spec/fields/log.yaml, Paged, Valued
    fn landed(
        &mut self,
        address: &Address,
        folded: chunked::Folded,
        applied: crate::chunk::values::Applied,
    ) -> Result<Finished, Error> {
        let container = self.containers.get_mut(address).ok_or_else(unheld)?;
        let mut docs = Vec::with_capacity(
            folded.chunks.len() + folded.ids.len() + folded.slots.len() + applied.written.len(),
        );
        docs.extend(
            folded
                .chunks
                .into_iter()
                .map(|chunk| (DocId::Chunk(chunk.inc), Rc::new(Doc::Chunk(chunk)))),
        );
        docs.extend(
            folded
                .ids
                .into_iter()
                .map(|ids| (DocId::Ids(ids.number), Rc::new(Doc::Ids(ids)))),
        );
        docs.extend(
            folded
                .slots
                .into_iter()
                .map(|slots| (DocId::Slots(slots.number), Rc::new(Doc::Slots(slots)))),
        );
        docs.extend(
            applied
                .written
                .into_iter()
                .map(|values| (DocId::Values(values.number), Rc::new(Doc::Values(values)))),
        );
        container.shelves.router = folded.router;
        container.shelves.index = folded.index;
        container.shelves.directory = folded.directory;
        container.shelves.valued = folded.valued;
        container.residue = Residue::default();
        let ids: Vec<DocId> = docs.iter().map(|(id, _)| *id).collect();
        container.current.extend(docs);
        let values = applied.dropped.iter().map(|&number| DocId::Values(number));
        let out: Vec<DocId> = values
            .chain(folded.maps.iter().map(|map| DocId::Chunk(map.inc)))
            .collect();
        if container.stand != Stand::Stored {
            container.fresh.extend(&ids);
        }
        for id in &out {
            container.current.remove(id);
            container.lent.remove(id);
            container.fresh.remove(id);
        }
        let mapped = self.maps.entry(address.housing()).or_default();
        for map in &folded.maps {
            mapped.asked.insert(map.inc);
            mapped.maps.insert(map.clone());
        }
        Ok(Finished {
            maps: folded.maps,
            docs: ids,
            out,
        })
    }
}

impl Open {
    /// docs/spec/fields/kinds.yaml, Composed
    fn dropping(&mut self, container: Option<&Container>, address: &Address, ids: &[ItemId]) {
        if container.is_none_or(|container| container.contained().is_empty()) {
            return;
        }
        for &id in ids {
            self.carried
                .fallen
                .insert(address.joined(&[Step::Item(id)]));
        }
    }

    /// docs/spec/fields/kinds.yaml, Composed
    fn put(&mut self, container: Option<&Container>, address: &Address, ids: &[ItemId]) {
        for path in container.map_or_default(Container::contained) {
            for &id in ids {
                let mut steps = vec![Step::Item(id)];
                steps.extend(path.iter().cloned().map(Step::Key));
                self.carried.puts.insert(address.joined(&steps));
            }
        }
    }
}

impl Loaded<'_> {
    fn lay(&mut self, address: &Address) {
        if let Some(container) = self.containers.get_mut(address)
            && container.stand == Stand::Unwritten
        {
            container.stand = Stand::Laid;
        }
    }

    /// docs/spec/sync/peers.yaml, Indexed; docs/spec/principles.yaml, Cost
    fn need(&mut self, address: &Address, ops: &[Op], names: &[u32]) -> Result<(), Stop> {
        let mut missing = Wanted::new();
        for op in ops {
            for span in op.spans() {
                if let Some(inc) = inc_of(&span.run) {
                    self.map(address, inc, &mut missing)?;
                }
            }
        }
        let empty = Maps::default();
        let maps = self
            .maps
            .get(&address.housing())
            .map_or(&empty, |mapped| &mapped.maps);
        let mut wanted = BTreeSet::new();
        let container = self.containers.get(address).ok_or_else(unheld)?;
        for op in ops {
            for span in op.spans() {
                let resolved = crate::chunk::text::Span {
                    run: crate::chunk::key::resolve(&span.run, names)?,
                    off: span.off,
                    len: span.len,
                };
                for piece in maps.current(&resolved, u32::MAX, &mut ChosenSet::default())? {
                    if let Some(inc) = inc_of(&piece.run)
                        && container.shelves.router.holds(inc)
                    {
                        wanted.insert(DocId::Chunk(inc));
                    }
                }
            }
            if !matches!(container.content, Content::List | Content::Tree) {
                continue;
            }
            let mut items: Vec<ItemId> = Vec::new();
            match unwrapped(op) {
                Op::Set { id, .. } | Op::Move { id, .. } | Op::Hang { id, .. } => items.push(*id),
                Op::Drop { items: dropped } => items.extend(dropped.ids()),
                inner => items.extend(placed(inner).iter().map(|item| item.id)),
            }
            for id in items {
                wanted.insert(DocId::Ids(
                    container.shelves.index.find(&id.resolved(names)?)?,
                ));
            }
        }
        if container.content == Content::Marks {
            wanted.extend(
                container
                    .shelves
                    .valued
                    .shelves
                    .iter()
                    .map(|shelf| DocId::Values(shelf.number)),
            );
        }
        for id in wanted {
            self.lend(address, id, &mut missing)?;
        }
        missing.stop()
    }

    /// docs/spec/fields/kinds.yaml, Composed
    fn changes<'r>(&mut self, rows: &'r [Edited], names: &[u32]) -> Result<Vec<Change<'r>>, Stop> {
        let mut wanted = Wanted::new();
        let mut changes = Vec::with_capacity(rows.len());
        for edited in rows {
            let spelled =
                chunked::named(&edited.address, names)?.unwrap_or_else(|| edited.address.clone());
            let address = Address::decode(&spelled)?;
            if self.opened(&address, &mut wanted)? {
                for (holder, _) in address.holders() {
                    self.opened(&holder, &mut wanted)?;
                }
            }
            changes.push(Change {
                edited,
                address,
                order: 0,
            });
        }
        wanted.stop()?;
        for change in &mut changes {
            let depth = change
                .edited
                .address
                .iter()
                .filter(|key| key.starts_with('$'))
                .count();
            let content = self
                .containers
                .get(&change.address)
                .ok_or_else(unheld)?
                .content;
            change.order = match (depth, content) {
                (0, Content::Tree) => 0,
                (0, Content::Text | Content::Marks) => 2,
                (0, Content::List | Content::Keyed) => 1,
                (depth, _) => 1 + depth,
            };
        }
        changes.sort_by_key(|change| change.order);
        Ok(changes)
    }
}

impl<'a> Fold<'a> {
    /// docs/spec/fields/kinds.yaml, Composed
    fn mark(&mut self, changes: &[Change<'_>], names: &[u32], judged: Judged) -> Result<(), Error> {
        let Self { loaded, open } = self;
        for change in changes {
            let ops = &change.edited.ops;
            // docs/spec/fields/merge.yaml, Born
            let lays = !ops.is_empty() && !matches!(judged, Judged::Seeded { .. });
            if change.address.housed() {
                open.carried.reached.insert(change.address.clone());
            }
            let mut dropped = Vec::new();
            let mut put = Vec::new();
            for op in ops {
                if let Op::Drop { items } = unwrapped(op) {
                    for id in items.ids() {
                        dropped.push(id.resolved(names)?);
                    }
                }
                for item in placed(unwrapped(op)) {
                    put.push(item.id.resolved(names)?);
                }
            }
            open.dropping(
                loaded.containers.get(&change.address),
                &change.address,
                &dropped,
            );
            for (holder, _) in change.address.holders() {
                if holder.housed() {
                    open.carried.reached.insert(holder.clone());
                }
                if lays {
                    loaded.lay(&holder);
                }
            }
            if lays {
                loaded.lay(&change.address);
                open.put(
                    loaded.containers.get(&change.address),
                    &change.address,
                    &put,
                );
            }
        }
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Bounded
    fn judged(
        &mut self,
        changes: &[Change<'_>],
        names: &[u32],
        text: bool,
    ) -> Result<(bool, i64), Stop> {
        let (mut held, mut added) = (false, 0);
        for change in changes {
            let ops = &change.edited.ops;
            if ops.is_empty() {
                continue;
            }
            let judged = self
                .loaded
                .run(&change.address, &mut |fold| fold.judge(ops, names, text));
            if let Some((found, bytes)) = self.open.lacking.past(judged)? {
                held |= found;
                added += bytes;
            }
        }
        Ok((held, added))
    }

    /// docs/spec/fields/log.yaml, Bounded, Keeps; docs/spec/fields/conflicts.yaml, Framed
    pub(crate) fn apply(
        mut self,
        own: u32,
        rank: Option<Rank>,
        rows: &[Edited],
        judged: Judged,
    ) -> Result<(Ran<'a>, Applied), Stop> {
        let names = [own];
        let mut applied = Applied {
            bytes: self.open.bytes,
            whole: true,
            floored: false,
            rows: Vec::with_capacity(rows.len()),
        };
        if let Judged::Admit { .. } = judged
            && let Some(said) = admit::foreign(rows, own)
        {
            return Ok((Ran::Refused(self, Refused::Foreign(said)), applied));
        }
        let Some(changes) = self.open.lacking.past(self.loaded.changes(rows, &names))? else {
            return Ok((Ran::Open(self), applied));
        };
        self.mark(&changes, &names, judged)?;
        for change in &changes {
            if !change.edited.ops.is_empty() {
                let needed = self
                    .loaded
                    .need(&change.address, &change.edited.ops, &names);
                self.open.lacking.past(needed)?;
            }
        }
        self = match self.checked(&changes, rows, own, judged)? {
            Ok(fold) => fold,
            Err(ran) => return Ok((ran, applied)),
        };
        let text = matches!(self.loaded.kind, Kind::Text);
        let (judging, limit, refusing) = match judged {
            Judged::None | Judged::Adopt { .. } | Judged::Seeded { .. } => (false, None, false),
            Judged::Bytes { limit } => (true, limit, false),
            Judged::Held { limit } | Judged::Admit { limit, .. } => (true, limit, true),
        };
        let held = if judging {
            let (held, added) = self.judged(&changes, &names, text)?;
            applied.bytes += added;
            held
        } else {
            false
        };
        let over = limit.is_some_and(|limit| applied.bytes > limit);
        if let Some(refused) = (held && refusing)
            .then_some(Refused::Held)
            .or_else(|| over.then_some(Refused::Over))
        {
            self.open.lacking.stop()?;
            return Ok((Ran::Refused(self, refused), applied));
        }
        let mut under = Vec::new();
        for change in &changes {
            let ops = &change.edited.ops;
            let mut standing = true;
            for (holder, id) in change.address.holders() {
                let stands = self.loaded.run(&holder, &mut |fold| fold.stands(id));
                standing &= self.open.lacking.past(stands)?.unwrap_or(true);
                self.open.uses.push(holder);
            }
            if !ops.is_empty() {
                self.open.uses.push(change.address.clone());
            }
            applied.whole &= standing;
            if ops.is_empty() || !standing {
                applied.rows.push(Edited {
                    address: change.edited.address.clone(),
                    ops: Vec::new(),
                });
                continue;
            }
            let ran = self.loaded.run(&change.address, &mut |fold| {
                fold.ranked(rank);
                match fold.record(ops, &names)? {
                    None => fold.applied().cloned().ok_or_else(unheld),
                    Some(error) => Err(error),
                }
            });
            let Some(ran) = self.open.lacking.past(ran)? else {
                continue;
            };
            applied.whole &= ran.whole;
            applied.floored |= ran.floored;
            applied.rows.push(Edited {
                address: change.edited.address.clone(),
                ops: ran.ops,
            });
            let ids: Vec<ItemId> = ran.under.iter().map(|(id, _)| *id).collect();
            self.open.dropping(
                self.loaded.containers.get(&change.address),
                &change.address,
                &ids,
            );
            under.extend(ran.under);
        }
        if judging {
            let ops = changes.iter().flat_map(|change| &change.edited.ops);
            applied.bytes -= crate::chunk::fold::kept::unjudged(ops, &names, &under)?;
        }
        self.open.bytes = applied.bytes;
        Ok((Ran::Open(self), applied))
    }
}

impl Fold<'_> {
    /// docs/spec/fields/log.yaml, Paged, Reseeded; docs/spec/fields/kinds.yaml, Composed
    pub(crate) fn settle(self, finish: Option<Finish>) -> Result<Settled, Stop> {
        let Self {
            mut loaded,
            open:
                Open {
                    carried,
                    uses,
                    mut lacking,
                    ..
                },
        } = self;
        let Some(finish) = finish else {
            lacking.stop()?;
            return Ok(loaded.settled(carried, Ended::default()));
        };
        let root = Address::root();
        let left: Vec<Address> = loaded
            .parts
            .keys()
            .chain(&carried.puts)
            .chain([&root])
            .cloned()
            .collect();
        for address in &left {
            lacking.past(loaded.open(address))?;
        }
        for address in &carried.puts {
            loaded.lay(address);
        }
        let mut next = finish.next;
        let mut finished = Vec::new();
        for address in loaded.order(&uses)? {
            let touched = loaded
                .containers
                .get(&address)
                .is_some_and(|container| !container.residue.untouched());
            if touched
                && let Some((counter, each)) =
                    lacking.past(loaded.finish_container(&address, finish.version, next))?
            {
                next = counter;
                finished.push((address, each));
            }
        }
        let next = loaded
            .containers
            .iter()
            .filter(|(at, _)| at.housed())
            .map(|(_, container)| container.shelves.last())
            .fold(next, Inc::max);
        let ended = Ended {
            next,
            gone: loaded.dropped(&carried, &mut lacking)?,
            ..Ended::default()
        };
        let ended = loaded.ended(ended, finished, &mut lacking)?;
        lacking.stop()?;
        Ok(loaded.settled(Carried::default(), ended))
    }
}

impl Loaded<'_> {
    /// docs/spec/fields/log.yaml, Reseeded
    fn order(&self, uses: &[Address]) -> Result<Vec<Address>, Error> {
        let mut seen = BTreeSet::new();
        let mut out: Vec<Address> = uses
            .iter()
            .rev()
            .filter(|address| seen.insert((*address).clone()))
            .cloned()
            .collect();
        out.reverse();
        let fixed = chunked::addresses(self.kind)
            .iter()
            .map(|each| Address::decode(each))
            .collect::<Result<Vec<_>, _>>()?;
        out.extend(
            fixed
                .into_iter()
                .chain(self.containers.keys().cloned())
                .filter(|address| {
                    self.containers.contains_key(address) && seen.insert(address.clone())
                }),
        );
        Ok(out)
    }

    /// docs/spec/fields/kinds.yaml, Composed
    fn dropped(
        &mut self,
        carried: &Carried,
        lacking: &mut Wanted,
    ) -> Result<Vec<(Address, Vec<DocId>)>, Stop> {
        for item in &carried.fallen {
            match self.docs.under(item)? {
                Found::Held(listed) => {
                    for address in &listed {
                        lacking.past(self.open(address))?;
                    }
                }
                Found::Absent => {}
                Found::Unlent => lacking.want(item, Want::Under),
            }
        }
        let due: Vec<Address> = self
            .containers
            .keys()
            .filter(|at| {
                carried.reached.contains(*at)
                    || at.steps().iter().enumerate().any(|(depth, step)| {
                        matches!(step, Step::Item(_))
                            && carried.fallen.contains(&at.prefix(depth + 1))
                    })
            })
            .cloned()
            .collect();
        let mut gone = BTreeMap::new();
        for address in due {
            let mut falls = false;
            for (holder, id) in address.holders() {
                falls = gone.contains_key(&holder) || {
                    let stands = self.run(&holder, &mut |fold| fold.stands(id));
                    !lacking.past(stands)?.unwrap_or(true)
                };
                if falls {
                    break;
                }
            }
            if let Some(container) = falls.then(|| self.containers.remove(&address)).flatten() {
                let stored = match container.stand {
                    Stand::Stored => container.shelves.docs(0),
                    Stand::Unwritten | Stand::Laid => Vec::new(),
                };
                gone.insert(address, stored);
            }
        }
        Ok(gone.into_iter().collect())
    }

    /// docs/spec/fields/log.yaml, Paged; docs/spec/fields/merge.yaml, Born
    fn ended(
        &mut self,
        mut ended: Ended,
        finished: Vec<(Address, Finished)>,
        lacking: &mut Wanted,
    ) -> Result<Ended, Error> {
        for (address, each) in finished {
            let housing = address.housing();
            if let Some(container) = self.containers.get(&address) {
                if container.stand != Stand::Unwritten {
                    let out = each.out.into_iter().map(|id| (address.clone(), id));
                    ended.out.extend(out);
                    let maps = each.maps.iter().map(|map| DocId::Map(map.inc));
                    ended.put.extend(maps.map(|id| (housing.clone(), id)));
                }
                if container.stand == Stand::Stored {
                    let docs = each.docs.iter().map(|&id| (address.clone(), id));
                    ended.put.extend(docs);
                }
                if address.is_root() {
                    ended.entries = each
                        .docs
                        .iter()
                        .filter_map(|id| match container.current.get(id).map(Rc::as_ref) {
                            Some(Doc::Chunk(chunk)) => {
                                let chars = u32::try_from(chunk.text.chars()).unwrap_or(u32::MAX);
                                Some((chunk.inc, chars))
                            }
                            _ => None,
                        })
                        .collect();
                    ended.entries.sort_unstable();
                }
            }
            let maps = each.maps.into_iter().map(|map| (housing.clone(), map));
            ended.maps.extend(maps);
        }
        let laid: Vec<Address> = self
            .containers
            .iter()
            .filter(|(_, container)| container.stand == Stand::Laid)
            .map(|(address, _)| address.clone())
            .collect();
        for address in laid {
            let container = self.containers.get_mut(&address).ok_or_else(unheld)?;
            container.stand = Stand::Stored;
            let fresh = std::mem::take(&mut container.fresh);
            for id in fresh {
                self.lend(&address, id, lacking)?;
                if let Some(container) = self.containers.get_mut(&address)
                    && let Some(doc) = container.lent.get(&id)
                {
                    let doc = Rc::clone(doc);
                    container.current.entry(id).or_insert(doc);
                }
                ended.put.push((address.clone(), id));
            }
        }
        Ok(ended)
    }

    /// docs/engineering/shape.yaml, Engines
    fn settled(self, carried: Carried, ended: Ended) -> Settled {
        let root = self.containers.get(&Address::root());
        let first = root.and_then(|container| container.shelves.router.first());
        let mut held: Vec<(Address, DocId, Rc<Doc>)> = Vec::new();
        let mut listed = Vec::with_capacity(self.containers.len());
        let mut parts: Vec<Part> = self.parts.into_values().collect();
        for (address, container) in self.containers {
            let state = container.shelves.state(container.content);
            held.extend(
                state
                    .into_iter()
                    .map(|(id, doc)| (address.clone(), id, Rc::new(doc))),
            );
            let current = container.current.into_iter();
            held.extend(current.map(|(id, doc)| (address.clone(), id, doc)));
            listed.push((address.clone(), container.stand != Stand::Unwritten));
            if container.stand != Stand::Stored || !container.residue.untouched() {
                parts.push(Part {
                    address,
                    stand: container.stand,
                    residue: container.residue,
                    fresh: container.fresh,
                });
            }
        }
        held.extend(
            ended
                .maps
                .into_iter()
                .map(|(at, map)| (at, DocId::Map(map.inc), Rc::new(Doc::Map(map)))),
        );
        Settled {
            next: ended.next,
            held,
            put: ended.put,
            out: ended.out,
            listed,
            gone: ended.gone,
            first,
            entries: ended.entries,
            work: Work { parts, carried },
        }
    }

    /// docs/spec/fields/log.yaml, Named; docs/spec/principles.yaml, Cost
    fn listed(&mut self, addresses: Vec<Address>, since: i64) -> Result<Vec<Listed>, Stop> {
        let mut wanted = Wanted::new();
        let mut out = Vec::with_capacity(addresses.len());
        for address in addresses {
            if !self.opened(&address, &mut wanted)? {
                continue;
            }
            let container = self.containers.get(&address).ok_or_else(unheld)?;
            let due = container.shelves.docs(since);
            for &id in &due {
                self.lend(&address, id, &mut wanted)?;
            }
            let container = self.containers.get(&address).ok_or_else(unheld)?;
            let docs = due.iter().filter_map(|id| {
                let doc = container
                    .current
                    .get(id)
                    .or_else(|| container.lent.get(id))?;
                Some((*id, Rc::clone(doc)))
            });
            let routed = container.shelves.router.entries().iter();
            out.push(Listed {
                state: container.shelves.state(container.content),
                docs: docs.collect(),
                routed: routed.map(|entry| entry.inc).collect(),
                address,
            });
        }
        wanted.stop()?;
        Ok(out)
    }

    /// docs/spec/principles.yaml, Cost; docs/spec/fields/kinds.yaml, Composed
    fn fill(
        &mut self,
        address: &Address,
        filled: &mut Vec<Address>,
        wanted: &mut Wanted,
    ) -> Result<(), Error> {
        if !self.opened(address, wanted)? {
            return Ok(());
        }
        filled.push(address.clone());
        let container = self.containers.get(address).ok_or_else(unheld)?;
        let whole = container.shelves.docs(-1);
        for id in whole {
            self.lend(address, id, wanted)?;
        }
        let container = self.containers.get(address).ok_or_else(unheld)?;
        let paths = container.contained();
        if paths.is_empty() {
            return Ok(());
        }
        let mut chunks = Vec::new();
        for entry in container.shelves.router.entries() {
            match container.doc(DocId::Chunk(entry.inc)) {
                Some(Doc::Chunk(chunk)) => chunks.push(chunk),
                _ => return Ok(()),
            }
        }
        let items: Vec<ItemId> = match container.content {
            Content::List => list::render(&chunks).iter().map(|item| item.id).collect(),
            Content::Tree => {
                let mut ids = Vec::new();
                for shelf in container.shelves.index.shelves() {
                    match container.doc(DocId::Ids(shelf.number)) {
                        Some(Doc::Ids(held)) => ids.push(held),
                        _ => return Ok(()),
                    }
                }
                tree::render(&chunks, &ids)?
                    .iter()
                    .map(|node| node.item.id)
                    .collect()
            }
            Content::Text | Content::Marks | Content::Keyed => Vec::new(),
        };
        for id in items {
            for path in &paths {
                let mut steps = vec![Step::Item(id)];
                steps.extend(path.iter().cloned().map(Step::Key));
                self.fill(&address.joined(&steps), filled, wanted)?;
            }
        }
        Ok(())
    }

    /// docs/spec/principles.yaml, Cost
    fn whole(&mut self) -> Result<Vec<Address>, Stop> {
        let mut filled = Vec::new();
        let mut wanted = Wanted::new();
        for each in chunked::addresses(self.kind) {
            self.fill(&Address::decode(&each)?, &mut filled, &mut wanted)?;
        }
        wanted.stop()?;
        Ok(filled)
    }

    /// docs/spec/fields/kinds.yaml, Composed
    fn shown<T>(
        &self,
        filled: &[Address],
        work: &mut dyn FnMut(&Shown<'_>) -> Result<T, Error>,
    ) -> Result<T, Error> {
        type Held<'h> = (
            Vec<String>,
            &'h Router,
            &'h Maps,
            Vec<&'h Chunk>,
            Vec<&'h Ids>,
            Vec<&'h Slots>,
            Vec<&'h Values>,
        );
        let empty = Maps::default();
        let mut held: Vec<Held<'_>> = Vec::with_capacity(filled.len());
        for address in filled {
            let container = self.containers.get(address).ok_or_else(unheld)?;
            let maps = self
                .maps
                .get(&address.housing())
                .map_or(&empty, |mapped| &mapped.maps);
            let (mut chunks, mut ids, mut slots, mut values) =
                (Vec::new(), Vec::new(), Vec::new(), Vec::new());
            for id in container.shelves.docs(-1) {
                match container.doc(id) {
                    Some(Doc::Chunk(chunk)) => chunks.push(chunk),
                    Some(Doc::Ids(each)) => ids.push(each),
                    Some(Doc::Slots(each)) => slots.push(each),
                    Some(Doc::Values(each)) => values.push(each),
                    _ => return Err(unlent()),
                }
            }
            held.push((
                address.spelled(),
                &container.shelves.router,
                maps,
                chunks,
                ids,
                slots,
                values,
            ));
        }
        let shown = Shown {
            views: held
                .iter()
                .map(|(at, router, maps, chunks, ids, slots, values)| {
                    (
                        at.clone(),
                        View {
                            router,
                            maps,
                            chunks,
                            ids,
                            slots,
                            values,
                        },
                    )
                })
                .collect(),
            floor: self.floor,
        };
        work(&shown)
    }

    /// docs/spec/fields/kinds.yaml, Unwritten
    pub(crate) fn render(&mut self) -> Result<Value, Stop> {
        let filled = self.whole()?;
        let kind = self.kind;
        Ok(self.shown(&filled, &mut |shown| chunked::render(kind, shown))?)
    }
}
