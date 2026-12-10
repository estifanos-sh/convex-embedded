//! A record's lift and landing, and the field's render.

use super::super::list::List;
use super::super::row::{Form, Frontier, Op};
use super::super::rows::{NONE, Scope, Seen};
use super::super::text::Text;
use crate::error::Error;
use crate::id::Id;
#[cfg(feature = "counters")]
use crate::id::Writer;
use crate::key::Key;
use crate::op::Step;
use value::{Limits, Value};

#[cfg(feature = "counters")]
use super::ordinal;
use super::{Container, Fold, Lifted, Render, Slot, holding};

impl Fold {
    pub(super) fn lift(&mut self, op: &Op, row: u32, stamp: u64, lifted: &mut Vec<Lifted>) {
        let Self {
            rows,
            containers,
            work,
            lenses,
            ..
        } = self;
        if let Form::Place { first, values, .. } = &op.form {
            for (offset, value) in (0u32..).zip(values) {
                let Value::Object(fields) = value else {
                    continue;
                };
                let path = Step::child(&op.path, Step::Item(first.add(offset)));
                if let Some(Container::Map(map)) = containers.get_mut(&path) {
                    for (key, _) in fields.iter() {
                        if let Some(register) = map.0.get_mut(key) {
                            let taken = register.take(rows, row);
                            lifted.push(Lifted::Entries(
                                path.clone(),
                                Slot::Key(key.to_owned()),
                                taken,
                            ));
                        }
                    }
                }
            }
        }
        let path = &op.path;
        let Some(container) = containers.get_mut(path) else {
            return;
        };
        match (&op.form, container) {
            (Form::Assign { key, .. } | Form::Unset { key }, Container::Map(map)) => {
                if let Some(register) = map.0.get_mut(key) {
                    let taken = register.take(rows, row);
                    lifted.push(Lifted::Entries(path.clone(), Slot::Key(key.clone()), taken));
                }
            }
            (Form::Add { value } | Form::Remove { value }, Container::Set(set)) => {
                let key = Key::of(value);
                if let Some(register) = set.0.get_mut(&key) {
                    let taken = register.take(rows, row);
                    lifted.push(Lifted::Entries(path.clone(), Slot::Member(key), taken));
                }
            }
            (Form::Cell { .. } | Form::Clear, Container::Cell(register)) => {
                let taken = register.take(rows, row);
                lifted.push(Lifted::Entries(path.clone(), Slot::Cell, taken));
            }
            (Form::Count { .. }, Container::Count(count)) => {
                lifted.push(Lifted::Counts(path.clone(), count.take(rows, row)));
            }
            (Form::Place { .. } | Form::Move { .. }, Container::List(list)) => {
                let spanned = lifted
                    .iter()
                    .any(|held| matches!(held, Lifted::Moves(at, ..) if at == path));
                if !spanned {
                    let mut scope = Scope { rows, lenses, work };
                    let (block, dirty) = list.unlog(row, stamp, &mut scope);
                    lifted.push(Lifted::Moves(path.clone(), block, dirty));
                }
            }
            _ => {}
        }
    }

    pub(super) fn land(&mut self, row: u32, lifted: Vec<Lifted>) {
        let Self {
            rows,
            containers,
            work,
            lenses,
            ..
        } = self;
        for held in lifted {
            match held {
                Lifted::Entries(path, slot, entries) => match (slot, containers.get_mut(&path)) {
                    (Slot::Key(key), Some(Container::Map(map))) => {
                        map.0.entry(key).or_default().put(rows, entries);
                    }
                    (Slot::Member(key), Some(Container::Set(set))) => {
                        set.0.entry(key).or_default().put(rows, entries);
                    }
                    (Slot::Cell, Some(Container::Cell(register))) => register.put(rows, entries),
                    _ => {}
                },
                Lifted::Counts(path, entries) => {
                    if let Some(Container::Count(count)) = containers.get_mut(&path) {
                        count.put(rows, entries);
                    }
                }
                Lifted::Moves(path, block, dirty) => {
                    if let Some(Container::List(list)) = containers.get_mut(&path) {
                        let mut scope = Scope { rows, lenses, work };
                        list.restamp(row, (block, dirty), &mut scope);
                    }
                }
            }
        }
    }

    /// docs/spec/fields/merge.yaml, Frontier
    #[must_use]
    pub fn frontier(&self) -> Frontier {
        self.rows.frontier()
    }

