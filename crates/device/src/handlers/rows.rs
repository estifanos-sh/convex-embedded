//! A page's rows as the store hands them over (`data::Records` in `crates/storage`: the text of
//! every string first, its length as four little-endian bytes, then each row its id, its creation
//! time and its fields under the table's shape, `Shape` in `crates/value`, each string its lengths
//! in that text), read into the documents a handler receives.

use std::sync::Arc;

use storage::Page;
use value::{Object, Reader, Refusal, Tag, Value};

/// Where a page's text starts: behind its length, four bytes.
const TEXT_AT: usize = 4;

/// The text of a page, and how far its rows have read it.
struct Text<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Text<'a> {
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
    fn new(bytes: &'a [u8]) -> Result<Self, Refusal> {
        let (text, rows) = bytes
            .split_first_chunk::<TEXT_AT>()
            .and_then(|(length, rest)| {
                rest.split_at_checked(usize::try_from(u32::from_le_bytes(*length)).ok()?)
            })
            .and_then(|(text, rows)| Some((std::str::from_utf8(text).ok()?, rows)))
            .ok_or_else(|| Reader::new(bytes).refusal_at(0, "a page's UTF-8 text"))?;
        Ok(Self {
            text: Text { text, at: 0 },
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
    let bytes = page.rows.concat();
    let mut records = Records::new(&bytes)?;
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
