//! docs/spec/fields/merge.yaml, Row

use value::{Reader, Refusal, Value, Writer as Bytes};

use crate::codec::Writers;
use crate::id::{Id, SAFE, WRITER, Writer};
use crate::op::{Path, Step};

/// docs/spec/fields/conflicts.yaml, Origins
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Side {
    Left,
    Right,
}

impl Side {
    #[must_use]
    pub const fn anchor(self, left: Option<Id>, right: Option<Id>) -> Option<Id> {
        match self {
            Self::Left => right,
            Self::Right => left,
        }
    }
}

/// docs/spec/fields/merge.yaml, Frontier
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Frontier(Vec<(Writer, u64)>);

impl Frontier {
    #[must_use]
    pub fn new(mut known: Vec<(Writer, u64)>) -> Self {
        known.sort_unstable();
        known.dedup_by(|later, earlier| {
            let same = later.0 == earlier.0;
            if same {
                earlier.1 = earlier.1.max(later.1);
            }
            same
        });
        known.retain(|(_, counter)| *counter > 0);
        Self(known)
    }

    #[must_use]
    pub fn get(&self, writer: &Writer) -> u64 {
        self.0
            .binary_search_by(|(held, _)| held.cmp(writer))
            .map_or_default(|at| self.0[at].1)
    }

    #[must_use]
    pub fn entries(&self) -> &[(Writer, u64)] {
        &self.0
    }

    /// docs/spec/fields/merge.yaml, Floor
    #[must_use]
    pub fn meet(frontiers: &[Self]) -> Self {
        let Some((first, rest)) = frontiers.split_first() else {
            return Self::default();
        };
        Self::new(
            first
                .0
                .iter()
                .map(|(writer, counter)| {
                    let low = rest
                        .iter()
                        .fold(*counter, |low, frontier| low.min(frontier.get(writer)));
                    (*writer, low)
                })
                .collect(),
        )
    }

