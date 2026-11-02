use sequence::{v2, Capability, Edits, Kind, Record, Writer, WRITER};
use value::{Reader, Refusal, Value, Writer as Bytes};

use super::kinds::Kinds;
use super::records::Tally;
use crate::keyspace::key::{Fields, Key};
use crate::types::push::Image;

/// One of this replica's records as one field it writes keeps it, under its own key: the seq it
/// stands on, its floor, its first clock and its write in the v2 record form (`edits`, ids
/// standing on that seq and the records before it), and the after-image it was authored with once
/// a step moved what its after-image is read from
/// (docs/spec/storage/fields/checkpoints.md, `AfterImage`). A placed record is kept while a later
/// pending record's after-image folds it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Pending {
    pub(crate) base: u64,
    /// Its floor: its own base, or lower, the floor of a pending record its `B` folds when it was
    /// authored, since each is placed at its own floor. An override placed past it can decide
    /// where they sit, and the replica's pin holds the field there until it resolves.
    pub(crate) pin: u64,
    pub(crate) clock: u64,
    /// Its write as its key stores it, held so: decoded only where it is placed, so a record
    /// costs its bytes once, and its open costs a copy of them.
    pub(crate) edits: Box<[u8]>,
    /// The canonical version it was authored on, and the tops of the checkpoint that version
    /// stood on and that checkpoint's version: its after-image is read from those pages and the
    /// steps logged past them through `authored`, until one is kept.
    pub(crate) authored: u64,
    pub(crate) tops: Vec<u8>,
    pub(crate) from: u64,
    /// The version the feed placed it at; kept past that only while a pending record's
    /// after-image replays it.
    pub(crate) settled: Option<u64>,
    /// The highest counter the replica held when the deployment refused it (`None` or a
    /// rejection): it folds onto the overlay no more, and is kept, as a placed one is, while the
    /// after-image of a pending record from it through that counter replays it.
    pub(crate) refused: Option<u64>,
    /// The after-image as its device showed it, once kept: a fold renders it again only on the
    /// version it was authored on, so it is kept, `None` when that fold no longer holds, before a
    /// step takes that version's pages.
    #[expect(
        clippy::option_option,
        reason = "kept or not, of what `showed` renders: an after-image, or none"
    )]
    pub(crate) image: Option<Option<Value>>,
}

impl Pending {
    /// `resolved` as a record holds it.
    pub(crate) fn encoded(resolved: &[v2::Edit]) -> Box<[u8]> {
        Edits::resolved_bytes(resolved).into_boxed_slice()
    }

    /// Its write's edits.
    pub(crate) fn resolved(&self) -> Result<Vec<v2::Edit>, sequence::Error> {
        Ok(Edits::decode_resolved(&self.edits)?)
    }

    pub(crate) const fn pending(&self) -> bool {
        self.settled.is_none() && self.refused.is_none()
    }

    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        out.u64(self.base);
        out.u64(self.pin);
        out.u64(self.clock);
        out.bytes(&self.edits);
        out.u64(self.authored);
        out.bytes(&self.tops);
        out.u64(self.from);
        out.option(self.settled.as_ref(), &mut |out, version| out.u64(*version));
        out.option(self.refused.as_ref(), &mut |out, counter| out.u64(*counter));
        out.option(self.image.as_ref(), &mut |out, image| {
            out.option(image.as_ref(), &mut |out, image| image.write(out));
        });
        out.finish()
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let base = reader.u64()?;
        let pin = reader.u64()?;
        let clock = reader.u64()?;
        let edits = reader.bytes()?.into_boxed_slice();
        let authored = reader.u64()?;
        let tops = reader.bytes()?;
        let from = reader.u64()?;
        let settled = reader.option(&mut |reader| reader.u64())?;
        let refused = reader.option(&mut |reader| reader.u64())?;
        let image =
            reader.option(&mut |reader| reader.option(&mut |reader| Value::read(reader)))?;
        reader.finish()?;
        Ok(Self {
            base,
            pin,
            clock,
            edits,
            authored,
            tops,
            from,
            settled,
            refused,
            image,
        })
    }
}

