use std::borrow::Cow;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::BTreeMap;

use crate::chunk::Chosen;
use rustc_hash::FxHashMap;
use value::{Object, Value};

use crate::diff::{Base, Prose};
use crate::error::Error;
use crate::id::Id;
use crate::leaf::{Leaf, Set};
use crate::marks::Rendered;
use crate::op::{Path, Step};
use crate::schema::Kind;
use crate::values::Values;

use super::Work;
use super::field::Container;
use super::list::Overlay;
use super::rows::{Rows, Seen};
use super::text::{Holds, Text};

struct Shown<'a> {
    text: &'a Text,
    rows: &'a Rows,
    holds: &'a Holds<'a>,
    seen: &'a Seen,
    rich: bool,
    scalars: OnceCell<usize>,
    read: Cell<u64>,
}

impl Prose for Shown<'_> {
    fn scalars(&self) -> usize {
        *self
            .scalars
            .get_or_init(|| self.text.visibles(self.rows, self.seen, &self.read))
    }

    fn ahead(&self) -> Box<dyn Iterator<Item = char> + '_> {
        Box::new(self.text.ahead(self.rows, self.seen, &self.read))
    }

    fn behind(&self) -> Box<dyn Iterator<Item = char> + '_> {
        Box::new(self.text.behind(self.rows, self.seen, &self.read))
    }

    fn marks(&self) -> Result<Vec<Rendered>, Error> {
        if !self.rich {
            return Ok(Vec::new());
        }
        let mut work = Work::default();
        let marks = self.text.rendered(
            (self.rows, self.holds),
            self.seen,
            true,
            &mut work,
            &mut |_| {},
        );
        self.read.set(self.read.get() + work.rendered);
        Ok(marks)
    }

    /// A fold's mark names its first and last scalars, never covers.
    fn pieces(&self, _: u64, _: u64, _: &mut dyn FnMut(Id, u32)) {}
}

/// docs/spec/fields/merge.yaml, Filter, Positioned: the fold at a frontier, read through its
/// writer's lens where the frontier excludes rows, so a list's places are the lens's and no read
/// walks the rows it excludes. Where the document's value at that frontier is given
/// (docs/spec/fields/log.yaml, Unrendered), a keyed value is read off it and a container it
/// shows as written is the same, so the backlog a keyed container holds is never walked.
pub(super) struct View<'a> {
    kind: &'a Kind,
    rows: &'a Rows,
    holds: &'a Holds<'a>,
    containers: &'a BTreeMap<Path, Container>,
    seen: &'a Seen,
    lens: Option<usize>,
    shown: Option<&'a Value>,
    work: RefCell<&'a mut Work>,
    texts: BTreeMap<&'a [Step], OnceCell<Shown<'a>>>,
    items: RefCell<BTreeMap<Path, FxHashMap<String, &'a Value>>>,
}

impl<'a> View<'a> {
    pub(super) fn new(
        kind: &'a Kind,
        (rows, holds): (&'a Rows, &'a Holds<'a>),
        containers: &'a BTreeMap<Path, Container>,
        (seen, lens, shown): (&'a Seen, Option<usize>, Option<&'a Value>),
        work: &'a mut Work,
    ) -> Self {
        let mut texts = BTreeMap::new();
        for (path, container) in containers {
            if let Container::Text(_) = container {
                texts.insert(path.as_slice(), OnceCell::new());
            }
        }
        Self {
            kind,
            rows,
            holds,
            containers,
            seen,
            lens,
            shown,
            work: RefCell::new(work),
            texts,
            items: RefCell::new(BTreeMap::new()),
        }
    }

    fn renders(&self, path: &[Step], kind: Option<&Kind>, work: &mut Work) -> bool {
        Container::renders(self.containers, (self.rows, self.seen), path, kind, work)
    }

    /// The document's value at `path`, none where it shows none or no document value is given.
    /// A list's items are found by their `_id`, each list indexed once.
    fn plain(&self, path: &[Step]) -> Option<&'a Value> {
        let mut at = self.shown?;
        for (depth, step) in path.iter().enumerate() {
            let next = match step {
                Step::Key(key) => Values::get(at, key),
                Step::Item(id) => {
                    let mut items = self.items.borrow_mut();
                    let index = items.entry(path[..depth].to_vec()).or_insert_with(|| {
                        Values::items(at)
                            .iter()
                            .filter_map(|item| match Values::get(item, "_id") {
                                Some(Value::String(named)) => Some((named.clone(), item)),
                                _ => None,
                            })
                            .collect()
                    });
                    index.get(&id.text()).copied()
                }
            };
            at = next?;
        }
        Some(at)
    }
}

impl Drop for View<'_> {
    fn drop(&mut self) {
        let read: u64 = self
            .texts
            .values()
            .filter_map(OnceCell::get)
            .map(|shown| shown.read.get())
            .sum();
        self.work.get_mut().rendered += read;
    }
}

