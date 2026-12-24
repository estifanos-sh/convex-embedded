//! docs/spec/fields/log.yaml, Second

use value::{Reader, Refusal, Writer as Bytes};

use super::row::{Form, Frontier, Op, Row, Side, read_side, write_side};
use crate::codec::Writers;
use crate::id::Id;

/// docs/spec/fields/log.yaml, Second
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Place {
        left: Option<Id>,
        right: Option<Id>,
        side: Side,
    },
    Range {
        first: Id,
        last: Id,
    },
    Items(Vec<usize>),
    Left,
}

/// docs/spec/fields/log.yaml, Second
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Delta {
    pub lowered: Vec<(usize, u64)>,
    pub changes: Vec<(usize, Change)>,
}

/// docs/spec/fields/log.yaml, Second
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Second {
    #[default]
    Same,
    Either(Delta),
    Sole,
}

impl Change {
    const fn fits(&self, form: &Form) -> bool {
        match self {
            Self::Place { .. } => matches!(
                form,
                Form::Insert { .. } | Form::Place { .. } | Form::Move { .. }
            ),
            Self::Range { .. } => matches!(form, Form::Delete { .. } | Form::Mark { .. }),
            Self::Items(_) => matches!(form, Form::Retract { .. }),
            Self::Left => matches!(
                form,
                Form::Delete { .. }
                    | Form::Retract { .. }
                    | Form::Move { .. }
                    | Form::Unset { .. }
                    | Form::Remove { .. }
                    | Form::Clear
            ),
        }
    }
}

impl Op {
    fn changed(&self, change: &Change) -> Option<Self> {
        let mut form = self.form.clone();
        match (&mut form, change) {
            (_, Change::Left) => return None,
            (
                Form::Insert {
                    left, right, side, ..
                }
                | Form::Place {
                    left, right, side, ..
                }
                | Form::Move {
                    left, right, side, ..
                },
                Change::Place {
                    left: to_left,
                    right: to_right,
                    side: to_side,
                },
            ) => (*left, *right, *side) = (*to_left, *to_right, *to_side),
            (
                Form::Delete { first, last } | Form::Mark { first, last, .. },
                Change::Range {
                    first: to_first,
                    last: to_last,
                },
            ) => (*first, *last) = (*to_first, *to_last),
            (Form::Retract { items }, Change::Items(out)) => {
                let mut at = 0;
                items.retain(|_| {
                    at += 1;
                    out.binary_search(&(at - 1)).is_err()
                });
            }
            _ => {}
        }
        Some(Self {
            path: self.path.clone(),
            form,
        })
    }
}

impl Delta {
    #[must_use]
    pub const fn empty(&self) -> bool {
        self.lowered.is_empty() && self.changes.is_empty()
    }

    #[must_use]
    pub fn derive(&self, row: &Row) -> Row {
        let mut known = row.frontier.entries().to_vec();
        for (at, counter) in &self.lowered {
            known[*at].1 = *counter;
        }
        let mut changes = self.changes.iter().peekable();
        let ops = row
            .ops
            .iter()
            .enumerate()
            .filter_map(|(at, op)| match changes.next_if(|(of, _)| *of == at) {
                Some((_, change)) => op.changed(change),
                None => Some(op.clone()),
            })
            .collect();
        Row {
            writer: row.writer,
            counter: row.counter,
            stamp: row.stamp,
            frontier: Frontier::new(known),
            ops,
        }
    }

