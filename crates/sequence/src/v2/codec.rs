//! The pieces every kind's record and op forms are written with, in the one strict codec
//! (`crates/value`'s `Writer` and `Reader`).

use rustc_hash::FxHashMap;
use value::{Reader, Refusal, Value, Writer as Bytes};

use crate::id::{ID, Id, SAFE, WRITER, Writer};

use super::resolve::{Interval, Range};

/// The writers one message names (a record's field, an entry, a step, a text's lists), which its
/// ids are spelled against, each against the ones before it: `u64(slot) [writer] i64(clock)`, its writer's slot among the writers
/// the message named before it, one past them naming a new writer spelled whole there, and its
/// clock less the last the message spelled of that writer (0 for a new one). A writer alone is its
/// slot. Every message starts its own, so each reads alone, with no table outside it, and keeps
/// every id its author assigned: only the spelling is shorter.
/// A writer the message names twice reads as the same ids; nothing compares the bytes it reads,
/// since a claim and model A's compare encode the decoded edits again.
/// `packages/embedded/src/sequence/v2/codec.ts` writes the same bytes.
///
/// A message's first two writers, most often its author and the one writer its edit stands next
/// to, are held in place, so such a message allocates nothing to spell or read its ids.
pub struct Writers {
    /// Slots 0 and 1: each writer and the last clock spelled or read of it.
    held: [(Writer, u64); HELD],
    /// How many of `held` are named.
    holds: usize,
    /// Writing: each later writer's slot and the last clock spelled of it.
    named: FxHashMap<Writer, (u64, u64)>,
    /// Reading: each later slot's writer and the last clock read of it, from slot 2.
    read: Vec<(Writer, u64)>,
}

const HELD: usize = 2;

impl Default for Writers {
    fn default() -> Self {
        Self {
            held: [(Writer([0; WRITER]), 0); HELD],
            holds: 0,
            named: FxHashMap::default(),
            read: Vec::new(),
        }
    }
}

/// `value - base`, both at most 2^53 − 1.
const fn delta(value: u64, base: u64) -> i64 {
    value.cast_signed().wrapping_sub(base.cast_signed())
}

impl Writers {
    /// `writer`'s slot, its 17 bytes after it the first time the message names it; answers the
    /// last clock spelled of it, to spell the next against.
    fn name(&mut self, out: &mut Bytes, writer: &Writer) -> &mut u64 {
        let holds = self.holds;
        if let Some(at) = self.held[..holds].iter().position(|held| held.0 == *writer) {
            out.u64(at as u64);
            return &mut self.held[at].1;
        }
        if holds < HELD {
            out.u64(holds as u64);
            out.raw(&writer.0);
            self.held[holds] = (*writer, 0);
            self.holds += 1;
            return &mut self.held[holds].1;
        }
        let next = (HELD + self.named.len()) as u64;
        let (slot, last) = self.named.entry(*writer).or_insert((next, 0));
        out.u64(*slot);
        if *slot == next {
            out.raw(&writer.0);
        }
        last
    }

    pub fn writer(&mut self, out: &mut Bytes, writer: &Writer) {
        self.name(out, writer);
    }

    /// Gives `writer` the next slot unspelled, for a message whose every reader holds it already.
    pub fn spelled(&mut self, writer: &Writer) {
        if self.holds < HELD {
            self.held[self.holds] = (*writer, 0);
            self.holds += 1;
        } else {
            let next = (HELD + self.named.len()) as u64;
            self.named.entry(*writer).or_insert((next, 0));
        }
    }

    /// Gives `writer` the next slot read, as `spelled` gave it the next slot written.
    pub fn held(&mut self, writer: &Writer) {
        if self.holds < HELD {
            self.held[self.holds] = (*writer, 0);
            self.holds += 1;
        } else {
            self.read.push((*writer, 0));
        }
    }

    pub fn id(&mut self, out: &mut Bytes, id: &Id) {
        let last = self.name(out, &id.writer);
        out.i64(delta(id.clock, *last));
        *last = id.clock;
    }

    pub fn opt_id(&mut self, out: &mut Bytes, id: Option<&Id>) {
        out.option(id, &mut |out, id| self.id(out, id));
    }

    /// The slot read next with its writer, refused past the writers named so far plus one.
    fn slot<'a>(&'a mut self, reader: &mut Reader<'_>) -> Result<&'a mut (Writer, u64), Refusal> {
        let at = reader.at();
        let slot = usize::try_from(reader.u64()?).unwrap_or(usize::MAX);
        if slot == self.holds + self.read.len() {
            let writer = (Writer(reader.array::<WRITER>()?), 0);
            if self.holds < HELD {
                self.held[self.holds] = writer;
                self.holds += 1;
            } else {
                self.read.push(writer);
            }
        }
        match slot.checked_sub(HELD) {
            None => self.held[..self.holds].get_mut(slot),
            Some(later) => self.read.get_mut(later),
        }
        .ok_or_else(|| reader.refusal_at(at, "a writer of the message"))
    }

    pub fn read_writer(&mut self, reader: &mut Reader<'_>) -> Result<Writer, Refusal> {
        Ok(self.slot(reader)?.0)
    }

    pub fn read_id(&mut self, reader: &mut Reader<'_>) -> Result<Id, Refusal> {
        let (writer, last) = self.slot(reader)?;
        let at = reader.at();
        let clock = last
            .cast_signed()
            .checked_add(reader.i64()?)
            .and_then(|clock| u64::try_from(clock).ok())
            .filter(|clock| *clock <= SAFE)
            .ok_or_else(|| reader.refusal_at(at, "a clock within a safe integer"))?;
        *last = clock;
        Ok(Id {
            writer: *writer,
            clock,
        })
    }

    pub fn read_opt_id(&mut self, reader: &mut Reader<'_>) -> Result<Option<Id>, Refusal> {
        reader.option(&mut |reader| self.read_id(reader))
    }
}

/// An id as a key spells it: its 25 bytes, which order and compare as the id.
pub fn read_key_id(reader: &mut Reader<'_>) -> Result<Id, Refusal> {
    let at = reader.at();
    let bytes = reader.take(ID)?;
    Id::decode(bytes).ok_or_else(|| reader.refusal_at(at, "an id"))
}

pub fn opt_value(out: &mut Bytes, value: Option<&Value>) {
    out.option(value, &mut |out, value| value.write(out));
}

pub fn read_opt_value(reader: &mut Reader<'_>) -> Result<Option<Value>, Refusal> {
    reader.option(&mut |reader| Value::read(reader))
}

impl Range {
    pub fn write(&self, out: &mut Bytes, ids: &mut Writers) {
        ids.id(out, &self.first);
        ids.id(out, &self.last);
        out.u64(u64::from(self.frame));
    }

    pub fn read(reader: &mut Reader<'_>, ids: &mut Writers) -> Result<Self, Refusal> {
        let first = ids.read_id(reader)?;
        let last = ids.read_id(reader)?;
        let at = reader.at();
        let frame = u32::try_from(reader.u64()?).map_err(|_| reader.refusal_at(at, "a frame"))?;
        Ok(Self { first, last, frame })
    }
}

impl Interval {
    pub fn write(&self, out: &mut Bytes, ids: &mut Writers) {
        ids.id(out, &self.first);
        ids.id(out, &self.last);
    }

    pub fn read(reader: &mut Reader<'_>, ids: &mut Writers) -> Result<Self, Refusal> {
        Ok(Self {
            first: ids.read_id(reader)?,
            last: ids.read_id(reader)?,
        })
    }
}
