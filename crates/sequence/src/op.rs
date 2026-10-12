//! What travels (protocol §3.1, §3.3), for every kind: a record's edits, each a change at a
//! container's path, positional against the state the edits before it left; and a canonical
//! entry's ops, positional at the canonical state before each, carrying the ids they expect.
//! A path names a nested container for its life: a map key, or a list item or tree node.

use crate::id::{Scalar, Writer};

use crate::value::{Bytes, Value};

pub type Id = Scalar;

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum Step {
    Key(String),
    Item(Id),
}

pub type Path = Vec<Step>;

/// `path := step*`, `step := 0x00 lp(key) | 0x01 item` (§2.1), behind the step count.
pub fn path(out: &mut Bytes, path: &[Step]) {
    out.len(path.len());
    for step in path {
        match step {
            Step::Key(key) => {
                out.u8(0);
                out.str(key);
            }
            Step::Item(id) => {
                out.u8(1);
                out.id(id);
            }
        }
    }
}

#[must_use]
pub fn path_bytes(steps: &[Step]) -> Vec<u8> {
    let mut out = Bytes::default();
    path(&mut out, steps);
    out.0
}

/// One change a record authors, against the state the changes before it left. Inserted scalars
/// and placed items mint the writer's clock from the record's `clock`, in order. A move, a
/// retraction and a mark name the ids they expect, as the device saw them.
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
    /// Marks scalars `from..to` with `value` under `key` (`None` retracts): exactly the scalars
    /// its author saw there, named as runs of consecutive ids, and no scalar inserted among them
    /// since.
    Mark {
        from: u32,
        to: u32,
        key: String,
        value: Option<Value>,
        covers: Vec<(Id, u32)>,
    },
    /// Fresh items (their plain fields) at `rank` under `parent` (`None`: a list, or the root).
    Place {
        parent: Option<Id>,
        rank: u32,
        values: Vec<Value>,
    },
    /// The item at `rank` under `parent` (a tree node with its subtree).
    Retract {
        parent: Option<Id>,
        rank: u32,
        id: Id,
    },
    /// The item at `at` under `from` to `rank` under `to`, counted once it has left.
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
    Count {
        delta: f64,
    },
    Cell {
        value: Value,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Edit {
    pub path: Path,
    pub change: Change,
}

impl Edit {
    /// The scalars and items the edit mints.
    #[must_use]
    pub fn minted(&self) -> u64 {
        match &self.change {
            Change::Insert { text, .. } => text.chars().count() as u64,
            Change::Place { values, .. } => values.len() as u64,
            _ => 0,
        }
    }

    pub fn encode(&self, out: &mut Bytes) {
        path(out, &self.path);
        match &self.change {
            Change::Insert { rank, text } => {
                out.u8(1);
                out.u32(*rank);
                out.str(text);
            }
            Change::Delete { rank, len } => {
                out.u8(2);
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
                out.u8(3);
                out.u32(*from);
                out.u32(*to);
                out.str(key);
                out.opt_value(value.as_ref());
                out.len(covers.len());
                for (first, count) in covers {
                    out.id(first);
                    out.u32(*count);
                }
            }
            Change::Place {
                parent,
                rank,
                values,
            } => {
                out.u8(4);
                out.opt_id(parent.as_ref());
                out.u32(*rank);
                out.len(values.len());
                for value in values {
                    value.encode(out);
                }
            }
            Change::Retract { parent, rank, id } => {
                out.u8(5);
                out.opt_id(parent.as_ref());
                out.u32(*rank);
                out.id(id);
            }
            Change::Move {
                from,
                at,
                to,
                rank,
                id,
            } => {
                out.u8(6);
                out.opt_id(from.as_ref());
                out.u32(*at);
                out.opt_id(to.as_ref());
                out.u32(*rank);
                out.id(id);
            }
            Change::Assign { key, value } => {
                out.u8(7);
                out.str(key);
                value.encode(out);
            }
            Change::Unset { key } => {
                out.u8(8);
                out.str(key);
            }
            Change::Add { value } => {
                out.u8(9);
                value.encode(out);
            }
            Change::Remove { value } => {
                out.u8(10);
                value.encode(out);
            }
            Change::Count { delta } => {
                out.u8(11);
                out.raw(&delta.to_bits().to_be_bytes());
            }
            Change::Cell { value } => {
                out.u8(12);
                value.encode(out);
            }
        }
    }

    /// The edits' bytes alone: what the deployment's compile must reproduce (model A).
    #[must_use]
    pub fn bytes(edits: &[Self]) -> Vec<u8> {
        let mut out = Bytes::default();
        out.len(edits.len());
        for edit in edits {
            edit.encode(&mut out);
        }
        out.0
    }
}

/// A device's write of one field: its counter, the canonical seq it stands on, the first clock
/// its inserts mint, and its edits.
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    pub counter: u64,
    pub base: u64,
    pub clock: u64,
    pub edits: Vec<Edit>,
}