    fn write(&self, out: &mut Bytes, row: &Row) {
        let mut ids = Writers::default();
        for (writer, _) in row.frontier.entries() {
            ids.spelled(writer);
        }
        let gap = |out: &mut Bytes, next: &mut usize, at: usize| {
            out.count(at - *next);
            *next = at + 1;
        };
        let mut next = 0;
        out.count(self.lowered.len());
        for (at, counter) in &self.lowered {
            gap(out, &mut next, *at);
            out.u64(*counter);
        }
        let mut next = 0;
        out.count(self.changes.len());
        for (at, change) in &self.changes {
            gap(out, &mut next, *at);
            match change {
                Change::Place { left, right, side } => {
                    out.byte(0);
                    ids.opt_id(out, left.as_ref());
                    ids.opt_id(out, right.as_ref());
                    write_side(out, *side);
                }
                Change::Range { first, last } => {
                    out.byte(1);
                    ids.id(out, first);
                    ids.id(out, last);
                }
                Change::Items(items) => {
                    out.byte(2);
                    out.count(items.len());
                    let mut next = 0;
                    for item in items {
                        gap(out, &mut next, *item);
                    }
                }
                Change::Left => out.byte(3),
            }
        }
    }

    fn read(reader: &mut Reader<'_>, row: &Row) -> Result<Self, Refusal> {
        fn places<T>(
            reader: &mut Reader<'_>,
            of: usize,
            read: &mut dyn FnMut(&mut Reader<'_>, usize) -> Result<T, Refusal>,
        ) -> Result<Vec<(usize, T)>, Refusal> {
            let mut next = 0;
            let mut out = Vec::new();
            for _ in 0..reader.count()? {
                let start = reader.at();
                let at = reader
                    .count()?
                    .checked_add(next)
                    .filter(|at| *at < of)
                    .ok_or_else(|| reader.refusal_at(start, "a place its row holds"))?;
                out.push((at, read(reader, at)?));
                next = at + 1;
            }
            Ok(out)
        }
        let mut ids = Writers::default();
        for (writer, _) in row.frontier.entries() {
            ids.held(writer);
        }
        let entries = row.frontier.entries();
        let lowered = places(reader, entries.len(), &mut |reader, at| {
            let start = reader.at();
            let (writer, held) = entries[at];
            let counter = reader.u64()?;
            if counter < held && writer != row.writer {
                Ok(counter)
            } else {
                Err(reader.refusal_at(start, "another writer's entry lowered"))
            }
        })?;
        let changes = places(reader, row.ops.len(), &mut |reader, at| {
            let start = reader.at();
            let form = &row.ops[at].form;
            let change = match reader.tag(4)? {
                0 => Change::Place {
                    left: ids.read_opt_id(reader)?,
                    right: ids.read_opt_id(reader)?,
                    side: read_side(reader)?,
                },
                1 => Change::Range {
                    first: ids.read_id(reader)?,
                    last: ids.read_id(reader)?,
                },
                2 => {
                    let of = match form {
                        Form::Retract { items } => items.len(),
                        _ => 0,
                    };
                    Change::Items(
                        places(reader, of, &mut |_, _| Ok(()))?
                            .into_iter()
                            .map(|(at, ())| at)
                            .collect(),
                    )
                }
                _ => Change::Left,
            };
            if change.fits(form) {
                Ok(change)
            } else {
                Err(reader.refusal_at(start, "a change its op can take"))
            }
        })?;
        Ok(Self { lowered, changes })
    }
}

impl Second {
    /// docs/spec/fields/log.yaml, Second
    #[must_use]
    pub fn encode(&self, row: &Row) -> Option<Vec<u8>> {
        let mut out = Bytes::new();
        match self {
            Self::Same => return None,
            Self::Sole => out.byte(0),
            Self::Either(delta) => {
                out.byte(1);
                delta.write(&mut out, row);
            }
        }
        Some(out.finish())
    }

    /// docs/spec/sync/reclaim.yaml, Rotate
    pub fn decode(bytes: Option<&[u8]>, row: &Row) -> Result<Self, Refusal> {
        let Some(bytes) = bytes else {
            return Ok(Self::Same);
        };
        let mut reader = Reader::new(bytes);
        let second = match reader.tag(2)? {
            0 => Self::Sole,
            _ => Self::Either(Delta::read(&mut reader, row)?),
        };
        reader.finish()?;
        Ok(second)
    }
}