    pub fn raise(&mut self, writer: Writer, counter: u64) {
        match self.0.binary_search_by(|(held, _)| held.cmp(&writer)) {
            Ok(at) => self.0[at].1 = self.0[at].1.max(counter),
            Err(at) if counter > 0 => self.0.insert(at, (writer, counter)),
            Err(_) => {}
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Op {
    pub path: Path,
    pub form: Form,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Form {
    Insert {
        left: Option<Id>,
        right: Option<Id>,
        side: Side,
        first: Id,
        text: String,
    },
    Delete {
        first: Id,
        last: Id,
    },
    Mark {
        first: Id,
        last: Id,
        key: String,
        value: Option<Value>,
    },
    Place {
        parent: Option<Id>,
        left: Option<Id>,
        right: Option<Id>,
        side: Side,
        first: Id,
        values: Vec<Value>,
    },
    Move {
        item: Id,
        key: Id,
        parent: Option<Id>,
        left: Option<Id>,
        right: Option<Id>,
        side: Side,
    },
    Retract {
        items: Vec<Id>,
    },
    Assign {
        key: String,
        value: Value,
    },
    Unset {
        key: String,
    },
    Add {
        value: Value,
    },
    Remove {
        value: Value,
    },
    Count {
        diff: i64,
    },
    Cell {
        value: Value,
    },
    Clear,
}

/// docs/spec/fields/merge.yaml, Row
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub writer: Writer,
    pub counter: u64,
    pub stamp: u64,
    pub frontier: Frontier,
    pub ops: Vec<Op>,
}

const INSERT: u8 = 0x01;
const DELETE: u8 = 0x02;
const MARK: u8 = 0x03;
const PLACE: u8 = 0x04;
const MOVE: u8 = 0x05;
const RETRACT: u8 = 0x06;
const ASSIGN: u8 = 0x08;
const UNSET: u8 = 0x09;
const ADD: u8 = 0x0A;
const REMOVE: u8 = 0x0B;
const COUNT: u8 = 0x0C;
const CELL: u8 = 0x0D;
const CLEAR: u8 = 0x0E;

pub(super) fn write_side(out: &mut Bytes, side: Side) {
    out.byte(match side {
        Side::Left => 0,
        Side::Right => 1,
    });
}

pub(super) fn read_side(reader: &mut Reader<'_>) -> Result<Side, Refusal> {
    Ok(match reader.tag(2)? {
        0 => Side::Left,
        _ => Side::Right,
    })
}

fn read_u64(reader: &mut Reader<'_>) -> Result<u64, Refusal> {
    let at = reader.at();
    let value = reader.u64()?;
    if value > SAFE {
        return Err(reader.refusal_at(at, "a u64 within a safe integer"));
    }
    Ok(value)
}

impl Op {
    #[must_use]
    pub fn minted(&self) -> u64 {
        match &self.form {
            Form::Insert { text, .. } => text.chars().count() as u64,
            Form::Place { values, .. } => values.len() as u64,
            Form::Move { .. } => 1,
            _ => 0,
        }
    }

    pub fn mints(&self, each: &mut dyn FnMut(Id)) {
        if let Some((first, last)) = self.run() {
            for clock in first.clock..=last.clock {
                each(Id {
                    writer: first.writer,
                    clock,
                });
            }
        }
    }

    /// The first and last ids this op mints: docs/spec/fields/ids.yaml, Counter.
    #[must_use]
    pub fn run(&self) -> Option<(Id, Id)> {
        let (first, len) = match &self.form {
            Form::Insert { first, text, .. } => (first, text.chars().count()),
            Form::Place { first, values, .. } => (first, values.len()),
            Form::Move { key, .. } => (key, 1),
            _ => return None,
        };
        let last = u32::try_from(len).ok()?.checked_sub(1)?;
        Some((*first, first.add(last)))
    }

    pub fn names(&self, each: &mut dyn FnMut(Id, bool)) {
        for step in &self.path {
            if let Step::Item(item) = step {
                each(*item, false);
            }
        }
        let origins = |left: &Option<Id>, right: &Option<Id>, each: &mut dyn FnMut(Id, bool)| {
            for id in left.iter().chain(right) {
                each(*id, true);
            }
        };
        match &self.form {
            Form::Insert { left, right, .. } => origins(left, right, each),
            Form::Delete { first, last } | Form::Mark { first, last, .. } => {
                each(*first, true);
                each(*last, true);
            }
            Form::Place {
                parent,
                left,
                right,
                ..
            } => {
                if let Some(id) = parent {
                    each(*id, false);
                }
                origins(left, right, each);
            }
            Form::Move {
                item,
                parent,
                left,
                right,
                ..
            } => {
                each(*item, false);
                if let Some(id) = parent {
                    each(*id, false);
                }
                origins(left, right, each);
            }
            Form::Retract { items } => {
                for item in items {
                    each(*item, false);
                }
            }
            _ => {}
        }
    }

    pub(super) fn same_mint(&self, other: &Self) -> bool {
        self.path == other.path
            && match (&self.form, &other.form) {
                (
                    Form::Insert { first, text, .. },
                    Form::Insert {
                        first: other_first,
                        text: other_text,
                        ..
                    },
                ) => first == other_first && text == other_text,
                (
                    Form::Place {
                        parent,
                        first,
                        values,
                        ..
                    },
                    Form::Place {
                        parent: other_parent,
                        first: other_first,
                        values: other_values,
                        ..
                    },
                ) => parent == other_parent && first == other_first && values == other_values,
                (
                    Form::Move {
                        item, key, parent, ..
                    },
                    Form::Move {
                        item: other_item,
                        key: other_key,
                        parent: other_parent,
                        ..
                    },
                ) => item == other_item && key == other_key && parent == other_parent,
                _ => false,
            }
    }

    pub(super) const fn parent(&self) -> Option<&Id> {
        match &self.form {
            Form::Place { parent, .. } | Form::Move { parent, .. } => parent.as_ref(),
            _ => None,
        }
    }

    pub(super) const fn ranged(&self) -> bool {
        matches!(self.form, Form::Delete { .. } | Form::Mark { .. })
    }

    #[expect(clippy::too_many_lines, reason = "one encoding per op form")]
    pub fn write(&self, out: &mut Bytes, ids: &mut Writers) {
        Step::write(&self.path, out, ids);
        match &self.form {
            Form::Insert {
                left,
                right,
                side,
                first,
                text,
            } => {
                out.byte(INSERT);
                ids.opt_id(out, left.as_ref());
                ids.opt_id(out, right.as_ref());
                write_side(out, *side);
                ids.id(out, first);
                out.str(text);
            }
            Form::Delete { first, last } => {
                out.byte(DELETE);
                ids.id(out, first);
                ids.id(out, last);
            }
            Form::Mark {
                first,
                last,
                key,
                value,
            } => {
                out.byte(MARK);
                ids.id(out, first);
                ids.id(out, last);
                out.str(key);
                out.option(value.as_ref(), &mut |out, value| value.write(out));
            }
            Form::Place {
                parent,
                left,
                right,
                side,
                first,
                values,
            } => {
                out.byte(PLACE);
                ids.opt_id(out, parent.as_ref());
                ids.opt_id(out, left.as_ref());
                ids.opt_id(out, right.as_ref());
                write_side(out, *side);
                ids.id(out, first);
                out.count(values.len());
                for value in values {
                    value.write(out);
                }
            }
            Form::Move {
                item,
                key,
                parent,
                left,
                right,
                side,
            } => {
                out.byte(MOVE);
                ids.id(out, item);
                ids.id(out, key);
                ids.opt_id(out, parent.as_ref());
                ids.opt_id(out, left.as_ref());
                ids.opt_id(out, right.as_ref());
                write_side(out, *side);
            }
            Form::Retract { items } => {
                out.byte(RETRACT);
                out.count(items.len());
                for item in items {
                    ids.id(out, item);
                }
            }
            Form::Assign { key, value } => {
                out.byte(ASSIGN);
                out.str(key);
                value.write(out);
            }
            Form::Unset { key } => {
                out.byte(UNSET);
                out.str(key);
            }
            Form::Add { value } => {
                out.byte(ADD);
                value.write(out);
            }
            Form::Remove { value } => {
                out.byte(REMOVE);
                value.write(out);
            }
            Form::Count { diff } => {
                out.byte(COUNT);
                out.i64(*diff);
            }
            Form::Cell { value } => {
                out.byte(CELL);
                value.write(out);
            }
            Form::Clear => out.byte(CLEAR),
        }
    }

    pub fn read(reader: &mut Reader<'_>, ids: &mut Writers) -> Result<Self, Refusal> {
        let path = Step::read(reader, ids)?;
        let at = reader.at();
        let form = match reader.byte()? {
            INSERT => Form::Insert {
                left: ids.read_opt_id(reader)?,
                right: ids.read_opt_id(reader)?,
                side: read_side(reader)?,
                first: ids.read_id(reader)?,
                text: reader.str()?,
            },
            DELETE => Form::Delete {
                first: ids.read_id(reader)?,
                last: ids.read_id(reader)?,
            },
            MARK => Form::Mark {
                first: ids.read_id(reader)?,
                last: ids.read_id(reader)?,
                key: reader.str()?,
                value: reader.option(&mut |reader| Value::read(reader))?,
            },
            PLACE => {
                let parent = ids.read_opt_id(reader)?;
                let left = ids.read_opt_id(reader)?;
                let right = ids.read_opt_id(reader)?;
                let side = read_side(reader)?;
                let first = ids.read_id(reader)?;
                let count = reader.count()?;
                let mut values = Vec::with_capacity(count.min(1024));
                for _ in 0..count {
                    values.push(Value::read(reader)?);
                }
                Form::Place {
                    parent,
                    left,
                    right,
                    side,
                    first,
                    values,
                }
            }
            MOVE => Form::Move {
                item: ids.read_id(reader)?,
                key: ids.read_id(reader)?,
                parent: ids.read_opt_id(reader)?,
                left: ids.read_opt_id(reader)?,
                right: ids.read_opt_id(reader)?,
                side: read_side(reader)?,
            },
            RETRACT => {
                let count = reader.count()?;
                let mut items = Vec::with_capacity(count.min(1024));
                for _ in 0..count {
                    items.push(ids.read_id(reader)?);
                }
                Form::Retract { items }
            }
            ASSIGN => Form::Assign {
                key: reader.str()?,
                value: Value::read(reader)?,
            },
            UNSET => Form::Unset { key: reader.str()? },
            ADD => Form::Add {
                value: Value::read(reader)?,
            },
            REMOVE => Form::Remove {
                value: Value::read(reader)?,
            },
            COUNT => Form::Count {
                diff: reader.i64()?,
            },
            CELL => Form::Cell {
                value: Value::read(reader)?,
            },
            CLEAR => Form::Clear,
            _ => return Err(reader.refusal_at(at, "an op")),
        };
        Ok(Self { path, form })
    }

    /// The ops' encoding summed as it is written, never held.
    pub(super) fn sum(ops: &[Self]) -> u64 {
        let mut out = Bytes::summing();
        let mut ids = Writers::default();
        out.count(ops.len());
        for op in ops {
            op.write(&mut out, &mut ids);
        }
        out.summed()
    }

    /// docs/spec/fields/merge.yaml, Merged
    #[must_use]
    pub fn bytes(ops: &[Self]) -> Vec<u8> {
        let mut out = Bytes::new();
        let mut ids = Writers::default();
        out.count(ops.len());
        for op in ops {
            op.write(&mut out, &mut ids);
        }
        out.finish()
    }
}

/// docs/spec/fields/merge.yaml, Named: a writer's last logged row as a reader holds it, the
/// row its writer's next logged row is spelled against.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Base {
    pub counter: u64,
    pub stamp: u64,
    pub frontier: Frontier,
}

/// docs/spec/fields/merge.yaml, Named: each writer's last logged row a reader holds, in writer
/// order.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Bases(Vec<(Writer, Base)>);

impl Bases {
    #[must_use]
    pub fn new(mut entries: Vec<(Writer, Base)>) -> Self {
        entries.sort_unstable_by_key(|(writer, _)| *writer);
        entries.dedup_by(|later, earlier| later.0 == earlier.0);
        Self(entries)
    }

    #[must_use]
    pub fn entries(&self) -> &[(Writer, Base)] {
        &self.0
    }

    #[must_use]
    pub fn get(&self, writer: &Writer) -> Option<&Base> {
        self.0
            .binary_search_by(|(held, _)| held.cmp(writer))
            .ok()
            .map(|at| &self.0[at].1)
    }

    /// Holds `row` as its writer's last logged row, unless one past it is held.
    /// `row` moved in as its writer's base where its counter rises.
    fn moved(&mut self, row: Row) -> Moved {
        let base = Base {
            counter: row.counter,
            stamp: row.stamp,
            frontier: row.frontier,
        };
        match self.0.binary_search_by(|(held, _)| held.cmp(&row.writer)) {
            Ok(at) if self.0[at].1.counter < base.counter => {
                Moved::Replaced(std::mem::replace(&mut self.0[at].1, base))
            }
            Ok(_) => Moved::Kept,
            Err(at) => {
                self.0.insert(at, (row.writer, base));
                Moved::Added
            }
        }
    }

    /// `writer`'s base put back as `moved` replaced it.
    fn restore(&mut self, writer: &Writer, replaced: Option<Base>) {
        let at = self.0.binary_search_by(|(held, _)| held.cmp(writer));
        match (at, replaced) {
            (Ok(at), Some(base)) => self.0[at].1 = base,
            (Ok(at), None) => drop(self.0.remove(at)),
            (Err(at), Some(base)) => self.0.insert(at, (*writer, base)),
            (Err(_), None) => {}
        }
    }

    pub fn advance(&mut self, row: &Row) {
        match self.0.binary_search_by(|(held, _)| held.cmp(&row.writer)) {
            Ok(at) => {
                let base = &mut self.0[at].1;
                if row.counter > base.counter {
                    base.counter = row.counter;
                    base.stamp = row.stamp;
                    base.frontier.0.clone_from(&row.frontier.0);
                }
            }
            Err(at) => self.0.insert(
                at,
                (
                    row.writer,
                    Base {
                        counter: row.counter,
                        stamp: row.stamp,
                        frontier: row.frontier.clone(),
                    },
                ),
            ),
        }
    }

    /// `row` spelled against its writer's last logged row: docs/spec/fields/merge.yaml, Named.
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn spell(&self, row: &Row) -> Vec<u8> {
        let base = self
            .get(&row.writer)
            .filter(|base| base.counter > 0 && base.counter < row.counter);
        let (counter, stamp, entries) = base.map_or((0, 0, &[][..]), |base| {
            (base.counter, base.stamp, base.frontier.entries())
        });
        let prior = |writer: &Writer| {
            let held = base.map_or_default(|base| base.frontier.get(writer));
            if *writer == row.writer {
                held.max(counter)
            } else {
                held
            }
        };
        let mut out = Bytes::new();
        out.raw(&row.writer.0);
        out.u64(row.counter);
        out.u64(if base.is_some() {
            row.counter - counter
        } else {
            0
        });
        out.i64(row.stamp.cast_signed().wrapping_sub(stamp.cast_signed()));
        let raised = |(writer, known): &&(Writer, u64)| *known > prior(writer);
        out.count(row.frontier.0.iter().filter(raised).count());
        for (writer, known) in row.frontier.0.iter().filter(raised) {
            if let Ok(at) = entries.binary_search_by(|(held, _)| held.cmp(writer)) {
                out.u64(at as u64 + 1);
            } else {
                out.u64(0);
                out.raw(&writer.0);
            }
            out.u64(*known);
        }
        let mut ids = Writers::default();
        for (writer, _) in &row.frontier.0 {
            ids.spelled(writer);
        }
        out.count(row.ops.len());
        for op in &row.ops {
            op.write(&mut out, &mut ids);
        }
        out.finish()
    }

    /// `row` logged as the deployment logs it (docs/spec/fields/log.yaml, Spelled): closed over its
    /// writer's last logged row and spelled against it, which it then stands for.
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn log(&mut self, row: &Row) -> Vec<u8> {
        let mut closed = row.clone();
        if let Some(base) = self
            .get(&row.writer)
            .filter(|base| base.counter < row.counter)
        {
            for (writer, counter) in base.frontier.entries() {
                closed.frontier.raise(*writer, *counter);
            }
            closed.frontier.raise(row.writer, base.counter);
        }
        let bytes = self.spell(&closed);
        self.advance(&closed);
        bytes
    }

    /// A named row read against its writer's last logged row, or `None` where this reader holds
    /// another row of that writer than the one it stands on: docs/spec/fields/merge.yaml, Named.
    #[cfg(feature = "counters")]
    pub fn read(&self, bytes: &[u8]) -> Result<Option<Row>, Refusal> {
        named(bytes, &|writer| self.get(writer).map(Base::held))
    }
}

impl Base {
    /// docs/spec/fields/merge.yaml, Named: the base as its reader keeps it.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::with_capacity(3 * 10 + self.frontier.0.len() * (WRITER + 10));
        out.u64(self.counter);
        out.u64(self.stamp);
        out.count(self.frontier.0.len());
        for (writer, counter) in &self.frontier.0 {
            out.raw(&writer.0);
            out.u64(*counter);
        }
        out.finish()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let counter = read_u64(&mut reader)?;
        let stamp = read_u64(&mut reader)?;
        let count = reader.count()?;
        let mut known = Vec::with_capacity(count.min(1024));
        for _ in 0..count {
            let at = reader.at();
            let writer = Writer(reader.array::<WRITER>()?);
            let held = read_u64(&mut reader)?;
            if known.last().is_some_and(|(last, _)| *last >= writer) || held == 0 {
                return Err(reader.refusal_at(at, "a frontier in writer order"));
            }
            known.push((writer, held));
        }
        reader.finish()?;
        Ok(Self {
            counter,
            stamp,
            frontier: Frontier(known),
        })
    }

    const fn held(&self) -> Held<'_> {
        Held {
            counter: self.counter,
            stamp: self.stamp,
            frontier: &self.frontier,
        }
    }
}