impl Record {
    #[must_use]
    pub fn minted(&self) -> u64 {
        self.edits.iter().map(Edit::minted).sum()
    }

    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::default();
        out.u64(self.counter);
        out.u64(self.base);
        out.u64(self.clock);
        out.raw(&Edit::bytes(&self.edits));
        out.0
    }
}

/// One canonical op, checked against the ids it expects before it applies.
#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    Insert {
        rank: u32,
        left: Option<Id>,
        first: Id,
        text: String,
    },
    Delete {
        rank: u32,
        len: u32,
        first: Id,
    },
    Mark {
        rank: u32,
        len: u32,
        key: String,
        value: Option<Value>,
        first: Id,
        last: Id,
    },
    /// Items placed at `rank` under `parent`: fresh ones with their plain fields, and an existing
    /// one (a move's or a repair's placement) with none.
    Place {
        parent: Option<Id>,
        rank: u32,
        left: Option<Id>,
        items: Vec<(Id, Option<Value>)>,
    },
    /// Placements taken out at `rank` under `parent`: retractions (a tree node's subtree with
    /// it), or a move's source or a superseded placement.
    Unplace {
        parent: Option<Id>,
        rank: u32,
        len: u32,
        first: Id,
        retract: bool,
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
        value: f64,
    },
    Cell {
        value: Value,
    },
}

/// An op at its container's path. A fixup is the sequencer's: a superseded placement, a
/// placement of a retracted item, or a tree move the cycle law reverts; it is a walker event of
/// its own, never part of the authored transform.
#[derive(Clone, Debug, PartialEq)]
pub struct Canon {
    pub path: Path,
    pub op: Op,
    pub fixup: bool,
}

impl Canon {
    pub fn encode(&self, out: &mut Bytes) {
        path(out, &self.path);
        out.u8(u8::from(self.fixup));
        match &self.op {
            Op::Insert {
                rank,
                left,
                first,
                text,
            } => {
                out.u8(1);
                out.u32(*rank);
                out.opt_id(left.as_ref());
                out.id(first);
                out.str(text);
            }
            Op::Delete { rank, len, first } => {
                out.u8(2);
                out.u32(*rank);
                out.u32(*len);
                out.id(first);
            }
            Op::Mark {
                rank,
                len,
                key,
                value,
                first,
                last,
            } => {
                out.u8(3);
                out.u32(*rank);
                out.u32(*len);
                out.str(key);
                out.opt_value(value.as_ref());
                out.id(first);
                out.id(last);
            }
            Op::Place {
                parent,
                rank,
                left,
                items,
            } => {
                out.u8(4);
                out.opt_id(parent.as_ref());
                out.u32(*rank);
                out.opt_id(left.as_ref());
                out.len(items.len());
                for (id, value) in items {
                    out.id(id);
                    out.opt_value(value.as_ref());
                }
            }
            Op::Unplace {
                parent,
                rank,
                len,
                first,
                retract,
            } => {
                out.u8(5);
                out.opt_id(parent.as_ref());
                out.u32(*rank);
                out.u32(*len);
                out.id(first);
                out.u8(u8::from(*retract));
            }
            Op::Assign { key, value } => {
                out.u8(7);
                out.str(key);
                value.encode(out);
            }
            Op::Unset { key } => {
                out.u8(8);
                out.str(key);
            }
            Op::Add { value } => {
                out.u8(9);
                value.encode(out);
            }
            Op::Remove { value } => {
                out.u8(10);
                value.encode(out);
            }
            Op::Count { value } => {
                out.u8(11);
                out.raw(&value.to_bits().to_be_bytes());
            }
            Op::Cell { value } => {
                out.u8(12);
                value.encode(out);
            }
        }
    }
}

/// One canonical entry: its seq, the group it names, the visible root after it, and its ops.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub seq: u64,
    pub writer: Writer,
    pub counter: u64,
    pub root: [u8; 32],
    pub ops: Vec<Canon>,
}

impl Entry {
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::default();
        out.u64(self.seq);
        out.raw(&self.writer.0);
        out.u64(self.counter);
        out.raw(&self.root);
        out.len(self.ops.len());
        for op in &self.ops {
            op.encode(&mut out);
        }
        out.0
    }
}
