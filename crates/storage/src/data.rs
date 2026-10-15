//! A document's data as the store keeps it: its fields in the binary value encoding, as a row
//! under its table's [`Shape`], without `_id` and `_creationTime`, which its key holds. Nothing on
//! the device path parses JSON: a read decodes the row once into the document [`Value`].

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use value::{Entries, Reader, Refusal, Shape, Tag, Value, Writer};

use crate::keyspace::documents::Doc;
use crate::types::{ColValue, TableDef};
use crate::StorageError;

pub(crate) type Fields = value::Object;

#[cold]
#[inline(never)]
pub(crate) fn refused(refusal: value::Refusal) -> StorageError {
    StorageError::Decode {
        expected: "a stored document",
        index: refusal.at,
        got: refusal.expected.to_owned(),
    }
}

#[cold]
#[inline(never)]
fn decoded_time() -> StorageError {
    StorageError::Decode {
        expected: "a stored document",
        index: 0,
        got: "no creation time".to_owned(),
    }
}

#[cold]
#[inline(never)]
fn unindexable() -> StorageError {
    StorageError::InvalidArgument(
        "indexed column value is not supported: bytes, an array or an object".to_owned(),
    )
}

#[cold]
#[inline(never)]
fn not_object() -> StorageError {
    StorageError::Unsatisfiable("stored document data must be an object".to_owned())
}

/// The id the next table codec takes: each is told apart in this instance of the artifact by its
/// own, which a page names its shape by. `0` is the empty shape's.
static SHAPES: AtomicU32 = AtomicU32::new(1);

/// The codec of one table's rows.
#[derive(Clone, Debug, Default)]
pub(crate) struct Data {
    shape: Arc<Shape>,
    /// The shape's id: a page names its rows' shape by it, and a reader asks for the names once.
    id: u32,
    /// The declared columns, in ascending order of the top-level field each reads.
    columns: Vec<Column>,
}

/// A declared column as a row's fields hold it.
#[derive(Clone, Debug)]
struct Column {
    /// The top-level field it reads.
    head: Arc<str>,
    /// The dotted path beneath that field, when it reads inside it.
    rest: Option<Arc<str>>,
    /// Its place in declaration order.
    at: usize,
}

impl Column {
    /// The encoding of the value this column reads in the value `head` holds, encoded as `value`.
    fn read<'a>(&self, value: &'a [u8]) -> Result<Option<&'a [u8]>, StorageError> {
        let Some(rest) = &self.rest else {
            return Ok(Some(value));
        };
        let mut held = value;
        for segment in rest.split('.') {
            if held.first() != Some(&Tag::OBJECT) {
                return Ok(None);
            }
            let found = Entries::new(held)
                .map_err(refused)?
                .find(|(name, _)| *name == segment);
            let Some((_, inner)) = found else {
                return Ok(None);
            };
            held = inner;
        }
        Ok(Some(held))
    }
}

impl Data {
    /// The codec of `table`'s rows: the names its document validator declares, when it declares
    /// an object, are the shape its rows carry without them.
    pub(crate) fn of(table: &TableDef) -> Self {
        let names = table
            .document
            .as_ref()
            .filter(|document| document.get("type").and_then(Value::as_str) == Some("object"))
            .and_then(|document| document.get("value"))
            .and_then(Value::as_object)
            .map_or_default(|fields| {
                fields
                    .entries()
                    .map(|(name, _)| Arc::clone(name))
                    .collect::<Vec<_>>()
            });
        let mut columns: Vec<Column> = table
            .columns
            .iter()
            .enumerate()
            .map(|(at, column)| {
                let field = column.field.as_deref().unwrap_or(&column.name);
                let (head, rest) = field.split_once('.').unzip();
                Column {
                    head: Arc::from(head.unwrap_or(field)),
                    rest: rest.map(Arc::from),
                    at,
                }
            })
            .collect();
        columns.sort_by(|left, right| left.head.cmp(&right.head));
        Self {
            shape: Arc::new(Shape::new(names)),
            id: SHAPES.fetch_add(1, Ordering::Relaxed),
            columns,
        }
    }

    pub(crate) const fn id(&self) -> u32 {
        self.id
    }

    pub(crate) const fn shape(&self) -> &Arc<Shape> {
        &self.shape
    }

    /// Appends a document stored as `bytes` to a page's rows as [`crate::Page::rows`] reads it.
    pub(crate) fn row(
        &self,
        records: &mut Records,
        id: &str,
        creation_time: f64,
        bytes: &[u8],
    ) -> Result<(), StorageError> {
        records
            .push(
                self.shape.names().len().div_ceil(8),
                id,
                creation_time,
                bytes,
            )
            .map_err(refused)
    }

    pub(crate) fn encode(&self, fields: &Fields) -> Vec<u8> {
        self.shape.encode(fields)
    }

