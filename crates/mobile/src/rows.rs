//! A page's rows as the store hands them over (`data::Records` in `crates/storage`: the text of
//! every string first, its length as four little-endian bytes, then each row its id, its creation
//! time and its fields under the table's shape, `Shape` in `crates/value`, each string its lengths
//! in that text), walked into the documents the host builds from them, without building a
//! `Value`: each row's fields in ascending name order with `_id` and `_creationTime` among them,
//! as the TypeScript `Rows` decoder places them, and what holding the row costs, as `Rows` counts
//! it.

use binding::{Limits, Reader, Refusal};
use value::Tag;

const CREATION_TIME: &str = "_creationTime";
/// Where a page's text starts: behind its length, four bytes.
const TEXT_AT: usize = 4;
const ID: &str = "_id";
/// What a row adds to its Convex size beside its fields: the object, the `_id` key and its
/// string's marker, and `_creationTime` and its float.
const SYSTEM_SIZE: usize = 2 + (ID.len() + 1 + 2) + (CREATION_TIME.len() + 1 + 9);

/// What holding a row, or an array or object inside one, costs, as `Value.freeze` estimates it
/// (`runtime/value.ts`), and how deep its objects nest below it; one holding bytes cannot be shared
/// and carries none. `size` is its size as Convex measures it (`DocumentSize.value` in
/// `lib/size.ts`), a row's with its own `_id`. `records` is where the page's bytes hold an array
/// or object: its records from the first to the second and its strings' text from the third to
/// the fourth, which a write that carries it back copies (`Writer.stored`); a row has none.
#[derive(Clone, Copy)]
pub struct Mark {
    pub depth: u32,
    pub bytes: f64,
    pub binary: bool,
    pub size: f64,
    pub records: [f64; 4],
}

/// What a walk of rows hands its host, in document order. A row's own field names are handed by
/// their index among the names the walk was given, then `_creationTime` and `_id`, so a host
/// names each once a page; a nested object's and an extra field's names are handed whole.
pub trait Sink {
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
    /// Closes the innermost open array or object, with its own mark, its depth counted below it.
    fn close(&mut self, mark: Mark);
    fn end(&mut self, mark: Mark);
}

/// Where a field's value starts in its row, and where its first string starts in the page's text.
#[derive(Clone, Copy)]
enum Slot {
    Shape(usize, usize, usize),
    Extra(usize, usize),
    CreationTime,
    Id,
}

/// A page's text and how far its rows have read it.
struct Text<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Text<'a> {
    /// The next string, its length in UTF-8 bytes and in UTF-16 units read from `input`.
    fn string(&mut self, input: &mut Reader<'_>) -> Result<&'a str, Refusal> {
        let at = input.at();
        let bytes = input.u64()?;
        input.u64()?;
        let string = usize::try_from(bytes)
            .ok()
            .and_then(|bytes| self.text.get(self.at..self.at.checked_add(bytes)?))
            .ok_or_else(|| input.refusal_at(at, "a string within the page's text"))?;
        self.at += string.len();
        Ok(string)
    }
}

pub struct Rows;