/// The row a named row stands on, as a reader holds it: a base, or a row read before it.
#[derive(Clone, Copy)]
struct Held<'a> {
    counter: u64,
    stamp: u64,
    frontier: &'a Frontier,
}

/// What moving a row into the bases did.
enum Moved {
    /// Its writer's base stood at its counter or past it.
    Kept,
    /// It replaced this base.
    Replaced(Base),
    /// Its writer had none.
    Added,
}

/// docs/spec/fields/merge.yaml, Named: one feed page's rows read against the bases they stand
/// on, each later row of a writer against the row before it. Its reader loads the base of each
/// writer the page names before its first row of that writer, so a page costs the bases of the
/// writers it names, never the field's every writer. Each row's frontier moves into the bases
/// once the next row is read, the one it replaces kept to put back, so a page of one row keeps
/// nothing; `through` answers only the bases the page's first rows moved.
#[derive(Default)]
pub struct Reading {
    bases: Bases,
    /// The writers loaded with no base, in writer order.
    absent: Vec<Writer>,
    last: Option<Row>,
    /// Rows read, `last` among them.
    read: usize,
    /// Each moved row's index, writer and the base it replaced, in the order they moved.
    moved: Vec<(usize, Writer, Option<Base>)>,
}

impl Reading {
    /// The writer of a named row, whose base its reader loads before reading it.
    pub fn writer(bytes: &[u8]) -> Result<Writer, Refusal> {
        Ok(Writer(Reader::new(bytes).array::<WRITER>()?))
    }

