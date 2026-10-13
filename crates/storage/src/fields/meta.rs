use sequence::text::pages::Id as PageId;
use sequence::{Edit, Fix, Id, Kind, Lv, Record, Step, Writer, ID, WRITER};
use value::{Reader, Refusal, Writer as Bytes};

use super::kinds::Kinds;

/// One of this replica's records as one field it writes keeps it, under its own key: a text
/// field its events (the first and last, and where they rank once the feed placed them); any
/// other kind its write as authored (the seq it stands on, its first clock, its edits) and the
/// repairs its view made when it was authored. `authored`, `doomed` and `settled` are the field's
/// ticks of those events: a record stood on every record before it that was neither settled nor
/// doomed when it was authored (§2.8), which is what its after-image replays (§2.7).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Pending {
    pub(crate) first: Lv,
    pub(crate) last: Lv,
    pub(crate) place: Lv,
    /// Whether a snapshot authored it again: what it archives is its write as re-authored.
    pub(crate) reauthored: bool,
    pub(crate) base: u64,
    pub(crate) clock: u64,
    pub(crate) edits: Vec<Edit>,
    pub(crate) fixes: Vec<Fix>,
    pub(crate) authored: u64,
    /// When it left the overlay for standing on a refused record's prediction.
    pub(crate) doomed: Option<u64>,
    /// When the feed placed it or its push's answer refused it; kept past that only while a
    /// pending record's after-image replays it, or, in a text, while its events stand.
    pub(crate) settled: Option<u64>,
}

impl Pending {
    pub(crate) const fn pending(&self) -> bool {
        self.settled.is_none()
    }

    /// Whether the record stood in the overlay a record authored at `tick` read.
    pub(crate) fn stood(&self, tick: u64) -> bool {
        self.settled.is_none_or(|settled| settled > tick)
            && self.doomed.is_none_or(|doomed| doomed > tick)
    }

    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        out.u32(self.first);
        out.u32(self.last);
        out.u32(self.place);
        out.bool(self.reauthored);
        out.u64(self.base);
        out.u64(self.clock);
        Edit::write_all(&self.edits, &mut out);
        out.count(self.fixes.len());
        for fix in &self.fixes {
            Meta::fix(fix, &mut out);
        }
        out.u64(self.authored);
        out.option(self.doomed.as_ref(), &mut |out, tick| out.u64(*tick));
        out.option(self.settled.as_ref(), &mut |out, tick| out.u64(*tick));
        out.finish()
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let first = reader.u32()?;
        let last = reader.u32()?;
        let place = reader.u32()?;
        let reauthored = reader.bool()?;
        let base = reader.u64()?;
        let clock = reader.u64()?;
        let edits = Edit::read_all(&mut reader)?;
        let mut fixes = Vec::new();
        for _ in 0..reader.count()? {
            fixes.push(Meta::read_fix(&mut reader)?);
        }
        let authored = reader.u64()?;
        let doomed = reader.option(&mut |reader| reader.u64())?;
        let settled = reader.option(&mut |reader| reader.u64())?;
        reader.finish()?;
        Ok(Self {
            first,
            last,
            place,
            reauthored,
            base,
            clock,
            edits,
            fixes,
            authored,
            doomed,
            settled,
        })
    }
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
    /// This replica's records that write the field and were never sent.
    pub(crate) unsent: u32,
    /// The field's clock of its records' events: each authoring, doom and settlement takes the
    /// next tick.
    pub(crate) tick: u64,
    /// The walker's next event and the canonical frontier among its events.
    pub(crate) next: Lv,
    pub(crate) frontier: Vec<Lv>,
    /// The visible tree's top page and its level, and the scalars under it.
    pub(crate) top: Option<(PageId, u8)>,
    pub(crate) count: u32,
    /// Whether another writer's entry merged into the overlay while records were pending, so a
    /// prediction may have parted from the canonical order (§2.8).
    pub(crate) dirty: bool,
    /// The scalars of the snapshot the field's events stand on: what their empty version holds.
    pub(crate) root: u32,
    /// A plain text's anchor: a version whose text, the events' at that version, is kept beside
    /// the field, set when a refusal leaves records pending (§2.8) and dropped at the next
    /// re-root. From then on the events' text at the canonical frontier need not be the canonical
    /// copy, so a reopened field renders its overlay forward from the anchor.
    pub(crate) anchor: Option<Vec<Lv>>,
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
            unsent: 0,
            tick: 0,
            next: 0,
            frontier: Vec::new(),
            top: None,
            count: 0,
            dirty: false,
            root: 0,
            anchor: None,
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
        out.u32(self.unsent);
        out.u64(self.tick);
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
        out.bool(self.dirty);
        out.u32(self.root);
        out.option(self.anchor.as_ref(), &mut |out, version| {
            out.count(version.len());
            for lv in version {
                out.u32(*lv);
            }
        });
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
        let unsent = reader.u32()?;
        let tick = reader.u64()?;
        let next = reader.u32()?;
        let mut frontier = Vec::new();
        for _ in 0..reader.count()? {
            frontier.push(reader.u32()?);
        }
        let top = reader.option(&mut |reader| Ok((reader.array::<32>()?, reader.byte()?)))?;
        let count = reader.u32()?;
        let dirty = reader.bool()?;
        let root = reader.u32()?;
        let anchor = reader.option(&mut |reader| {
            let mut version = Vec::new();
            for _ in 0..reader.count()? {
                version.push(reader.u32()?);
            }
            Ok(version)
        })?;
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
            unsent,
            tick,
            next,
            frontier,
            top,
            count,
            dirty,
            root,
            anchor,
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

/// Where a record stands in its replica's pushes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Status {
    /// Authored and never sent: the next batch sends it, authored again when its field moved.
    Held,
    /// Sent, and not yet answered or resolved.
    Sent,
    /// Sent, and answered `OutOfOrder` or `Clock` (§4.4 rows 7a and the clock check): the
    /// deployment holds nothing of it, and the next batch sends it again as it stands.
    Again,
}

/// A record the replica authored and has not seen resolved: the record, the mutation it is the
/// record of, where it stands in the pushes and whether its push answered it, the fields it
/// writes, and how many of them still hold it pending. It leaves once answered and, merged, once
/// every field it writes has its entry: until its answer the device may have to send it again,
/// byte for byte.
#[derive(Clone, Debug)]
pub(crate) struct Unsent {
    pub(crate) record: Record,
    pub(crate) mutation: String,
    pub(crate) status: Status,
    pub(crate) answered: bool,
    pub(crate) places: Vec<(String, String, String)>,
    pub(crate) left: u32,
}

impl Unsent {
    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        out.bytes(&self.record.encode());
        out.str(&self.mutation);
        out.byte(match self.status {
            Status::Held => 0,
            Status::Sent => 1,
            Status::Again => 2,
        });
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
        let status = match reader.tag(3)? {
            0 => Status::Held,
            1 => Status::Sent,
            _ => Status::Again,
        };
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
            status,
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
