use sequence::{v2, Edit, Fix, Id, Kind, Record, Writer, ID, WRITER};
use value::{Reader, Refusal, Value, Writer as Bytes};

use super::kinds::Kinds;
use crate::types::push::Image;

/// One of this replica's records as one field it writes keeps it, under its own key: the seq it
/// stands on and its first clock, a plain text's write in the v2 record form (`resolved`, ids
/// standing on that seq and the records before it), any other kind's as authored (`edits`) with
/// the repairs its view made. `authored`, `doomed` and `settled` are a whole field's ticks of those
/// events: a record stood on every record before it that was neither settled nor doomed when it
/// was authored (§2.8), which is what its after-image replays (§2.7).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Pending {
    /// Whether a snapshot authored it again: what it archives is its write as re-authored.
    pub(crate) reauthored: bool,
    pub(crate) base: u64,
    /// A plain text's: the lowest base among the field's pending records when it was authored,
    /// itself included. Its `B` folds those records, so an override placed past it can decide
    /// where they sit, and the replica's pin holds the field there until it resolves.
    pub(crate) pin: u64,
    pub(crate) clock: u64,
    pub(crate) edits: Vec<Edit>,
    pub(crate) fixes: Vec<Fix>,
    pub(crate) resolved: Vec<v2::Edit>,
    /// A text's: the canonical version it was authored on, and that version's tops, which its
    /// after-image is read from until one is kept.
    pub(crate) authored: u64,
    pub(crate) tops: Vec<u8>,
    /// When it left the overlay for standing on a refused record's prediction.
    pub(crate) doomed: Option<u64>,
    /// When the feed placed it or its push's answer refused it; kept past that only while a
    /// pending record's after-image replays it.
    pub(crate) settled: Option<u64>,
    /// A text's after-image as its device showed it, kept once a canonical step moved what the
    /// overlay folds the record on: a fold renders it again only on the version it was authored
    /// on.
    pub(crate) image: Option<Value>,
}

impl Pending {
    pub(crate) const fn pending(&self) -> bool {
        self.settled.is_none()
    }

    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        out.bool(self.reauthored);
        out.u64(self.base);
        out.u64(self.pin);
        out.u64(self.clock);
        Edit::write_all(&self.edits, &mut out);
        out.count(self.fixes.len());
        for fix in &self.fixes {
            fix.write(&mut out);
        }
        out.count(self.resolved.len());
        for edit in &self.resolved {
            edit.write(&mut out);
        }
        out.u64(self.authored);
        out.bytes(&self.tops);
        out.option(self.doomed.as_ref(), &mut |out, tick| out.u64(*tick));
        out.option(self.settled.as_ref(), &mut |out, tick| out.u64(*tick));
        out.option(self.image.as_ref(), &mut |out, image| image.write(out));
        out.finish()
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let reauthored = reader.bool()?;
        let base = reader.u64()?;
        let pin = reader.u64()?;
        let clock = reader.u64()?;
        let edits = Edit::read_all(&mut reader)?;
        let mut fixes = Vec::new();
        for _ in 0..reader.count()? {
            fixes.push(Fix::read(&mut reader)?);
        }
        let mut resolved = Vec::new();
        for _ in 0..reader.count()? {
            resolved.push(v2::Edit::read(&mut reader)?);
        }
        let authored = reader.u64()?;
        let tops = reader.bytes()?;
        let doomed = reader.option(&mut |reader| reader.u64())?;
        let settled = reader.option(&mut |reader| reader.u64())?;
        let image = reader.option(&mut |reader| Value::read(reader))?;
        reader.finish()?;
        Ok(Self {
            reauthored,
            base,
            pin,
            clock,
            edits,
            fixes,
            resolved,
            authored,
            tops,
            doomed,
            settled,
            image,
        })
    }
}

