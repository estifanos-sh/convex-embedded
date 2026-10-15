//! Lists and their moves (architecture v2 §4.3, §4.4): an order tree of placements, each keyed by
//! its item's id (a first placement) or by the id its move minted (D11), and a view tree of items
//! by id. A retraction is a framed range, lazily tagged (`retractTag`) and materialized onto an
//! item's first placement as its `retracted` flag (§8.6). Wave 3 (`lists`) builds placement,
//! retraction, moves, fixups and view repairs; this module holds the forms and their bytes, which a
//! tree's sibling lists share (§4.5).

use value::{Reader, Refusal, Value, Writer as Bytes};

use crate::id::Id;

use super::codec;
use super::resolve::{Interval, Range};

/// A list or tree edit as a record carries it.
#[derive(Clone, Debug, PartialEq)]
pub enum ListEdit {
    /// `0x04 opt(parent) opt(leftKey) opt(rightKey) count value*`: items minted in order.
    Place {
        parent: Option<Id>,
        left: Option<Id>,
        right: Option<Id>,
        values: Vec<Value>,
    },
    /// `0x05 range`: the placements rendering between its ends.
    Retract(Range),
    /// `0x07 item leaves opt(parent) opt(leftKey) opt(rightKey)`: its new placement's key is
    /// minted, never written.
    Move {
        item: Id,
        leaves: Id,
        parent: Option<Id>,
        left: Option<Id>,
        right: Option<Id>,
    },
}

/// A list or tree op as a canonical entry carries it.
#[derive(Clone, Debug, PartialEq)]
pub enum ListOp {
    /// `0x04 opt(parent) opt(left) count (key opt(value))*`: right after `left`; an existing
    /// item's placement carries its key and no value, its run naming the item.
    Place {
        parent: Option<Id>,
        left: Option<Id>,
        items: Vec<(Id, Option<Value>)>,
    },
    /// `0x05 interval`: one head interval of a retraction.
    Retract(Interval),
    /// `0x06 target flags`: a placement taken out.
    Unplace {
        target: Id,
        retract: bool,
        fixup: bool,
    },
}

impl ListEdit {
    pub const PLACE: u8 = 0x04;
    pub const RETRACT: u8 = 0x05;
    pub const UNPLACE: u8 = 0x06;
    pub const MOVE: u8 = 0x07;

    pub fn write(&self, out: &mut Bytes) {
        match self {
            Self::Place {
                parent,
                left,
                right,
                values,
            } => {
                out.byte(Self::PLACE);
                codec::opt_id(out, parent.as_ref());
                codec::opt_id(out, left.as_ref());
                codec::opt_id(out, right.as_ref());
                out.count(values.len());
                for value in values {
                    value.write(out);
                }
            }
            Self::Retract(range) => {
                out.byte(Self::RETRACT);
                range.write(out);
            }
            Self::Move {
                item,
                leaves,
                parent,
                left,
                right,
            } => {
                out.byte(Self::MOVE);
                codec::id(out, item);
                codec::id(out, leaves);
                codec::opt_id(out, parent.as_ref());
                codec::opt_id(out, left.as_ref());
                codec::opt_id(out, right.as_ref());
            }
        }
    }

    pub fn read(tag: u8, reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        match tag {
            Self::PLACE => {
                let parent = codec::read_opt_id(reader)?;
                let left = codec::read_opt_id(reader)?;
                let right = codec::read_opt_id(reader)?;
                let count = reader.count()?;
                let mut values = Vec::with_capacity(count.min(256));
                for _ in 0..count {
                    values.push(Value::read(reader)?);
                }
                Ok(Self::Place {
                    parent,
                    left,
                    right,
                    values,
                })
            }
            Self::RETRACT => Ok(Self::Retract(Range::read(reader)?)),
            _ => Ok(Self::Move {
                item: codec::read_id(reader)?,
                leaves: codec::read_id(reader)?,
                parent: codec::read_opt_id(reader)?,
                left: codec::read_opt_id(reader)?,
                right: codec::read_opt_id(reader)?,
            }),
        }
    }

    /// The ids it mints: a placed item each, and a move's new placement.
    #[must_use]
    pub fn minted(&self) -> u64 {
        match self {
            Self::Place { values, .. } => values.len() as u64,
            Self::Move { .. } => 1,
            Self::Retract(_) => 0,
        }
    }
}

impl ListOp {
    pub fn write(&self, out: &mut Bytes) {
        match self {
            Self::Place {
                parent,
                left,
                items,
            } => {
                out.byte(ListEdit::PLACE);
                codec::opt_id(out, parent.as_ref());
                codec::opt_id(out, left.as_ref());
                out.count(items.len());
                for (key, value) in items {
                    codec::id(out, key);
                    codec::opt_value(out, value.as_ref());
                }
            }
            Self::Retract(interval) => {
                out.byte(ListEdit::RETRACT);
                interval.write(out);
            }
            Self::Unplace {
                target,
                retract,
                fixup,
            } => {
                out.byte(ListEdit::UNPLACE);
                codec::id(out, target);
                out.byte(u8::from(*retract) | (u8::from(*fixup) << 1));
            }
        }
    }

    pub fn read(tag: u8, reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        match tag {
            ListEdit::PLACE => {
                let parent = codec::read_opt_id(reader)?;
                let left = codec::read_opt_id(reader)?;
                let count = reader.count()?;
                let mut items = Vec::with_capacity(count.min(256));
                for _ in 0..count {
                    items.push((codec::read_id(reader)?, codec::read_opt_value(reader)?));
                }
                Ok(Self::Place {
                    parent,
                    left,
                    items,
                })
            }
            ListEdit::RETRACT => Ok(Self::Retract(Interval::read(reader)?)),
            _ => {
                let target = codec::read_id(reader)?;
                let at = reader.at();
                let flags = reader.byte()?;
                if flags > 3 {
                    return Err(reader.refusal_at(at, "unplace flags"));
                }
                Ok(Self::Unplace {
                    target,
                    retract: flags & 1 == 1,
                    fixup: flags & 2 == 2,
                })
            }
        }
    }
}
