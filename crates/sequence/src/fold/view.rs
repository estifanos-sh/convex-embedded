use std::borrow::Cow;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::BTreeMap;

use rustc_hash::FxHashMap;
use value::{Object, Value};

use crate::diff::{Base, Prose};
use crate::error::Error;
use crate::id::Id;
use crate::leaf::{Leaf, Set};
use crate::marks::Rendered;
use crate::op::{Path, Step};
use crate::schema::Kind;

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

/// docs/spec/fields/merge.yaml, Filter
pub(super) struct View<'a> {
    kind: &'a Kind,
    rows: &'a Rows,
    holds: &'a Holds<'a>,
    containers: &'a BTreeMap<Path, Container>,
    seen: &'a Seen,
    work: RefCell<&'a mut Work>,
    texts: BTreeMap<&'a [Step], OnceCell<Shown<'a>>>,
    overlays: BTreeMap<&'a [Step], OnceCell<Overlay>>,
}

impl<'a> View<'a> {
    pub(super) fn new(
        kind: &'a Kind,
        (rows, holds): (&'a Rows, &'a Holds<'a>),
        containers: &'a BTreeMap<Path, Container>,
        seen: &'a Seen,
        work: &'a mut Work,
    ) -> Self {
        let (mut texts, mut overlays) = (BTreeMap::new(), BTreeMap::new());
        for (path, container) in containers {
            match container {
                Container::Text(_) => {
                    texts.insert(path.as_slice(), OnceCell::new());
                }
                Container::List(_) => {
                    overlays.insert(path.as_slice(), OnceCell::new());
                }
                _ => {}
            }
        }
        Self {
            kind,
            rows,
            holds,
            containers,
            seen,
            work: RefCell::new(work),
            texts,
            overlays,
        }
    }

    fn renders(&self, path: &[Step], kind: Option<&Kind>, work: &mut Work) -> bool {
        Container::renders(self.containers, (self.rows, self.seen), path, kind, work)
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
        match self.containers.get(path) {
            Some(Container::Count(count)) => {
                count.value(self.rows, self.seen, &mut self.work.borrow_mut())
            }
            _ => 0.0,
        }
    }

    fn cell(&self, path: &[Step]) -> Option<&Value> {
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
        let members = set.members(self.rows, self.seen, &mut self.work.borrow_mut());
        let mut leaves = Vec::with_capacity(members.len());
        for member in &members {
            leaves.push(Set::added(member, 0)?);
        }
        Ok(leaves)
    }

    fn map(&self, path: &[Step]) -> Cow<'_, Object> {
        let mut plain = Object::new();
        if let Some(Container::Map(map)) = self.containers.get(path) {
            map.plain(
                self.rows,
                self.seen,
                &mut self.work.borrow_mut(),
                &mut plain,
            );
        }
        Cow::Owned(plain)
    }

    fn list(&self, path: &[Step], parent: Option<&Id>, each: &mut dyn FnMut(Id)) {
        let (Some(Container::List(list)), Some(cell)) =
            (self.containers.get(path), self.overlays.get(path))
        else {
            return;
        };
        let overlay =
            cell.get_or_init(|| list.overlay(self.rows, self.seen, &mut self.work.borrow_mut()));
        list.rendered(
            self.rows,
            self.seen,
            overlay,
            parent,
            &mut FxHashMap::default(),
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

    fn same(&self, _: &[Step], _: &Value) -> bool {
        false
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
