//! docs/spec/fields/merge.yaml, Row

use value::{Reader, Refusal, Value, Writer as Bytes};

use crate::id::{Id, SAFE, WRITER, Writer};
use crate::op::{Path, Step};
use crate::v2::codec::Writers;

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
