//! What travels (protocol §3.1, §3.3), for every kind, in the one strict codec (`crates/value`'s
//! `Writer` and `Reader`): a record's edits, each a change at a container's path, positional
//! against the state the edits before it left; a canonical entry's ops, positional at the
//! canonical state before each and carrying the ids they expect; and the push's answer. A path
//! names a nested container for its life: a map key, or a list item or tree node.
//! `packages/embedded/src/sequence/op.ts` writes the same bytes.

use value::{Reader, Refusal, Value, Writer as Bytes};

use crate::id::{Id, Writer, ID, SAFE, WRITER};

/// A view's repair kept with the record authored on it: the placement at `pos` of one list taken
/// out once the own record numbered `after` was folded into the view.
#[derive(Clone, Debug, PartialEq)]
pub struct Fix {
    pub after: u64,
    pub path: Path,
    pub parent: Option<Id>,
    pub pos: u32,
    pub retract: bool,
}

/// A replica's record as authored: what its own branch replays at its base.
#[derive(Clone, Debug)]
pub struct Own {
    pub counter: u64,
    pub base: u64,
    pub clock: u64,
    pub writer: Writer,
    pub edits: Vec<Edit>,
    pub fixes: Vec<Fix>,
    /// A text's Head edits in the v2 record form, which its writer's branch places as its own.
    pub resolved: Vec<crate::v2::Edit>,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum Step {
    Key(String),
    Item(Id),
}

pub type Path = Vec<Step>;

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
    /// Fresh items at `rank` under `parent` (`None`: a list, or the root): a list item's or
    /// tree node's plain fields, or a plain-value list's values.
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
    /// A count's difference: the written value less the base, an integer.
    Count {
        delta: i64,
    },
    Cell {
        value: Value,
    },
    /// A nested cell's assignment retracted: its key renders absent again.
    Clear,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Edit {
    pub path: Path,
    pub change: Change,
}

/// One field a record writes: the field, the canonical seq `S` its edits stand on, and its edits.
/// `cap` (the page answer's capability, §2.3) and `sig` (an author's signature) are reserved:
/// neither changes what the record means, so neither enters its claim.
#[derive(Clone, Debug, PartialEq)]
pub struct Write {
    pub field: Vec<u8>,
    pub base: u64,
    pub cap: Option<[u8; 16]>,
    pub edits: Edits,
    pub sig: Option<[u8; 64]>,
}

/// A field's edits, `0x00 count v2edit*` or `0x01 view[32] count edit*`. A text's are resolved
/// identities (architecture v2 §4.1, §7), standing on `base` and the writer's in-flight records,
/// with no view: equal ids on another `B` are the same write (D4). Every other kind's are
/// positional until wave 3 moves it, with the root of the view its device authored them on
/// (canonical(S) and its pending records, §4.4), so a positional edit merges only where the
/// deployment's `B` has that root.
#[derive(Clone, Debug, PartialEq)]
pub enum Edits {
    Resolved(Vec<crate::v2::Edit>),
    Positional { view: [u8; 32], edits: Vec<Edit> },
}

/// A device's record: the replica's one counter, the first clock its inserts mint (in field
/// order, then edit order), the oldest of the replica's records it held unresolved when it was
/// authored (`since`, the record's own counter when none), and the fields it writes. The
/// writer's records from `since` up to it are the ones its `B` may fold: a resend can follow a
/// record that resolved and left the device's pending set meanwhile, which `pending` no longer
/// names.
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    pub counter: u64,
    pub clock: u64,
    pub since: u64,
    pub fields: Vec<Write>,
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
    /// Marks the visible run `[rank, rank + len)`.
    Mark {
        rank: u32,
        len: u32,
        key: String,
        value: Option<Value>,
        first: Id,
        last: Id,
    },
    /// Items placed at `rank` under `parent`: fresh ones with their value, and an existing one
    /// (a move's or a repair's placement) with none.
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
    Clear,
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

/// One canonical entry: its seq, the record it names (a replica's when it merged, the
/// deployment's otherwise), the record a Head entry was written for (`head_of`: its writer and
/// counter), the visible root after it, and its ops.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub seq: u64,
    pub writer: Writer,
    pub counter: u64,
    pub head_of: Option<(Writer, u64)>,
    /// The field's view root after the entry: carried by a batch's last entry alone, where every
    /// feed answer page ends.
    pub root: Option<[u8; 32]>,
    pub ops: Vec<Canon>,
    /// A text's ops in the v2 canonical form (id form, drops included); every other kind's are
    /// `ops`, until wave 3.
    pub resolved: Vec<crate::v2::Op>,
}