impl Rows {
    /// Walks every row `bytes` holds under the shape whose names `names` joins with NULs, in
    /// ascending order, into `sink`; the first byte that is not a row's canonical encoding is
    /// refused.
    pub fn walk(names: &str, bytes: &[u8], sink: &mut dyn Sink) -> Result<(), Refusal> {
        let shape: Vec<&str> = if names.is_empty() {
            Vec::new()
        } else {
            names.split('\0').collect()
        };
        let (text, rows) = bytes
            .split_first_chunk::<4>()
            .and_then(|(length, rest)| {
                rest.split_at_checked(usize::try_from(u32::from_le_bytes(*length)).ok()?)
            })
            .and_then(|(text, rows)| Some((std::str::from_utf8(text).ok()?, rows)))
            .ok_or_else(|| Reader::new(bytes).refusal_at(0, "a page's UTF-8 text"))?;
        let mut input = Reader::new(rows);
        let rows_at = bytes.len() - rows.len();
        let mut text = Text { text, at: 0 };
        let mut open: Vec<(bool, usize)> = Vec::new();
        let mut slots: Vec<(&str, Slot)> = Vec::with_capacity(shape.len() + 2);
        while input.at() < rows.len() {
            let id = text.string(&mut input)?;
            let creation_time = input.f64()?;
            let length = u32::from_le_bytes(input.array::<4>()?);
            let part_at = rows_at + input.at();
            let part = input.take(
                usize::try_from(length)
                    .map_err(|_| input.refusal_at(input.at(), "a row's length"))?,
            )?;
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
                slots.push((name, Slot::Shape(index, row.at(), text.at)));
                Self::skip(&mut row, &mut text, &mut open)?;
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
                slots.push((name, Slot::Extra(row.at(), text.at)));
                Self::skip(&mut row, &mut text, &mut open)?;
            }
            row.finish()?;
            if extras > 0 {
                slots.sort_unstable_by_key(|&(name, _)| name);
            }
            Self::emit(
                &shape,
                &slots,
                (id, creation_time),
                (part, part_at),
                text.text,
                sink,
            )?;
        }
        if text.at != text.text.len() {
            return Err(input.refusal_at(input.at(), "a page's text read whole by its rows"));
        }
        Ok(())
    }

    /// Hands one row's fields to `sink` in `slots`' order, then its mark.
    fn emit(
        shape: &[&str],
        slots: &[(&str, Slot)],
        (id, creation_time): (&str, f64),
        (part, part_at): (&[u8], usize),
        text: &str,
        sink: &mut dyn Sink,
    ) -> Result<(), Refusal> {
        sink.row();
        let mut held = Held {
            bytes: 48.0,
            size: SYSTEM_SIZE + id.len(),
            ..Held::default()
        };
        for &(name, slot) in slots {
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
                Slot::Shape(index, at, from) => {
                    sink.field(index);
                    let mut strings = Text { text, at: from };
                    let mut input = Reader::new(&part[at..]);
                    held.field(name, sink, (&mut input, part_at + at), &mut strings)?;
                }
                Slot::Extra(at, from) => {
                    sink.key(name);
                    let mut strings = Text { text, at: from };
                    let mut input = Reader::new(&part[at..]);
                    held.field(name, sink, (&mut input, part_at + at), &mut strings)?;
                }
            }
        }
        sink.end(Mark {
            depth: held.depth,
            bytes: held.bytes,
            binary: held.binary,
            size: Held::count(held.size),
            records: [0.0; 4],
        });
        Ok(())
    }

    /// Reads past one value of a row, and past the text of each string it holds.
    fn skip(
        input: &mut Reader<'_>,
        text: &mut Text<'_>,
        open: &mut Vec<(bool, usize)>,
    ) -> Result<(), Refusal> {
        // Each open array or object, with how many values it has left; an object's values each
        // follow their name.
        open.clear();
        open.push((false, 1));
        while let Some((named, left)) = open.last_mut() {
            if *left == 0 {
                open.pop();
                continue;
            }
            *left -= 1;
            if *named {
                input.slice()?;
            }
            let at = input.at();
            match input.byte()? {
                Tag::NULL | Tag::FALSE | Tag::TRUE | Tag::COMMIT_TS => {}
                Tag::INT64 => {
                    input.i64()?;
                }
                Tag::FLOAT64 => {
                    input.f64()?;
                }
                Tag::STRING => {
                    text.string(input)?;
                }
                Tag::BYTES => {
                    input.slice()?;
                }
                Tag::ARRAY => {
                    let count = input.count()?;
                    open.push((false, count));
                }
                Tag::OBJECT => {
                    let count = input.count()?;
                    open.push((true, count));
                }
                _ => return Err(input.refusal_at(at, "a value tag")),
            }
        }
        Ok(())
    }
}

/// A row's cost as it is walked, and its Convex size.
#[derive(Default)]
struct Held {
    bytes: f64,
    depth: u32,
    binary: bool,
    size: usize,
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

    /// Opens an array or object: its two bytes of size, and a binary flag of its own, answering
    /// what it closes against.
    fn open(&mut self) -> (usize, bool) {
        let open = (self.size, std::mem::replace(&mut self.binary, false));
        self.size += 2;
        open
    }