/// What a field keeps beside its pages and records: fixed size, but for `heads`.
#[derive(Clone, Debug)]
pub(crate) struct Meta {
    pub(crate) kind: Kind,
    pub(crate) name: Vec<u8>,
    /// The capability of the newest seq disclosed (`due`), which its feed carries.
    pub(crate) cap: Option<[u8; 16]>,
    /// The newest capability disclosed at or below `seq` once `cap` moved past it.
    pub(crate) based: Option<Capability>,
    pub(crate) seq: u64,
    /// The mark of `seq` its feed answer or snapshot named (docs/spec/sync/drift.yaml, Marked).
    pub(crate) mark: Option<[u8; 16]>,
    /// The seq a page disclosed: the field reads once it holds that much.
    pub(crate) due: u64,
    pub(crate) ready: bool,
    /// The generation of its pages: a snapshot is staged under the next, and its last
    /// answer page switches to it.
    pub(crate) generation: u32,
    /// Its canonical version, one a step: past every version its pages hold, a snapshot's
    /// included, so no write lands on a row a version still reads.
    pub(crate) version: u64,
    /// Its checkpoint's tops, empty before it holds any: a plain text's `v2::Roots`, any other
    /// kind's field tops (`v2::Field::persist`). The canonical version is the checkpoint with
    /// the steps logged past it replayed (`Step`).
    pub(crate) tops: Vec<u8>,
    /// The overrides and own-authored-delete marks at its checkpoint, a plain text's
    /// (`Text::lists`) or each sequence container's of any other kind (`Field::lists`), which an
    /// open reads beside its tops rather than finding them in every run.
    pub(crate) lists: Vec<u8>,
    /// The version its checkpoint was written at.
    pub(crate) checkpoint: u64,
    /// The bytes of the steps logged since the checkpoint with the page bytes each one's answer
    /// read replaying the steps before it, and the bytes the checkpoint wrote (a composite
    /// field's a step it covered; none for a field's first, which writes every page): the next
    /// is written once the first weighs as much as the second.
    pub(crate) logged: u64,
    pub(crate) cost: u64,
    /// What its records of this replica come to (`Records`).
    pub(crate) tally: Tally,
    /// The overlay the store holds while records are pending, which an operation opens in place
    /// of folding every record again.
    pub(crate) overlay: Option<Drawn>,
    /// The bytes of the pending records folded past the kept overlay (every one while none is
    /// kept), summed over every operation that folded them, and the bytes the overlay's pages took
    /// when last written or weighed: they are written again once the first weighs as much as the
    /// second (docs/spec/storage/fields/overlay.md, Rewritten).
    pub(crate) past: u64,
    pub(crate) weight: u64,
    /// The counters of this replica's records whose run the deployment Head'ed with an entry in
    /// this field the record does not write: each waits for the entry its Head places here
    /// (docs/spec/sync/push.yaml, Settles). Empty but while such an answer waits.
    pub(crate) heads: Vec<u64>,
}

/// An overlay as the store holds it: the canonical version it folds the pending records on, the
/// stamp of its newest pages, its tops, as the canonical version's (`Meta::tops`), and the newest
/// record its pages fold. Its own pages are rows of the overlay generation (`Prefix::overlay`),
/// stamped past `OVERLAY`; every other page it names is the canonical version's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Drawn {
    pub(crate) version: u64,
    pub(crate) stamp: u64,
    pub(crate) tops: Vec<u8>,
    /// Its overrides and marks, as `Meta::lists`.
    pub(crate) lists: Vec<u8>,
    pub(crate) through: u64,
}

impl Meta {
    /// A page disclosed the field at `seq` with `cap`. The capability kept is the one of the
    /// newest seq disclosed, which a feed reads under after a restart.
    pub(crate) fn disclose(&mut self, seq: u64, cap: Option<[u8; 16]>) {
        self.based = cap
            .map(|seal| Capability { seq, seal })
            .into_iter()
            .chain(self.capability())
            .filter(|held| held.seq <= self.seq)
            .max_by_key(|held| held.seq);
        if seq >= self.due {
            self.cap = cap.or_else(|| self.cap.filter(|_| seq == self.due));
        }
        self.due = self.due.max(seq);
        self.ready |= self.seq >= self.due;
    }

    /// docs/spec/mutations/admission.yaml, Based
    pub(crate) fn capability(&self) -> Option<Capability> {
        self.cap
            .map(|seal| Capability {
                seq: self.due,
                seal,
            })
            .into_iter()
            .chain(self.based)
            .filter(|held| held.seq <= self.seq)
            .max_by_key(|held| held.seq)
    }

