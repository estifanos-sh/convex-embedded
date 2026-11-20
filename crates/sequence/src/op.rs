//! What travels, for every kind, in the one strict codec (`crates/value`'s
//! `Writer` and `Reader`): a record's edits, each a change at a container's path, positional
//! against the state the edits before it left; a canonical entry's ops, positional at the
//! canonical state before each and carrying the ids they expect; and the push's answer. A path
//! names a nested container for its life: a map key, or a list item or tree node.
//! `packages/embedded/src/sequence/op.ts` writes the same bytes.

use value::{Reader, Refusal, Value, Writer as Bytes};

use crate::id::{Id, SAFE, WRITER, Writer};
use crate::v2::codec::Writers;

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

#[derive(Clone, Debug, Eq, Hash, PartialEq, Ord, PartialOrd)]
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

/// docs/spec/fields/disclosure.yaml, Capability
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capability {
    pub seq: u64,
    pub seal: [u8; 16],
}

/// One field a record writes: the field, the canonical seq `S` its edits stand on, and its edits.
/// `cap` (docs/spec/mutations/admission.yaml, Based) and `sig` (an author's signature, reserved)
/// change nothing of what the record means, so neither enters its claim.
#[derive(Clone, Debug, PartialEq)]
pub struct Write {
    pub field: Vec<u8>,
    pub base: u64,
    pub cap: Option<Capability>,
    pub edits: Edits,
    pub sig: Option<[u8; 64]>,
}

/// A field's edits, `0x00 count v2edit*` or `0x01 view[32] count edit*`. Resolved edits are
/// identities, standing on `base` and the writer's in-flight records, with no view: equal ids
/// on another `B` are the same write (docs/spec/fields/merge.yaml, Rooted); the device authors only
/// these (`fields::held`). Positional edits carry the root of the view their device authored them
/// on (canonical(S) and its pending records), so one merges only where the deployment's `B` has
/// that root.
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

/// Why the sequencer refused a record it placed as a Head that writes nothing
/// (docs/spec/fields/merge.yaml, Failure), as the record's revision names it: the deployment's error
/// (`EMBEDDED_REJECTED`, with the `ConvexError` data it threw), or Convex's limit
/// (`EMBEDDED_INADMISSIBLE` `limitExceeded`).
#[derive(Clone, Debug, PartialEq)]
pub enum Failure {
    Rejected { data: Option<Value> },
    LimitExceeded,
}

const FAILURES: u64 = 2;

/// One canonical entry: its seq, the record it names (a replica's when it merged, the
/// deployment's otherwise), the record a Head entry was written for (`head_of`: its writer and
/// counter), the visible root after it, and its ops.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub seq: u64,
    pub writer: Writer,
    pub counter: u64,
    pub head_of: Option<(Writer, u64)>,
    /// Why the record `head_of` names was refused: carried by a Head entry alone.
    pub refused: Option<Failure>,
    /// The field's view root after the entry: carried by a batch's last entry alone, where every
    /// feed answer page ends.
    pub root: Option<[u8; 32]>,
    /// Its ops in the v2 canonical form (id form, drops included).
    pub resolved: Vec<crate::v2::Op>,
}

/// What a push answers for one record (docs/spec/mutations/admission.yaml, Verdict). `Merge`, `Head`,
/// `None` and `Rejected` settle it; `Acked` answers a counter at or below what the device
/// acknowledged; `OutOfOrder` and `Clock` settle nothing and write nothing: the device resends from
/// `ready_through + 1`, or after advancing its clock past `clock`.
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
const ANSWERS: u64 = 7;

impl Step {
    /// Convex refuses a field name opening `$`, so this key is no field's.
    const PRESENCE: &'static str = "$presence";

    /// The register of a field's presence: docs/spec/fields/log.yaml, Removed.
    #[must_use]
    pub fn presence() -> Path {
        vec![Self::Key(Self::PRESENCE.to_owned())]
    }

    #[must_use]
    pub fn present(path: &[Self]) -> bool {
        matches!(path, [Self::Key(key)] if key == Self::PRESENCE)
    }

    /// `path := step*`, `step := 0x00 lp(key) | 0x01 item`, behind the step count, its items
    /// among the message's ids.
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

    /// `count edit*`, one message's ids.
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