    /// Whether `writer`'s base is loaded, or loaded as absent.
    #[must_use]
    pub fn holds(&self, writer: &Writer) -> bool {
        self.bases.get(writer).is_some() || self.absent.binary_search(writer).is_ok()
    }

    /// `writer`'s base as its reader keeps it, `None` where it keeps none.
    pub fn load(&mut self, writer: Writer, base: Option<Base>) {
        match base {
            Some(base) => self.bases.restore(&writer, Some(base)),
            None => {
                if let Err(at) = self.absent.binary_search(&writer) {
                    self.absent.insert(at, writer);
                }
            }
        }
    }

    /// The page's next row, or `None` where this reader holds another row of its writer than
    /// the one it stands on.
    pub fn read(&mut self, bytes: &[u8]) -> Result<Option<&Row>, Refusal> {
        if let Some(row) = self.last.take() {
            let (index, writer) = (self.read - 1, row.writer);
            match self.bases.moved(row) {
                Moved::Kept => {}
                Moved::Replaced(base) => self.moved.push((index, writer, Some(base))),
                Moved::Added => self.moved.push((index, writer, None)),
            }
        }
        let bases = &self.bases;
        let Some(row) = named(bytes, &|writer| bases.get(writer).map(Base::held))? else {
            return Ok(None);
        };
        self.read += 1;
        Ok(Some(self.last.insert(row)))
    }