    /// The row `fields` encode with the fields of `paths` left out: encoded as it stands when
    /// every path is a top-level field, else from a copy without them.
    pub(crate) fn encode_without(&self, fields: &Fields, paths: &crate::paths::Paths) -> Vec<u8> {
        if paths.flat() {
            self.shape.encode_without(fields, paths.names())
        } else {
            self.shape.encode(&paths.without(fields))
        }
    }

    /// The document the object `document` encodes as a write stores it, in one buffer: its
    /// creation time and its row with every field `skip` names left out, read off the encoding
    /// without building it, then its declared columns' order keys.
    pub(crate) fn doc(
        &self,
        document: &[u8],
        creation_time: f64,
        skip: &[Arc<str>],
    ) -> Result<Doc, StorageError> {
        // A row is no longer than its document and bitmap, and a column takes eight bytes of slot
        // and a key at most nine bytes longer than its value, so the buffer is never grown.
        let width = self.shape.names().len().div_ceil(8);
        let mut out =
            Writer::with_capacity(8 + width + 2 * document.len() + 17 * self.columns.len());
        out.raw(&creation_time.to_bits().to_be_bytes());
        self.shape
            .write_encoded(document, skip, &mut out)
            .map_err(refused)?;
        let mut bytes = out.finish();
        let stored = bytes.len();
        let mut fields = Entries::new(document).map_err(refused)?;
        self.cols(&mut fields, &mut bytes)?;
        Ok(Doc::new(bytes, stored))
    }

    /// The creation time and declared columns' order keys of the document stored as `value`, its
    /// creation time first: nothing else of it is copied out.
    pub(crate) fn keys(&self, value: &[u8]) -> Result<Doc, StorageError> {
        let (time, data) = value.split_at_checked(8).ok_or_else(decoded_time)?;
        let mut bytes = Vec::with_capacity(8 + data.len() + 17 * self.columns.len());
        bytes.extend_from_slice(time);
        let mut fields = self.shape.fields(data).map_err(refused)?;
        self.cols(&mut fields, &mut bytes)?;
        Ok(Doc::new(bytes, 8))
    }

    /// Appends to `out` where each declared column's order key starts and ends, four bytes each,
    /// then the keys: each read from the field of `fields` it names, a column whose field the
    /// row lacks holding undefined's.
    fn cols(
        &self,
        fields: &mut dyn Iterator<Item = (&str, &[u8])>,
        out: &mut Vec<u8>,
    ) -> Result<(), StorageError> {
        let slots = out.len();
        out.resize(slots + 8 * self.columns.len(), 0);
        for (name, value) in fields {
            let first = self.columns.partition_point(|column| *column.head < *name);
            for column in self.columns[first..]
                .iter()
                .take_while(|column| *column.head == *name)
            {
                let start = out.len();
                match column.read(value)? {
                    Some(value) => Self::key(value, out)?,
                    None => ColValue::Undefined.write_key(out),
                }
                Doc::slot(out, slots, column.at, start);
            }
        }
        for column in &self.columns {
            if Doc::unset(out, slots, column.at) {
                let start = out.len();
                ColValue::Undefined.write_key(out);
                Doc::slot(out, slots, column.at, start);
            }
        }
        Ok(())
    }

    /// Appends the order key of the value encoded as `value`, as [`ColValue::encode_key`] keys it.
    fn key(value: &[u8], out: &mut Vec<u8>) -> Result<(), StorageError> {
        let mut input = Reader::new(value);
        let column = match input.byte().map_err(refused)? {
            Tag::NULL => ColValue::Null,
            Tag::FALSE => ColValue::Bool(false),
            Tag::TRUE => ColValue::Bool(true),
            Tag::INT64 => ColValue::Integer(input.i64().map_err(refused)?),
            Tag::FLOAT64 => ColValue::Real(input.f64().map_err(refused)?),
            Tag::COMMIT_TS => ColValue::PendingCommitTs,
            Tag::STRING => {
                ColValue::write_text(out, input.slice().map_err(refused)?);
                return Ok(());
            }
            _ => return Err(unindexable()),
        };
        column.write_key(out);
        Ok(())
    }

    pub(crate) fn decode(&self, bytes: &[u8]) -> Result<Fields, StorageError> {
        self.shape.decode(bytes).map_err(refused)
    }

    /// The size of the fields a stored row holds, as [`value::Object::size`] counts it, read off
    /// its bytes.
    pub(crate) fn measure(&self, bytes: &[u8]) -> Result<usize, StorageError> {
        self.shape.measure(bytes).map_err(refused)
    }