    /// Closes what `open` opened, its children nesting to `inner`: its own mark, the row's binary
    /// flag and the field's deepest level carried on.
    fn shut(
        &mut self,
        (size, binary): (usize, bool),
        (level, inner, bytes): (u32, u32, f64),
        records: [usize; 4],
        deepest: &mut u32,
    ) -> Mark {
        *deepest = (*deepest).max(inner);
        let mark = Mark {
            depth: inner - (level + 1),
            bytes,
            binary: self.binary,
            size: Self::count(self.size - size),
            records: records.map(Self::count),
        };
        self.binary |= binary;
        mark
    }

    /// A count as the cost counts it; a stored row is at most a Convex document's 1 MiB, so every
    /// count in it fits.
    fn count(count: usize) -> f64 {
        f64::from(u32::try_from(count).unwrap_or(u32::MAX))
    }

    /// A field's value, read by `input` over the page's bytes from the second of its pair on.
    fn field(
        &mut self,
        name: &str,
        sink: &mut dyn Sink,
        input: (&mut Reader<'_>, usize),
        text: &mut Text<'_>,
    ) -> Result<(), Refusal> {
        let mut deepest = 0u32;
        self.size += name.len() + 1;
        let bytes = Self::value(sink, input, text, 0, &mut deepest, self)?;
        self.bytes += 24.0 + Self::text(name) + bytes;
        self.depth = self.depth.max(deepest);
        Ok(())
    }

    /// Hands one value to `sink`, answering what holding it costs and adding its Convex size to
    /// the row's; `level` is how many arrays and objects hold it within its field.
    fn value(
        sink: &mut dyn Sink,
        (input, base): (&mut Reader<'_>, usize),
        text: &mut Text<'_>,
        level: u32,
        deepest: &mut u32,
        row: &mut Self,
    ) -> Result<f64, Refusal> {
        let at = input.at();
        let text_at = TEXT_AT + text.at;
        Ok(match input.byte()? {
            Tag::NULL => {
                sink.null();
                row.size += 1;
                16.0
            }
            Tag::INT64 => {
                sink.bigint(input.i64()?);
                row.size += 9;
                16.0
            }
            Tag::FLOAT64 => {
                let value = input.f64()?;
                if value.is_nan() && value.to_bits() != Tag::NAN {
                    return Err(input.refusal_at(at, "a canonical NaN"));
                }
                sink.number(value);
                row.size += 9;
                8.0
            }
            Tag::FALSE => {
                sink.boolean(false);
                row.size += 1;
                8.0
            }
            Tag::TRUE => {
                sink.boolean(true);
                row.size += 1;
                8.0
            }
            Tag::STRING => {
                let string = text.string(input)?;
                sink.string(string);
                row.size += 2 + string.len();
                24.0 + Self::text(string)
            }
            Tag::BYTES => {
                let data = input.slice()?;
                sink.bytes(data);
                row.binary = true;
                row.size += 2 + data.len();
                24.0 + Self::count(data.len())
            }
            Tag::ARRAY | Tag::OBJECT if level as usize >= Limits::VALUE_NESTING => {
                return Err(input.refusal_at(at, "a value nested within the depth limit"));
            }
            Tag::ARRAY => {
                let count = input.count()?;
                sink.array(count);
                let open = row.open();
                let mut inner = level + 1;
                let mut bytes = 32.0 + 8.0 * Self::count(count);
                for _ in 0..count {
                    bytes +=
                        Self::value(sink, (&mut *input, base), text, level + 1, &mut inner, row)?;
                }
                let records = [base + at, base + input.at(), text_at, TEXT_AT + text.at];
                sink.close(row.shut(open, (level, inner, bytes), records, deepest));
                bytes
            }
            Tag::OBJECT => {
                let count = input.count()?;
                sink.object(count);
                let open = row.open();
                let mut inner = level + 1;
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
                    row.size += name.len() + 1;
                    bytes += 24.0
                        + Self::text(name)
                        + Self::value(sink, (&mut *input, base), text, level + 1, &mut inner, row)?;
                }
                let records = [base + at, base + input.at(), text_at, TEXT_AT + text.at];
                sink.close(row.shut(open, (level, inner, bytes), records, deepest));
                bytes
            }
            Tag::COMMIT_TS => {
                sink.commit_ts();
                row.size += 9;
                16.0
            }
            _ => return Err(input.refusal_at(at, "a value tag")),
        })
    }
}
