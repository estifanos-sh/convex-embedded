use std::collections::BTreeMap;

use rustc_hash::FxHashMap;
use value::{Limits, Object, Value};

use crate::error::Error;
use crate::id::{Id, Writer, SAFE};
use crate::op::{Change, Edit, Path, Step};
use crate::schema::Kind;

use super::keyed::{Count, Map, Register, Set};
use super::list::List;
use super::row::{Form, Frontier, Op, Row, Side};
use super::rows::{Rows, Seen, NONE, PENDING};
use super::text::Text;
use super::Work;

enum Container {
    Text(Text),
    List(List),
    Map(Map),
    Set(Set),
    Count(Count),
    Cell(Register),
}

/// docs/spec/fields/merge.yaml, Fold
pub struct Fold {
    kind: Kind,
    rows: Rows,
    containers: BTreeMap<Path, Container>,
    held: FxHashMap<u32, Vec<Op>>,
    pub work: Work,
}

struct Render<'a> {
    rows: &'a Rows,
    containers: &'a BTreeMap<Path, Container>,
    seen: &'a Seen,
    work: &'a mut Work,
}

fn ordinal(at: usize) -> u32 {
    u32::try_from(at).unwrap_or(NONE)
}

impl Fold {
    #[must_use]
    pub fn new(kind: Kind) -> Self {
        Self {
            kind,
            rows: Rows::default(),
            containers: BTreeMap::new(),
            held: FxHashMap::default(),
            work: Work::default(),
        }
    }

    #[must_use]
    pub fn holds(&self, writer: &Writer, counter: u64) -> bool {
        self.rows.find(writer, counter).is_some()
    }