impl Base for View<'_> {
    fn kind(&self) -> &Kind {
        self.kind
    }

    fn text(&self, path: &[Step]) -> Option<&dyn Prose> {
        let (cell, Some(Container::Text(text))) =
            (self.texts.get(path)?, self.containers.get(path))
        else {
            return None;
        };
        Some(cell.get_or_init(|| Shown {
            text,
            rows: self.rows,
            holds: self.holds,
            seen: self.seen,
            rich: matches!(Kind::at(self.kind, path), Some(Kind::Rich)),
            scalars: OnceCell::new(),
            read: Cell::new(0),
        }) as &dyn Prose)
    }

    fn count(&self, path: &[Step]) -> f64 {
        if self.shown.is_some() {
            return match self.plain(path) {
                Some(Value::Float64(count)) => *count,
                #[expect(clippy::cast_precision_loss, reason = "a count below 2^53")]
                Some(Value::Int64(count)) => *count as f64,
                _ => 0.0,
            };
        }
        match self.containers.get(path) {
            Some(Container::Count(count)) => {
                count.value(self.rows, self.seen, &mut self.work.borrow_mut())
            }
            _ => 0.0,
        }
    }

    fn cell(&self, path: &[Step]) -> Option<&Value> {
        if self.shown.is_some() {
            return match self.containers.get(path) {
                Some(Container::Cell(_)) => self.plain(path),
                _ => None,
            };
        }
        match self.containers.get(path) {
            Some(Container::Cell(register)) => {
                register.value(self.rows, self.seen, &mut self.work.borrow_mut())
            }
            _ => None,
        }
    }

    fn set(&self, path: &[Step]) -> Result<Vec<Leaf>, Error> {
        let Some(Container::Set(set)) = self.containers.get(path) else {
            return Ok(Vec::new());
        };
        if self.shown.is_some() {
            let members = self.plain(path).map_or(&[][..], Values::items);
            let mut leaves = Vec::with_capacity(members.len());
            for member in members {
                leaves.push(Set::added(member, 0)?);
            }
            leaves.sort_by(|a, b| a.key().cmp(b.key()));
            leaves.dedup_by(|a, b| a.key() == b.key());
            return Ok(leaves);
        }
        let members = set.members(self.rows, self.seen, &mut self.work.borrow_mut());
        let mut leaves = Vec::with_capacity(members.len());
        for member in &members {
            leaves.push(Set::added(member, 0)?);
        }
        Ok(leaves)
    }

    fn map(&self, path: &[Step]) -> Cow<'_, Object> {
        let mut plain = Object::new();
        let Some(Container::Map(map)) = self.containers.get(path) else {
            return Cow::Owned(plain);
        };
        if self.shown.is_none() {
            map.plain(
                self.rows,
                self.seen,
                &mut self.work.borrow_mut(),
                &mut plain,
            );
            return Cow::Owned(plain);
        }
        // A declared key's register holds only its presence, which the document renders as
        // the nested value: that one is read off the fold, every plain key off the document.
        let kind = Kind::at(self.kind, path);
        let declared = |key: &str| kind.is_some_and(|kind| kind.field(key).is_some());
        let node = path
            .split_last()
            .and_then(|(_, up)| Kind::at(self.kind, up))
            .is_some_and(|up| matches!(up, Kind::Tree(_)));
        if let Some(Value::Object(fields)) = self.plain(path) {
            for (key, value) in fields.iter() {
                if key != "_id" && !(node && key == "parent") && !declared(key) {
                    plain.insert(key, value.clone());
                }
            }
        }
        let mut work = self.work.borrow_mut();
        for (key, register) in &map.0 {
            if declared(key)
                && let Some(value) = register.value(self.rows, self.seen, &mut work)
            {
                plain.insert(key.as_str(), value.clone());
            }
        }
        Cow::Owned(plain)
    }

    fn list(&self, path: &[Step], parent: Option<&Id>, each: &mut dyn FnMut(Id)) {
        let Some(Container::List(list)) = self.containers.get(path) else {
            return;
        };
        let empty = Overlay::default();
        let overlay = self
            .lens
            .and_then(|lens| list.places(lens))
            .unwrap_or(&empty);
        list.rendered(
            self.rows,
            self.seen,
            overlay,
            parent,
            &mut Chosen::default(),
            &mut self.work.borrow_mut(),
            &mut |item| {
                each(*item);
                true
            },
        );
    }

    fn values(&self, path: &[Step], each: &mut dyn FnMut(Value)) {
        let Some(Container::List(list)) = self.containers.get(path) else {
            return;
        };
        self.list(path, None, &mut |id| {
            each(
                list.items
                    .get(&id)
                    .and_then(|item| item.value.clone())
                    .unwrap_or(Value::Null),
            );
        });
    }

    fn same(&self, path: &[Step], written: &Value) -> bool {
        self.plain(path)
            .is_some_and(|shown| Values::same(shown, written))
    }

    fn unreached(&self, path: &[Step]) -> bool {
        let mut work = self.work.borrow_mut();
        let register = match path.split_last() {
            None => match self.containers.get(Step::presence().as_slice()) {
                Some(Container::Cell(presence)) => Some(presence),
                _ => None,
            },
            Some((Step::Key(key), parent)) => match self.containers.get(parent) {
                Some(Container::Map(map)) => map.0.get(key),
                _ => None,
            },
            Some(_) => return false,
        };
        let assigned =
            register.is_some_and(|held| held.value(self.rows, self.seen, &mut work).is_some());
        !assigned && !self.renders(path, Kind::at(self.kind, path), &mut work)
    }

    fn unset(&self, path: &[Step]) -> Option<bool> {
        let (Step::Key(key), parent) = path.split_last()? else {
            return None;
        };
        let mut work = self.work.borrow_mut();
        let best = match self.containers.get(parent) {
            Some(Container::Map(map)) => map
                .0
                .get(key)
                .and_then(|held| held.best(self.rows, self.seen, &mut work)),
            _ => None,
        };
        match best {
            Some(entry) if entry.value.is_none() => Some(true),
            Some(_) => Some(false),
            None => self
                .renders(path, Kind::at(self.kind, path), &mut work)
                .then_some(false),
        }
    }

    fn same_item(&self, _: &[Step], _: &Id, _: &Value) -> bool {
        false
    }

    fn removed(&self) -> bool {
        let Some(Container::Cell(presence)) = self.containers.get(Step::presence().as_slice())
        else {
            return false;
        };
        presence
            .best(self.rows, self.seen, &mut self.work.borrow_mut())
            .is_some_and(|entry| entry.value.is_none())
    }
}
