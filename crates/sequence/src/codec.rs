use crate::chunk::Chosen;
use value::{Reader, Refusal, Value, Writer as Bytes};

use crate::id::{Id, SAFE, WRITER, Writer};

/// docs/spec/fields/sequencer.yaml, Spelled
pub struct Writers {
    held: [(Writer, u64); HELD],
    holds: usize,
    named: Chosen<Writer, (u64, u64)>,
    read: Vec<(Writer, u64)>,
}

const HELD: usize = 2;

impl Default for Writers {
    fn default() -> Self {
        Self {
            held: [(Writer([0; WRITER]), 0); HELD],
            holds: 0,
            named: Chosen::default(),
            read: Vec::new(),
        }
    }
}

const fn delta(value: u64, base: u64) -> i64 {
    value.cast_signed().wrapping_sub(base.cast_signed())
}

impl Writers {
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

    pub fn spelled(&mut self, writer: &Writer) {
        if self.holds < HELD {
            self.held[self.holds] = (*writer, 0);
            self.holds += 1;
        } else {
            let next = (HELD + self.named.len()) as u64;
            self.named.entry(*writer).or_insert((next, 0));
        }
    }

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

pub fn opt_value(out: &mut Bytes, value: Option<&Value>) {
    out.option(value, &mut |out, value| value.write(out));
}

pub fn read_opt_value(reader: &mut Reader<'_>) -> Result<Option<Value>, Refusal> {
    reader.option(&mut |reader| Value::read(reader))
}