    /// Drops each structure in turn, `each` naming it once it is gone, so a caller reading its
    /// allocator between calls sees what each one held.
    #[cfg(feature = "counters")]
    pub fn shed(&mut self, each: &mut dyn FnMut(&'static str)) {
        drop(std::mem::take(&mut self.held));
        drop(std::mem::take(&mut self.named));
        drop(std::mem::take(&mut self.knowers));
        drop(std::mem::take(&mut self.out));
        drop(std::mem::take(&mut self.liable));
        each("held");
        drop(std::mem::take(&mut self.reach));
        each("reach");
        drop(std::mem::take(&mut self.lenses));
        each("lenses");
        self.rows.shed(each);
        for container in self.containers.values_mut() {
            if let Container::Text(text) = container {
                text.shed(each);
            }
        }
        drop(std::mem::take(&mut self.containers));
        each("containers");
    }

    /// docs/spec/fields/merge.yaml, Purged
    pub fn purge(&mut self, floor: &Frontier) {
        self.lenses.clear();
        let Self {
            rows,
            containers,
            work,
            reach,
            ..
        } = self;
        let rows = &*rows;
        let covered = |row: u32| rows.covered(row, floor);
        reach.retain(&|row| !covered(row));
        for container in containers.values_mut() {
            match container {
                Container::Text(text) => {
                    text.blur();
                    text.purge(rows, &covered, work);
                }
                Container::List(list) => {
                    list.blur();
                    list.purge(rows, &covered, work);
                }
                Container::Map(map) => {
                    for register in map.0.values_mut() {
                        register.purge(&covered);
                    }
                }
                Container::Set(set) => {
                    for register in set.0.values_mut() {
                        register.purge(&covered);
                    }
                }
                Container::Count(count) => count.purge(&covered),
                Container::Cell(register) => register.purge(&covered),
            }
        }
    }

    /// docs/spec/fields/merge.yaml, Unsettled
    #[cfg(feature = "counters")]
    pub fn remove(&mut self, writer: &Writer, counter: u64) -> Result<(), Error> {
        let Some(slot) = self.rows.known(writer) else {
            return Ok(());
        };
        let dot = (slot, counter);
        let Some(at) = self.rows.find(writer, counter) else {
            self.leave(dot);
            return Ok(());
        };
        let Some(held) = self.leave(dot) else {
            return Err(Error::mismatch("a row removed that was applied for good"));
        };
        for (undo, op) in held.ops.iter().enumerate().rev() {
            if !self.unput(op, at, ordinal(undo)) {
                return Err(Error::mismatch("a row removed under a row still held"));
            }
        }
        self.forget(at);
        Ok(())
    }

    /// docs/spec/fields/merge.yaml, Filter
    pub fn value(&mut self, frontier: Option<&Frontier>) -> Result<Value, Error> {
        let value = self.render(frontier, Limits::DOCUMENT_NESTING)?;
        if self.level.saturating_sub(1) + value.nesting() > Limits::DOCUMENT_NESTING {
            return Err(Self::deep());
        }
        Ok(value)
    }

    /// docs/spec/runtime/limits/fields.yaml, Depth, unbounded, for a harness to measure.
    #[cfg(feature = "counters")]
    pub fn rendered(&mut self, frontier: Option<&Frontier>) -> Result<Value, Error> {
        self.render(frontier, usize::MAX)
    }

    pub(super) fn render(
        &mut self,
        frontier: Option<&Frontier>,
        bound: usize,
    ) -> Result<Value, Error> {
        if frontier.is_some_and(|frontier| self.rows.below(frontier, None)) {
            return Err(Self::beneath_floor());
        }
        let seen = match frontier {
            Some(frontier) => self.rows.seen(Some(frontier), NONE),
            None => Seen::all(),
        };
        let holds = holding(&self.rows, &self.held);
        let mut render = Render {
            rows: &self.rows,
            holds: &holds,
            containers: &self.containers,
            seen: &seen,
            work: &mut self.work,
            bound,
        };
        Ok(render
            .container(&self.kind, &mut Vec::new(), self.level.saturating_sub(1))?
            .0
            .unwrap_or(Value::Null))
    }

    /// docs/spec/runtime/limits/fields.yaml, Counter
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(super) fn exhausted() -> Error {
        Error::limit("a record whose counter or clock passes 2^53 - 1")
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(super) fn deep() -> Error {
        Error::limit(format!(
            "a collaborative value nested past {} levels of its document",
            Limits::DOCUMENT_NESTING
        ))
    }

    pub(super) fn under(&self, path: &[Step], test: fn(&List, &Id) -> bool) -> bool {
        path.iter().enumerate().any(|(at, step)| {
            matches!(step, Step::Item(item)
                if self.list(&path[..at]).is_some_and(|list| test(list, item)))
        })
    }

    pub(super) fn list(&self, path: &[Step]) -> Option<&List> {
        match self.containers.get(path) {
            Some(Container::List(list)) => Some(list),
            _ => None,
        }
    }

    pub(super) fn text(&self, path: &[Step]) -> Option<&Text> {
        match self.containers.get(path) {
            Some(Container::Text(text)) => Some(text),
            _ => None,
        }
    }

    pub(super) fn check(&self, op: &Op) -> Result<(), Error> {
        self.admits(op, false)
    }

    pub(super) fn reseatable(&self, op: &Op) -> Result<(), Error> {
        self.admits(op, true)
    }
}
