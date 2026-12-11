//! docs/spec/fields/ids.yaml, Expected

use value::{Reader, Refusal, Value, Writer as Bytes};

use crate::codec::Writers;
use crate::id::{Id, SAFE};

#[derive(Clone, Debug, Eq, Hash, PartialEq, Ord, PartialOrd)]
pub enum Step {
    Key(String),
    Item(Id),
}

pub type Path = Vec<Step>;

#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Insert {
        rank: u32,
        text: String,
    },
    Delete {
        rank: u32,
        len: u32,
    },
    /// docs/spec/fields/conflicts.yaml, Marks
    Mark {
        from: u32,
        to: u32,
        key: String,
        value: Option<Value>,
        covers: Vec<(Id, u32)>,
    },
    Place {
        parent: Option<Id>,
        rank: u32,
        values: Vec<Value>,
    },
    Retract {
        parent: Option<Id>,
        rank: u32,
        id: Id,
    },
    Move {
        from: Option<Id>,
        at: u32,
        to: Option<Id>,
        rank: u32,
        id: Id,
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
    /// docs/spec/fields/conflicts.yaml, Exact
    Count {
        delta: i64,
    },
    Cell {
        value: Value,
    },
    Clear,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Edit {
    pub path: Path,
    pub change: Change,
}

const CHANGES: u64 = 13;

impl Step {
    const PRESENCE: &'static str = "$presence";

    /// docs/spec/fields/log.yaml, Removed
    #[must_use]
    pub fn presence() -> Path {
        vec![Self::Key(Self::PRESENCE.to_owned())]
    }

    #[must_use]
    pub fn present(path: &[Self]) -> bool {
        matches!(path, [Self::Key(key)] if key == Self::PRESENCE)
    }

    pub fn write(path: &[Self], out: &mut Bytes, ids: &mut Writers) {
        out.count(path.len());
        for step in path {
            match step {
                Self::Key(key) => {
                    out.byte(0);
                    out.str(key);
                }
                Self::Item(id) => {
                    out.byte(1);
                    ids.id(out, id);
                }
            }
        }
    }

    pub fn read(reader: &mut Reader<'_>, ids: &mut Writers) -> Result<Path, Refusal> {
        let count = reader.count()?;
        let mut path = Vec::with_capacity(count);
        for _ in 0..count {
            path.push(match reader.tag(2)? {
                0 => Self::Key(reader.str()?),
                _ => Self::Item(ids.read_id(reader)?),
            });
        }
        Ok(path)
    }

    #[must_use]
    pub fn child(path: &[Self], step: Self) -> Path {
        let mut out = Vec::with_capacity(path.len() + 1);
        out.extend_from_slice(path);
        out.push(step);
        out
    }
}

fn write_value(out: &mut Bytes, value: Option<&Value>) {
    out.option(value, &mut |out, value| value.write(out));
}

fn read_value(reader: &mut Reader<'_>) -> Result<Option<Value>, Refusal> {
    reader.option(&mut |reader| Value::read(reader))
}

impl Edit {
    #[must_use]
    pub fn minted(&self) -> u64 {
        match &self.change {
            Change::Insert { text, .. } => text.chars().count() as u64,
            Change::Place { values, .. } => values.len() as u64,
            _ => 0,
        }
    }

    pub fn write(&self, out: &mut Bytes, ids: &mut Writers) {
        Step::write(&self.path, out, ids);
        match &self.change {
            Change::Insert { rank, text } => {
                out.byte(0);
                out.u32(*rank);
                out.str(text);
            }
            Change::Delete { rank, len } => {
                out.byte(1);
                out.u32(*rank);
                out.u32(*len);
            }
            Change::Mark {
                from,
                to,
                key,
                value,
                covers,
            } => {
                out.byte(2);
                out.u32(*from);
                out.u32(*to);
                out.str(key);
                write_value(out, value.as_ref());
                out.count(covers.len());
                for (first, count) in covers {
                    ids.id(out, first);
                    out.u32(*count);
                }
            }
            Change::Place {
                parent,
                rank,
                values,
            } => {
                out.byte(3);
                ids.opt_id(out, parent.as_ref());
                out.u32(*rank);
                out.count(values.len());
                for value in values {
                    value.write(out);
                }
            }
            Change::Retract { parent, rank, id } => {
                out.byte(4);
                ids.opt_id(out, parent.as_ref());
                out.u32(*rank);
                ids.id(out, id);
            }
            Change::Move {
                from,
                at,
                to,
                rank,
                id,
            } => {
                out.byte(5);
                ids.opt_id(out, from.as_ref());
                out.u32(*at);
                ids.opt_id(out, to.as_ref());
                out.u32(*rank);
                ids.id(out, id);
            }
            Change::Assign { key, value } => {
                out.byte(6);
                out.str(key);
                value.write(out);
            }
            Change::Unset { key } => {
                out.byte(7);
                out.str(key);
            }
            Change::Add { value } => {
                out.byte(8);
                value.write(out);
            }
            Change::Remove { value } => {
                out.byte(9);
                value.write(out);
            }
            Change::Count { delta } => {
                out.byte(10);
                out.i64(*delta);
            }
            Change::Cell { value } => {
                out.byte(11);
                value.write(out);
            }
            Change::Clear => out.byte(12),
        }
    }

    pub fn read(reader: &mut Reader<'_>, ids: &mut Writers) -> Result<Self, Refusal> {
        let path = Step::read(reader, ids)?;
        let change = match reader.tag(CHANGES)? {
            0 => Change::Insert {
                rank: reader.u32()?,
                text: reader.str()?,
            },
            1 => Change::Delete {
                rank: reader.u32()?,
                len: reader.u32()?,
            },
            2 => {
                let from = reader.u32()?;
                let to = reader.u32()?;
                let key = reader.str()?;
                let value = read_value(reader)?;
                let count = reader.count()?;
                let mut covers = Vec::with_capacity(count);
                for _ in 0..count {
                    covers.push((ids.read_id(reader)?, reader.u32()?));
                }
                Change::Mark {
                    from,
                    to,
                    key,
                    value,
                    covers,
                }
            }
            3 => {
                let parent = ids.read_opt_id(reader)?;
                let rank = reader.u32()?;
                let count = reader.count()?;
                let mut values = Vec::with_capacity(count);
                for _ in 0..count {
                    values.push(Value::read(reader)?);
                }
                Change::Place {
                    parent,
                    rank,
                    values,
                }
            }
            4 => Change::Retract {
                parent: ids.read_opt_id(reader)?,
                rank: reader.u32()?,
                id: ids.read_id(reader)?,
            },
            5 => Change::Move {
                from: ids.read_opt_id(reader)?,
                at: reader.u32()?,
                to: ids.read_opt_id(reader)?,
                rank: reader.u32()?,
                id: ids.read_id(reader)?,
            },
            6 => Change::Assign {
                key: reader.str()?,
                value: Value::read(reader)?,
            },
            7 => Change::Unset { key: reader.str()? },
            8 => Change::Add {
                value: Value::read(reader)?,
            },
            9 => Change::Remove {
                value: Value::read(reader)?,
            },
            10 => {
                let at = reader.at();
                let delta = reader.i64()?;
                if delta.unsigned_abs() > SAFE {
                    return Err(reader.refusal_at(at, "a difference within a safe integer"));
                }
                Change::Count { delta }
            }
            11 => Change::Cell {
                value: Value::read(reader)?,
            },
            _ => Change::Clear,
        };
        Ok(Self { path, change })
    }

    pub fn write_all(edits: &[Self], out: &mut Bytes) {
        let mut ids = Writers::default();
        out.count(edits.len());
        for edit in edits {
            edit.write(out, &mut ids);
        }
    }

    pub fn read_all(reader: &mut Reader<'_>) -> Result<Vec<Self>, Refusal> {
        let mut ids = Writers::default();
        let count = reader.count()?;
        let mut edits = Vec::with_capacity(count);
        for _ in 0..count {
            edits.push(Self::read(reader, &mut ids)?);
        }
        Ok(edits)
    }

    #[must_use]
    pub fn bytes(edits: &[Self]) -> Vec<u8> {
        let mut out = Bytes::new();
        Self::write_all(edits, &mut out);
        out.finish()
    }

    pub fn decode(bytes: &[u8]) -> Result<Vec<Self>, Refusal> {
        let mut reader = Reader::new(bytes);
        let edits = Self::read_all(&mut reader)?;
        reader.finish()?;
        Ok(edits)
    }
}
