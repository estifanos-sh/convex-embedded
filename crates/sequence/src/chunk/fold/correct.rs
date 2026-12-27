//! docs/spec/fields/kinds.yaml, Diff

use std::cell::Cell;

use value::Value;

use super::{Edited, Inner, View, Views, identity, joined, kind_at, ops_of, text_diff};
use crate::chunk::Chosen;
use crate::chunk::bits::Bits;
use crate::chunk::codec::Chunk;
use crate::chunk::items::{Ids, Item, ItemId};
use crate::chunk::key::{Author, Inc, Tie};
use crate::chunk::keyed::Slots;
use crate::chunk::list;
use crate::chunk::map::Maps;
use crate::chunk::mint::Hand;
use crate::chunk::op::Op;
use crate::chunk::router::Router;
use crate::chunk::text::Span;
use crate::chunk::tree::{self, Standings, Under};
use crate::chunk::values::Values;
use crate::error::Error;
use crate::schema::Kind;
use crate::windows::Window;

pub(crate) struct Base {
    pub(crate) router: Router,
    pub(crate) maps: Maps,
}

#[derive(Default)]
pub(crate) struct Documents {
    pub(crate) chunks: Vec<Chunk>,
    pub(crate) ids: Vec<Ids>,
    pub(crate) slots: Vec<Slots>,
    pub(crate) values: Vec<Values>,
}

struct Lent<'a> {
    base: &'a Base,
    chunks: Vec<&'a Chunk>,
    ids: Vec<&'a Ids>,
    slots: Vec<&'a Slots>,
    values: Vec<&'a Values>,
}

impl<'a> Lent<'a> {
    fn new(base: &'a Base, documents: &'a Documents) -> Self {
        Self {
            base,
            chunks: documents.chunks.iter().collect(),
            ids: documents.ids.iter().collect(),
            slots: documents.slots.iter().collect(),
            values: documents.values.iter().collect(),
        }
    }

    fn view(&self) -> View<'_> {
        View {
            router: &self.base.router,
            maps: &self.base.maps,
            chunks: &self.chunks,
            ids: &self.ids,
            slots: &self.slots,
            values: &self.values,
        }
    }
}

pub(crate) struct Node {
    pub(crate) key: Span,
    pub(crate) item: Item,
    pub(crate) parent: Option<ItemId>,
}

/// docs/spec/fields/kinds.yaml, Diff
struct Reduced<'a> {
    nodes: &'a [Node],
    at: Chosen<ItemId, usize>,
}

impl<'a> Reduced<'a> {
    fn new(nodes: &'a [Node]) -> Self {
        let at = nodes
            .iter()
            .enumerate()
            .map(|(at, node)| (node.item.id, at))
            .collect();
        Self { nodes, at }
    }
}

impl<'a> Standings<'a> for Reduced<'a> {
    type Entry = usize;

    fn len(&self) -> usize {
        self.nodes.len()
    }

    fn find(&self, id: &ItemId) -> Option<usize> {
        self.at.get(id).copied()
    }

    fn index(entry: usize) -> usize {
        entry
    }

    fn stands(&mut self, entry: usize) -> Option<(u32, &'a Item)> {
        let node = self.nodes.get(entry)?;
        Some((u32::try_from(entry).ok()?, &node.item))
    }

    fn sits(&self, entry: usize, under: Under) -> bool {
        let Some(node) = self.nodes.get(entry) else {
            return false;
        };
        match under {
            Under::Root => node.parent.is_none(),
            Under::Held(id) => node.parent == Some(id),
            Under::New => false,
        }
    }

    fn stays(&self, node: &Value, under: Under) -> Option<u32> {
        let entry = self.find(&tree::named(node)?)?;
        self.sits(entry, under)
            .then(|| u32::try_from(entry).ok())
            .flatten()
    }

    fn key(&self, place: u32) -> Option<Span> {
        let node = self.nodes.get(usize::try_from(place).ok()?)?;
        Some(node.key.clone())
    }

    fn drops(&self, marked: &Bits, ops: &mut Vec<Op>) {
        let gone: Vec<ItemId> = self
            .nodes
            .iter()
            .enumerate()
            .filter(|(entry, node)| {
                !marked.get(*entry)
                    && node
                        .parent
                        .is_none_or(|parent| self.find(&parent).is_some_and(|at| marked.get(at)))
            })
            .map(|(_, node)| node.item.id)
            .collect();
        ops.extend(Op::drops(&gone));
    }
}

pub(crate) enum Take {
    Whole(Documents),
    Items(Documents, usize, usize),
    Written(Documents, Value, Option<Vec<Window>>),
    Stood(Vec<Node>),
}

pub(crate) struct Part {
    pub(crate) address: Vec<String>,
    pub(crate) written: Value,
    pub(crate) base: Option<Base>,
    pub(crate) takes: Vec<Take>,
}

/// docs/spec/fields/kinds.yaml, Values
pub(crate) fn standing(
    chunks: &[Chunk],
    vertices: Vec<(Span, ItemId, Value, Option<ItemId>)>,
) -> Result<Take, Error> {
    let chunks: Vec<&Chunk> = chunks.iter().collect();
    let entries: Chosen<ItemId, _> = list::forward(&chunks, 0)
        .map(|(_, item)| (item.id, &item.keyed))
        .collect();
    let mut nodes = Vec::with_capacity(vertices.len());
    for (key, held, value, parent) in vertices {
        let mut item = Item::new(held, value);
        item.keyed.clone_from(
            entries
                .get(&held)
                .copied()
                .ok_or_else(|| Error::mismatch("a standing node its chunks lack"))?,
        );
        nodes.push(Node { key, item, parent });
    }
    Ok(Take::Stood(nodes))
}

