use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::chunk::Chosen;
use value::{Object, Reader, Value, Writer as Bytes};

use crate::codec::Writers;
use crate::error::Error;
use crate::id::{Id, Writer};
use crate::op::{Path, Step};
use crate::schema::Kind;
use crate::values::Values;

use super::Work;
use super::keyed::{Count, Entry, Map, Register, Set};
use super::list::{List, Move, Overlay};
use super::reach::Reach;
use super::row::{Form, Frontier, Op, Row};
use super::rows::{Dot, Lens, NONE, Rows, Seen};
use super::text::{Holds, Text};

mod admit;
mod land;
mod put;
mod seat;
mod wait;
mod write;

pub(super) enum Container {
    Text(Box<Text>),
    List(Box<List>),
    Map(Map),
    Set(Set),
    Count(Count),
    Cell(Register),
}

impl Container {
    /// docs/spec/fields/kinds.yaml, Unwritten
    pub(super) fn reached(&self, rows: &Rows, seen: &Seen, work: &mut Work) -> bool {
        if seen.whole() {
            return true;
        }
        match self {
            Self::Text(text) => text.reached(rows, seen, work),
            Self::List(list) => list.reached(rows, seen, work),
            Self::Map(map) => map.reached(rows, seen, work),
            Self::Set(set) => set.reached(rows, seen, work),
            Self::Count(count) => count.reached(rows, seen, work),
            Self::Cell(register) => register.best(rows, seen, work).is_some(),
        }
    }

    /// docs/spec/fields/kinds.yaml, Unwritten
    pub(super) fn renders(
        containers: &BTreeMap<Path, Self>,
        (rows, seen): (&Rows, &Seen),
        path: &[Step],
        kind: Option<&Kind>,
        work: &mut Work,
    ) -> bool {
        if containers
            .get(path)
            .is_some_and(|held| held.reached(rows, seen, work))
        {
            return true;
        }
        let Some(Kind::Map(fields)) = kind else {
            return false;
        };
        fields.iter().any(|(key, nested)| {
            Self::renders(
                containers,
                (rows, seen),
                &Step::child(path, Step::Key(key.clone())),
                Some(nested),
                work,
            )
        })
    }
}

enum Slot {
    Key(String),
    Member(Vec<u8>),
    Cell,
}

enum Lifted {
    Entries(Path, Slot, Vec<Entry>),
    Counts(Path, Vec<(u32, u32, i64)>),
    Moves(Path, Vec<Move>, Vec<Id>),
}

#[derive(Clone, Copy)]
enum Admit<'a> {
    Apply,
    Hold,
    Restore(&'a Writer),
}

type Standing = (u64, u32, u64);

type Seat = (u64, u32, u64, u32);

type Spelled = fn(&Text, (&Rows, &Holds<'_>), &mut Bytes, &mut Writers) -> Result<(), Error>;

struct Carry<'a> {
    path: &'a Path,
    first: Id,
    last: u64,
    was: Option<Id>,
    moved: bool,
    now: Option<Id>,
    impure: bool,
}

struct Held {
    authored: bool,
    stamp: u64,
    order: u64,
    frontier: Frontier,
    ops: Arc<[Op]>,
    at: Option<u32>,
}

/// docs/spec/fields/merge.yaml, Fold
pub struct Fold {
    kind: Kind,
    level: usize,
    rows: Rows,
    containers: BTreeMap<Path, Container>,
    held: BTreeMap<Dot, Held>,
    named: BTreeSet<(Id, u32, u64, u32, bool)>,
    knowers: BTreeSet<(u32, u64, u32, u64)>,
    out: BTreeSet<Dot>,
    /// The rows in the fold a row out of it can hold out: never an authored one.
    liable: BTreeSet<Dot>,
    reach: Reach,
    lenses: Vec<Lens>,
    order: u64,
    pub work: Work,
}

struct Render<'a> {
    rows: &'a Rows,
    holds: &'a Holds<'a>,
    containers: &'a BTreeMap<Path, Container>,
    seen: &'a Seen,
    work: &'a mut Work,
    bound: usize,
}

/// What a held row's op at an index holds, beside the frontier the row was written against.
fn holding<'a: 'r, 'r>(
    rows: &'a Rows,
    held: &'a BTreeMap<Dot, Held>,
) -> impl Fn(u32, u32) -> Option<(&'r Frontier, &'r Form)> + 'a {
    move |row, index| {
        let meta = rows.metas.get(row as usize)?;
        let by = held.get(&(meta.writer, meta.counter))?;
        Some((&by.frontier, &by.ops.get(index as usize)?.form))
    }
}