    /// The bases the page's first `through` rows moved, each writer's last of them.
    #[must_use]
    pub fn through(mut self, through: usize) -> Bases {
        let mut last = None;
        if let Some(row) = self.last.take()
            && self.read <= through
        {
            last = Some(row.writer);
            drop(self.bases.moved(row));
        }
        while let Some(&(index, ..)) = self.moved.last() {
            if index < through {
                break;
            }
            if let Some((_, writer, replaced)) = self.moved.pop() {
                self.bases.restore(&writer, replaced);
            }
        }
        self.moved.sort_unstable_by_key(|(_, writer, _)| *writer);
        let moved = &self.moved;
        self.bases.0.retain(|(writer, _)| {
            last == Some(*writer)
                || moved
                    .binary_search_by(|(_, held, _)| held.cmp(writer))
                    .is_ok()
        });
        self.bases
    }
}

/// A named row read against `base`, its writer's row it stands on: docs/spec/fields/merge.yaml,
/// Named.
fn named<'a>(
    bytes: &[u8],
    base: &dyn Fn(&Writer) -> Option<Held<'a>>,
) -> Result<Option<Row>, Refusal> {
    let mut reader = Reader::new(bytes);
    let writer = Writer(reader.array::<WRITER>()?);
    let counter = read_u64(&mut reader)?;
    let at = reader.at();
    let below = reader.u64()?;
    let base = if below == 0 {
        None
    } else {
        let stands = counter
            .checked_sub(below)
            .filter(|stands| *stands > 0)
            .ok_or_else(|| reader.refusal_at(at, "a base below its row"))?;
        match base(&writer) {
            Some(base) if base.counter == stands => Some(base),
            _ => return Ok(None),
        }
    };
    let at = reader.at();
    let stamp = base
        .map_or_default(|base| base.stamp)
        .cast_signed()
        .checked_add(reader.i64()?)
        .and_then(|stamp| u64::try_from(stamp).ok())
        .filter(|stamp| *stamp <= SAFE)
        .ok_or_else(|| reader.refusal_at(at, "a stamp within a safe integer"))?;
    let entries = base.map_or(&[][..], |base| base.frontier.entries());
    let count = reader.count()?;
    let mut scan = reader.clone();
    let mut fresh = usize::from(
        base.is_some()
            && entries
                .binary_search_by(|(named, _)| named.cmp(&writer))
                .is_err(),
    );
    for _ in 0..count {
        if scan.u64()? == 0 {
            scan.array::<WRITER>()?;
            fresh += 1;
        }
        scan.u64()?;
    }
    let mut known = Vec::with_capacity(entries.len() + fresh);
    known.extend_from_slice(entries);
    let mut frontier = Frontier(known);
    if let Some(base) = base {
        frontier.raise(writer, base.counter);
    }
    let mut last: Option<Writer> = None;
    for _ in 0..count {
        let at = reader.at();
        let place = usize::try_from(reader.u64()?).unwrap_or(usize::MAX);
        let named = match place.checked_sub(1) {
            None => Writer(reader.array::<WRITER>()?),
            Some(place) => {
                entries
                    .get(place)
                    .ok_or_else(|| reader.refusal_at(at, "a writer its base names"))?
                    .0
            }
        };
        let raised = read_u64(&mut reader)?;
        if last.is_some_and(|last| last >= named) || raised <= frontier.get(&named) {
            return Err(reader.refusal_at(at, "a delta in writer order that raises"));
        }
        last = Some(named);
        frontier.raise(named, raised);
    }
    let mut ids = Writers::default();
    for (named, _) in &frontier.0 {
        ids.held(named);
    }
    let count = reader.count()?;
    let mut ops = Vec::with_capacity(count.min(1024));
    for _ in 0..count {
        ops.push(Op::read(&mut reader, &mut ids)?);
    }
    reader.finish()?;
    Ok(Some(Row {
        writer,
        counter,
        stamp,
        frontier,
        ops,
    }))
}

