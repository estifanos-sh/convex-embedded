//! docs/spec/storage/layout.md, Data

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use value::{Entries, Minted, Reader, Refusal, Shape, Tag, Value, Writer};

use super::paths::{place, split};
use super::{Fields, Sink, unbatched, unread};
use crate::StorageError;
use crate::keyspace::documents::Doc;
use crate::types::{ColValue, TableDef};
use crate::walk::{Measure, Named};

#[cold]
#[optimize(size)]
#[inline(never)]
fn decoded_time() -> StorageError {
    StorageError::corrupt("a stored document", "no creation time".to_owned())
}

static SHAPES: AtomicU32 = AtomicU32::new(1);

#[derive(Clone, Debug, Default)]
pub(crate) struct Data {
    shape: Arc<Shape>,
    id: u32,
    columns: Vec<Column>,
    numbered: bool,
}

#[derive(Clone, Debug)]
struct Column {
    field: Arc<str>,
    at: usize,
    ids: Option<Arc<str>>,
}

enum Held<'a> {
    Stored(&'a [u8]),
    Set(&'a Value),
    Id(&'a str),
    Time(f64),
}

impl Data {
    pub(crate) fn of(table: &TableDef, document: Option<&Value>) -> Self {
        let names = document
            .filter(|document| Self::kind(document) == Some("object"))
            .and_then(|document| document.get("value"))
            .and_then(Value::as_object)
            .map_or_default(|fields| {
                fields
                    .entries()
                    .map(|(name, _)| Arc::clone(name))
                    .collect::<Vec<_>>()
            });
        let mut columns: Vec<Column> = (table.slots().into_iter().enumerate())
            .map(|(at, field)| Column {
                field: Arc::from(field),
                at,
                ids: document.and_then(|document| Self::ids(document, field)),
            })
            .collect();
        columns.sort_by(|left, right| Self::head(&left.field).cmp(Self::head(&right.field)));
        Self {
            shape: Arc::new(Shape::new(names)),
            id: SHAPES.fetch_add(1, Ordering::Relaxed),
            columns,
            numbered: !table.search_indexes.is_empty() || !table.vector_indexes.is_empty(),
        }
    }

    /// docs/spec/storage/migration.md, Widened
    pub(crate) fn reads_as(&self, earlier: &Self) -> bool {
        self.shape == earlier.shape
            && (self.columns.iter().map(|column| (column.at, &column.ids))).eq(earlier
                .columns
                .iter()
                .map(|column| (column.at, &column.ids)))
    }

    pub(crate) const fn numbered(&self) -> bool {
        self.numbered
    }

    pub(crate) fn split<'v>(
        &self,
        value: &'v [u8],
    ) -> Result<(Option<u64>, &'v [u8]), StorageError> {
        let data = value.get(8..).ok_or_else(decoded_time)?;
        if !self.numbered {
            return Ok((None, data));
        }
        let mut input = Reader::new(data);
        let number = input.u64().map_err(unread)?;
        Ok((Some(number), input.rest()))
    }

    pub(crate) const fn id(&self) -> u32 {
        self.id
    }

    pub(crate) fn ids(document: &Value, path: &str) -> Option<Arc<str>> {
        let mut table = None;
        for member in Self::members(document)? {
            let Some(field) = Self::declared(member, path) else {
                continue;
            };
            for member in Self::members(field)? {
                match Self::kind(member)? {
                    "null" => {}
                    "id" => {
                        let named = member.get("tableName").and_then(Value::as_str)?;
                        if *table.get_or_insert(named) != named {
                            return None;
                        }
                    }
                    _ => return None,
                }
            }
        }
        table.map(Arc::from)
    }

    fn kind(validator: &Value) -> Option<&str> {
        validator.get("type").and_then(Value::as_str)
    }

    fn members(validator: &Value) -> Option<&[Value]> {
        match Self::kind(validator) {
            Some("union") => validator.get("value")?.as_array(),
            _ => Some(std::slice::from_ref(validator)),
        }
    }

    fn declared<'a>(document: &'a Value, path: &str) -> Option<&'a Value> {
        path.split('.').try_fold(document, |validator, name| {
            (validator.get("value"))
                .filter(|_| Self::kind(validator) == Some("object"))?
                .get(name)?
                .get("fieldType")
        })
    }

    pub(crate) fn column_ids(&self, at: usize) -> Option<Arc<str>> {
        self.columns
            .iter()
            .find(|column| column.at == at)
            .and_then(|column| column.ids.clone())
    }

    pub(crate) const fn shape(&self) -> &Arc<Shape> {
        &self.shape
    }

    pub(crate) fn row(
        &self,
        rows: &mut dyn Sink,
        id: &str,
        creation_time: f64,
        bytes: &[u8],
    ) -> Result<usize, StorageError> {
        rows.push(self.shape.names(), id, creation_time, bytes, &[])
            .map_err(unread)
    }

    pub(crate) fn object(
        &self,
        id: &str,
        creation_time: f64,
        bytes: &[u8],
        set: &[(String, Value)],
    ) -> Result<(Vec<u8>, usize), StorageError> {
        let stored = self.shape.fields(bytes).map_err(unread)?;
        let width = self.shape.names().len();
        Self::object_of(stored, width, id, creation_time, set).map_err(unread)
    }

    pub(crate) fn object_in(
        id: &str,
        creation_time: f64,
        document: &[u8],
        set: &[(String, Value)],
    ) -> Result<(Vec<u8>, usize), StorageError> {
        let fields = Entries::new(document).map_err(unbatched)?;
        let width = fields.size_hint().1.unwrap_or_default();
        Self::object_of(fields, width, id, creation_time, set).map_err(unbatched)
    }

    fn object_of<'f>(
        stored: impl Iterator<Item = (&'f str, &'f [u8])>,
        width: usize,
        id: &str,
        creation_time: f64,
        set: &[(String, Value)],
    ) -> Result<(Vec<u8>, usize), Refusal> {
        let mut fields: Vec<(&str, Held<'_>)> = Vec::with_capacity(width + set.len() + 2);
        let mut size = 2;
        for (name, value) in stored {
            if !set.iter().any(|(given, _)| given == name) {
                size += name.len() + 1 + Value::measure(value)?;
                fields.push((name, Held::Stored(value)));
            }
        }
        size += (set.iter())
            .map(|(name, value)| name.len() + 1 + value.size())
            .sum::<usize>();
        fields.extend((set.iter()).map(|(name, value)| (name.as_str(), Held::Set(value))));
        fields.push(("_id", Held::Id(id)));
        fields.push(("_creationTime", Held::Time(creation_time)));
        fields.sort_unstable_by(|left, right| left.0.cmp(right.0));
        let write = |out: &mut Writer| {
            out.byte(Tag::OBJECT);
            out.count(fields.len());
            for (name, held) in &fields {
                out.str(name);
                match *held {
                    Held::Stored(value) => out.raw(value),
                    Held::Set(value) => value.write(out),
                    Held::Id(id) => Value::string(out, id),
                    Held::Time(time) => Value::Float64(time).write(out),
                }
            }
        };
        let mut measured = Writer::measure();
        write(&mut measured);
        let mut out = Writer::with_capacity(measured.size());
        write(&mut out);
        Ok((out.finish(), size))
    }

    /// docs/spec/storage/layout.md, Documents
    pub(crate) fn keyed(&self, document: &[u8], creation_time: f64) -> Result<Doc, StorageError> {
        let mut keys = Vec::new();
        let mut fields = Entries::new(document).map_err(unbatched)?;
        self.cols(&mut fields, &mut keys).map_err(unbatched)?;
        let mut doc = self.laid(document, creation_time, &[], keys.len())?;
        let (slots, keyed) = keys.split_at(8 * self.columns.len());
        let stored = u32::try_from(doc.stored).unwrap_or(u32::MAX);
        doc.bytes
            .extend((slots.as_chunks::<4>().0.iter()).flat_map(|word| {
                u32::from_le_bytes(*word)
                    .saturating_add(stored)
                    .to_le_bytes()
            }));
        doc.bytes.extend_from_slice(keyed);
        Ok(doc)
    }

    pub(crate) fn stored(
        &self,
        document: &[u8],
        creation_time: f64,
        skip: &[Arc<str>],
    ) -> Result<Doc, StorageError> {
        self.laid(document, creation_time, skip, 0)
    }

    fn laid(
        &self,
        document: &[u8],
        creation_time: f64,
        skip: &[Arc<str>],
        keys: usize,
    ) -> Result<Doc, StorageError> {
        let mut measured = Writer::measure();
        self.shape
            .write_encoded(document, skip, &mut measured)
            .map_err(unbatched)?;
        let mut out = Writer::with_capacity(8 + measured.size() + keys);
        out.raw(&creation_time.to_bits().to_be_bytes());
        self.shape
            .write_encoded(document, skip, &mut out)
            .map_err(unbatched)?;
        let bytes = out.finish();
        let stored = bytes.len();
        Ok(Doc {
            bytes,
            stored,
            number: None,
        })
    }

    pub(crate) fn keys(&self, held: &Doc) -> Result<Doc, StorageError> {
        let mut bytes = Vec::with_capacity(8 + 17 * self.columns.len());
        bytes.extend_from_slice(held.bytes.get(..8).unwrap_or_default());
        self.cols(&mut self.entries(held.data())?, &mut bytes)
            .map_err(unread)?;
        Ok(Doc {
            bytes,
            stored: 8,
            number: held.number,
        })
    }

    fn cols(
        &self,
        fields: &mut dyn Iterator<Item = (&str, &[u8])>,
        out: &mut Vec<u8>,
    ) -> Result<(), Refusal> {
        let slots = out.len();
        out.resize(slots + 8 * self.columns.len(), 0);
        for (name, value) in fields {
            let first = self
                .columns
                .partition_point(|column| Self::head(&column.field) < name);
            for column in (self.columns[first..].iter())
                .take_while(|column| Self::head(&column.field) == name)
            {
                column.lay(Self::at(&column.field, value)?, out, slots)?;
            }
        }
        for column in &self.columns {
            if Doc::unset(out, slots, column.at) {
                column.lay(None, out, slots)?;
            }
        }
        Ok(())
    }

    pub(crate) fn key(value: &[u8], out: &mut Vec<u8>, ids: Option<&str>) -> Result<(), Refusal> {
        let mut input = Reader::new(value);
        match input.byte()? {
            Tag::STRING => ColValue::write_text_in(out, input.slice()?, ids),
            Tag::ID => {
                let id = Minted::read(&mut input)?;
                if ids == Some(id.table) {
                    ColValue::write_minted(out, &id.bits);
                } else {
                    ColValue::write_text_in(out, id.text().as_bytes(), ids);
                }
            }
            _ => ColValue::from(Some(Value::decode(value)?)).write_key_in(out, ids),
        }
        Ok(())
    }

    pub(crate) fn head(path: &str) -> &str {
        split(path).0
    }

    pub(crate) fn at<'v>(path: &str, value: &'v [u8]) -> Result<Option<&'v [u8]>, Refusal> {
        let mut held = value;
        for segment in path.split('.').skip(1) {
            if held.first() != Some(&Tag::OBJECT) {
                return Ok(None);
            }
            let Some((_, inner)) = Entries::new(held)?.find(|(name, _)| *name == segment) else {
                return Ok(None);
            };
            held = inner;
        }
        Ok(Some(held))
    }

    pub(crate) fn entries<'a>(&'a self, data: &'a [u8]) -> Result<value::Fields<'a>, StorageError> {
        self.shape.fields(data).map_err(unread)
    }

    pub(crate) fn decode(&self, bytes: &[u8]) -> Result<Fields, StorageError> {
        self.shape.decode(bytes).map_err(unread)
    }

    /// docs/spec/runtime/limits/documents.yaml, Measured
    pub(crate) fn references<'w>(
        &self,
        bytes: &[u8],
        measure: &Measure<'w>,
    ) -> Result<Vec<Named<'w>>, StorageError> {
        measure.stored(self.entries(bytes)?).map_err(unread)
    }

    pub(crate) fn pick(
        &self,
        bytes: &[u8],
        names: &[&str],
    ) -> Result<(Fields, usize), StorageError> {
        let mut picked = Fields::new();
        let mut size = 2;
        for (name, value) in self.entries(bytes)? {
            size += name.len() + 1 + Value::measure(value).map_err(unread)?;
            if names.contains(&name) {
                picked.insert(name, Value::decode(value).map_err(unread)?);
            }
        }
        Ok((picked, size))
    }

    pub(crate) fn patched(
        &self,
        data: &[u8],
        path: &str,
        value: Option<Value>,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        let mut fields: Vec<(&str, &[u8])> = self.entries(data)?.collect();
        fields.sort_unstable_by_key(|(name, _)| *name);
        let (top, rest) = split(path);
        let held = (fields.iter())
            .find(|(name, _)| *name == top)
            .map(|(_, held)| *held);
        let mut set = (rest.and(held).map(Value::decode))
            .transpose()
            .map_err(unread)?;
        if !place(&mut set, rest, value) {
            return Ok(None);
        }
        let set = set.as_ref().map(Value::encode);
        Ok((set.as_deref() != held)
            .then(|| Entries::spliced(fields.into_iter(), &[(top, set.as_deref())])))
    }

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

impl Column {
    fn lay(&self, value: Option<&[u8]>, out: &mut Vec<u8>, slots: usize) -> Result<(), Refusal> {
        let start = out.len();
        match value {
            Some(value) => Data::key(value, out, self.ids.as_deref())?,
            None => ColValue::Undefined.write_key(out),
        }
        Doc::slot(out, slots, self.at, start);
        Ok(())
    }
}
