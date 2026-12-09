//! A value in the one encoding `crates/value` writes, walked into the host's [`Sink`] without
//! building a `Value`: a call's result and a watch's answer or puts, built straight into the host's
//! runtime as `Reader.value` in `lib/reader.ts` reads them, a run of a read's records
//! (`Tag::RECORDS`) among them, and refused where it refuses.

use crate::{Limits, Reader, Refusal};
use value::{Minted, Tag};

/// What a walk hands its host, in value order; an object's field names are handed whole.
pub trait Sink {
    fn key(&mut self, name: &str);
    fn null(&mut self);
    fn boolean(&mut self, value: bool);
    fn number(&mut self, value: f64);
    fn bigint(&mut self, value: i64);
    fn string(&mut self, value: &str);
    fn bytes(&mut self, value: &[u8]);
    fn commit_ts(&mut self);
    fn array(&mut self, items: usize);
    fn object(&mut self, fields: usize);
    /// Closes the innermost open array or object.
    fn close(&mut self);
}

pub struct Values;

impl Values {
    /// Walks the one value `bytes` encode into `sink`; the first byte that is not its canonical
    /// encoding is refused.
    pub fn walk(bytes: &[u8], sink: &mut dyn Sink) -> Result<(), Refusal> {
        let mut input = Reader::new(bytes);
        Self::nested(&mut input, 0, sink)?;
        input.finish()
    }

    fn nested(input: &mut Reader<'_>, depth: usize, sink: &mut dyn Sink) -> Result<(), Refusal> {
        let at = input.at();
        match input.byte()? {
            Tag::NULL => sink.null(),
            Tag::INT64 => sink.bigint(input.i64()?),
            Tag::FLOAT64 => {
                let value = input.f64()?;
                if value.is_nan() && value.to_bits() != Tag::NAN {
                    return Err(input.refusal_at(at, "a canonical NaN"));
                }
                sink.number(value);
            }
            Tag::FALSE => sink.boolean(false),
            Tag::TRUE => sink.boolean(true),
            Tag::STRING => {
                let text = input.text()?;
                if Minted::decode(text).is_some() {
                    return Err(input.refusal_at(at, "a minted id behind its own tag"));
                }
                sink.string(text);
            }
            Tag::ID => sink.string(&Minted::read(input)?.text()),
            Tag::BYTES => sink.bytes(input.slice()?),
            Tag::ARRAY | Tag::OBJECT if depth >= Limits::VALUE_NESTING => {
                return Err(input.refusal_at(at, "a value nested within the depth limit"));
            }
            Tag::ARRAY => {
                let count = input.count()?;
                sink.array(count);
                let mut held = 0;
                while held < count {
                    if input.clone().byte()? == Tag::RECORDS {
                        input.byte()?;
                        held += Self::records(input, depth + 1, count - held, sink)?;
                    } else {
                        Self::nested(input, depth + 1, sink)?;
                        held += 1;
                    }
                }
                sink.close();
            }
            Tag::OBJECT => {
                let count = input.count()?;
                sink.object(count);
                let mut last: Option<&str> = None;
                for _ in 0..count {
                    let at = input.at();
                    let name = input.text()?;
                    if last.is_some_and(|last| last >= name) {
                        return Err(input.refusal_at(at, "map keys in ascending order"));
                    }
                    last = Some(name);
                    sink.key(name);
                    Self::nested(input, depth + 1, sink)?;
                }
                sink.close();
            }
            Tag::COMMIT_TS => sink.commit_ts(),
            Tag::RECORDS => {
                if Self::records(input, depth, 1, sink)? != 1 {
                    return Err(input.refusal_at(at, "a run of one value standing as a value"));
                }
            }
            _ => return Err(input.refusal_at(at, "a value tag")),
        }
        Ok(())
    }

    /// Walks the values of the run at `input`, past its tag: at most `room` of them, each as a
    /// read's records hold it, its strings' text the run's own. Answers how many it held.
    fn records(
        input: &mut Reader<'_>,
        depth: usize,
        room: usize,
        sink: &mut dyn Sink,
    ) -> Result<usize, Refusal> {
        let at = input.at();
        let count = input.count()?;
        if count == 0 || count > room {
            return Err(input.refusal_at(at, "a run of values within its array"));
        }
        let mut rows = Reader::new(input.slice()?);
        let mut text = Reader::new(input.slice()?);
        for _ in 0..count {
            Self::record(&mut rows, &mut text, depth, sink)?;
        }
        rows.finish()?;
        text.finish()?;
        Ok(count)
    }

    /// One value as a read's records hold it (`Value::record` in `crates/value`).
    fn record(
        rows: &mut Reader<'_>,
        text: &mut Reader<'_>,
        depth: usize,
        sink: &mut dyn Sink,
    ) -> Result<(), Refusal> {
        let at = rows.at();
        let tag = rows.clone().byte()?;
        if !matches!(
            tag,
            Tag::STRING | Tag::ARRAY | Tag::OBJECT | Tag::ID | Tag::RECORDS
        ) {
            return Self::nested(rows, depth, sink);
        }
        rows.byte()?;
        match tag {
            Tag::STRING => {
                let length = rows.u64()?;
                let units = rows.u64()?;
                let start = text.at();
                let bytes = usize::try_from(length)
                    .map_err(|_| text.refusal_at(start, "a string within the run's text"))
                    .and_then(|length| text.take(length))?;
                let string =
                    std::str::from_utf8(bytes).map_err(|_| text.refusal_at(start, "UTF-8 text"))?;
                if u64::try_from(string.encode_utf16().count()).ok() != Some(units) {
                    return Err(rows.refusal_at(at, "a string's length in UTF-16 units"));
                }
                sink.string(string);
            }
            Tag::ARRAY | Tag::OBJECT if depth >= Limits::VALUE_NESTING => {
                return Err(rows.refusal_at(at, "a value nested within the depth limit"));
            }
            Tag::ARRAY => {
                let count = rows.count()?;
                sink.array(count);
                for _ in 0..count {
                    Self::record(rows, text, depth + 1, sink)?;
                }
                sink.close();
            }
            Tag::OBJECT => {
                let count = rows.count()?;
                sink.object(count);
                let mut last: Option<&str> = None;
                for _ in 0..count {
                    let at = rows.at();
                    let name = rows.text()?;
                    if last.is_some_and(|last| last >= name) {
                        return Err(rows.refusal_at(at, "map keys in ascending order"));
                    }
                    last = Some(name);
                    sink.key(name);
                    Self::record(rows, text, depth + 1, sink)?;
                }
                sink.close();
            }
            _ => return Err(rows.refusal_at(at, "a value a read's records hold")),
        }
        Ok(())
    }
}
