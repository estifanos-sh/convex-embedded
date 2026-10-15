//! Map, set, count and cell (architecture v2 §4.6): a view tree only, one leaf a key, member or
//! slot (protocol §2.5's grammar), replaced and rehashed on its path. Their records and ops are
//! the same forms and mean the same on any `B`. Wave 3 (`trees-keyed`) builds placement and the
//! nested doc composition (§4.7) here.

use value::{Reader, Refusal, Value, Writer as Bytes};

#[derive(Clone, Debug, PartialEq)]
pub enum KeyedEdit {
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
    /// A count's difference in a record; the count it reaches at the head in an op.
    Count {
        value: f64,
    },
    Cell {
        value: Value,
    },
    Clear,
}

impl KeyedEdit {
    pub const ASSIGN: u8 = 0x08;
    pub const UNSET: u8 = 0x09;
    pub const ADD: u8 = 0x0A;
    pub const REMOVE: u8 = 0x0B;
    pub const COUNT: u8 = 0x0C;
    pub const CELL: u8 = 0x0D;
    pub const CLEAR: u8 = 0x0E;

    pub fn write(&self, out: &mut Bytes) {
        match self {
            Self::Assign { key, value } => {
                out.byte(Self::ASSIGN);
                out.str(key);
                value.write(out);
            }
            Self::Unset { key } => {
                out.byte(Self::UNSET);
                out.str(key);
            }
            Self::Add { value } => {
                out.byte(Self::ADD);
                value.write(out);
            }
            Self::Remove { value } => {
                out.byte(Self::REMOVE);
                value.write(out);
            }
            Self::Count { value } => {
                out.byte(Self::COUNT);
                Value::Float64(*value).write(out);
            }
            Self::Cell { value } => {
                out.byte(Self::CELL);
                value.write(out);
            }
            Self::Clear => out.byte(Self::CLEAR),
        }
    }

    pub fn read(tag: u8, reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        Ok(match tag {
            Self::ASSIGN => Self::Assign {
                key: reader.str()?,
                value: Value::read(reader)?,
            },
            Self::UNSET => Self::Unset { key: reader.str()? },
            Self::ADD => Self::Add {
                value: Value::read(reader)?,
            },
            Self::REMOVE => Self::Remove {
                value: Value::read(reader)?,
            },
            Self::COUNT => {
                let at = reader.at();
                match Value::read(reader)? {
                    Value::Float64(value) => Self::Count { value },
                    _ => return Err(reader.refusal_at(at, "a count")),
                }
            }
            Self::CELL => Self::Cell {
                value: Value::read(reader)?,
            },
            _ => Self::Clear,
        })
    }
}