    /// Scalars and placements held, tombstones included.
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
        self.admit(row, false)
    }

    /// docs/spec/fields/merge.yaml, Pending
    pub fn hold(&mut self, row: &Row) -> Result<(), Error> {
        self.admit(row, true)
    }

    fn admit(&mut self, row: &Row, removable: bool) -> Result<(), Error> {
        if self.holds(&row.writer, row.counter) {
            return Ok(());
        }
        if !self.ready(row) {
            return Err(Error::missing("a row before a row its frontier names"));
        }
        if row.counter <= self.rows.highest(&row.writer) {
            return Err(Self::behind());
        }
        let at = self.rows.add(&row.writer, row.counter, row.stamp);
        let seen = self.rows.seen(Some(&row.frontier), at);
        for (op_at, op) in row.ops.iter().enumerate() {
            if let Err(error) = self.check(op) {
                for (undo, op) in row.ops[..op_at].iter().enumerate().rev() {
                    self.unput(op, at, ordinal(undo));
                }
                self.rows.forget(at);
                return Err(error);
            }
            self.put(op, &seen, at, ordinal(op_at));
        }
        if removable {
            self.held.insert(at, row.ops.clone());
        }
        Ok(())
    }

    /// docs/spec/fields/merge.yaml, Ready
    #[must_use]
    pub fn ready(&self, row: &Row) -> bool {
        row.frontier
            .entries()
            .iter()
            .all(|(writer, counter)| *writer == row.writer || self.rows.highest(writer) >= *counter)
    }

    /// docs/spec/fields/merge.yaml, Ready
    pub fn spend(&mut self, writer: &Writer, counter: u64) {
        self.rows.spend(writer, counter);
    }

    #[cold]
    #[inline(never)]
    fn behind() -> Error {
        Error::mismatch("a counter at or below its writer's last")
    }

    /// docs/spec/fields/merge.yaml, Resolved
    pub fn author(
        &mut self,
        frontier: Option<&Frontier>,
        (writer, counter): (&Writer, u64),
        (minter, mut clock): (&Writer, u64),
        edits: &[Edit],
    ) -> Result<Vec<Op>, Error> {
        if self.holds(writer, counter) {
            return Err(Error::mismatch("a record authored twice"));
        }
        if counter <= self.rows.highest(writer) {
            return Err(Self::behind());
        }
        let at = self.rows.add(writer, counter, PENDING);
        let mut ops: Vec<Op> = Vec::with_capacity(edits.len());
        for edit in edits {
            let seen = self.rows.seen(frontier, at);
            let resolved = self
                .resolve(edit, &seen, minter, &mut clock)
                .and_then(|op| self.check(&op).map(|()| op));
            match resolved {
                Ok(op) => {
                    self.put(&op, &seen, at, ordinal(ops.len()));
                    ops.push(op);
                }
                Err(error) => {
                    for (undo, op) in ops.iter().enumerate().rev() {
                        self.unput(op, at, ordinal(undo));
                    }
                    self.rows.forget(at);
                    return Err(error);
                }
            }
        }
        self.held.insert(at, ops.clone());
        Ok(ops)
    }

    /// docs/spec/fields/merge.yaml, Pending
    pub fn settle(&mut self, writer: &Writer, counter: u64, stamp: u64) -> Result<(), Error> {
        let Some(at) = self.rows.find(writer, counter) else {
            return Err(Error::mismatch("a row settled that is not held"));
        };
        self.rows.metas[at as usize].stamp = stamp;
        self.held.remove(&at);
        for container in self.containers.values_mut() {
            if let Container::List(list) = container {
                list.restamp(&self.rows, &|row| row == at, &mut self.work);
            }
        }
        Ok(())
    }

    /// docs/spec/fields/merge.yaml, Pending
    pub fn remove(&mut self, writer: &Writer, counter: u64) -> Result<(), Error> {
        let Some(at) = self.rows.find(writer, counter) else {
            return Ok(());
        };
        let Some(ops) = self.held.remove(&at) else {
            return Err(Error::mismatch("a row removed that was applied for good"));
        };
        for (undo, op) in ops.iter().enumerate().rev() {
            if !self.unput(op, at, ordinal(undo)) {
                return Err(Error::mismatch("a row removed under a row still held"));
            }
        }
        self.rows.forget(at);
        Ok(())
    }

    /// docs/spec/fields/merge.yaml, Filter
    pub fn value(&mut self, frontier: Option<&Frontier>) -> Result<Value, Error> {
        let seen = match frontier {
            Some(frontier) => self.rows.seen(Some(frontier), NONE),
            None => Seen::all(),
        };
        let mut render = Render {
            rows: &self.rows,
            containers: &self.containers,
            seen: &seen,
            work: &mut self.work,
        };
        let value = render
            .container(&self.kind, &mut Vec::new(), 0)?
            .unwrap_or(Value::Null);
        if value.nesting() > Limits::VALUE_NESTING {
            return Err(Self::deep());
        }
        Ok(value)
    }

    #[cold]
    #[inline(never)]
    fn deep() -> Error {
        Error::limit(format!(
            "a collaborative value nested past {} levels",
            Limits::VALUE_NESTING
        ))
    }

    fn list(&self, path: &[Step]) -> Option<&List> {
        match self.containers.get(path) {
            Some(Container::List(list)) => Some(list),
            _ => None,
        }
    }

    fn text(&self, path: &[Step]) -> Option<&Text> {
        match self.containers.get(path) {
            Some(Container::Text(text)) => Some(text),
            _ => None,
        }
    }

    #[expect(clippy::too_many_lines, reason = "one admission rule per op form")]
    fn check(&self, op: &Op) -> Result<(), Error> {
        let kind = Kind::at(&self.kind, &op.path)
            .ok_or_else(|| Error::mismatch("a path the schema does not declare"))?;
        for (at, step) in op.path.iter().enumerate() {
            if let Step::Item(item) = step {
                if !self
                    .list(&op.path[..at])
                    .is_some_and(|list| list.items.contains_key(item))
                {
                    return Err(Error::mismatch("an item its list does not hold"));
                }
            }
        }
        let holds = |id: &Id| self.text(&op.path).is_some_and(|text| text.holds(id));
        let list = self.list(&op.path);
        let fresh = |first: &Id, len: u64| {
            first.clock + len.max(1) - 1 <= SAFE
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
            (Form::Assign { key, .. } | Form::Unset { key }, Kind::Map(_)) => {
                kind.field(key).is_none()
            }
            (Form::Add { .. } | Form::Remove { .. }, Kind::Set)
            | (Form::Count { .. }, Kind::Count)
            | (Form::Cell { .. } | Form::Clear, Kind::Cell) => true,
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

    fn container(&mut self, path: &Path) -> &mut Container {
        let kind = Kind::at(&self.kind, path);
        self.containers
            .entry(path.clone())
            .or_insert_with(|| match kind {
                Some(Kind::Text | Kind::Rich) => Container::Text(Text::new()),
                Some(Kind::List(_)) => Container::List(List::new(false)),
                Some(Kind::Tree(_)) => Container::List(List::new(true)),
                Some(Kind::Set) => Container::Set(Set::default()),
                Some(Kind::Count) => Container::Count(Count::default()),
                Some(Kind::Cell) => Container::Cell(Register::default()),
                _ => Container::Map(Map::default()),
            })
    }

    #[expect(clippy::too_many_lines, reason = "one application per op form")]
    fn put(&mut self, op: &Op, seen: &Seen, row: u32, index: u32) {
        let plain = Kind::at(&self.kind, &op.path)
            .and_then(Kind::item)
            .is_some_and(|item| matches!(item, Kind::Value));
        if let Form::Place { first, values, .. } = &op.form {
            if !plain {
                for (offset, value) in (0u32..).zip(values) {
                    let Value::Object(fields) = value else {
                        continue;
                    };
                    let path = Step::child(&op.path, Step::Item(first.add(offset)));
                    if let Container::Map(map) = self.container(&path) {
                        for (key, value) in fields.iter() {
                            map.0.entry(key.to_owned()).or_default().push(
                                row,
                                index,
                                Some(value.clone()),
                            );
                        }
                    }
                }
            }
        }
        self.container(&op.path);
        let Self {
            rows,
            containers,
            work,
            ..
        } = self;
        let Some(container) = containers.get_mut(&op.path) else {
            return;
        };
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
            ) => held.insert(
                side.anchor(*left, *right).as_ref(),
                *side,
                first,
                text,
                row,
                work,
            ),
            (Form::Delete { first, last }, Container::Text(held)) => {
                held.delete(rows, seen, (first, last), row, work);
            }
            (
                Form::Mark {
                    first,
                    last,
                    key,
                    value,
                },
                Container::Text(held),
            ) => held.mark(
                rows,
                seen,
                (first, last),
                (key, value.as_ref()),
                (row, index),
                work,
            ),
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
                let mut before = side.anchor(*left, *right);
                let mut side = *side;
                for (offset, value) in (0u32..).zip(values) {
                    let key = first.add(offset);
                    held.place(
                        rows,
                        (parent.as_ref(), before.as_ref(), side),
                        &key,
                        &key,
                        (true, plain.then(|| value.clone())),
                        (row, index),
                        work,
                    );
                    before = Some(key);
                    side = Side::Right;
                }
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
                rows,
                (parent.as_ref(), side.anchor(*left, *right).as_ref(), *side),
                key,
                item,
                (false, None),
                (row, index),
                work,
            ),
            (Form::Retract { items }, Container::List(held)) => held.retract(items, row),
            (Form::Assign { key, value }, Container::Map(held)) => held
                .0
                .entry(key.clone())
                .or_default()
                .push(row, index, Some(value.clone())),
            (Form::Unset { key }, Container::Map(held)) => {
                held.0
                    .entry(key.clone())
                    .or_default()
                    .push(row, index, None);
            }
            (Form::Add { value }, Container::Set(held)) => {
                held.member(value).push(row, index, Some(value.clone()));
            }
            (Form::Remove { value }, Container::Set(held)) => {
                held.member(value).push(row, index, None);
            }
            (Form::Count { diff }, Container::Count(held)) => held.0.push((row, index, *diff)),
            (Form::Cell { value }, Container::Cell(held)) => {
                held.push(row, index, Some(value.clone()));
            }
            (Form::Clear, Container::Cell(held)) => held.push(row, index, None),
            _ => {}
        }
    }

    /// Undoes `put`, leaving no register or container it alone created.
    fn unput(&mut self, op: &Op, row: u32, index: u32) -> bool {
        let Self {
            rows,
            containers,
            work,
            ..
        } = self;
        if let Form::Place { first, values, .. } = &op.form {
            for offset in 0..ordinal(values.len()) {
                let path = Step::child(&op.path, Step::Item(first.add(offset)));
                if let Some(Container::Map(map)) = containers.get_mut(&path) {
                    map.0.retain(|_, register| {
                        register.drop(row, index);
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
                held.uninsert(first, ordinal(text.chars().count()))
            }
            (Form::Delete { first, last }, Container::Text(held)) => {
                held.undelete((first, last), row, work);
                true
            }
            (Form::Mark { first, last, .. }, Container::Text(held)) => {
                held.unmark((first, last), (row, index), work);
                true
            }
            (Form::Place { first, values, .. }, Container::List(held)) => {
                (0..ordinal(values.len()))
                    .rev()
                    .all(|offset| held.unplace(rows, &first.add(offset), (row, index), true, work))
            }
            (Form::Move { key, .. }, Container::List(held)) => {
                held.unplace(rows, key, (row, index), false, work)
            }
            (Form::Retract { items }, Container::List(held)) => {
                held.unretract(items, row);
                true
            }
            (Form::Assign { key, .. } | Form::Unset { key }, Container::Map(held)) => {
                held.drop(key, row, index);
                true
            }
            (Form::Add { value } | Form::Remove { value }, Container::Set(held)) => {
                held.drop(value, row, index);
                true
            }
            (Form::Count { .. }, Container::Count(held)) => {
                held.0.retain(|(by, at, _)| *by != row || *at != index);
                true
            }
            (Form::Cell { .. } | Form::Clear, Container::Cell(held)) => {
                held.drop(row, index);
                true
            }
            _ => true,
        };
        Self::vacate(containers, &op.path);
        undone
    }

    fn vacate(containers: &mut BTreeMap<Path, Container>, path: &Path) {
        let empty = match containers.get(path) {
            Some(Container::Text(text)) => text.pos.len() == 0,
            Some(Container::List(list)) => list.len() == 0 && list.items.is_empty(),
            Some(Container::Map(map)) => map.0.is_empty(),
            Some(Container::Set(set)) => set.0.is_empty(),
            Some(Container::Count(count)) => count.0.is_empty(),
            Some(Container::Cell(register)) => register.is_empty(),
            None => false,
        };
        if empty {
            containers.remove(path);
        }
    }

    #[expect(clippy::too_many_lines, reason = "one resolution per change")]
    fn resolve(
        &mut self,
        edit: &Edit,
        seen: &Seen,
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
            text.and_then(|text| text.at(rows, seen, rank, work).map(|node| text.id(node)))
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
                        .origin(rows, seen, u64::from(*rank), work)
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
                        .origin(rows, seen, parent.as_ref(), u64::from(*rank), None, work)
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
                        list.origin(rows, seen, to.as_ref(), u64::from(*rank), Some(id), work)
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

    #[cfg(feature = "bench")]
    #[must_use]
    pub fn shape(&mut self) -> Vec<u8> {
        let mut out = value::Writer::new();
        let Self {
            rows,
            containers,
            work,
            ..
        } = self;
        let dot = |out: &mut value::Writer, row: u32| {
            let (writer, counter) = rows.dot(row);
            out.raw(&writer.0);
            out.u64(counter);
        };
        for (path, container) in containers.iter() {
            Step::write(path, &mut out, &mut crate::v2::codec::Writers::default());
            let piece = Self::piece(rows, container, work, &dot);
            out.bytes(&piece);
        }
        out.finish()
    }

    #[cfg(feature = "bench")]
    #[must_use]
    pub fn walk(&self, path: &[Step], parent: Option<&Id>) -> Vec<super::Placed> {
        match self.containers.get(path) {
            Some(Container::Text(text)) => text.pos.placed(),
            Some(Container::List(list)) => list.placed(parent),
            _ => Vec::new(),
        }
    }

    #[cfg(feature = "bench")]
    fn piece(
        rows: &Rows,
        container: &Container,
        work: &mut Work,
        dot: &dyn Fn(&mut value::Writer, u32),
    ) -> Vec<u8> {
        let mut out = value::Writer::new();
        match container {
            Container::Text(text) => text.shape(rows, &mut out, work, dot),
            Container::List(list) => list.shape(rows, &mut out, work, dot),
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
                    .0
                    .iter()
                    .map(|(row, at, diff)| (rows.dot(*row), *at, *diff))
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
    fn entries(rows: &Rows, register: &Register, out: &mut value::Writer) {
        let mut entries: Vec<_> = register
            .entries()
            .iter()
            .map(|entry| (rows.dot(entry.row), entry.index, entry.value.as_ref()))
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

impl Render<'_> {
    fn container(
        &mut self,
        kind: &Kind,
        path: &mut Path,
        depth: usize,
    ) -> Result<Option<Value>, Error> {
        if depth > Limits::VALUE_NESTING {
            return Err(Fold::deep());
        }
        let containers = self.containers;
        let held = containers.get(path.as_slice());
        Ok(Some(match kind {
            Kind::Text | Kind::Rich => {
                let rich = matches!(kind, Kind::Rich);
                match held {
                    Some(Container::Text(text)) => {
                        text.value(self.rows, self.seen, rich, self.work)
                    }
                    _ => Text::new().value(self.rows, self.seen, rich, self.work),
                }
            }
            Kind::Count => Value::Float64(match held {
                Some(Container::Count(count)) => count.value(self.rows, self.seen),
                _ => 0.0,
            }),
            Kind::Cell => {
                let value = match held {
                    Some(Container::Cell(register)) => register.value(self.rows, self.seen),
                    _ => None,
                };
                match value {
                    Some(value) => value.clone(),
                    None if path.is_empty() => Value::Null,
                    None => return Ok(None),
                }
            }
            Kind::Set => Value::Array(match held {
                Some(Container::Set(set)) => set.members(self.rows, self.seen),
                _ => Vec::new(),
            }),
            Kind::Map(fields) => {
                let mut out = Object::new();
                if let Some(Container::Map(map)) = held {
                    map.plain(self.rows, self.seen, &mut out);
                }
                for (name, nested) in fields {
                    path.push(Step::Key(name.clone()));
                    let value = self.container(nested, path, depth + 1);
                    path.pop();
                    if let Some(value) = value? {
                        out.insert(name.as_str(), value);
                    }
                }
                Value::Object(out)
            }
            Kind::List(each) | Kind::Tree(each) => match held {
                Some(Container::List(list)) => {
                    let current = list.places(self.rows, self.seen, self.work);
                    let mut memo = FxHashMap::default();
                    self.items(list, each, &current, &mut memo, path, None, depth + 1)?
                }
                _ => Value::Array(Vec::new()),
            },
            Kind::Value => Value::Null,
        }))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one sibling list's walk at a view"
    )]
    fn items(
        &mut self,
        list: &List,
        each: &Kind,
        current: &FxHashMap<Id, super::list::Place>,
        memo: &mut FxHashMap<Id, bool>,
        path: &mut Path,
        parent: Option<&Id>,
        depth: usize,
    ) -> Result<Value, Error> {
        if depth > Limits::VALUE_NESTING {
            return Err(Fold::deep());
        }
        let mut ids = Vec::new();
        list.rendered(
            self.rows,
            self.seen,
            current,
            parent,
            None,
            memo,
            self.work,
            &mut |_, item| {
                ids.push(*item);
                true
            },
        );
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            if matches!(each, Kind::Value) {
                out.push(
                    list.items
                        .get(&id)
                        .and_then(|item| item.value.clone())
                        .unwrap_or(Value::Null),
                );
                continue;
            }
            path.push(Step::Item(id));
            let value = self.container(each, path, depth + 1);
            path.pop();
            let mut value = value?.unwrap_or(Value::Null);
            let children = if list.tree {
                Some(self.items(list, each, current, memo, path, Some(&id), depth + 2)?)
            } else {
                None
            };
            if let Value::Object(fields) = &mut value {
                fields.insert("_id", Value::String(id.text()));
                if let Some(children) = children {
                    fields.insert("children", children);
                }
            }
            out.push(value);
        }
        Ok(Value::Array(out))
    }
}