/// What a push answers for one record (§3.1). `Merge`, `Head`, `None` and `Rejected` settle it;
/// `Acked` answers a counter at or below what the device acknowledged; `OutOfOrder` and `Clock`
/// settle nothing and write nothing: the device resends from `ready_through + 1`, or after
/// advancing its clock past `clock`.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    Merge {
        counter: u64,
    },
    Head {
        counter: u64,
    },
    None {
        counter: u64,
    },
    /// The handler threw; `data` is its `ConvexError`'s.
    Rejected {
        counter: u64,
        data: Option<Value>,
    },
    Acked {
        counter: u64,
    },
    OutOfOrder {
        counter: u64,
        ready_through: u64,
    },
    Clock {
        counter: u64,
        clock: u64,
    },
}

const CHANGES: u64 = 13;
const OPS: u64 = 12;
const ANSWERS: u64 = 7;

impl Step {
    /// `path := step*`, `step := 0x00 lp(key) | 0x01 item` (§2.1), behind the step count.
    pub fn write(path: &[Self], out: &mut Bytes) {
        out.count(path.len());
        for step in path {
            match step {
                Self::Key(key) => {
                    out.byte(0);
                    out.str(key);
                }
                Self::Item(id) => {
                    out.byte(1);
                    out.raw(&id.bytes());
                }
            }
        }
    }

    pub fn read(reader: &mut Reader<'_>) -> Result<Path, Refusal> {
        let count = reader.count()?;
        let mut path = Vec::with_capacity(count);
        for _ in 0..count {
            path.push(match reader.tag(2)? {
                0 => Self::Key(reader.str()?),
                _ => Self::Item(read_id(reader)?),
            });
        }
        Ok(path)
    }

    /// A path's bytes: the key every container and lane is held under.
    #[must_use]
    pub fn bytes(path: &[Self]) -> Vec<u8> {
        let size = path
            .iter()
            .map(|step| match step {
                Self::Key(key) => 6 + key.len(),
                Self::Item(_) => 1 + ID,
            })
            .sum::<usize>();
        let mut out = Bytes::with_capacity(5 + size);
        Self::write(path, &mut out);
        out.finish()
    }

    /// `path` and then `step`.
    #[must_use]
    pub fn child(path: &[Self], step: Self) -> Path {
        let mut out = Vec::with_capacity(path.len() + 1);
        out.extend_from_slice(path);
        out.push(step);
        out
    }
}

/// A u64 the protocol carries: a counter, clock or seq, never past `SAFE`.
fn read_u64(reader: &mut Reader<'_>) -> Result<u64, Refusal> {
    let at = reader.at();
    let value = reader.u64()?;
    if value > SAFE {
        return Err(reader.refusal_at(at, "a u64 within a safe integer"));
    }
    Ok(value)
}

fn write_id(out: &mut Bytes, id: &Id) {
    out.raw(&id.bytes());
}

fn read_id(reader: &mut Reader<'_>) -> Result<Id, Refusal> {
    let at = reader.at();
    let bytes = reader.take(ID)?;
    Id::decode(bytes).ok_or_else(|| reader.refusal_at(at, "an id"))
}

fn write_parent(out: &mut Bytes, id: Option<&Id>) {
    out.option(id, &mut |out, id| write_id(out, id));
}

