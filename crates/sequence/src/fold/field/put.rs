//! A put and its undoing, and the walk over the field's slots.

use super::super::Work;
use super::super::keyed::{Count, Map, Register, Set};
use super::super::list::List;
use super::super::row::{Form, Op, Row, Side};
#[cfg(feature = "bench")]
use super::super::rows::Rows;
use super::super::rows::{Scope, Seen};
#[cfg(feature = "bench")]
use super::super::text::Holds;
#[cfg(feature = "bench")]
use super::super::text::Sown;
use super::super::text::Text;
use crate::error::Error;
use crate::id::{Id, SAFE, Writer};
use crate::op::{Change, Edit, Path, Step};
use crate::schema::Kind;
use crate::values::Values;
use std::collections::BTreeMap;
use value::Value;

use super::{Container, Fold, holding, ordinal};

impl Fold {
    #[expect(clippy::too_many_lines, reason = "one admission rule per op form")]
    pub(super) fn admits(&self, op: &Op, held: bool) -> Result<(), Error> {
        let kind = Kind::at(&self.kind, &op.path)
            .ok_or_else(|| Error::mismatch("a path the schema does not declare"))?;
        for (at, step) in op.path.iter().enumerate() {
            if let Step::Item(item) = step
                && !self
                    .list(&op.path[..at])
                    .is_some_and(|list| list.items.contains_key(item))
            {
                return Err(Error::mismatch("an item its list does not hold"));
            }
        }
        let holds = |id: &Id| self.text(&op.path).is_some_and(|text| text.holds(id));
        let list = self.list(&op.path);
        let fresh = |first: &Id, len: u64| {
            held || first.clock + len.max(1) - 1 <= SAFE
                && (0..len).all(|offset| {
                    let id = Id {
                        writer: first.writer,
                        clock: first.clock + offset,
                    };
                    !holds(&id) && list.is_none_or(|list| list.fresh(&id))
                })
        };
        let item = |id: &Id| list.is_some_and(|list| list.items.contains_key(id));
        let key = |parent: Option<&Id>, origin: Option<&Id>| {
            origin.is_none_or(|origin| list.is_some_and(|list| list.holds_key(parent, origin)))
        };
        let placed =
            |parent: Option<&Id>, (left, right): (Option<&Id>, Option<&Id>), side: Side| {
                parent.is_none_or(|parent| matches!(kind, Kind::Tree(_)) && item(parent))
                    && (side == Side::Right || right.is_some())
                    && key(parent, left)
                    && key(parent, right)
            };
        let fits = match (&op.form, kind) {
            (
                Form::Insert {
                    left,
                    right,
                    side,
                    first,
                    text,
                },
                Kind::Text | Kind::Rich,
            ) => {
                !text.is_empty()
                    && fresh(first, text.chars().count() as u64)
                    && (*side == Side::Right || right.is_some())
                    && left.as_ref().is_none_or(holds)
                    && right.as_ref().is_none_or(holds)
            }
            (Form::Delete { first, last }, Kind::Text | Kind::Rich)
            | (Form::Mark { first, last, .. }, Kind::Rich) => holds(first) && holds(last),
            (
                Form::Place {
                    parent,
                    left,
                    right,
                    side,
                    first,
                    values,
                },
                Kind::List(each) | Kind::Tree(each),
            ) => {
                !values.is_empty()
                    && fresh(first, values.len() as u64)
                    && placed(parent.as_ref(), (left.as_ref(), right.as_ref()), *side)
                    && (matches!(**each, Kind::Value)
                        || values.iter().all(|value| matches!(value, Value::Object(_))))
            }
            (
                Form::Move {
                    item: moved,
                    key: placed_key,
                    parent,
                    left,
                    right,
                    side,
                },
                Kind::List(_) | Kind::Tree(_),
            ) => {
                item(moved)
                    && fresh(placed_key, 1)
                    && placed(parent.as_ref(), (left.as_ref(), right.as_ref()), *side)
            }
            (Form::Retract { items }, Kind::List(_) | Kind::Tree(_)) => {
                !items.is_empty() && items.iter().all(item)
            }
            (Form::Assign { key, value }, Kind::Map(_)) => kind.field(key).is_none_or(|field| {
                field
                    .empty()
                    .is_some_and(|empty| Values::same(&empty, value))
            }),
            (Form::Unset { .. }, Kind::Map(_))
            | (Form::Add { .. } | Form::Remove { .. }, Kind::Set)
            | (Form::Cell { .. } | Form::Clear, Kind::Cell) => true,
            (Form::Count { diff }, Kind::Count) => diff.unsigned_abs() <= SAFE,
            _ => false,
        };
        if fits {
            Ok(())
        } else {
            Err(Error::mismatch(
                "an op whose ids or kind the field does not hold",
            ))
        }
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(super) fn shown(writer: &Writer, clock: u64) -> String {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut out = String::new();
        for byte in &writer.0[..3] {
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 0xf)]));
        }
        out.push(':');
        out.push_str(&clock.to_string());
        out
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(super) fn of(error: Error, row: &Row) -> Error {
        match error {
            Error::Mismatch(mut what) => {
                what.push_str(", in row ");
                what.push_str(&Self::shown(&row.writer, row.counter));
                Error::Mismatch(what)
            }
            other => other,
        }
    }

    pub(super) fn made<'a>(
        containers: &'a mut BTreeMap<Path, Container>,
        kind: &Kind,
        path: &Path,
    ) -> &'a mut Container {
        let kind = Kind::at(kind, path);
        containers
            .entry(path.clone())
            .or_insert_with(|| match kind {
                Some(Kind::Text | Kind::Rich) => Container::Text(Box::new(Text::new())),
                Some(Kind::List(_)) => Container::List(List::new(false)),
                Some(Kind::Tree(_)) => Container::List(List::new(true)),
                Some(Kind::Set) => Container::Set(Set::default()),
                Some(Kind::Count) => Container::Count(Count::default()),
                Some(Kind::Cell) => Container::Cell(Register::default()),
                _ => Container::Map(Map::default()),
            })
    }

    #[expect(clippy::too_many_lines, reason = "one application per op form")]
    pub(super) fn put(
        &mut self,
        op: &Op,
        seen: &Seen,
        row: u32,
        index: u32,
        pending: bool,
    ) -> Result<(), Error> {
        let plain = Kind::at(&self.kind, &op.path)
            .and_then(Kind::item)
            .is_some_and(|item| matches!(item, Kind::Value));
        if let Form::Place { first, values, .. } = &op.form
            && !plain
        {
            for (offset, value) in (0u32..).zip(values) {
                let Value::Object(fields) = value else {
                    continue;
                };
                let path = Step::child(&op.path, Step::Item(first.add(offset)));
                if let Container::Map(map) = Self::made(&mut self.containers, &self.kind, &path) {
                    for (key, value) in fields.iter() {
                        map.0.entry(key.to_owned()).or_default().push(
                            &self.rows,
                            row,
                            index,
                            Some(value.clone()),
                        );
                    }
                }
            }
        }
        Self::made(&mut self.containers, &self.kind, &op.path);
        let Self {
            rows,
            containers,
            work,
            lenses,
            reach,
            held,
            ..
        } = self;
        let Some(container) = containers.get_mut(&op.path) else {
            return Ok(());
        };
        let holds = holding(rows, held);
        if matches!(container, Container::Text(_) | Container::List(_)) {
            reach.add(row, &op.path);
        }
        let mut scope = Scope { rows, lenses, work };
        match (&op.form, container) {
            (
                Form::Insert {
                    left,
                    right,
                    side,
                    first,
                    text,
                },
                Container::Text(held),
            ) => {
                return held.insert(
                    (left.as_ref(), right.as_ref(), *side),
                    first,
                    text,
                    (row, index),
                    &holds,
                    &mut scope,
                );
            }
            (Form::Delete { first, last }, Container::Text(held)) => {
                return held.delete(
                    seen,
                    (first, last),
                    (row, index, pending),
                    &holds,
                    &mut scope,
                );
            }
            (
                Form::Mark {
                    first,
                    last,
                    key,
                    value,
                },
                Container::Text(held),
            ) => {
                return held.mark(
                    seen,
                    (first, last),
                    (key, value.as_ref()),
                    (row, index, pending),
                    &mut scope,
                );
            }
            (
                Form::Place {
                    parent,
                    left,
                    right,
                    side,
                    first,
                    values,
                },
                Container::List(held),
            ) => {
                let placing = (0u32..)
                    .zip(values)
                    .map(|(offset, value)| (first.add(offset), true, plain.then(|| value.clone())))
                    .collect();
                held.place(
                    (parent.as_ref(), left.as_ref(), right.as_ref(), *side),
                    first,
                    placing,
                    (row, index),
                    &mut scope,
                );
            }
            (
                Form::Move {
                    item,
                    key,
                    parent,
                    left,
                    right,
                    side,
                },
                Container::List(held),
            ) => held.place(
                (parent.as_ref(), left.as_ref(), right.as_ref(), *side),
                key,
                vec![(*item, false, None)],
                (row, index),
                &mut scope,
            ),
            (Form::Retract { items }, Container::List(held)) => {
                held.retract(items, row, &mut scope);
            }
            (Form::Assign { key, value }, Container::Map(held)) => held
                .0
                .entry(key.clone())
                .or_default()
                .push(rows, row, index, Some(value.clone())),
            (Form::Unset { key }, Container::Map(held)) => {
                held.0
                    .entry(key.clone())
                    .or_default()
                    .push(rows, row, index, None);
            }
            (Form::Add { value }, Container::Set(held)) => {
                held.member(value)
                    .push(rows, row, index, Some(value.clone()));
            }
            (Form::Remove { value }, Container::Set(held)) => {
                held.member(value).push(rows, row, index, None);
            }
            (Form::Count { diff }, Container::Count(held)) => held.push(rows, row, index, *diff),
            (Form::Cell { value }, Container::Cell(held)) => {
                held.push(rows, row, index, Some(value.clone()));
            }
            (Form::Clear, Container::Cell(held)) => held.push(rows, row, index, None),
            _ => {}
        }
        Ok(())
    }

    pub(super) fn unput(&mut self, op: &Op, row: u32, index: u32) -> bool {
        let Self {
            rows,
            containers,
            work,
            lenses,
            held: holder,
            ..
        } = self;
        let holds = holding(rows, holder);
        let mut scope = Scope { rows, lenses, work };
        if let Form::Place { first, values, .. } = &op.form {
            for offset in 0..ordinal(values.len()) {
                let path = Step::child(&op.path, Step::Item(first.add(offset)));
                if let Some(Container::Map(map)) = containers.get_mut(&path) {
                    map.0.retain(|_, register| {
                        register.drop(rows, row, index);
                        !register.is_empty()
                    });
                }
                Self::vacate(containers, &path);
            }
        }
        let Some(container) = containers.get_mut(&op.path) else {
            return true;
        };
        let undone = match (&op.form, container) {
            (Form::Insert { first, text, .. }, Container::Text(held)) => {
                held.uninsert(first, ordinal(text.chars().count()), scope.work)
            }
            (Form::Delete { .. }, Container::Text(held)) => {
                held.undelete((row, index), &holds, &mut scope);
                true
            }
            (Form::Mark { .. }, Container::Text(held)) => {
                held.unmark((row, index), scope.work);
                true
            }
            (Form::Place { first, values, .. }, Container::List(held)) => {
                (0..ordinal(values.len()))
                    .rev()
                    .all(|offset| held.unplace(&first.add(offset), (row, index), true, &mut scope))
            }
            (Form::Move { key, .. }, Container::List(held)) => {
                held.unplace(key, (row, index), false, &mut scope)
            }
            (Form::Retract { items }, Container::List(held)) => {
                held.unretract(items, row, &mut scope);
                true
            }
            (Form::Assign { key, .. } | Form::Unset { key }, Container::Map(held)) => {
                held.drop(rows, key, row, index);
                true
            }
            (Form::Add { value } | Form::Remove { value }, Container::Set(held)) => {
                held.drop(rows, value, row, index);
                true
            }
            (Form::Count { .. }, Container::Count(held)) => {
                held.drop(rows, row, index);
                true
            }
            (Form::Cell { .. } | Form::Clear, Container::Cell(held)) => {
                held.drop(rows, row, index);
                true
            }
            _ => true,
        };
        Self::vacate(containers, &op.path);
        undone
    }

    pub(super) fn vacate(containers: &mut BTreeMap<Path, Container>, path: &Path) {
        let empty = match containers.get(path) {
            Some(Container::Text(text)) => text.pos.len() == 0,
            Some(Container::List(list)) => list.len() == 0 && list.items.is_empty(),
            Some(Container::Map(map)) => map.0.is_empty() && !map.1,
            Some(Container::Set(set)) => set.0.is_empty() && !set.1,
            Some(Container::Count(count)) => count.is_empty(),
            Some(Container::Cell(register)) => register.is_empty(),
            None => false,
        };
        if empty {
            containers.remove(path);
        }
    }

    #[expect(clippy::too_many_lines, reason = "one resolution per change")]
    pub(super) fn resolve(
        &mut self,
        edit: &Edit,
        (seen, lens): (&Seen, Option<usize>),
        minter: &Writer,
        clock: &mut u64,
    ) -> Result<Op, Error> {
        let Self {
            rows,
            containers,
            work,
            ..
        } = self;
        let text = match containers.get(&edit.path) {
            Some(Container::Text(text)) => Some(text),
            _ => None,
        };
        let list = match containers.get(&edit.path) {
            Some(Container::List(list)) => Some(list),
            _ => None,
        };
        let missing = || Error::mismatch("an edit past what its view holds");
        let scalar = |rank: u64, work: &mut Work| {
            text.and_then(|text| text.at(lens, rank, work).map(|node| text.id(node)))
                .ok_or_else(missing)
        };
        let mut mint = |len: u64| {
            let first = Id {
                writer: *minter,
                clock: *clock,
            };
            *clock += len;
            first
        };
        let form = match &edit.change {
            Change::Insert { rank, text: typed } => {
                let (left, right, side) = match text {
                    Some(text) => text
                        .origin(rows, (seen, lens), u64::from(*rank), work)
                        .ok_or_else(missing)?,
                    None if *rank == 0 => (None, None, Side::Right),
                    None => return Err(missing()),
                };
                Form::Insert {
                    left,
                    right,
                    side,
                    first: mint(typed.chars().count() as u64),
                    text: typed.clone(),
                }
            }
            Change::Delete { rank, len } => Form::Delete {
                first: scalar(u64::from(*rank), work)?,
                last: scalar(
                    (u64::from(*rank) + u64::from(*len))
                        .checked_sub(1)
                        .ok_or_else(missing)?,
                    work,
                )?,
            },
            Change::Mark {
                from,
                to,
                key,
                value,
                ..
            } => Form::Mark {
                first: scalar(u64::from(*from), work)?,
                last: scalar(u64::from(*to).checked_sub(1).ok_or_else(missing)?, work)?,
                key: key.clone(),
                value: value.clone(),
            },
            Change::Place {
                parent,
                rank,
                values,
            } => {
                let (left, right, side) = match list {
                    Some(list) => list
                        .origin(
                            rows,
                            (seen, lens),
                            (parent.as_ref(), u64::from(*rank), None),
                            work,
                        )
                        .ok_or_else(missing)?,
                    None if *rank == 0 => (None, None, Side::Right),
                    None => return Err(missing()),
                };
                Form::Place {
                    parent: *parent,
                    left,
                    right,
                    side,
                    first: mint(values.len() as u64),
                    values: values.clone(),
                }
            }
            Change::Retract { id, .. } => Form::Retract { items: vec![*id] },
            Change::Move { to, rank, id, .. } => {
                let (left, right, side) = list
                    .and_then(|list| {
                        list.origin(
                            rows,
                            (seen, lens),
                            (to.as_ref(), u64::from(*rank), Some(id)),
                            work,
                        )
                    })
                    .ok_or_else(missing)?;
                Form::Move {
                    item: *id,
                    key: mint(1),
                    parent: *to,
                    left,
                    right,
                    side,
                }
            }
            Change::Assign { key, value } => Form::Assign {
                key: key.clone(),
                value: value.clone(),
            },
            Change::Unset { key } => Form::Unset { key: key.clone() },
            Change::Add { value } => Form::Add {
                value: value.clone(),
            },
            Change::Remove { value } => Form::Remove {
                value: value.clone(),
            },
            Change::Count { delta } => Form::Count { diff: *delta },
            Change::Cell { value } => Form::Cell {
                value: value.clone(),
            },
            Change::Clear => Form::Clear,
        };
        Ok(Op {
            path: edit.path.clone(),
            form,
        })
    }

    /// docs/spec/fields/merge.yaml, Withheld
    #[cfg(feature = "bench")]
    #[must_use]
    pub fn withheld(&self, writer: &Writer, counter: u64) -> bool {
        self.rows.known(writer).is_some_and(|slot| {
            self.held.get(&(slot, counter)).is_some_and(|held| {
                held.at.is_none() && self.blocked((slot, counter), &held.frontier)
            })
        })
    }

    #[cfg(feature = "bench")]
    #[must_use]
    pub fn shape(&mut self) -> Vec<u8> {
        let mut out = value::Writer::new();
        let Self {
            rows,
            containers,
            held,
            ..
        } = self;
        let holds = holding(rows, held);
        let dot = |out: &mut value::Writer, row: u32| {
            let (writer, counter) = rows.name(rows.dot(row));
            out.raw(&writer.0);
            out.u64(counter);
        };
        for (path, container) in containers.iter() {
            Step::write(path, &mut out, &mut crate::codec::Writers::default());
            let piece = Self::piece((rows, &holds), container, &dot);
            out.bytes(&piece);
        }
        out.finish()
    }

    /// The marks the fold's texts hold.
    #[cfg(feature = "bench")]
    #[must_use]
    pub fn marks(&self) -> usize {
        self.containers
            .values()
            .map(|container| match container {
                Container::Text(text) => text.marks(),
                _ => 0,
            })
            .sum()
    }

    #[cfg(feature = "bench")]
    #[must_use]
    pub fn audit(&self) -> bool {
        self.containers.values().all(|container| match container {
            Container::List(list) => list.audit(),
            _ => true,
        })
    }

    #[cfg(feature = "bench")]
    #[must_use]
    pub fn sown(&self) -> Sown {
        let mut out = Sown::default();
        for container in self.containers.values() {
            if let Container::Text(text) = container {
                let tally = text.tally(&self.rows, &holding(&self.rows, &self.held));
                out.runs += tally.runs;
                out.stretches += tally.stretches;
                out.marks += tally.marks;
            }
        }
        out
    }

    #[cfg(feature = "bench")]
    #[must_use]
    pub fn slots(&self) -> [usize; 4] {
        let (rows, live) = self.rows.slots();
        let (mut nodes, mut held) = (0, 0);
        for container in self.containers.values() {
            let (all, used) = match container {
                Container::Text(text) => text.pos.slots(),
                Container::List(list) => list.slots(),
                _ => (0, 0),
            };
            nodes += all;
            held += used;
        }
        [nodes, held, rows, live]
    }

    #[cfg(feature = "bench")]
    #[must_use]
    pub fn walk(&self, path: &[Step], parent: Option<&Id>) -> Vec<super::super::Placed> {
        match self.containers.get(path) {
            Some(Container::Text(text)) => text.pos.placed(),
            Some(Container::List(list)) => list.placed(parent),
            _ => Vec::new(),
        }
    }

    #[cfg(feature = "bench")]
    pub(super) fn piece(
        (rows, holds): (&Rows, &Holds<'_>),
        container: &Container,
        dot: &dyn Fn(&mut value::Writer, u32),
    ) -> Vec<u8> {
        let mut out = value::Writer::new();
        match container {
            Container::Text(text) => text.shape(rows, holds, &mut out),
            Container::List(list) => list.shape(rows, &mut out, dot),
            Container::Map(map) => {
                for (key, register) in &map.0 {
                    out.str(key);
                    Self::entries(rows, register, &mut out);
                }
            }
            Container::Set(set) => {
                for (key, register) in &set.0 {
                    out.bytes(key);
                    Self::entries(rows, register, &mut out);
                }
            }
            Container::Cell(register) => Self::entries(rows, register, &mut out),
            Container::Count(count) => {
                let mut entries: Vec<_> = count
                    .entries()
                    .iter()
                    .map(|(row, at, diff)| (rows.name(rows.dot(*row)), *at, *diff))
                    .collect();
                entries.sort_unstable();
                for ((writer, counter), at, diff) in entries {
                    out.raw(&writer.0);
                    out.u64(counter);
                    out.u32(at);
                    out.i64(diff);
                }
            }
        }
        out.finish()
    }

    #[cfg(feature = "bench")]
    pub(super) fn entries(rows: &Rows, register: &Register, out: &mut value::Writer) {
        let mut entries: Vec<_> = register
            .entries()
            .iter()
            .map(|entry| {
                (
                    rows.name(rows.dot(entry.row)),
                    entry.index,
                    entry.value.as_ref(),
                )
            })
            .collect();
        entries.sort_by_key(|entry| (entry.0, entry.1));
        for ((writer, counter), at, value) in entries {
            out.raw(&writer.0);
            out.u64(counter);
            out.u32(at);
            out.option(value, &mut |out, value| value.write(out));
        }
    }
}
