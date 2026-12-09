//! A document's data as the store keeps it: its fields in the binary value encoding, as a row
//! under its table's [`Shape`], without `_id` and `_creationTime`, which its key holds. Nothing on
//! the device path parses JSON: a read decodes the row once into the document [`Value`].

use std::borrow::Cow;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use value::{Entries, Minted, Parts, Reader, Refusal, Shape, Tag, Value, Writer};

use crate::StorageError;
use crate::chunks::Chunks;
use crate::keyspace::documents::Doc;
use crate::objects::Objects;
use crate::types::{ColValue, TableDef};

pub(crate) type Fields = value::Object;

#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn refused(refusal: value::Refusal) -> StorageError {
    StorageError::Decode {
        expected: "a stored document",
        index: refusal.at,
        got: refusal.expected.to_owned(),
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn decoded_time() -> StorageError {
    StorageError::Decode {
        expected: "a stored document",
        index: 0,
        got: "no creation time".to_owned(),
    }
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
    /// Whether the table is searched, so each row carries its number after its creation time.
    numbered: bool,
}

/// A declared column: the dotted path of the field it reads, its place in declaration order, and
/// the table whose ids the schema types its values as, which its keys pack.
#[derive(Clone, Debug)]
struct Column {
    field: Arc<str>,
    at: usize,
    ids: Option<Arc<str>>,
}

impl Data {
    /// The codec of `table`'s rows: the names its document validator, `document`, declares, when
    /// it declares an object, are the shape its rows carry without them.
    pub(crate) fn of(table: &TableDef, document: Option<&Value>) -> Self {
        let names = document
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
                Column {
                    field: Arc::from(field),
                    at,
                    ids: document.and_then(|document| Self::ids(document, field)),
                }
            })
            .collect();
        columns.sort_by(|left, right| Self::head(&left.field).cmp(Self::head(&right.field)));
        Self {
            shape: Arc::new(Shape::new(names)),
            id: SHAPES.fetch_add(1, Ordering::Relaxed),
            columns,
            numbered: !table.search_indexes.is_empty(),
        }
    }

    pub(crate) const fn numbered(&self) -> bool {
        self.numbered
    }

    /// The number a stored row `value` carries, when the table is searched, and its data, both
    /// past its creation time.
    pub(crate) fn split<'v>(
        &self,
        value: &'v [u8],
    ) -> Result<(Option<u64>, &'v [u8]), StorageError> {
        let data = value.get(8..).ok_or_else(decoded_time)?;
        if !self.numbered {
            return Ok((None, data));
        }
        let mut input = Reader::new(data);
        let number = input.u64().map_err(refused)?;
        Ok((Some(number), input.rest()))
    }

    pub(crate) const fn id(&self) -> u32 {
        self.id
    }

    /// The table whose ids the validator `document` types the field at the dotted `path` as:
    /// an id of one table, alone or beside null. A missing field keys as undefined, so an
    /// optional one is typed as its value is. A union document types it as its members do
    /// together, a member that declares no such field adding nothing.
    pub(crate) fn ids(document: &Value, path: &str) -> Option<Arc<str>> {
        let mut table = None;
        if document.get("type").and_then(Value::as_str) == Some("union") {
            for member in document.get("value")?.as_array()? {
                if let Some(field) = Self::declared(member, path) {
                    Self::typed(field, &mut table)?;
                }
            }
        } else {
            Self::typed(Self::declared(document, path)?, &mut table)?;
        }
        table.map(Arc::from)
    }

    /// The validator of the field at the dotted `path` of the object `document` declares.
    fn declared<'a>(document: &'a Value, path: &str) -> Option<&'a Value> {
        let mut validator = document;
        for name in path.split('.') {
            if validator.get("type").and_then(Value::as_str) != Some("object") {
                return None;
            }
            validator = validator.get("value")?.get(name)?.get("fieldType")?;
        }
        Some(validator)
    }

    /// Folds into `table` the table whose ids the field validator `validator` types; `None` when
    /// it types anything but ids of that one table and null.
    fn typed<'a>(validator: &'a Value, table: &mut Option<&'a str>) -> Option<()> {
        let members = match validator.get("type").and_then(Value::as_str)? {
            "union" => validator.get("value")?.as_array()?,
            _ => std::slice::from_ref(validator),
        };
        for member in members {
            match member.get("type").and_then(Value::as_str)? {
                "null" => {}
                "id" => {
                    let named = member.get("tableName").and_then(Value::as_str)?;
                    if table.is_some_and(|held| held != named) {
                        return None;
                    }
                    *table = Some(named);
                }
                _ => return None,
            }
        }
        Some(())
    }

    /// The table whose ids the schema types the declared column `at`'s values as.
    pub(crate) fn column_ids(&self, at: usize) -> Option<Arc<str>> {
        self.columns
            .iter()
            .find(|column| column.at == at)
            .and_then(|column| column.ids.clone())
    }

    pub(crate) const fn shape(&self) -> &Arc<Shape> {
        &self.shape
    }

    /// Appends a document stored as `bytes` to a page's rows as [`crate::Page::rows`] reads it;
    /// answers its size as Convex measures it ([`value::Object::size`]), counted as it is copied.
    pub(crate) fn row(
        &self,
        rows: &mut dyn Sink,
        id: &str,
        creation_time: f64,
        bytes: &[u8],
    ) -> Result<usize, StorageError> {
        rows.push(self.shape.names(), id, creation_time, bytes, &[])
            .map_err(refused)
    }

    /// The document a row stored as `bytes` holds, with each of `set` in place of its own value
    /// of that field, as the value encoding writes the object, `_id` and `_creationTime` among
    /// its fields; and its size as [`Self::row_with`] answers it.
    pub(crate) fn object(
        &self,
        id: &str,
        creation_time: f64,
        bytes: &[u8],
        set: &[(String, Value)],
    ) -> Result<(Vec<u8>, usize), StorageError> {
        let stored = self.shape.fields(bytes).map_err(refused)?;
        let set: Vec<(&str, &Value)> = set
            .iter()
            .map(|(name, value)| (name.as_str(), value))
            .collect();
        Self::object_of(stored, self.shape.names().len(), id, creation_time, &set)
    }

    /// [`Self::object`] of the object `document` encodes, whose fields are read as they stand.
    pub(crate) fn object_in(
        id: &str,
        creation_time: f64,
        document: &[u8],
        set: &[(String, Value)],
    ) -> Result<(Vec<u8>, usize), StorageError> {
        let fields = Entries::new(document).map_err(refused)?;
        let set: Vec<(&str, &Value)> = set
            .iter()
            .map(|(name, value)| (name.as_str(), value))
            .collect();
        let width = fields.size_hint().1.unwrap_or_default();
        Self::object_of(fields, width, id, creation_time, &set)
    }

    fn object_of<'f>(
        stored: impl Iterator<Item = (&'f str, &'f [u8])>,
        width: usize,
        id: &str,
        creation_time: f64,
        set: &[(&str, &Value)],
    ) -> Result<(Vec<u8>, usize), StorageError> {
        enum Held<'a> {
            Stored(&'a [u8]),
            Set(&'a Value),
            Id,
            Time,
        }
        let mut fields: Vec<(&str, Held<'_>)> = Vec::with_capacity(width + set.len() + 2);
        let mut size = 2;
        for (name, value) in stored {
            if !set.iter().any(|(given, _)| *given == name) {
                size += name.len() + 1 + Value::measure(value).map_err(refused)?;
                fields.push((name, Held::Stored(value)));
            }
        }
        for &(name, value) in set {
            size += name.len() + 1 + value.size();
            fields.push((name, Held::Set(value)));
        }
        fields.push(("_id", Held::Id));
        fields.push(("_creationTime", Held::Time));
        fields.sort_unstable_by(|left, right| left.0.cmp(right.0));
        let write = |out: &mut Writer| {
            out.byte(Tag::OBJECT);
            out.count(fields.len());
            for (name, held) in &fields {
                out.str(name);
                match held {
                    Held::Stored(value) => out.raw(value),
                    Held::Set(value) => value.write(out),
                    Held::Id => {
                        if let Some(minted) = Minted::decode(id) {
                            minted.write(out);
                        } else {
                            out.byte(Tag::STRING);
                            out.str(id);
                        }
                    }
                    Held::Time => Value::Float64(creation_time).write(out),
                }
            }
        };
        let mut measured = Writer::measure();
        write(&mut measured);
        let mut out = Writer::with_capacity(measured.size());
        write(&mut out);
        Ok((out.finish(), size))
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
        self.keyed(self.stored(document, creation_time, skip)?, document)
    }

    /// `doc`, stored from the object `document` encodes, with its declared columns' order keys.
    pub(crate) fn keyed(&self, mut doc: Doc, document: &[u8]) -> Result<Doc, StorageError> {
        let mut fields = Entries::new(document).map_err(refused)?;
        self.cols(&mut fields, &mut doc.bytes)?;
        Ok(doc)
    }

    /// [`Self::doc`] without its columns' keys, for a write that moves none.
    pub(crate) fn stored(
        &self,
        document: &[u8],
        creation_time: f64,
        skip: &[Arc<str>],
    ) -> Result<Doc, StorageError> {
        let width = self.shape.names().len().div_ceil(8);
        let mut out = Writer::with_capacity(8 + width + document.len() + 17 * self.columns.len());
        out.raw(&creation_time.to_bits().to_be_bytes());
        self.shape
            .write_encoded(document, skip, &mut out)
            .map_err(refused)?;
        let bytes = out.finish();
        let stored = bytes.len();
        Ok(Doc {
            bytes,
            stored,
            number: None,
        })
    }

    /// The document `value` holds, its creation time then its data, with its declared columns'
    /// order keys, as a write takes it.
    pub(crate) fn restored(&self, value: &[u8]) -> Result<Doc, StorageError> {
        let data = value.get(8..).ok_or_else(decoded_time)?;
        let mut bytes = Vec::with_capacity(value.len() + 17 * self.columns.len());
        bytes.extend_from_slice(value);
        self.cols(&mut self.entries(data)?, &mut bytes)?;
        Ok(Doc {
            bytes,
            stored: value.len(),
            number: None,
        })
    }

    /// The creation time, number and declared columns' order keys of the document stored as
    /// `value`, its creation time first: nothing else of it is copied out.
    pub(crate) fn keys(&self, value: &[u8]) -> Result<Doc, StorageError> {
        let (number, data) = self.split(value)?;
        let mut bytes = Vec::with_capacity(8 + 17 * self.columns.len());
        bytes.extend_from_slice(value.get(..8).unwrap_or_default());
        self.cols(&mut self.entries(data)?, &mut bytes)?;
        Ok(Doc {
            bytes,
            stored: 8,
            number,
        })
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
            let first = self
                .columns
                .partition_point(|column| Self::head(&column.field) < name);
            for column in self.columns[first..]
                .iter()
                .take_while(|column| Self::head(&column.field) == name)
            {
                let start = out.len();
                match Self::at(&column.field, value)? {
                    Some(value) => Self::key(value, out, column.ids.as_deref())?,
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

    /// Appends the order key of the value encoded as `value`, as [`ColValue::write_key_in`] keys
    /// it in a column whose text is keyed as `ids` says.
    pub(crate) fn key(
        value: &[u8],
        out: &mut Vec<u8>,
        ids: Option<&str>,
    ) -> Result<(), StorageError> {
        let mut input = Reader::new(value);
        let column = match input.byte().map_err(refused)? {
            Tag::NULL => ColValue::Null,
            Tag::FALSE => ColValue::Bool(false),
            Tag::TRUE => ColValue::Bool(true),
            Tag::INT64 => ColValue::Integer(input.i64().map_err(refused)?),
            Tag::FLOAT64 => ColValue::Real(input.f64().map_err(refused)?),
            Tag::COMMIT_TS => ColValue::PendingCommitTs,
            Tag::STRING => {
                ColValue::write_text_in(out, input.slice().map_err(refused)?, ids);
                return Ok(());
            }
            Tag::ID => {
                let id = Minted::read(&mut input).map_err(refused)?;
                if ids == Some(id.table) {
                    ColValue::write_minted(out, &id.bits);
                } else {
                    ColValue::write_text_in(out, id.text().as_bytes(), ids);
                }
                return Ok(());
            }
            _ => ColValue::Compound(Value::decode(value).map_err(refused)?),
        };
        column.write_key_in(out, ids);
        Ok(())
    }

    /// The top-level field a dotted path starts at.
    pub(crate) fn head(path: &str) -> &str {
        path.split_once('.').map_or(path, |(head, _)| head)
    }

    /// The encoding of the value at the dotted `path`, whose top-level field holds the value
    /// encoded as `value`; `None` where nothing stands at it.
    pub(crate) fn at<'v>(path: &str, value: &'v [u8]) -> Result<Option<&'v [u8]>, StorageError> {
        let mut held = value;
        for segment in path.split('.').skip(1) {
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

    /// The text of the string encoded as `value`, or `None` when it encodes another value.
    pub(crate) fn text(value: &[u8]) -> Option<Cow<'_, str>> {
        let mut input = Reader::new(value);
        match input.byte().ok()? {
            Tag::STRING => input.text().ok().map(Cow::Borrowed),
            Tag::ID => Minted::read(&mut input)
                .ok()
                .map(|id| Cow::Owned(id.text())),
            _ => None,
        }
    }

    /// The fields of the stored row `data`, each name and its value's encoding.
    pub(crate) fn entries<'a>(&'a self, data: &'a [u8]) -> Result<value::Fields<'a>, StorageError> {
        self.shape.fields(data).map_err(refused)
    }

    pub(crate) fn decode(&self, bytes: &[u8]) -> Result<Fields, StorageError> {
        self.shape.decode(bytes).map_err(refused)
    }

    /// The fields of the row `bytes` encode that `names` names, each built, and no other: what a
    /// filter that reads only those reads of it; and the row's size as [`Fields::size`] counts it,
    /// read off its bytes.
    pub(crate) fn pick(
        &self,
        bytes: &[u8],
        names: &[&str],
    ) -> Result<(Fields, usize), StorageError> {
        let mut picked = Fields::new();
        let mut size = 2;
        for (name, value) in self.shape.fields(bytes).map_err(refused)? {
            size += name.len() + 1 + Value::measure(value).map_err(refused)?;
            if names.contains(&name) {
                picked.insert(name, Value::decode(value).map_err(refused)?);
            }
        }
        Ok((picked, size))
    }

    /// The document the row `data` holds with its field at the dotted `path` set to `value`, or
    /// removed for `None`, in the encoding a write takes: every other field copied as its own
    /// encoding, the one `path` leads into the only one built, and the buffer sized once. `None`
    /// when the row holds that already.
    pub(crate) fn patched(
        &self,
        data: &[u8],
        path: &str,
        value: Option<Value>,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        let mut fields: Vec<(&str, &[u8])> = self.entries(data)?.collect();
        fields.sort_unstable_by_key(|(name, _)| *name);
        let (top, rest) = path.split_once('.').unwrap_or((path, ""));
        let at = fields.binary_search_by_key(&top, |(name, _)| *name);
        let held = at.ok().and_then(|at| fields.get(at)).map(|(_, held)| *held);
        let set = if rest.is_empty() {
            value
        } else {
            let mut object = match held.map(Value::decode).transpose().map_err(refused)? {
                Some(Value::Object(object)) => object,
                _ if value.is_none() => return Ok(None),
                _ => Fields::new(),
            };
            put_path(&mut object, rest, value);
            Some(Value::Object(object))
        };
        let write = |out: &mut Writer| -> (usize, usize) {
            out.byte(Tag::OBJECT);
            out.count(fields.len() - usize::from(held.is_some()) + usize::from(set.is_some()));
            let mut spot = (0, 0);
            let mut put = |out: &mut Writer| {
                if let Some(set) = &set {
                    out.str(top);
                    let start = out.size();
                    set.write(out);
                    spot = (start, out.size());
                }
            };
            let mut placed = false;
            for (name, bytes) in &fields {
                if !placed && *name >= top {
                    put(out);
                    placed = true;
                }
                if *name != top {
                    out.str(name);
                    out.raw(bytes);
                }
            }
            if !placed {
                put(out);
            }
            spot
        };
        if held.is_none() && set.is_none() {
            return Ok(None);
        }
        let mut measured = Writer::measure();
        write(&mut measured);
        let mut out = Writer::with_capacity(measured.size());
        let (start, end) = write(&mut out);
        let bytes = out.finish();
        let same = set.is_some() && held.is_some() && held == bytes.get(start..end);
        Ok((!same).then_some(bytes))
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

/// Puts `value` at the dotted `path` of `object`, or removes what it holds there.
/// The object `row` encodes with each `(path, value)` of `edits` put as [`put_path`] puts it:
/// a field a dotted path leads into is the only one built, every other copied as its own
/// encoding. `None` when `edits` is empty.
pub(crate) fn put_paths(
    row: &value::Shared,
    edits: Vec<(&str, Option<Value>)>,
) -> Result<Option<value::Shared>, StorageError> {
    if edits.is_empty() {
        return Ok(None);
    }
    let mut tops: Vec<(&str, Option<Value>)> = Vec::with_capacity(edits.len());
    for (path, value) in edits {
        let (top, rest) = path.split_once('.').unwrap_or((path, ""));
        let at = if let Some(at) = tops.iter().position(|(held, _)| *held == top) {
            at
        } else {
            let held = value::Entries::new(row.bytes())
                .map_err(refused)?
                .find(|(name, _)| *name == top)
                .map(|(_, held)| Value::decode(held))
                .transpose()
                .map_err(refused)?;
            tops.push((top, held));
            tops.len() - 1
        };
        let Some((_, held)) = tops.get_mut(at) else {
            continue;
        };
        if rest.is_empty() {
            *held = value;
            continue;
        }
        if !matches!(held, Some(Value::Object(_))) {
            if value.is_none() {
                continue;
            }
            *held = Some(Value::Object(Fields::new()));
        }
        if let Some(Value::Object(object)) = held {
            put_path(object, rest, value);
        }
    }
    let encoded = tops
        .iter()
        .map(|(top, value)| (*top, value.as_ref().map(Value::encode)))
        .collect::<Vec<_>>();
    let mut patch = encoded
        .iter()
        .map(|(top, value)| (*top, value.as_deref()))
        .collect::<Vec<_>>();
    let bytes = row.patched(&mut patch).map_err(refused)?;
    Ok(Some(value::Shared::new(bytes)))
}

pub(crate) fn put_path(object: &mut Fields, path: &str, value: Option<Value>) {
    match path.split_once('.') {
        None => {
            match value {
                Some(value) => object.insert(path, value),
                None => object.remove(path),
            };
        }
        Some((head, rest)) => {
            if !matches!(object.get(head), Some(Value::Object(_))) {
                if value.is_none() {
                    return;
                }
                object.insert(head, Value::Object(Fields::new()));
            }
            if let Some(Value::Object(inner)) = object.get_mut(head) {
                put_path(inner, rest, value);
            }
        }
    }
}

/// What a read writes its rows into: [`Records`] for a returned result, [`Objects`] for a
/// handler or a page. Each appends the row `bytes` encode under a shape of `names`, with each
/// field `set` names (in ascending order, each a name of the shape, each value as its own
/// encoding) in place of the row's own value of it, and answers the row's size as
/// [`value::Object::size`] counts it.
pub(crate) trait Sink {
    fn push(
        &mut self,
        names: &[Arc<str>],
        id: &str,
        creation_time: f64,
        bytes: &[u8],
        set: &[(&str, &[u8])],
    ) -> Result<usize, Refusal>;
}

impl Sink for Records {
    fn push(
        &mut self,
        names: &[Arc<str>],
        id: &str,
        creation_time: f64,
        bytes: &[u8],
        set: &[(&str, &[u8])],
    ) -> Result<usize, Refusal> {
        self.record(names, id, creation_time, bytes, set)
    }
}

impl Sink for Objects {
    fn push(
        &mut self,
        names: &[Arc<str>],
        id: &str,
        creation_time: f64,
        bytes: &[u8],
        set: &[(&str, &[u8])],
    ) -> Result<usize, Refusal> {
        self.object(names, id, creation_time, bytes, set)
    }
}

/// The bytes of a page text's length (`Records`).
const TEXT_LENGTH: usize = 4;

/// A page's rows as [`crate::Page::rows`] carries them to a reader: first the UTF-8 text of every
/// row's id and string values, a minted id ([`Minted`]) spelled out as the string it is, its
/// length first as four little-endian bytes, which a JavaScript reader decodes in one call where
/// one call a string costs it several times as much; then each
/// row, its id as its length in bytes and in UTF-16 units, its creation time, and its fields as
/// its table's [`Shape`] writes them, their length first as four little-endian bytes, but each
/// string value as its tag and those two lengths, its text in the page's, in the order the row
/// holds them.
///
/// The text's length and each row's have a fixed width so each is written where the page ends
/// up: a row is copied into the rows once, its length filled in after it, finishing the page fills
/// in the text's, and the answer writes the text and then the rows from the chunks they were
/// built in, the text in [`Chunks`], so growing it copies nothing and the answer is its one copy.
pub(crate) struct Records {
    /// The text's length, then the text.
    text: Chunks,
    rows: Vec<u8>,
}

impl Default for Records {
    fn default() -> Self {
        let mut text = Chunks::default();
        text.push(&[0; TEXT_LENGTH]);
        Self {
            text,
            rows: Vec::new(),
        }
    }
}

impl Records {
    /// [`Sink::push`], into the page's text and rows.
    fn record(
        &mut self,
        names: &[Arc<str>],
        id: &str,
        creation_time: f64,
        bytes: &[u8],
        set: &[(&str, &[u8])],
    ) -> Result<usize, Refusal> {
        let Self { text, rows } = self;
        Self::text(rows, text, id.as_bytes());
        rows.extend_from_slice(&creation_time.to_le_bytes());
        let framed = rows.len();
        rows.extend_from_slice(&[0; 4]);
        let mut input = Reader::new(bytes);
        let bitmap = input.take(names.len().div_ceil(8))?;
        let at = rows.len();
        rows.extend_from_slice(bitmap);
        let mut size = 2;
        let mut given = set.iter().peekable();
        for (index, name) in names.iter().enumerate() {
            let stored = bitmap[index / 8] & (1 << (index % 8)) != 0;
            if let Some((_, value)) = given.next_if(|(given, _)| *given == &**name) {
                rows[at + index / 8] |= 1 << (index % 8);
                if stored {
                    Self::skip(&mut input, bytes, text)?;
                }
                size += name.len() + 1 + Self::value(&mut Reader::new(value), value, rows, text)?;
            } else if stored {
                size += name.len() + 1 + Self::value(&mut input, bytes, rows, text)?;
            }
        }
        if given.peek().is_some() {
            return Err(input.refusal_at(0, "a shape naming each field rendered into its row"));
        }
        let at = input.at();
        let extras = input.count()?;
        rows.extend_from_slice(&bytes[at..input.at()]);
        for _ in 0..extras {
            let at = input.at();
            size += input.slice()?.len() + 1;
            rows.extend_from_slice(&bytes[at..input.at()]);
            size += Self::value(&mut input, bytes, rows, text)?;
        }
        input.finish()?;
        let length = u32::try_from(rows.len() - framed - 4)
            .map_err(|_| input.refusal_at(0, "a row within four gigabytes"))?;
        rows[framed..framed + 4].copy_from_slice(&length.to_le_bytes());
        Ok(size)
    }

    /// Reads past the value at `input`, writing nothing.
    fn skip(input: &mut Reader<'_>, bytes: &[u8], text: &mut Chunks) -> Result<(), Refusal> {
        let mark = text.mark();
        Self::value(input, bytes, &mut Vec::new(), text)?;
        text.truncate(mark);
        Ok(())
    }

    /// The page's rows: the text, length first, then the rows, each in the chunks it was built
    /// in, which the answer writes as one field.
    pub(crate) fn finish(self) -> Parts {
        let Self { text, rows } = self;
        let length = u32::try_from(text.len() - TEXT_LENGTH).unwrap_or(u32::MAX);
        let mut pieces = text.finish();
        if let Some(first) = pieces.first_mut() {
            first[..TEXT_LENGTH].copy_from_slice(&length.to_le_bytes());
        }
        pieces.push(rows);
        Parts::new(pieces)
    }

    /// Copies one value from `input` to `out`, each string's text moved to `text`: every other
    /// byte is copied as it stands, an object's names among them. Answers its size as
    /// Convex measures it.
    fn value(
        input: &mut Reader<'_>,
        bytes: &[u8],
        out: &mut Vec<u8>,
        text: &mut Chunks,
    ) -> Result<usize, Refusal> {
        let at = input.at();
        let (size, opened) = Self::item(input, bytes, out, text, at)?;
        let Some(opened) = opened else {
            return Ok(size);
        };
        let mut size = size;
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
                size += input.slice()?.len() + 1;
            }
            let (item, opened) = Self::item(input, bytes, out, text, at)?;
            size += item;
            open.extend(opened);
        }
        Ok(size)
    }

    /// Copies the value at `input`, from `at` (where its name starts, in an object), to `out`,
    /// a string's text moved to `text`; an array or object is copied up to its first value, and
    /// answers whether its values are named and how many follow. Answers the size
    /// Convex measures for it, an array's or object's without its values.
    fn item(
        input: &mut Reader<'_>,
        bytes: &[u8],
        out: &mut Vec<u8>,
        text: &mut Chunks,
        at: usize,
    ) -> Result<(usize, Option<(bool, usize)>), Refusal> {
        let tag_at = input.at();
        let mut opened = None;
        let size = match input.byte()? {
            Tag::STRING => {
                out.extend_from_slice(&bytes[at..input.at()]);
                let string = input.slice()?;
                Self::text(out, text, string);
                return Ok((2 + string.len(), None));
            }
            Tag::ID => {
                out.extend_from_slice(&bytes[at..tag_at]);
                out.push(Tag::STRING);
                let string = Minted::read(input)?.text();
                Self::text(out, text, string.as_bytes());
                return Ok((2 + string.len(), None));
            }
            Tag::INT64 => {
                input.i64()?;
                9
            }
            Tag::FLOAT64 => {
                input.f64()?;
                9
            }
            Tag::BYTES => 2 + input.slice()?.len(),
            Tag::ARRAY => {
                opened = Some((false, input.count()?));
                2
            }
            Tag::OBJECT => {
                opened = Some((true, input.count()?));
                2
            }
            Tag::COMMIT_TS => 9,
            Tag::NULL | Tag::FALSE | Tag::TRUE => 1,
            _ => return Err(input.refusal_at(tag_at, "a value tag")),
        };
        out.extend_from_slice(&bytes[at..input.at()]);
        Ok((size, opened))
    }

    /// Writes a string's lengths to `out` and its text to `text`.
    fn text(out: &mut Vec<u8>, text: &mut Chunks, string: &[u8]) {
        Self::count(out, string.len());
        Self::count(out, Self::units(string));
        text.push(string);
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