    /// The length of [`Self::resolved_bytes`], counted without building them.
    #[must_use]
    pub fn resolved_size(edits: &[crate::v2::Edit]) -> usize {
        let mut out = Bytes::measure();
        write_resolved(edits, &mut out);
        out.size()
    }

    pub fn decode_resolved(bytes: &[u8]) -> Result<Vec<crate::v2::Edit>, Refusal> {
        let mut reader = Reader::new(bytes);
        let edits = read_resolved(&mut reader)?;
        reader.finish()?;
        Ok(edits)
    }
}

/// `count v2edit*`, one message's ids.
fn write_resolved(edits: &[crate::v2::Edit], out: &mut Bytes) {
    let mut ids = Writers::default();
    out.count(edits.len());
    for edit in edits {
        edit.write(out, &mut ids);
    }
}

fn read_resolved(reader: &mut Reader<'_>) -> Result<Vec<crate::v2::Edit>, Refusal> {
    let mut ids = Writers::default();
    let count = reader.count()?;
    let mut edits = Vec::with_capacity(count.min(1024));
    for _ in 0..count {
        edits.push(crate::v2::Edit::read(reader, &mut ids)?);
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
            out.option(write.cap.as_ref(), &mut |out, cap| {
                out.u64(cap.seq);
                out.raw(&cap.seal);
            });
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
                cap: reader.option(&mut |reader| {
                    Ok(Capability {
                        seq: read_u64(reader)?,
                        seal: reader.array::<16>()?,
                    })
                })?,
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

impl Entry {
    /// `u64(seq) writer u64(counter) opt(writer[17] u64(counter) opt(failure)) opt(root) count
    /// op*`, `failure := 0x00 opt(value) | 0x01`, its writer and its ops' ids one message's; a
    /// Head's owner is spelled whole, apart from them.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        let mut ids = Writers::default();
        out.u64(self.seq);
        ids.writer(&mut out, &self.writer);
        out.u64(self.counter);
        out.option(self.head_of.as_ref(), &mut |out, (writer, counter)| {
            out.raw(&writer.0);
            out.u64(*counter);
            out.option(self.refused.as_ref(), &mut |out, failure| match failure {
                Failure::Rejected { data } => {
                    out.byte(0);
                    write_value(out, data.as_ref());
                }
                Failure::LimitExceeded => out.byte(1),
            });
        });
        out.option(self.root.as_ref(), &mut |out, root| out.raw(root));
        out.count(self.resolved.len());
        for op in &self.resolved {
            op.write(&mut out, &mut ids);
        }
        out.finish()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let mut ids = Writers::default();
        let seq = read_u64(&mut reader)?;
        let writer = ids.read_writer(&mut reader)?;
        let counter = read_u64(&mut reader)?;
        let mut refused = None;
        let head_of = reader.option(&mut |reader| {
            let of = (Writer(reader.array::<WRITER>()?), read_u64(reader)?);
            refused = reader.option(&mut |reader| {
                Ok(match reader.tag(FAILURES)? {
                    0 => Failure::Rejected {
                        data: read_value(reader)?,
                    },
                    _ => Failure::LimitExceeded,
                })
            })?;
            Ok(of)
        })?;
        let root = reader.option(&mut |reader| reader.array::<32>())?;
        let count = reader.count()?;
        let mut resolved = Vec::with_capacity(count.min(1024));
        for _ in 0..count {
            resolved.push(crate::v2::Op::read(&mut reader, &mut ids)?);
        }
        reader.finish()?;
        Ok(Self {
            seq,
            writer,
            counter,
            head_of,
            refused,
            root,
            resolved,
        })
    }
}

impl Fix {
    pub fn read(reader: &mut Reader<'_>, ids: &mut Writers) -> Result<Self, Refusal> {
        Ok(Self {
            after: reader.u64()?,
            path: Step::read(reader, ids)?,
            parent: ids.read_opt_id(reader)?,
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
        let mut ids = Writers::default();
        let count = fixes.count()?;
        let mut read = Vec::with_capacity(count);
        for _ in 0..count {
            read.push(Fix::read(&mut fixes, &mut ids)?);
        }
        fixes.finish()?;
        let resolved = read_resolved(&mut reader)?;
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