    pub(crate) fn new(kind: Kind, name: Vec<u8>) -> Self {
        Self {
            kind,
            name,
            cap: None,
            based: None,
            seq: 0,
            mark: None,
            due: 0,
            ready: false,
            generation: 0,
            version: 0,
            tops: Vec::new(),
            lists: Vec::new(),
            checkpoint: 0,
            logged: 0,
            cost: 0,
            tally: Tally::default(),
            overlay: None,
            past: 0,
            weight: 0,
            heads: Vec::new(),
        }
    }

    /// docs/spec/fields/sequencer.yaml, Lag
    pub(crate) fn readable(&self) -> bool {
        self.ready && self.heads.is_empty()
    }

    /// Whether record `counter` waits in the field for its Head's entry, which it no longer does.
    pub(crate) fn headed(&mut self, counter: u64) -> bool {
        let Some(at) = self.heads.iter().position(|held| *held == counter) else {
            return false;
        };
        self.heads.swap_remove(at);
        true
    }

    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        Kinds::write(&self.kind, &mut out);
        out.bytes(&self.name);
        out.option(self.cap.as_ref(), &mut |out, cap| out.raw(cap));
        out.option(self.based.as_ref(), &mut |out, based| {
            out.u64(based.seq);
            out.raw(&based.seal);
        });
        out.u64(self.seq);
        out.option(self.mark.as_ref(), &mut |out, mark| out.raw(mark));
        out.u64(self.due);
        out.bool(self.ready);
        out.u32(self.generation);
        out.u64(self.version);
        out.bytes(&self.tops);
        out.bytes(&self.lists);
        out.u64(self.checkpoint);
        out.u64(self.logged);
        out.u64(self.cost);
        self.tally.write(&mut out);
        out.option(self.overlay.as_ref(), &mut |out, drawn| {
            out.u64(drawn.version);
            out.u64(drawn.stamp);
            out.bytes(&drawn.tops);
            out.bytes(&drawn.lists);
            out.u64(drawn.through);
        });
        out.u64(self.past);
        out.u64(self.weight);
        out.count(self.heads.len());
        for counter in &self.heads {
            out.u64(*counter);
        }
        out.finish()
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let kind = Kinds::read(&mut reader)?;
        let name = reader.bytes()?;
        let cap = reader.option(&mut |reader| reader.array::<16>())?;
        let based = reader.option(&mut |reader| {
            Ok(Capability {
                seq: reader.u64()?,
                seal: reader.array::<16>()?,
            })
        })?;
        let seq = reader.u64()?;
        let mark = reader.option(&mut |reader| reader.array::<16>())?;
        let due = reader.u64()?;
        let ready = reader.bool()?;
        let generation = reader.u32()?;
        let version = reader.u64()?;
        let tops = reader.bytes()?;
        let lists = reader.bytes()?;
        let checkpoint = reader.u64()?;
        let logged = reader.u64()?;
        let cost = reader.u64()?;
        let tally = Tally::read(&mut reader)?;
        let overlay = reader.option(&mut |reader| {
            Ok(Drawn {
                version: reader.u64()?,
                stamp: reader.u64()?,
                tops: reader.bytes()?,
                lists: reader.bytes()?,
                through: reader.u64()?,
            })
        })?;
        let past = reader.u64()?;
        let weight = reader.u64()?;
        let heads = (0..reader.count()?)
            .map(|_| reader.u64())
            .collect::<Result<_, _>>()?;
        reader.finish()?;
        Ok(Self {
            kind,
            name,
            cap,
            based,
            seq,
            mark,
            due,
            ready,
            generation,
            version,
            tops,
            lists,
            checkpoint,
            logged,
            cost,
            tally,
            overlay,
            past,
            weight,
            heads,
        })
    }
}

/// Where a record stands in its replica's pushes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Status {
    /// Authored and never sent: the next batch sends it.
    Held,
    /// Sent, and not yet answered or resolved.
    Sent,
    /// Sent, and answered `Clock` (docs/spec/mutations/admission.yaml, Clock): the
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
        out.bytes(Key::default().packed(&self.mutation).as_bytes());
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
        let mutation = Fields::new(reader.slice()?, 0)
            .packed()
            .map_err(|_| unpacked())?;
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

#[cold]
#[inline(never)]
fn unpacked() -> Refusal {
    Refusal {
        at: 0,
        expected: "a packed mutation id",
        fault: value::Fault::Malformed,
    }
}
