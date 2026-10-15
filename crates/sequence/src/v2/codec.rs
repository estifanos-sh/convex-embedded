//! The pieces every kind's record and op forms are written with, in the one strict codec
//! (`crates/value`'s `Writer` and `Reader`).

use value::{Reader, Refusal, Value, Writer as Bytes};

use crate::id::{Id, ID};

use super::resolve::{Interval, Range};

pub fn id(out: &mut Bytes, id: &Id) {
    out.raw(&id.bytes());
}

pub fn read_id(reader: &mut Reader<'_>) -> Result<Id, Refusal> {
    let at = reader.at();
    let bytes = reader.take(ID)?;
    Id::decode(bytes).ok_or_else(|| reader.refusal_at(at, "an id"))
}

pub fn opt_id(out: &mut Bytes, value: Option<&Id>) {
    out.option(value, &mut |out, value| id(out, value));
}

pub fn read_opt_id(reader: &mut Reader<'_>) -> Result<Option<Id>, Refusal> {
    reader.option(&mut |reader| read_id(reader))
}

pub fn opt_value(out: &mut Bytes, value: Option<&Value>) {
    out.option(value, &mut |out, value| value.write(out));
}

pub fn read_opt_value(reader: &mut Reader<'_>) -> Result<Option<Value>, Refusal> {
    reader.option(&mut |reader| Value::read(reader))
}

impl Range {
    pub fn write(&self, out: &mut Bytes) {
        id(out, &self.first);
        id(out, &self.last);
        out.u64(u64::from(self.frame));
    }

    pub fn read(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        let first = read_id(reader)?;
        let last = read_id(reader)?;
        let at = reader.at();
        let frame = u32::try_from(reader.u64()?).map_err(|_| reader.refusal_at(at, "a frame"))?;
        Ok(Self { first, last, frame })
    }
}

impl Interval {
    pub fn write(&self, out: &mut Bytes) {
        id(out, &self.first);
        id(out, &self.last);
    }

    pub fn read(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        Ok(Self {
            first: read_id(reader)?,
            last: read_id(reader)?,
        })
    }
}