impl Row {
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        let mut ids = Writers::default();
        out.raw(&self.writer.0);
        out.u64(self.counter);
        out.u64(self.stamp);
        out.count(self.frontier.0.len());
        for (writer, counter) in &self.frontier.0 {
            ids.writer(&mut out, writer);
            out.u64(*counter);
        }
        out.count(self.ops.len());
        for op in &self.ops {
            op.write(&mut out, &mut ids);
        }
        out.finish()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let mut ids = Writers::default();
        let writer = Writer(reader.array::<WRITER>()?);
        let counter = read_u64(&mut reader)?;
        let stamp = read_u64(&mut reader)?;
        let count = reader.count()?;
        let mut known = Vec::with_capacity(count.min(1024));
        for _ in 0..count {
            let at = reader.at();
            let held = ids.read_writer(&mut reader)?;
            let counter = read_u64(&mut reader)?;
            if known.last().is_some_and(|(last, _)| *last >= held) || counter == 0 {
                return Err(reader.refusal_at(at, "a frontier in writer order"));
            }
            known.push((held, counter));
        }
        let count = reader.count()?;
        let mut ops = Vec::with_capacity(count.min(1024));
        for _ in 0..count {
            ops.push(Op::read(&mut reader, &mut ids)?);
        }
        reader.finish()?;
        Ok(Self {
            writer,
            counter,
            stamp,
            frontier: Frontier(known),
            ops,
        })
    }
}
