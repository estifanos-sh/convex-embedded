//! docs/spec/storage/layout.md, Data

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

impl Data {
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
            .map_err(refused)
    }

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

    /// Refuses `document` as [`Self::keyed`] does, building no row.
    pub(crate) fn fits(&self, document: &[u8]) -> Result<(), StorageError> {
        let mut fields = Entries::new(document).map_err(refused)?;
        self.cols(&mut fields, &mut Vec::new())
    }

    pub(crate) fn keyed(&self, mut doc: Doc, document: &[u8]) -> Result<Doc, StorageError> {
        let mut fields = Entries::new(document).map_err(refused)?;
        self.cols(&mut fields, &mut doc.bytes)?;
        Ok(doc)
    }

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

    pub(crate) fn head(path: &str) -> &str {
        path.split_once('.').map_or(path, |(head, _)| head)
    }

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

    pub(crate) fn entries<'a>(&'a self, data: &'a [u8]) -> Result<value::Fields<'a>, StorageError> {
        self.shape.fields(data).map_err(refused)
    }

    pub(crate) fn decode(&self, bytes: &[u8]) -> Result<Fields, StorageError> {
        self.shape.decode(bytes).map_err(refused)
    }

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

    /// The document `data` stores, each field copied as its own encoding.
    pub(crate) fn document(&self, data: &[u8]) -> Result<Vec<u8>, StorageError> {
        let mut fields: Vec<(&str, &[u8])> = self.entries(data)?.collect();
        fields.sort_unstable_by_key(|(name, _)| *name);
        let write = |out: &mut Writer| {
            out.byte(Tag::OBJECT);
            out.count(fields.len());
            for (name, bytes) in &fields {
                out.str(name);
                out.raw(bytes);
            }
        };
        let mut measured = Writer::measure();
        write(&mut measured);
        let mut out = Writer::with_capacity(measured.size());
        write(&mut out);
        Ok(out.finish())
    }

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

const TEXT_LENGTH: usize = 4;

pub(crate) struct Records {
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

    fn skip(input: &mut Reader<'_>, bytes: &[u8], text: &mut Chunks) -> Result<(), Refusal> {
        let mark = text.mark();
        Self::value(input, bytes, &mut Vec::new(), text)?;
        text.truncate(mark);
        Ok(())
    }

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

    fn text(out: &mut Vec<u8>, text: &mut Chunks, string: &[u8]) {
        Self::count(out, string.len());
        Self::count(out, Self::units(string));
        text.push(string);
    }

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
