use std::collections::BTreeMap;

use sequence::text::pages::Id as PageId;
use sequence::{Edit, Fix, Id, Kind, Lv, Record, Step, Writer, ID, WRITER};
use value::{Reader, Refusal, Writer as Bytes};

use super::kinds::Kinds;

/// A pending record as one field it writes keeps it: a text field its last event; any other kind
/// its write as authored (the seq it stands on, its first clock, its edits), the repairs its view
/// made when it was authored, and the pending records that view folded.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Pending {
    pub(crate) last: Lv,
    pub(crate) base: u64,
    pub(crate) clock: u64,
    pub(crate) edits: Vec<Edit>,
    pub(crate) fixes: Vec<Fix>,
    pub(crate) deps: Vec<u64>,
}

/// What a field keeps beside its pages, copy and events: fixed size but for its pending records.
#[derive(Clone, Debug)]
pub(crate) struct Meta {
    pub(crate) kind: Kind,
    pub(crate) name: Vec<u8>,
    /// The capability its page answer minted, which its records and its feed carry.
    pub(crate) cap: Option<[u8; 16]>,
    pub(crate) seq: u64,
    /// The seq a page disclosed: the field reads once it holds that much.
    pub(crate) due: u64,
    pub(crate) ready: bool,
    /// Whether another writer's entry merged into the overlay while unsent records stood on it,
    /// so the next batch authors them again on the view as it stands.
    pub(crate) moved: bool,
    pub(crate) archived: u64,
    /// The generation of the field's pages and text copy: a snapshot is staged under the next,
    /// and its last answer page switches to it and drops the old in one transaction (§3.4).
    pub(crate) generation: u32,
    /// Each pending record by its counter.
    pub(crate) pending: BTreeMap<u64, Pending>,
    /// Refused records a pending record stands on, so it leaves the overlay (§2.8).
    pub(crate) refused: Vec<u64>,
    /// The walker's next event and the canonical frontier among its events.
    pub(crate) next: Lv,
    pub(crate) frontier: Vec<Lv>,
    /// The visible tree's top page and its level, and the scalars under it.
    pub(crate) top: Option<(PageId, u8)>,
    pub(crate) count: u32,
    /// This writer's events since the field's events were last dropped, by their first: each
    /// record's last event and the place it ranks at among concurrent insertions.
    pub(crate) own: BTreeMap<Lv, (Lv, Lv)>,
    /// Whether another writer's entry merged into the overlay while records were pending, so a
    /// prediction may have parted from the canonical order (§2.8).
    pub(crate) dirty: bool,
    /// The scalars of the snapshot the field's events stand on: what their empty version holds.
    pub(crate) root: u32,
}

