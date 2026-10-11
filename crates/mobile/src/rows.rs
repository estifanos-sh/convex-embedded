//! A page's rows as the store hands them over (`Data::row` in `crates/storage`: each row its id,
//! its creation time and its fields under the table's shape, `Shape` in `crates/value`), walked
//! into the documents the host builds from them, without building a `Value`: each row's fields in
//! ascending name order with `_id` and `_creationTime` among them, as the TypeScript `Rows`
//! decoder places them, and what holding the row costs, as `Rows` counts it.

use binding::{Reader, Refusal, Value};

const NULL: u8 = 0;
const INT64: u8 = 1;
const FLOAT64: u8 = 2;
const FALSE: u8 = 3;
const TRUE: u8 = 4;
const STRING: u8 = 5;
const BYTES: u8 = 6;
const ARRAY: u8 = 7;
const OBJECT: u8 = 8;
const COMMIT_TS: u8 = 9;
/// The canonical NaN, the one a stored float may hold (`crates/value`).
const NAN: u64 = 0x7ff8_0000_0000_0000;
/// Convex's nesting bound, which the stored value already met (`crates/value` `MAX_DEPTH`).
const MAX_DEPTH: usize = 64;

const CREATION_TIME: &str = "_creationTime";
const ID: &str = "_id";

/// What holding a row costs, as `Value.freeze` estimates it (`runtime/value.ts`), and how deep
/// its objects nest; a row holding bytes cannot be shared and carries none.
#[derive(Clone, Copy)]
pub(crate) struct Mark {
    pub(crate) depth: u32,
    pub(crate) bytes: f64,
    pub(crate) binary: bool,
}

/// What a walk of rows hands its host, in document order. A row's own field names are handed by
/// their index among the names the walk was given, then `_creationTime` and `_id`, so a host
/// names each once a page; a nested object's and an extra field's names are handed whole.
pub(crate) trait Sink {
    fn row(&mut self);
    fn field(&mut self, index: usize);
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
    fn end(&mut self, mark: Mark);
}

#[derive(Clone, Copy)]
enum Slot {
    Shape(usize, usize),
    Extra(usize),
    CreationTime,
    Id,
}

pub(crate) struct Rows;

impl Rows {
    /// Walks every row `bytes` holds under the shape whose names `names` joins with NULs, in
    /// ascending order, into `sink`; the first byte that is not a row's canonical encoding is
    /// refused.
    pub(crate) fn walk(names: &str, bytes: &[u8], sink: &mut dyn Sink) -> Result<(), Refusal> {
        let shape: Vec<&str> = if names.is_empty() {
            Vec::new()
        } else {
            names.split('\0').collect()
        };
        let mut input = Reader::new(bytes);
        let mut slots: Vec<(&str, Slot)> = Vec::with_capacity(shape.len() + 2);
        while input.at() < bytes.len() {
            let id = input.text()?;
            let creation_time = input.f64()?;
            let part = input.slice()?;
            let mut row = Reader::new(part);
            slots.clear();
            let width = shape.len().div_ceil(8);
            for byte in 0..width {
                let at = row.at();
                let used = shape.len() - byte * 8;
                let held = row.byte()?;
                if used < 8 && held >> used != 0 {
                    return Err(row.refusal_at(at, "a presence bitmap within the shape"));
                }
            }
            let bitmap = &part[..width];
            let mut system = [(CREATION_TIME, Slot::CreationTime), (ID, Slot::Id)]
                .into_iter()
                .peekable();
            for (index, name) in shape.iter().enumerate() {
                if bitmap[index / 8] & (1 << (index % 8)) == 0 {
                    continue;
                }
                slots.extend(system.next_if(|(held, _)| *held < *name));
                slots.extend(system.next_if(|(held, _)| *held < *name));
                slots.push((name, Slot::Shape(index, row.at())));
                Value::skip(&mut row)?;
            }
            slots.extend(system);
            let extras = row.count()?;
            let mut last: Option<&str> = None;
            for _ in 0..extras {
                let at = row.at();
                let name = row.text()?;
                if last.is_some_and(|last| last >= name) {
                    return Err(row.refusal_at(at, "extra fields in ascending order"));
                }
                if shape.binary_search(&name).is_ok() {
                    return Err(row.refusal_at(at, "an extra field the shape does not hold"));
                }
                last = Some(name);
                slots.push((name, Slot::Extra(row.at())));
                Value::skip(&mut row)?;
            }
            row.finish()?;
            if extras > 0 {
                slots.sort_unstable_by_key(|&(name, _)| name);
            }
            sink.row();
            let mut held = Held {
                bytes: 48.0,
                ..Held::default()
            };
            for &(name, slot) in &slots {
                match slot {
                    Slot::CreationTime => {
                        sink.field(shape.len());
                        sink.number(creation_time);
                        held.bytes += 58.0;
                    }
                    Slot::Id => {
                        sink.field(shape.len() + 1);
                        sink.string(id);
                        held.bytes += 54.0 + Held::text(id);
                    }
                    Slot::Shape(index, at) => {
                        sink.field(index);
                        held.field(name, sink, &mut Reader::new(&part[at..]))?;
                    }
                    Slot::Extra(at) => {
                        sink.key(name);
                        held.field(name, sink, &mut Reader::new(&part[at..]))?;
                    }
                }
            }
            sink.end(Mark {
                depth: held.depth,
                bytes: held.bytes,
                binary: held.binary,
            });
        }
        Ok(())
    }
}