fn read_parent(reader: &mut Reader<'_>) -> Result<Option<Id>, Refusal> {
    reader.option(&mut |reader| read_id(reader))
}

fn write_value(out: &mut Bytes, value: Option<&Value>) {
    out.option(value, &mut |out, value| value.write(out));
}

fn read_value(reader: &mut Reader<'_>) -> Result<Option<Value>, Refusal> {
    reader.option(&mut |reader| Value::read(reader))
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

    /// Whether the edit names a position in its container, which means another place in a
    /// state that differs from the one it was authored on; a keyed edit (an assignment, a set's
    /// member, a count's difference, a cell's value) means the same on any state.
    #[must_use]
    pub const fn positional(&self) -> bool {
        matches!(
            self.change,
            Change::Insert { .. }
                | Change::Delete { .. }
                | Change::Mark { .. }
                | Change::Place { .. }
                | Change::Retract { .. }
                | Change::Move { .. }
        )
    }

    pub fn write(&self, out: &mut Bytes) {
        Step::write(&self.path, out);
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
                    write_id(out, first);
                    out.u32(*count);
                }
            }
            Change::Place {
                parent,
                rank,
                values,
            } => {
                out.byte(3);
                write_parent(out, parent.as_ref());
                out.u32(*rank);
                out.count(values.len());
                for value in values {
                    value.write(out);
                }
            }
            Change::Retract { parent, rank, id } => {
                out.byte(4);
                write_parent(out, parent.as_ref());
                out.u32(*rank);
                write_id(out, id);
            }
            Change::Move {
                from,
                at,
                to,
                rank,
                id,
            } => {
                out.byte(5);
                write_parent(out, from.as_ref());
                out.u32(*at);
                write_parent(out, to.as_ref());
                out.u32(*rank);
                write_id(out, id);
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

    pub fn read(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        let path = Step::read(reader)?;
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
                    covers.push((read_id(reader)?, reader.u32()?));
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
                let parent = read_parent(reader)?;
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
                parent: read_parent(reader)?,
                rank: reader.u32()?,
                id: read_id(reader)?,
            },
            5 => Change::Move {
                from: read_parent(reader)?,
                at: reader.u32()?,
                to: read_parent(reader)?,
                rank: reader.u32()?,
                id: read_id(reader)?,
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
        out.count(edits.len());
        for edit in edits {
            edit.write(out);
        }
    }

    pub fn read_all(reader: &mut Reader<'_>) -> Result<Vec<Self>, Refusal> {
        let count = reader.count()?;
        let mut edits = Vec::with_capacity(count);
        for _ in 0..count {
            edits.push(Self::read(reader)?);
        }
        Ok(edits)
    }

    /// The edits' bytes alone: what the deployment's compile must reproduce (model A), and what a
    /// record's claim names its field's ops by.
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

impl Edits {
    /// The scalars and items they mint.
    #[must_use]
    pub fn minted(&self) -> u64 {
        match self {
            Self::Resolved(edits) => edits.iter().map(crate::v2::Edit::minted).sum(),
            Self::Positional { edits, .. } => edits.iter().map(Edit::minted).sum(),
        }
    }

    /// The commands they hold, which a record's bound counts.
    #[must_use]
    pub const fn len(&self) -> usize {
        match self {
            Self::Resolved(edits) => edits.len(),
            Self::Positional { edits, .. } => edits.len(),
        }
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn write(&self, out: &mut Bytes) {
        match self {
            Self::Resolved(edits) => {
                out.byte(0);
                write_resolved(edits, out);
            }
            Self::Positional { view, edits } => {
                out.byte(1);
                out.raw(view);
                Edit::write_all(edits, out);
            }
        }
    }

    pub fn read(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        Ok(match reader.tag(2)? {
            0 => Self::Resolved(read_resolved(reader)?),
            _ => Self::Positional {
                view: reader.array::<32>()?,
                edits: Edit::read_all(reader)?,
            },
        })
    }

    /// Their bytes, the tag first: what a record's claim names its field by.
    #[must_use]
    pub fn bytes(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        self.write(&mut out);
        out.finish()
    }

    /// A text's resolved edits as a `records` row keeps them and model A compares them:
    /// `count v2edit*`.
    #[must_use]
    pub fn resolved_bytes(edits: &[crate::v2::Edit]) -> Vec<u8> {
        let mut out = Bytes::new();
        write_resolved(edits, &mut out);
        out.finish()
    }

    pub fn decode_resolved(bytes: &[u8]) -> Result<Vec<crate::v2::Edit>, Refusal> {
        let mut reader = Reader::new(bytes);
        let edits = read_resolved(&mut reader)?;
        reader.finish()?;
        Ok(edits)
    }
}

fn write_resolved(edits: &[crate::v2::Edit], out: &mut Bytes) {
    out.count(edits.len());
    for edit in edits {
        edit.write(out);
    }
}

fn read_resolved(reader: &mut Reader<'_>) -> Result<Vec<crate::v2::Edit>, Refusal> {
    let count = reader.count()?;
    let mut edits = Vec::with_capacity(count.min(1024));
    for _ in 0..count {
        edits.push(crate::v2::Edit::read(reader)?);
    }
    Ok(edits)
}

impl Write {
    /// The scalars and items the field's edits mint.
    #[must_use]
    pub fn minted(&self) -> u64 {
        self.edits.minted()
    }
}

impl Record {
    /// The scalars and items the record mints, across its fields.
    #[must_use]
    pub fn minted(&self) -> u64 {
        self.fields.iter().map(Write::minted).sum()
    }

    /// Each field's first clock: the record's, then past what the fields before it minted.
    #[must_use]
    pub fn clocks(&self) -> Vec<u64> {
        let mut clock = self.clock;
        self.fields
            .iter()
            .map(|write| {
                let first = clock;
                clock += write.minted();
                first
            })
            .collect()
    }

    /// The edits across every field: what the record's bound on commands counts.
    #[must_use]
    pub fn commands(&self) -> usize {
        self.fields.iter().map(|write| write.edits.len()).sum()
    }

    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        out.u64(self.counter);
        out.u64(self.clock);
        out.u64(self.since);
        out.count(self.fields.len());
        for write in &self.fields {
            out.bytes(&write.field);
            out.u64(write.base);
            out.option(write.cap.as_ref(), &mut |out, cap| out.raw(cap));
            write.edits.write(&mut out);
            out.option(write.sig.as_ref(), &mut |out, sig| out.raw(sig));
        }
        out.finish()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let counter = read_u64(&mut reader)?;
        let clock = read_u64(&mut reader)?;
        let since = read_u64(&mut reader)?;
        let count = reader.count()?;
        let mut fields = Vec::with_capacity(count);
        for _ in 0..count {
            fields.push(Write {
                field: reader.bytes()?,
                base: read_u64(&mut reader)?,
                cap: reader.option(&mut |reader| reader.array::<16>())?,
                edits: Edits::read(&mut reader)?,
                sig: reader.option(&mut |reader| reader.array::<64>())?,
            });
        }
        reader.finish()?;
        Ok(Self {
            counter,
            clock,
            since,
            fields,
        })
    }
}

impl Canon {
    pub fn write(&self, out: &mut Bytes) {
        Step::write(&self.path, out);
        out.byte(u8::from(self.fixup));
        match &self.op {
            Op::Insert {
                rank,
                left,
                first,
                text,
            } => {
                out.byte(0);
                out.u32(*rank);
                write_parent(out, left.as_ref());
                write_id(out, first);
                out.str(text);
            }
            Op::Delete { rank, len, first } => {
                out.byte(1);
                out.u32(*rank);
                out.u32(*len);
                write_id(out, first);
            }
            Op::Mark {
                rank,
                len,
                key,
                value,
                first,
                last,
            } => {
                out.byte(2);
                out.u32(*rank);
                out.u32(*len);
                out.str(key);
                write_value(out, value.as_ref());
                write_id(out, first);
                write_id(out, last);
            }
            Op::Place {
                parent,
                rank,
                left,
                items,
            } => {
                out.byte(3);
                write_parent(out, parent.as_ref());
                out.u32(*rank);
                write_parent(out, left.as_ref());
                out.count(items.len());
                for (id, value) in items {
                    write_id(out, id);
                    write_value(out, value.as_ref());
                }
            }
            Op::Unplace {
                parent,
                rank,
                len,
                first,
                retract,
            } => {
                out.byte(4);
                write_parent(out, parent.as_ref());
                out.u32(*rank);
                out.u32(*len);
                write_id(out, first);
                out.bool(*retract);
            }
            Op::Assign { key, value } => {
                out.byte(5);
                out.str(key);
                value.write(out);
            }
            Op::Unset { key } => {
                out.byte(6);
                out.str(key);
            }
            Op::Add { value } => {
                out.byte(7);
                value.write(out);
            }
            Op::Remove { value } => {
                out.byte(8);
                value.write(out);
            }
            Op::Count { value } => {
                out.byte(9);
                out.f64(*value);
            }
            Op::Cell { value } => {
                out.byte(10);
                value.write(out);
            }
            Op::Clear => out.byte(11),
        }
    }

    pub fn read(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        let path = Step::read(reader)?;
        let fixup = reader.bool()?;
        let op = match reader.tag(OPS)? {
            0 => Op::Insert {
                rank: reader.u32()?,
                left: read_parent(reader)?,
                first: read_id(reader)?,
                text: reader.str()?,
            },
            1 => Op::Delete {
                rank: reader.u32()?,
                len: reader.u32()?,
                first: read_id(reader)?,
            },
            2 => Op::Mark {
                rank: reader.u32()?,
                len: reader.u32()?,
                key: reader.str()?,
                value: read_value(reader)?,
                first: read_id(reader)?,
                last: read_id(reader)?,
            },
            3 => {
                let parent = read_parent(reader)?;
                let rank = reader.u32()?;
                let left = read_parent(reader)?;
                let count = reader.count()?;
                let mut items = Vec::with_capacity(count);
                for _ in 0..count {
                    items.push((read_id(reader)?, read_value(reader)?));
                }
                Op::Place {
                    parent,
                    rank,
                    left,
                    items,
                }
            }
            4 => Op::Unplace {
                parent: read_parent(reader)?,
                rank: reader.u32()?,
                len: reader.u32()?,
                first: read_id(reader)?,
                retract: reader.bool()?,
            },
            5 => Op::Assign {
                key: reader.str()?,
                value: Value::read(reader)?,
            },
            6 => Op::Unset { key: reader.str()? },
            7 => Op::Add {
                value: Value::read(reader)?,
            },
            8 => Op::Remove {
                value: Value::read(reader)?,
            },
            9 => Op::Count {
                value: reader.f64()?,
            },
            10 => Op::Cell {
                value: Value::read(reader)?,
            },
            _ => Op::Clear,
        };
        Ok(Self { path, op, fixup })
    }
}

impl Entry {
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        out.u64(self.seq);
        out.raw(&self.writer.0);
        out.u64(self.counter);
        out.option(self.head_of.as_ref(), &mut |out, (writer, counter)| {
            out.raw(&writer.0);
            out.u64(*counter);
        });
        out.option(self.root.as_ref(), &mut |out, root| out.raw(root));
        out.count(self.ops.len());
        for op in &self.ops {
            op.write(&mut out);
        }
        out.count(self.resolved.len());
        for op in &self.resolved {
            op.write(&mut out);
        }
        out.finish()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let seq = read_u64(&mut reader)?;
        let writer = Writer(reader.array::<WRITER>()?);
        let counter = read_u64(&mut reader)?;
        let head_of = reader
            .option(&mut |reader| Ok((Writer(reader.array::<WRITER>()?), read_u64(reader)?)))?;
        let root = reader.option(&mut |reader| reader.array::<32>())?;
        let count = reader.count()?;
        let mut ops = Vec::with_capacity(count);
        for _ in 0..count {
            ops.push(Canon::read(&mut reader)?);
        }
        let count = reader.count()?;
        let mut resolved = Vec::with_capacity(count.min(1024));
        for _ in 0..count {
            resolved.push(crate::v2::Op::read(&mut reader)?);
        }
        reader.finish()?;
        Ok(Self {
            seq,
            writer,
            counter,
            head_of,
            root,
            ops,
            resolved,
        })
    }
}