    /// The value at a dotted `path` of `fields`.
    pub(crate) fn path<'v>(fields: &'v Fields, path: &str) -> Option<&'v Value> {
        let mut segments = path.split('.');
        let mut current = fields.get(segments.next()?)?;
        for segment in segments {
            let Value::Object(object) = current else {
                return None;
            };
            current = object.get(segment)?;
        }
        Some(current)
    }

    /// The fields of a document value.
    pub(crate) fn fields(data: Value) -> Result<Fields, StorageError> {
        match data {
            Value::Object(fields) => Ok(fields),
            _ => Err(not_object()),
        }
    }

    /// Removes the value at a dotted `path` of `fields`.
    pub(crate) fn remove(fields: &mut Fields, path: &str) {
        match path.split_once('.') {
            None => {
                fields.remove(path);
            }
            Some((head, rest)) => {
                if let Some(Value::Object(child)) = fields.get_mut(head) {
                    Self::remove(child, rest);
                }
            }
        }
    }

    /// Sets the value at each dotted path of `values` in `fields`, making each object on the way,
    /// a later value of one path winning. One merge per object level, so setting `k` paths costs
    /// the object's fields once plus `k log k`, never their product.
    pub(crate) fn set(fields: &mut Fields, values: Vec<(String, Value)>) {
        let mut top: Vec<(String, Value)> = Vec::with_capacity(values.len());
        let mut nested: Vec<(String, String, Value)> = Vec::new();
        for (path, value) in values {
            match path.split_once('.') {
                None => top.push((path, value)),
                Some((head, rest)) => nested.push((head.to_owned(), rest.to_owned(), value)),
            }
        }
        // Stable, so a later path under one head stays later.
        nested.sort_by(|left, right| left.0.cmp(&right.0));
        let mut nested = nested.into_iter().peekable();
        while let Some((head, rest, value)) = nested.next() {
            let mut under = vec![(rest, value)];
            while let Some((_, rest, value)) = nested.next_if(|next| next.0 == head) {
                under.push((rest, value));
            }
            let mut child = match fields.get_mut(&head) {
                Some(Value::Object(child)) => std::mem::take(child),
                _ => Fields::new(),
            };
            Self::set(&mut child, under);
            top.push((head, Value::Object(child)));
        }
        fields.extend(top);
    }

    pub(crate) fn col(value: Option<&Value>) -> Result<ColValue, StorageError> {
        Ok(match value {
            None => ColValue::Undefined,
            Some(Value::Null) => ColValue::Null,
            Some(Value::Boolean(value)) => ColValue::Bool(*value),
            Some(Value::String(value)) => ColValue::Text(value.clone()),
            Some(Value::Float64(value)) => ColValue::Real(*value),
            Some(Value::Int64(value)) => ColValue::Integer(*value),
            Some(Value::CommitTs) => ColValue::PendingCommitTs,
            Some(Value::Bytes(_) | Value::Array(_) | Value::Object(_)) => {
                return Err(unindexable());
            }
        })
    }

    /// `value` with every pending commit timestamp resolved to `timestamp`.
    pub(crate) fn resolve_commit_ts(value: &mut Value, timestamp: i64) {
        match value {
            Value::CommitTs => *value = Value::Int64(timestamp),
            Value::Array(items) => {
                for item in items {
                    Self::resolve_commit_ts(item, timestamp);
                }
            }
            Value::Object(fields) => {
                for item in fields.values_mut() {
                    Self::resolve_commit_ts(item, timestamp);
                }
            }
            _ => {}
        }
    }
}

/// The bytes of a page text's length (`Records`).
const TEXT_LENGTH: usize = 4;

/// A page's rows as [`crate::Page::rows`] carries them to a reader: first the UTF-8 text of every
/// row's id and string values, its length first as four little-endian bytes, which a JavaScript
/// reader decodes in one call where one call a string costs it several times as much; then each
/// row, its id as its length in bytes and in UTF-16 units, its creation time, and its fields as
/// its table's [`Shape`] writes them, length first, but each string value as its tag and those
/// two lengths, its text in the page's, in the order the row holds them.
///
/// The text's length has a fixed width so the text is written where the page ends up: finishing
/// the page fills in the length and appends the rows behind it, never copying the text.
pub(crate) struct Records {
    /// The text's length, then the text.
    text: Vec<u8>,
    rows: Vec<u8>,
    /// The row being written, whose length frames it: one buffer every row reuses.
    row: Vec<u8>,
}

impl Default for Records {
    fn default() -> Self {
        Self::with_capacity(0)
    }
}

impl Records {
    /// Records whose text holds `text` bytes before it grows: a reader that knows the rows it
    /// will write sizes the text by them.
    pub(crate) fn with_capacity(text: usize) -> Self {
        let mut held = Vec::with_capacity(TEXT_LENGTH + text);
        held.extend_from_slice(&[0; TEXT_LENGTH]);
        Self {
            text: held,
            rows: Vec::new(),
            row: Vec::new(),
        }
    }