fn ordinal(at: usize) -> u32 {
    u32::try_from(at).unwrap_or(NONE)
}

impl Fold {
    /// docs/spec/runtime/limits/fields.yaml, Depth: the level of a value at a document's top key,
    /// under its object at level 1.
    pub const TOP: usize = 2;

    #[must_use]
    pub fn new(kind: Kind, level: usize) -> Self {
        Self {
            kind,
            level,
            rows: Rows::default(),
            containers: BTreeMap::new(),
            held: BTreeMap::new(),
            named: BTreeSet::new(),
            knowers: BTreeSet::new(),
            out: BTreeSet::new(),
            liable: BTreeSet::new(),
            reach: Reach::default(),
            lenses: Vec::new(),
            order: 0,
            work: Work::default(),
        }
    }

    /// docs/spec/fields/merge.yaml, Seed
    pub fn encode(&self) -> Result<Vec<u8>, Error> {
        self.spell(|text, (rows, holds), out, ids| text.encode(rows, holds, out, ids))
    }

    /// Round 3's seed (live text and value marks alone), the merge race's control arm.
    #[cfg(feature = "counters")]
    pub fn encode_plain(&self) -> Result<Vec<u8>, Error> {
        self.spell(|text, (rows, holds), out, ids| {
            text.encode_plain(rows, holds, out, ids);
            Ok(())
        })
    }

    #[cfg(feature = "counters")]
    pub fn decode_plain(kind: Kind, level: usize, bytes: &[u8]) -> Result<Self, Error> {
        Self::load(kind, level, bytes, Text::decode_plain)
    }

    fn spell(&self, spelled: Spelled) -> Result<Vec<u8>, Error> {
        if !self.held.is_empty() {
            return Err(Error::mismatch("a snapshot of a pending row"));
        }
        let mut out = Bytes::new();
        let mut ids = Writers::default();
        let holds = holding(&self.rows, &self.held);
        self.rows.encode(&mut out, &mut ids, !self.viewed());
        let kept: Vec<_> = self
            .containers
            .iter()
            .filter(|(path, _)| !self.under(path, List::retired))
            .collect();
        out.count(kept.len());
        for (path, container) in kept {
            Step::write(path, &mut out, &mut ids);
            match container {
                Container::Text(text) => spelled(text, (&self.rows, &holds), &mut out, &mut ids)?,
                Container::List(list) => list.encode(&mut out, &mut ids),
                Container::Map(map) => {
                    let kind = Kind::at(&self.kind, path);
                    map.encode(&mut out, &|key| {
                        kind.and_then(|kind| kind.field(key)).is_some()
                    });
                }
                Container::Set(set) => set.encode(&mut out),
                Container::Count(count) => count.encode(&mut out),
                Container::Cell(register) => register.encode(&mut out),
            }
        }
        Ok(out.finish())
    }

    pub fn decode(kind: Kind, level: usize, bytes: &[u8]) -> Result<Self, Error> {
        Self::load(kind, level, bytes, Text::decode)
    }