fn array(written: &Value) -> Result<&[Value], Error> {
    match written {
        Value::Array(items) => Ok(items),
        _ => Err(Error::invalid("a list's value is an array")),
    }
}

/// docs/spec/fields/kinds.yaml, Diff, Composed
pub(crate) type Viewed = (Vec<String>, Option<(Base, Documents)>);

/// docs/spec/fields/kinds.yaml, Diff, Composed
pub(crate) fn edits(
    kind: &Kind,
    parts: &[Part],
    views: &[Viewed],
    (author, counter, born): ((Author, Tie), &mut i64, bool),
    (nested, floor): (bool, Inc),
) -> Result<Vec<Edited>, Error> {
    let lent: Vec<_> = views
        .iter()
        .map(|(address, held)| {
            (
                address,
                held.as_ref()
                    .map(|(base, documents)| Lent::new(base, documents)),
            )
        })
        .collect();
    let mut views = Addressed(Chosen::default(), floor);
    for (address, lent) in &lent {
        match lent {
            Some(lent) => {
                views.0.insert(address.as_slice(), Some(lent.view()));
            }
            None => {
                views.0.entry(address.as_slice()).or_insert(None);
            }
        }
    }
    let mut edited = Vec::new();
    for part in parts {
        part.edit(kind, (author, counter, born), nested, &views, &mut edited)?;
    }
    Ok(edited)
}

/// docs/spec/principles.yaml, Cost
struct Addressed<'a>(Chosen<&'a [String], Option<View<'a>>>, Inc);

impl Views for Addressed<'_> {
    fn floor(&self) -> Inc {
        self.1
    }

    fn unmoved(&self, address: &[String]) -> bool {
        matches!(self.0.get(address), Some(None))
    }

    fn view(&self, address: &[String]) -> Result<View<'_>, Error> {
        self.0
            .get(address)
            .copied()
            .flatten()
            .ok_or_else(|| Error::mismatch("a container its views do not hold"))
    }
}

impl Part {
    fn edit(
        &self,
        kind: &Kind,
        (author, counter, born): ((Author, Tie), &mut i64, bool),
        nested: bool,
        views: &dyn Views,
        out: &mut Vec<Edited>,
    ) -> Result<(), Error> {
        let inner = kind_at(kind, &self.address)?;
        // docs/spec/fields/merge.yaml, Born
        let next = Cell::new(0);
        let hand = if born && self.address.iter().any(|key| key.starts_with('$')) {
            Hand::Born(&next)
        } else {
            Hand::Writer(author.1)
        };
        let author = (author.0, hand);
        let mut news = Vec::new();
        let mut ops = Vec::new();
        for (base, take) in self
            .base
            .iter()
            .flat_map(|base| self.takes.iter().map(move |take| (base, take)))
        {
            match take {
                Take::Whole(documents) => ops.extend(ops_of(
                    inner,
                    &Lent::new(base, documents).view(),
                    &self.written,
                    (author, &mut *counter, born),
                    &mut news,
                )?),
                Take::Items(documents, from, to) => {
                    let Kind::List(item) = inner else {
                        return Err(Error::mismatch("a window of items outside a list"));
                    };
                    let items = array(&self.written)?
                        .get(*from..*to)
                        .ok_or_else(|| Error::mismatch("a window past its list"))?;
                    let lent = Lent::new(base, documents);
                    ops.extend(list::diff(
                        &lent.chunks,
                        items,
                        (identity(item)?, item),
                        author,
                        &mut *counter,
                        &base.router,
                        (born, &mut news),
                    )?);
                }
                Take::Written(documents, written, cut) => {
                    let lent = Lent::new(base, documents);
                    let view = lent.view();
                    match (cut, written) {
                        (Some(cut), Value::String(text)) => ops.extend(
                            text_diff(
                                &joined(&view),
                                (text, Some(cut.clone())),
                                author,
                                &mut *counter,
                                view.router,
                            )?
                            .0,
                        ),
                        _ => ops.extend(ops_of(
                            inner,
                            &view,
                            written,
                            (author, &mut *counter, born),
                            &mut Vec::new(),
                        )?),
                    }
                }
                Take::Stood(nodes) => {
                    let Kind::Tree(item) = inner else {
                        return Err(Error::mismatch("standing nodes outside a tree"));
                    };
                    ops.extend(tree::diff_over(
                        Reduced::new(nodes),
                        &base.router,
                        (array(&self.written)?, item),
                        (author, born),
                        (&mut *counter, &mut news),
                    )?);
                }
            }
        }
        if !ops.is_empty() {
            out.push(Edited {
                address: self.address.clone(),
                ops,
            });
        }
        if nested
            && let Kind::List(item) | Kind::Tree(item) = inner
            && let Value::Array(written) = &self.written
        {
            Inner::new(item, &self.address).diff(
                written,
                &news,
                views,
                (author, counter, born),
                out,
            )?;
        }
        Ok(())
    }
}