/// A row's cost as it is walked.
#[derive(Default)]
struct Held {
    bytes: f64,
    depth: u32,
    binary: bool,
}

impl Held {
    /// A string's cost: JavaScript holds it as UTF-16, two bytes a code unit.
    fn text(text: &str) -> f64 {
        let units = if text.is_ascii() {
            text.len()
        } else {
            text.encode_utf16().count()
        };
        2.0 * Self::count(units)
    }

    /// A count as the cost counts it; a stored row is at most a Convex document's 1 MiB, so every
    /// count in it fits.
    fn count(count: usize) -> f64 {
        f64::from(u32::try_from(count).unwrap_or(u32::MAX))
    }

    fn field(
        &mut self,
        name: &str,
        sink: &mut dyn Sink,
        input: &mut Reader<'_>,
    ) -> Result<(), Refusal> {
        let mut deepest = 0u32;
        let bytes = Self::value(sink, input, 0, &mut deepest, &mut self.binary)?;
        self.bytes += 24.0 + Self::text(name) + bytes;
        self.depth = self.depth.max(deepest);
        Ok(())
    }

    /// Hands one value to `sink`, answering what holding it costs; `level` is how many arrays and
    /// objects hold it within its field.
    fn value(
        sink: &mut dyn Sink,
        input: &mut Reader<'_>,
        level: u32,
        deepest: &mut u32,
        binary: &mut bool,
    ) -> Result<f64, Refusal> {
        let at = input.at();
        Ok(match input.byte()? {
            NULL => {
                sink.null();
                16.0
            }
            INT64 => {
                sink.bigint(input.i64()?);
                16.0
            }
            FLOAT64 => {
                let value = input.f64()?;
                if value.is_nan() && value.to_bits() != NAN {
                    return Err(input.refusal_at(at, "a canonical NaN"));
                }
                sink.number(value);
                8.0
            }
            FALSE => {
                sink.boolean(false);
                8.0
            }
            TRUE => {
                sink.boolean(true);
                8.0
            }
            STRING => {
                let text = input.text()?;
                sink.string(text);
                24.0 + Self::text(text)
            }
            BYTES => {
                let data = input.slice()?;
                sink.bytes(data);
                *binary = true;
                24.0 + Self::count(data.len())
            }
            ARRAY | OBJECT if level as usize >= MAX_DEPTH => {
                return Err(input.refusal_at(at, "a value nested within the depth limit"));
            }
            ARRAY => {
                *deepest = (*deepest).max(level + 1);
                let count = input.count()?;
                sink.array(count);
                let mut bytes = 32.0 + 8.0 * Self::count(count);
                for _ in 0..count {
                    bytes += Self::value(sink, input, level + 1, deepest, binary)?;
                }
                sink.close();
                bytes
            }
            OBJECT => {
                *deepest = (*deepest).max(level + 1);
                let count = input.count()?;
                sink.object(count);
                let mut bytes = 48.0;
                let mut last: Option<&str> = None;
                for _ in 0..count {
                    let at = input.at();
                    let name = input.text()?;
                    if last.is_some_and(|last| last >= name) {
                        return Err(input.refusal_at(at, "map keys in ascending order"));
                    }
                    last = Some(name);
                    sink.key(name);
                    bytes += 24.0
                        + Self::text(name)
                        + Self::value(sink, input, level + 1, deepest, binary)?;
                }
                sink.close();
                bytes
            }
            COMMIT_TS => {
                sink.commit_ts();
                16.0
            }
            _ => return Err(input.refusal_at(at, "a value tag")),
        })
    }
}