    fn load(
        kind: Kind,
        level: usize,
        bytes: &[u8],
        loaded: fn(&mut Rows, &mut Reader<'_>, &mut Writers) -> Result<Text, Error>,
    ) -> Result<Self, Error> {
        let mut reader = Reader::new(bytes);
        let mut ids = Writers::default();
        let mut rows = Rows::decode(
            &mut reader,
            &mut ids,
            !matches!(kind, Kind::Text | Kind::Rich),
        )?;
        let mut containers = BTreeMap::new();
        for _ in 0..reader.count()? {
            let path = Step::read(&mut reader, &mut ids)?;
            let container = match Kind::at(&kind, &path) {
                Some(Kind::Text | Kind::Rich) => {
                    Container::Text(Box::new(loaded(&mut rows, &mut reader, &mut ids)?))
                }
                Some(Kind::List(_)) => {
                    Container::List(Box::new(List::decode(&mut reader, &mut ids, false)?))
                }
                Some(Kind::Tree(_)) => {
                    Container::List(Box::new(List::decode(&mut reader, &mut ids, true)?))
                }
                Some(Kind::Set) => Container::Set(Set::decode(&mut reader)?),
                Some(Kind::Count) => Container::Count(Count::decode(&mut reader)?),
                Some(Kind::Cell) => Container::Cell(Register::decode(&mut reader)?),
                Some(_) => Container::Map(Map::decode(&mut reader)?),
                None => return Err(Error::mismatch("a path the schema does not declare")),
            };
            containers.insert(path, container);
        }
        reader.finish()?;
        Ok(Self {
            rows,
            containers,
            ..Self::new(kind, level)
        })
    }

    /// docs/spec/fields/merge.yaml, Seed
    const fn viewed(&self) -> bool {
        matches!(self.kind, Kind::Text | Kind::Rich)
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn beneath_floor() -> Error {
        Error::mismatch("a frontier or stamp below its snapshot's floor")
    }

    #[must_use]
    pub fn holds(&self, writer: &Writer, counter: u64) -> bool {
        self.rows.find(writer, counter).is_some() || self.rows.floored(writer, counter)
    }

    #[must_use]
    pub fn items(&self) -> usize {
        self.containers
            .values()
            .map(|container| match container {
                Container::Text(text) => text.pos.len(),
                Container::List(list) => list.len(),
                _ => 0,
            })
            .sum()
    }

    /// docs/spec/fields/ids.yaml, Mismatch
    pub fn apply(&mut self, row: &Row) -> Result<(), Error> {
        self.admit(row, Admit::Apply)
    }

    pub fn hold(&mut self, row: &Row) -> Result<(), Error> {
        self.admit(row, Admit::Hold)
    }

    /// docs/spec/fields/merge.yaml, Replaced: holds `row` as `reader` held it before it reopened,
    /// out of the fold while what it names is gone, until that returns or its answer arrives.
    pub fn restore(&mut self, row: &Row, reader: &Writer) -> Result<(), Error> {
        self.admit(row, Admit::Restore(reader))
    }

    /// docs/spec/fields/merge.yaml, Replaced: folds each row `restore` held out, in the order it
    /// was held, once every row it stands on is restored.
    pub fn refold(&mut self) -> Result<(), Error> {
        let mut out: Vec<(u64, Dot)> = self
            .held
            .iter()
            .filter(|(_, held)| held.at.is_none())
            .map(|(dot, held)| (held.order, *dot))
            .collect();
        out.sort_unstable();
        let mut jobs = BTreeSet::new();
        let mut failed = None;
        for (_, dot) in out {
            if self.held.get(&dot).is_some_and(|held| held.at.is_none())
                && let Err(error) = self.rehold(dot, &mut jobs)
            {
                failed.get_or_insert(error);
            }
        }
        while let Some(key) = jobs.pop_first() {
            let dot = (key.1, key.2);
            if self.held.get(&dot).is_some_and(|held| held.at.is_none())
                && let Err(error) = self.rehold(dot, &mut jobs)
            {
                failed.get_or_insert(error);
            }
        }
        failed.map_or(Ok(()), Err)
    }
}

impl Render<'_> {
    /// docs/spec/fields/kinds.yaml, Unwritten
    fn container(
        &mut self,
        kind: &Kind,
        path: &mut Path,
        depth: usize,
    ) -> Result<(Option<Value>, bool), Error> {
        if depth > self.bound {
            return Err(Fold::deep());
        }
        let containers = self.containers;
        let held = containers.get(path.as_slice());
        let field = matches!(path.last(), Some(Step::Key(_)));
        let (rows, seen) = (self.rows, self.seen);
        let reached = |work: &mut Work| held.is_some_and(|held| held.reached(rows, seen, work));
        if field && !matches!(kind, Kind::Map(_)) && !reached(self.work) {
            return Ok((None, false));
        }
        let value = match kind {
            Kind::Text | Kind::Rich => {
                let rich = matches!(kind, Kind::Rich);
                match held {
                    Some(Container::Text(text)) => {
                        text.value((self.rows, self.holds), self.seen, rich, self.work)
                    }
                    _ => Text::new().value((self.rows, self.holds), self.seen, rich, self.work),
                }
            }
            Kind::Count => Value::Float64(match held {
                Some(Container::Count(count)) => count.value(self.rows, self.seen, self.work),
                _ => 0.0,
            }),
            Kind::Cell => {
                let value = match held {
                    Some(Container::Cell(register)) => {
                        register.value(self.rows, self.seen, self.work)
                    }
                    _ => None,
                };
                match value {
                    Some(value) => value.clone(),
                    None if path.is_empty() => Value::Null,
                    None => return Ok((None, true)),
                }
            }
            Kind::Set => Value::Array(match held {
                Some(Container::Set(set)) => set.members(self.rows, self.seen, self.work),
                _ => Vec::new(),
            }),
            Kind::Map(fields) => {
                let mut out = Object::new();
                if let Some(Container::Map(map)) = held {
                    map.plain(self.rows, self.seen, self.work, &mut out);
                }
                let mut nested_reached = false;
                for (name, nested) in fields {
                    path.push(Step::Key(name.clone()));
                    let rendered = self.container(nested, path, depth + 1);
                    path.pop();
                    let (value, reached) = rendered?;
                    nested_reached |= reached;
                    if let Some(value) = value {
                        out.insert(name.as_str(), value);
                    }
                }
                if field && out.is_empty() && !nested_reached && !reached(self.work) {
                    return Ok((None, false));
                }
                Value::Object(out)
            }
            Kind::List(each) | Kind::Tree(each) => match held {
                Some(Container::List(list)) => {
                    let overlay = list.overlay(self.rows, self.seen, self.work);
                    let mut memo = Chosen::default();
                    let mut out = Vec::new();
                    self.items(list, each, (&overlay, &mut memo), path, depth + 1, &mut out)?;
                    Value::Array(out)
                }
                _ => Value::Array(Vec::new()),
            },
            Kind::Value => Value::Null,
        };
        Ok(((!self.omitted(kind, path, &value)).then_some(value), true))
    }

    /// docs/spec/fields/kinds.yaml, Omitted; docs/spec/fields/log.yaml, Removed
    fn omitted(&mut self, kind: &Kind, path: &[Step], value: &Value) -> bool {
        let register = match path.split_last() {
            None => match self.containers.get(Step::presence().as_slice()) {
                Some(Container::Cell(presence)) => Some(presence),
                _ => None,
            },
            Some((Step::Key(key), parent)) => match self.containers.get(parent) {
                Some(Container::Map(map)) => map.0.get(key),
                _ => None,
            },
            Some(_) => None,
        };
        register
            .and_then(|held| held.best(self.rows, self.seen, self.work))
            .is_some_and(|entry| entry.value.is_none())
            && kind
                .empty()
                .is_some_and(|empty| Values::same(value, &empty))
    }

    /// A list's items at a view into `out`, a tree's in pre-order, each node but a root naming its
    /// `parent`. The walk keeps its own stack, so a tree's height is no depth of the call stack.
    fn items(
        &mut self,
        list: &List,
        each: &Kind,
        (overlay, memo): (&Overlay, &mut Chosen<Id, bool>),
        path: &mut Path,
        depth: usize,
        out: &mut Vec<Value>,
    ) -> Result<(), Error> {
        if depth > self.bound {
            return Err(Fold::deep());
        }
        let mut stack: Vec<(Option<Id>, Id)> = Vec::new();
        let mut parent = None;
        loop {
            let at = stack.len();
            list.rendered(
                self.rows,
                self.seen,
                overlay,
                parent.as_ref(),
                memo,
                self.work,
                &mut |item| {
                    stack.push((parent, *item));
                    true
                },
            );
            if let Some(placed) = stack.get_mut(at..) {
                placed.reverse();
            }
            let Some((above, id)) = stack.pop() else {
                return Ok(());
            };
            let mut value = self.item(list, each, path, id, depth)?;
            if let (Some(above), Value::Object(fields)) = (above, &mut value) {
                fields.insert("parent", Value::String(above.text()));
            }
            out.push(value);
            parent = list.tree.then_some(id);
            if !list.tree {
                while let Some((_, id)) = stack.pop() {
                    out.push(self.item(list, each, path, id, depth)?);
                }
                return Ok(());
            }
        }
    }

    fn item(
        &mut self,
        list: &List,
        each: &Kind,
        path: &mut Path,
        id: Id,
        depth: usize,
    ) -> Result<Value, Error> {
        if matches!(each, Kind::Value) {
            return Ok(list
                .items
                .get(&id)
                .and_then(|item| item.value.clone())
                .unwrap_or(Value::Null));
        }
        path.push(Step::Item(id));
        let value = self.container(each, path, depth + 1);
        path.pop();
        let mut value = value?.0.unwrap_or(Value::Null);
        if let Value::Object(fields) = &mut value {
            fields.insert("_id", Value::String(id.text()));
        }
        Ok(value)
    }
}
