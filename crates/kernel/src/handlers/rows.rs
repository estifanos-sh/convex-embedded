//! A page's rows as the store hands them over (`data::Records` in `crates/storage`: the text of
//! every string first, its length as four little-endian bytes, then each row its id, its creation
//! time and its fields under the table's shape, `Shape` in `crates/value`, each string its lengths
//! in that text), read into the documents a handler receives.

use std::sync::Arc;

use storage::Page;
use value::{Object, Reader, Refusal, Tag, Value};

/// Where a page's text starts: behind its length, four bytes.
const TEXT_AT: usize = 4;

/// The text of a page, read where its pieces stand. A string lies whole in one piece, so a piece
/// the cursor has used up ends where its last string does.
struct Text<'a> {
    pieces: &'a [Vec<u8>],
    piece: usize,
    at: usize,
    /// How far into the last piece the text reaches: its rows start there.
    last: usize,
}

impl<'a> Text<'a> {
    fn string(&mut self, input: &mut Reader<'_>) -> Result<&'a str, Refusal> {
        let at = input.at();
        let bytes = input.u64()?;
        input.u64()?;
        usize::try_from(bytes)
            .ok()
            .and_then(|bytes| self.take(bytes))
            .and_then(|string| std::str::from_utf8(string).ok())
            .ok_or_else(|| input.refusal_at(at, "a string within the page's text"))
    }

    fn take(&mut self, length: usize) -> Option<&'a [u8]> {
        if length == 0 {
            return Some(&[]);
        }
        loop {
            let piece = self.pieces.get(self.piece)?;
            let limit = if self.piece + 1 == self.pieces.len() {
                self.last
            } else {
                piece.len()
            };
            if self.at < limit {
                let end = self.at.checked_add(length).filter(|end| *end <= limit)?;
                let string = piece.get(self.at..end)?;
                self.at = end;
                return Some(string);
            }
            self.piece += 1;
            self.at = 0;
        }
    }
}

/// One row of a page: its id, its creation time, and its fields under the page's shape.
struct Record<'a> {
    id: &'a str,
    creation_time: f64,
    fields: Reader<'a>,
}

/// The rows of a page, read in order, each string out of the page's text.
struct Records<'a> {
    text: Text<'a>,
    rows: Reader<'a>,
    end: usize,
}

impl<'a> Records<'a> {
    fn new(pieces: &'a [Vec<u8>]) -> Result<Self, Refusal> {
        let page = || Reader::new(pieces.first().map_or(&[][..], Vec::as_slice));
        let (first, last) = pieces
            .first()
            .zip(pieces.last())
            .ok_or_else(|| page().refusal_at(0, "a page's UTF-8 text"))?;
        let before_last = pieces.iter().map(Vec::len).sum::<usize>() - last.len();
        let (rows_at, rows) = first
            .split_first_chunk::<TEXT_AT>()
            .and_then(|(length, _)| {
                let at = TEXT_AT.checked_add(usize::try_from(u32::from_le_bytes(*length)).ok()?)?;
                let in_last = at.checked_sub(before_last)?;
                Some((in_last, last.get(in_last..)?))
            })
            .ok_or_else(|| page().refusal_at(0, "a page's UTF-8 text"))?;
        Ok(Self {
            text: Text {
                pieces,
                piece: 0,
                at: TEXT_AT,
                last: rows_at,
            },
            rows: Reader::new(rows),
            end: rows.len(),
        })
    }

    fn next(&mut self) -> Result<Option<Record<'a>>, Refusal> {
        if self.rows.at() >= self.end {
            return Ok(None);
        }
        let id = self.text.string(&mut self.rows)?;
        let creation_time = self.rows.f64()?;
        let length = u32::from_le_bytes(self.rows.array::<4>()?);
        let length = usize::try_from(length)
            .map_err(|_| self.rows.refusal_at(self.rows.at(), "a row's length"))?;
        let fields = Reader::new(self.rows.take(length)?);
        Ok(Some(Record {
            id,
            creation_time,
            fields,
        }))
    }
}

/// Every document `page` holds, in order, as the shape of `names` lays its rows out.
pub(crate) fn documents(names: &[String], page: &Page) -> Result<Vec<Object>, Refusal> {
    let pieces = page.rows.pieces();
    let mut records = Records::new(&pieces)?;
    let mut documents = Vec::new();
    let keys: Vec<Arc<str>> = names.iter().map(|name| Arc::from(name.as_str())).collect();
    let (id_key, time_key): (Arc<str>, Arc<str>) = (Arc::from("_id"), Arc::from("_creationTime"));
    while let Some(mut record) = records.next()? {
        let row = &mut record.fields;
        let bitmap = row.take(names.len().div_ceil(8))?;
        let mut document = Object::with_capacity(names.len() + 2);
        for (index, name) in keys.iter().enumerate() {
            if bitmap[index / 8] & (1 << (index % 8)) != 0 {
                document.insert(Arc::clone(name), value(row, &mut records.text)?);
            }
        }
        for _ in 0..row.count()? {
            let name: Arc<str> = Arc::from(row.text()?);
            document.insert(name, value(row, &mut records.text)?);
        }
        row.finish()?;
        document.insert(Arc::clone(&id_key), Value::String(record.id.to_owned()));
        document.insert(Arc::clone(&time_key), Value::Float64(record.creation_time));
        documents.push(document);
    }
    Ok(documents)
}

fn value(input: &mut Reader<'_>, text: &mut Text<'_>) -> Result<Value, Refusal> {
    let at = input.at();
    Ok(match input.byte()? {
        Tag::NULL => Value::Null,
        Tag::INT64 => Value::Int64(input.i64()?),
        Tag::FLOAT64 => Value::Float64(input.f64()?),
        Tag::FALSE => Value::Boolean(false),
        Tag::TRUE => Value::Boolean(true),
        Tag::STRING => Value::String(text.string(input)?.to_owned()),
        Tag::BYTES => Value::Bytes(input.bytes()?),
        Tag::COMMIT_TS => Value::CommitTs,
        Tag::ARRAY => {
            let count = input.count()?;
            let mut items = Vec::with_capacity(count);
            for _ in 0..count {
                items.push(value(input, text)?);
            }
            Value::Array(items)
        }
        Tag::OBJECT => {
            let count = input.count()?;
            let mut fields = Object::with_capacity(count);
            for _ in 0..count {
                let name: Arc<str> = Arc::from(input.text()?);
                fields.insert(name, value(input, text)?);
            }
            Value::Object(fields)
        }
        _ => return Err(input.refusal_at(at, "a value tag")),
    })
}