/// What a field keeps beside its pages and records: fixed size.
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
    /// The generation of a plain text's pages: a snapshot is staged under the next, and its last
    /// answer page switches to it (§6.2).
    pub(crate) generation: u32,
    /// The field's clock of its records' events: each authoring, doom and settlement takes the
    /// next tick.
    pub(crate) tick: u64,
    /// The version a plain text's next pages are written at: past every version its pages hold,
    /// a snapshot's included, so no write lands on a row a version still reads.
    pub(crate) version: u64,
    /// A plain text's canonical tops (`v2::Roots`, encoded), empty before it holds any.
    pub(crate) tops: Vec<u8>,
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
            generation: 0,
            tick: 0,
            version: 0,
            tops: Vec::new(),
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
        out.u32(self.generation);
        out.u64(self.tick);
        out.u64(self.version);
        out.bytes(&self.tops);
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
        let generation = reader.u32()?;
        let tick = reader.u64()?;
        let version = reader.u64()?;
        let tops = reader.bytes()?;
        reader.finish()?;
        Ok(Self {
            kind,
            name,
            cap,
            seq,
            due,
            ready,
            generation,
            tick,
            version,
            tops,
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
    /// Authored and never sent: the next batch sends it.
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
    /// Each field's floor: the seq the replica's pin holds it at while this record is unresolved.
    pub(crate) floors: Vec<u64>,
    pub(crate) left: u32,
    /// A record its push answered merged while its entries had not all landed: what its write
    /// archives if the deployment writes a Head for it after all (one whose placement would
    /// cross a Convex limit), its push's envelope being gone by then.
    pub(crate) kept: Option<Kept>,
}

/// What a merged record's archive reads once its push's envelope is gone: when its mutation ran
/// and the after-images of the rows whose collaborative fields it wrote.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Kept {
    pub(crate) time: f64,
    pub(crate) images: Vec<Image>,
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
        out.count(self.floors.len());
        for floor in &self.floors {
            out.u64(*floor);
        }
        out.u32(self.left);
        out.option(self.kept.as_ref(), &mut |out, kept| {
            out.f64(kept.time);
            out.count(kept.images.len());
            for image in &kept.images {
                image.encode(out);
            }
        });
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
        let mut floors = Vec::new();
        for _ in 0..reader.count()? {
            floors.push(reader.u64()?);
        }
        let left = reader.u32()?;
        let kept = reader.option(&mut |reader| {
            let time = reader.f64()?;
            let mut images = Vec::new();
            for _ in 0..reader.count()? {
                images.push(Image::decode(reader)?);
            }
            Ok(Kept { time, images })
        })?;
        reader.finish()?;
        Ok(Self {
            record,
            mutation,
            status,
            answered,
            places,
            floors,
            left,
            kept,
        })
    }
}

/// One field's pin as the deployment took it from the replica's push: its name and seq.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pinned {
    pub field: String,
    pub seq: u64,
}

impl Pinned {
    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        out.str(&self.field);
        out.u64(self.seq);
        out.finish()
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let field = reader.str()?;
        let seq = reader.u64()?;
        reader.finish()?;
        Ok(Self { field, seq })
    }
}

/// The replica's writer, the counter its next record takes, the clock its next insert mints, the
/// counter its writer's first record took (a reclaim's fresh writer counts from 0 on the wire while
/// the device's own counters run on, so no counter it keeps a record under is reused), and, once a
/// push of it was answered reclaimed, the counter the deployment settled it through. Every record
/// below `low` has left, so a read of the records starts there and never walks the deletes of
/// the records before it.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Replica {
    pub(crate) writer: Option<Writer>,
    pub(crate) next: u64,
    pub(crate) clock: u64,
    pub(crate) base: u64,
    pub(crate) reclaimed: Option<u64>,
    pub(crate) low: u64,
}

impl Replica {
    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        out.option(self.writer.as_ref(), &mut |out, writer| out.raw(&writer.0));
        out.u64(self.next);
        out.u64(self.clock);
        out.u64(self.base);
        out.option(self.reclaimed.as_ref(), &mut |out, through| {
            out.u64(*through);
        });
        out.u64(self.low);
        out.finish()
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let writer = reader.option(&mut |reader| Ok(Writer(reader.array::<WRITER>()?)))?;
        let next = reader.u64()?;
        let clock = reader.u64()?;
        let base = reader.u64()?;
        let reclaimed = reader.option(&mut |reader| reader.u64())?;
        let low = reader.u64()?;
        reader.finish()?;
        Ok(Self {
            writer,
            next,
            clock,
            base,
            reclaimed,
            low,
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
            base: stored.base,
            reclaimed: stored.reclaimed,
        }
    }
}