impl Meta {
    pub(crate) fn new(kind: Kind, name: Vec<u8>) -> Self {
        Self {
            kind,
            name,
            cap: None,
            seq: 0,
            due: 0,
            ready: false,
            moved: false,
            archived: 0,
            generation: 0,
            pending: BTreeMap::new(),
            refused: Vec::new(),
            next: 0,
            frontier: Vec::new(),
            top: None,
            count: 0,
            own: BTreeMap::new(),
            dirty: false,
            root: 0,
        }
    }

    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        Kinds::write(&self.kind, &mut out);
        out.bytes(&self.name);
        out.option(self.cap.as_ref(), &mut |out, cap| out.raw(cap));
        out.u64(self.seq);
        out.u64(self.due);
        out.bool(self.ready);
        out.bool(self.moved);
        out.u64(self.archived);
        out.u32(self.generation);
        out.count(self.pending.len());
        for (counter, pending) in &self.pending {
            out.u64(*counter);
            out.u32(pending.last);
            out.u64(pending.base);
            out.u64(pending.clock);
            Edit::write_all(&pending.edits, &mut out);
            out.count(pending.fixes.len());
            for fix in &pending.fixes {
                Self::fix(fix, &mut out);
            }
            out.count(pending.deps.len());
            for dep in &pending.deps {
                out.u64(*dep);
            }
        }
        out.count(self.refused.len());
        for counter in &self.refused {
            out.u64(*counter);
        }
        out.u32(self.next);
        out.count(self.frontier.len());
        for lv in &self.frontier {
            out.u32(*lv);
        }
        out.option(self.top.as_ref(), &mut |out, (id, level)| {
            out.raw(id);
            out.byte(*level);
        });
        out.u32(self.count);
        out.count(self.own.len());
        for (first, (last, place)) in &self.own {
            out.u32(*first);
            out.u32(*last);
            out.u32(*place);
        }
        out.bool(self.dirty);
        out.u32(self.root);
        out.finish()
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let kind = Kinds::read(&mut reader)?;
        let name = reader.bytes()?;
        let cap = reader.option(&mut |reader| reader.array::<16>())?;
        let seq = reader.u64()?;
        let due = reader.u64()?;
        let ready = reader.bool()?;
        let moved = reader.bool()?;
        let archived = reader.u64()?;
        let generation = reader.u32()?;
        let mut pending = BTreeMap::new();
        for _ in 0..reader.count()? {
            let counter = reader.u64()?;
            let last = reader.u32()?;
            let base = reader.u64()?;
            let clock = reader.u64()?;
            let edits = Edit::read_all(&mut reader)?;
            let mut fixes = Vec::new();
            for _ in 0..reader.count()? {
                fixes.push(Self::read_fix(&mut reader)?);
            }
            let mut deps = Vec::new();
            for _ in 0..reader.count()? {
                deps.push(reader.u64()?);
            }
            pending.insert(
                counter,
                Pending {
                    last,
                    base,
                    clock,
                    edits,
                    fixes,
                    deps,
                },
            );
        }
        let mut refused = Vec::new();
        for _ in 0..reader.count()? {
            refused.push(reader.u64()?);
        }
        let next = reader.u32()?;
        let mut frontier = Vec::new();
        for _ in 0..reader.count()? {
            frontier.push(reader.u32()?);
        }
        let top = reader.option(&mut |reader| Ok((reader.array::<32>()?, reader.byte()?)))?;
        let count = reader.u32()?;
        let mut own = BTreeMap::new();
        for _ in 0..reader.count()? {
            own.insert(reader.u32()?, (reader.u32()?, reader.u32()?));
        }
        let dirty = reader.bool()?;
        let root = reader.u32()?;
        reader.finish()?;
        Ok(Self {
            kind,
            name,
            cap,
            seq,
            due,
            ready,
            moved,
            archived,
            generation,
            pending,
            refused,
            next,
            frontier,
            top,
            count,
            own,
            dirty,
            root,
        })
    }

    pub(crate) fn fix(fix: &Fix, out: &mut Bytes) {
        out.u64(fix.after);
        Step::write(&fix.path, out);
        out.option(fix.parent.as_ref(), &mut |out, id| out.raw(&id.bytes()));
        out.u32(fix.pos);
        out.bool(fix.retract);
    }

    pub(crate) fn read_fix(reader: &mut Reader<'_>) -> Result<Fix, Refusal> {
        Ok(Fix {
            after: reader.u64()?,
            path: Step::read(reader)?,
            parent: reader.option(&mut Self::read_id)?,
            pos: reader.u32()?,
            retract: reader.bool()?,
        })
    }

    pub(crate) fn read_id(reader: &mut Reader<'_>) -> Result<Id, Refusal> {
        let at = reader.at();
        let bytes = reader.array::<ID>()?;
        Id::decode(&bytes).ok_or_else(|| reader.refusal_at(at, "an id"))
    }
}

/// A record the replica authored and has not seen resolved: the record, the mutation it is the
/// record of, whether it was sent and whether its push answered it, the fields it writes, and how
/// many of them still hold it pending. It leaves once answered and, merged, once every field it
/// writes has its entry: until its answer the device may have to send it again, byte for byte.
#[derive(Clone, Debug)]
pub(crate) struct Unsent {
    pub(crate) record: Record,
    pub(crate) mutation: String,
    pub(crate) sent: bool,
    pub(crate) answered: bool,
    pub(crate) places: Vec<(String, String, String)>,
    pub(crate) left: u32,
}

impl Unsent {
    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        out.bytes(&self.record.encode());
        out.str(&self.mutation);
        out.bool(self.sent);
        out.bool(self.answered);
        out.count(self.places.len());
        for (table, row, field) in &self.places {
            out.str(table);
            out.str(row);
            out.str(field);
        }
        out.u32(self.left);
        out.finish()
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let record = Record::decode(reader.slice()?)?;
        let mutation = reader.str()?;
        let sent = reader.bool()?;
        let answered = reader.bool()?;
        let mut places = Vec::new();
        for _ in 0..reader.count()? {
            places.push((reader.str()?, reader.str()?, reader.str()?));
        }
        let left = reader.u32()?;
        reader.finish()?;
        Ok(Self {
            record,
            mutation,
            sent,
            answered,
            places,
            left,
        })
    }
}

/// The replica's writer, the counter its next record takes and the clock its next insert mints.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Replica {
    pub(crate) writer: Option<Writer>,
    pub(crate) next: u64,
    pub(crate) clock: u64,
}

impl Replica {
    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        out.option(self.writer.as_ref(), &mut |out, writer| out.raw(&writer.0));
        out.u64(self.next);
        out.u64(self.clock);
        out.finish()
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let writer = reader.option(&mut |reader| Ok(Writer(reader.array::<WRITER>()?)))?;
        let next = reader.u64()?;
        let clock = reader.u64()?;
        reader.finish()?;
        Ok(Self {
            writer,
            next,
            clock,
        })
    }
}

/// The replica as its stored record holds it.
impl From<Replica> for super::Replica {
    fn from(stored: Replica) -> Self {
        Self {
            writer: stored.writer,
            next: stored.next,
            clock: stored.clock,
        }
    }
}