impl Fix {
    pub fn write(&self, out: &mut Bytes) {
        out.u64(self.after);
        Step::write(&self.path, out);
        write_parent(out, self.parent.as_ref());
        out.u32(self.pos);
        out.bool(self.retract);
    }

    pub fn read(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        Ok(Self {
            after: reader.u64()?,
            path: Step::read(reader)?,
            parent: read_parent(reader)?,
            pos: reader.u32()?,
            retract: reader.bool()?,
        })
    }
}

impl Own {
    /// The record a Head entry was written for, as the deployment wrote it: the bytes its log row
    /// keeps beside the entry (`component/sequenced/owns.ts`), which the feed answers beside it.
    /// Its writer's branch replays it under the record's Head writer, as its own.
    pub fn head(writer: Writer, counter: u64, bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let base = read_u64(&mut reader)?;
        let clock = read_u64(&mut reader)?;
        let edits = Edit::decode(&reader.bytes()?)?;
        let fixes = reader.bytes()?;
        let mut fixes = Reader::new(&fixes);
        let count = fixes.count()?;
        let mut read = Vec::with_capacity(count);
        for _ in 0..count {
            read.push(Fix::read(&mut fixes)?);
        }
        fixes.finish()?;
        let count = reader.count()?;
        let mut resolved = Vec::with_capacity(count.min(1024));
        for _ in 0..count {
            resolved.push(crate::v2::Edit::read(&mut reader)?);
        }
        reader.finish()?;
        Ok(Self {
            counter,
            base,
            clock,
            writer: Writer::head(writer, counter),
            edits,
            fixes: read,
            resolved,
        })
    }
}