    /// Makes room for `text` more bytes of text.
    pub(crate) fn reserve(&mut self, text: usize) {
        self.text.reserve(text);
    }

    /// Appends the row `bytes` encode under a shape whose presence bitmap is `width` bytes.
    fn push(
        &mut self,
        width: usize,
        id: &str,
        creation_time: f64,
        bytes: &[u8],
    ) -> Result<(), Refusal> {
        let Self { text, rows, row } = self;
        Self::text(rows, text, id.as_bytes());
        rows.extend_from_slice(&creation_time.to_le_bytes());
        row.clear();
        let mut input = Reader::new(bytes);
        let mut values = 0usize;
        for _ in 0..width {
            let byte = input.byte()?;
            values += byte.count_ones() as usize;
            row.push(byte);
        }
        for _ in 0..values {
            Self::value(&mut input, bytes, row, text)?;
        }
        let at = input.at();
        let extras = input.count()?;
        row.extend_from_slice(&bytes[at..input.at()]);
        for _ in 0..extras {
            let at = input.at();
            input.slice()?;
            row.extend_from_slice(&bytes[at..input.at()]);
            Self::value(&mut input, bytes, row, text)?;
        }
        input.finish()?;
        Self::count(rows, row.len());
        rows.extend_from_slice(row);
        Ok(())
    }

    /// Whether no row was appended.
    pub(crate) fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// The page's rows: the text, length first, then the rows.
    pub(crate) fn finish(self) -> Vec<u8> {
        let Self { mut text, rows, .. } = self;
        let length = u32::try_from(text.len() - TEXT_LENGTH).unwrap_or(u32::MAX);
        text[..TEXT_LENGTH].copy_from_slice(&length.to_le_bytes());
        text.extend_from_slice(&rows);
        text
    }

    /// Copies one value from `input` to `out`, each string's text moved to `text`: every other
    /// byte is copied as it stands, an object's names among them.
    fn value(
        input: &mut Reader<'_>,
        bytes: &[u8],
        out: &mut Vec<u8>,
        text: &mut Vec<u8>,
    ) -> Result<(), Refusal> {
        let at = input.at();
        let Some(opened) = Self::item(input, bytes, out, text, at)? else {
            return Ok(());
        };
        // Each open array or object, with how many values it has left; an object's values each
        // follow their name.
        let mut open: Vec<(bool, usize)> = vec![opened];
        while let Some((named, left)) = open.last_mut() {
            if *left == 0 {
                open.pop();
                continue;
            }
            *left -= 1;
            let named = *named;
            let at = input.at();
            if named {
                input.slice()?;
            }
            open.extend(Self::item(input, bytes, out, text, at)?);
        }
        Ok(())
    }

    /// Copies the value at `input`, from `at` (where its name starts, in an object), to `out`,
    /// a string's text moved to `text`; an array or object is copied up to its first value, and
    /// answers whether its values are named and how many follow.
    fn item(
        input: &mut Reader<'_>,
        bytes: &[u8],
        out: &mut Vec<u8>,
        text: &mut Vec<u8>,
        at: usize,
    ) -> Result<Option<(bool, usize)>, Refusal> {
        let tag_at = input.at();
        let mut opened = None;
        match input.byte()? {
            Tag::STRING => {
                out.extend_from_slice(&bytes[at..input.at()]);
                let string = input.slice()?;
                Self::text(out, text, string);
                return Ok(None);
            }
            Tag::INT64 => {
                input.i64()?;
            }
            Tag::FLOAT64 => {
                input.f64()?;
            }
            Tag::BYTES => {
                input.slice()?;
            }
            Tag::ARRAY => opened = Some((false, input.count()?)),
            Tag::OBJECT => opened = Some((true, input.count()?)),
            Tag::NULL | Tag::FALSE | Tag::TRUE | Tag::COMMIT_TS => {}
            _ => return Err(input.refusal_at(tag_at, "a value tag")),
        }
        out.extend_from_slice(&bytes[at..input.at()]);
        Ok(opened)
    }

    /// Writes a string's lengths to `out` and its text to `text`.
    fn text(out: &mut Vec<u8>, text: &mut Vec<u8>, string: &[u8]) {
        Self::count(out, string.len());
        Self::count(out, Self::units(string));
        text.extend_from_slice(string);
    }

    /// The UTF-16 code units of UTF-8 text: one for each scalar, two for one past the BMP.
    fn units(string: &[u8]) -> usize {
        if string.is_ascii() {
            return string.len();
        }
        string
            .iter()
            .map(|&byte| usize::from(byte & 0xc0 != 0x80) + usize::from(byte >= 0xf0))
            .sum()
    }

    fn count(out: &mut Vec<u8>, count: usize) {
        Writer::varint(out, count as u64);
    }
}