impl Answer {
    #[must_use]
    pub const fn counter(&self) -> u64 {
        match self {
            Self::Merge { counter }
            | Self::Head { counter }
            | Self::None { counter }
            | Self::Rejected { counter, .. }
            | Self::Acked { counter }
            | Self::OutOfOrder { counter, .. }
            | Self::Clock { counter, .. } => *counter,
        }
    }

    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        match self {
            Self::Merge { counter } => {
                out.byte(0);
                out.u64(*counter);
            }
            Self::Head { counter } => {
                out.byte(1);
                out.u64(*counter);
            }
            Self::None { counter } => {
                out.byte(2);
                out.u64(*counter);
            }
            Self::Rejected { counter, data } => {
                out.byte(3);
                out.u64(*counter);
                write_value(&mut out, data.as_ref());
            }
            Self::Acked { counter } => {
                out.byte(4);
                out.u64(*counter);
            }
            Self::OutOfOrder {
                counter,
                ready_through,
            } => {
                out.byte(5);
                out.u64(*counter);
                out.u64(*ready_through);
            }
            Self::Clock { counter, clock } => {
                out.byte(6);
                out.u64(*counter);
                out.u64(*clock);
            }
        }
        out.finish()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let tag = reader.tag(ANSWERS)?;
        let counter = read_u64(&mut reader)?;
        let answer = match tag {
            0 => Self::Merge { counter },
            1 => Self::Head { counter },
            2 => Self::None { counter },
            3 => Self::Rejected {
                counter,
                data: read_value(&mut reader)?,
            },
            4 => Self::Acked { counter },
            5 => Self::OutOfOrder {
                counter,
                ready_through: read_u64(&mut reader)?,
            },
            _ => Self::Clock {
                counter,
                clock: read_u64(&mut reader)?,
            },
        };
        reader.finish()?;
        Ok(answer)
    }
}
