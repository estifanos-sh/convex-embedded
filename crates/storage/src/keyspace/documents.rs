//! docs/spec/storage/layout.md, Documents

use std::ops::{Bound, ControlFlow};
use std::sync::Arc;

use super::Keys;
use super::counts::Rows;
use super::hosted::Hosted;
use super::key::{Fields, Key};
use super::names::Kind;
use crate::data::Data;
use crate::error::StorageError;
use crate::store::Token;

/// docs/spec/search/cost.yaml, Retokenize
type Held = Vec<Option<Vec<(String, u32)>>>;

pub(crate) type Indexed = (u64, Vec<(String, u32)>);

/// docs/spec/storage/layout.md, Vectors
type Was = Vec<Option<super::vector::Entry>>;

/// docs/spec/search/cost.yaml, Search
pub(crate) type Searched<'w> = dyn FnMut(
        &super::vector::Layout,
        Option<&mut super::vector::Vectors<'_, '_>>,
    ) -> Result<(), StorageError>
    + 'w;
use crate::types::{ColValue, TableDef};

pub(crate) const DOCUMENTS: u8 = 0x10;
const ROWS: u8 = 0;
const ORDER: u8 = 1;
const INDEX: u8 = 2;
const SEARCH: u8 = 3;
const VECTOR: u8 = 4;

const CREATION_TIME: &str = "creation_time_ms";
const ID: &str = "id";

/// docs/spec/storage/layout.md, Documents
const MINTED: u8 = 1;
const NAMED: u8 = 2;
const HOSTED: u8 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    CreationTime,
    Id,
    Column(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Index {
    pub(crate) name: String,
    /// docs/spec/storage/layout.md, Documents
    pub(crate) columns: Vec<Source>,
}

/// docs/spec/storage/layout.md, Documents
#[derive(Clone, Debug)]
pub(crate) struct Layout {
    pub(crate) indexes: Vec<Index>,
    pub(crate) search: Vec<super::search::Layout>,
    pub(crate) vector: Vec<super::vector::Layout>,
    pub(crate) data: Data,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Doc {
    pub(crate) bytes: Vec<u8>,
    pub(crate) stored: usize,
    /// docs/spec/storage/layout.md, Documents
    pub(crate) number: Option<u64>,
}

pub(crate) type Bodies<'b> = dyn FnMut(&Found, usize, &[u8]) -> Result<bool, StorageError> + 'b;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Column {
    Time,
    Id,
    /// docs/spec/storage/layout.md, Documents
    Value(Option<Arc<str>>),
}

#[derive(Debug, Default)]
pub(crate) struct Found {
    pub(crate) hits: Vec<Hit>,
    pub(crate) read: usize,
    columns: Vec<Column>,
    keys: Vec<u8>,
    ids: String,
}

impl Found {
    fn new(columns: &[Column]) -> Self {
        Self {
            columns: columns.to_vec(),
            ..Self::default()
        }
    }

    pub(crate) fn id(&self, hit: &Hit) -> &str {
        self.ids.get(hit.id.0..hit.id.1).unwrap_or_default()
    }

    pub(crate) fn key(&self, hit: &Hit) -> &[u8] {
        self.keys.get(hit.key.0..hit.key.1).unwrap_or_default()
    }

    pub(crate) fn columns(&self, hit: &Hit) -> Result<Vec<ColValue>, StorageError> {
        let mut fields = Fields::new(self.key(hit), 0);
        self.columns
            .iter()
            .map(|column| match column {
                Column::Time => read_time(&mut fields).map(ColValue::Real),
                Column::Id => {
                    skip_id(&mut fields)?;
                    Ok(ColValue::Text(self.id(hit).to_owned()))
                }
                Column::Value(ids) => ColValue::decode_key_in(&fields.bytes()?, ids.as_deref())
                    .ok_or_else(|| decoded("a document order key")),
            })
            .collect()
    }

    pub(crate) fn write_keys(&self, hit: &Hit, out: &mut Vec<Vec<u8>>) -> Result<(), StorageError> {
        #[cfg(feature = "counters")]
        crate::KEYED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        out.resize_with(self.columns.len(), Vec::new);
        let mut fields = Fields::new(self.key(hit), 0);
        for (column, key) in self.columns.iter().zip(out.iter_mut()) {
            key.clear();
            match column {
                Column::Time => ColValue::Real(read_time(&mut fields)?).write_key(key),
                Column::Id => {
                    skip_id(&mut fields)?;
                    ColValue::write_text_in(key, self.id(hit).as_bytes(), None);
                }
                Column::Value(ids) => {
                    fields.bytes_into(key)?;
                    ColValue::rekey(key, ids.as_deref())
                        .ok_or_else(|| decoded("a document order key"))?;
                }
            }
        }
        Ok(())
    }

    fn keep(&mut self, key: &[&[u8]], creation_time: f64, id: usize) -> Hit {
        let start = self.keys.len();
        for part in key {
            self.keys.extend_from_slice(part);
        }
        let hit = Hit {
            creation_time,
            key: (start, self.keys.len()),
            id: (id, self.ids.len()),
        };
        self.hits.push(hit);
        hit
    }

    fn hit(
        &mut self,
        key: &[u8],
        value: &[u8],
        skip: usize,
        table: &str,
        path: Path,
    ) -> Result<Hit, StorageError> {
        let mut fields = Fields::new(key, skip);
        let id = self.ids.len();
        let mut creation_time = None;
        for at in 0..width(path, self.columns.len()) {
            match &self.columns[at] {
                Column::Time => creation_time = Some(read_time(&mut fields)?),
                Column::Id => read_id_into(&mut fields, table, &mut self.ids)?,
                Column::Value(_) => fields.skip()?,
            }
        }
        let fields = key.get(skip..).unwrap_or_default();
        if path == Path::Ids {
            // docs/spec/storage/layout.md, Documents
            let creation_time = stored_time(value)?;
            return Ok(self.keep(&[fields, &time(creation_time)], creation_time, id));
        }
        let creation_time = creation_time.ok_or_else(|| decoded("a creation time"))?;
        Ok(self.keep(&[fields], creation_time, id))
    }
}

pub(crate) type Visitor<'f> = dyn FnMut(&str, f64, &[u8]) -> Result<(), StorageError> + 'f;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Path {
    /// docs/spec/storage/layout.md, Documents
    Rows,
    /// docs/spec/storage/layout.md, Documents
    Ids,
    Index(usize),
}

pub(crate) type Edge = Option<(ColValue, bool)>;

#[derive(Clone, Debug)]
pub(crate) struct Scan {
    pub(crate) path: Path,
    pub(crate) equal: Vec<ColValue>,
    pub(crate) lower: Edge,
    pub(crate) upper: Edge,
    pub(crate) after: Option<Vec<ColValue>>,
    /// docs/spec/queries/pagination.yaml, Reached
    pub(crate) until: Option<Vec<ColValue>>,
    pub(crate) descending: bool,
    pub(crate) limit: usize,
    /// docs/spec/queries/pagination.yaml, Budget
    pub(crate) budget: usize,
}

type Bounds<'a> = (Bound<&'a [u8]>, Bound<&'a [u8]>);

fn split<'a>(
    (lower, upper): Bounds<'a>,
    until: &'a [u8],
    descending: bool,
) -> (Bounds<'a>, Bounds<'a>) {
    if descending {
        (
            (Bound::Included(until), upper),
            (lower, Bound::Excluded(until)),
        )
    } else {
        (
            (lower, Bound::Included(until)),
            (Bound::Excluded(until), upper),
        )
    }
}

struct Written<'w> {
    number: Option<u64>,
    doc: Option<&'w Doc>,
    terms: &'w Held,
    kept: &'w [bool],
    was: &'w Was,
    insert: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Hit {
    pub(crate) creation_time: f64,
    key: (usize, usize),
    id: (usize, usize),
}

impl Layout {
    /// docs/spec/search/cost.yaml, Write
    fn kept(&self, doc: &Doc, time: &[u8], data: &[u8]) -> Result<Vec<bool>, StorageError> {
        if self.search.is_empty() || doc.value().get(..8) != Some(time) {
            return Ok(Vec::new());
        }
        let (old, new) = (self.data.entries(data)?, self.data.entries(doc.data())?);
        Ok(self
            .search
            .iter()
            .map(|index| index.read(&mut old.clone()) == index.read(&mut new.clone()))
            .collect())
    }

    /// docs/spec/search/cost.yaml, Retokenize
    fn held(&self, time: f64, data: &[u8], kept: &[bool]) -> Result<Held, StorageError> {
        if self.search.is_empty() {
            return Ok(Vec::new());
        }
        let fields = self.data.entries(data)?;
        self.search
            .iter()
            .enumerate()
            .map(|(at, index)| {
                (!kept.get(at).copied().unwrap_or(false))
                    .then(|| Ok(index.entry(&mut fields.clone(), time)?.terms))
                    .transpose()
            })
            .collect()
    }

    /// docs/spec/storage/layout.md, Vectors
    fn was(&self, data: &[u8]) -> Result<Was, StorageError> {
        if self.vector.is_empty() {
            return Ok(Vec::new());
        }
        let fields = self.data.entries(data)?;
        self.vector
            .iter()
            .map(|index| index.entry(&mut fields.clone()))
            .collect()
    }

    fn compared(
        &self,
        value: &[u8],
        unless: Option<&Doc>,
        (kept, terms, was): (&mut Vec<bool>, &mut Held, &mut Was),
    ) -> Result<Option<Doc>, StorageError> {
        let (_, data) = self.data.split(value)?;
        let (bytes, time) = (value.get(..8).unwrap_or_default(), stored_time(value)?);
        *was = self.was(data)?;
        match unless {
            None => *terms = self.held(time, data, &[])?,
            Some(doc) if doc.value().get(..8) == Some(bytes) && doc.data() == data => {
                was.clear();
                return Ok(None);
            }
            Some(doc) => {
                let mask = self.kept(doc, bytes, data)?;
                *terms = self.held(time, data, &mask)?;
                *kept = mask;
            }
        }
        self.data.keys(value).map(Some)
    }

    pub(crate) fn new(def: &TableDef, document: Option<&value::Value>) -> Self {
        let indexes = def
            .indexes
            .iter()
            .filter(|index| !index.built_in() && !Self::clustered(index.keys()))
            .map(|index| Index {
                name: index.name.clone(),
                columns: index
                    .physical()
                    .iter()
                    .map(|column| match column.as_str() {
                        CREATION_TIME => Source::CreationTime,
                        ID => Source::Id,
                        name => Source::Column(
                            def.columns
                                .iter()
                                .position(|declared| declared.name == name)
                                .unwrap_or(usize::MAX),
                        ),
                    })
                    .collect(),
            })
            .collect();
        let search = def
            .search_indexes
            .iter()
            .map(|index| {
                let field = index.fields.first().cloned().unwrap_or_default();
                super::search::Layout {
                    name: index.name.clone(),
                    field,
                    filters: index
                        .fields
                        .iter()
                        .skip(1)
                        .map(|filter| super::search::Filter {
                            field: filter.clone(),
                            ids: document.and_then(|document| Data::ids(document, filter)),
                        })
                        .collect(),
                }
            })
            .collect();
        let vector = def
            .vector_indexes
            .iter()
            .map(|index| super::vector::Layout {
                name: index.name.clone(),
                field: index.field.clone(),
                dimensions: index.dimensions,
                filters: index
                    .filters
                    .iter()
                    .map(|filter| super::search::Filter {
                        field: filter.clone(),
                        ids: document.and_then(|document| Data::ids(document, filter)),
                    })
                    .collect(),
            })
            .collect();
        Self {
            indexes,
            search,
            vector,
            data: Data::of(def, document),
        }
    }

    /// docs/spec/storage/migration.md, Widened
    pub(crate) fn reads_as(&self, earlier: &Self) -> bool {
        self.data.reads_as(&earlier.data)
            && (self.search.iter().map(|index| &index.filters))
                .eq(earlier.search.iter().map(|index| &index.filters))
            && (self.vector.iter().map(|index| &index.filters))
                .eq(earlier.vector.iter().map(|index| &index.filters))
    }

    pub(crate) fn clustered(keys: &[String]) -> bool {
        matches!(keys, [key] if key == CREATION_TIME)
    }

    pub(crate) fn path(&self, def: &TableDef, index: Option<&str>) -> Result<Path, StorageError> {
        let Some(name) = index else {
            return Ok(Path::Rows);
        };
        let declared = def
            .indexes
            .iter()
            .find(|held| held.name == name)
            .ok_or_else(|| {
                StorageError::Unsatisfiable(format!("unknown index {name} on {}", def.name))
            })?;
        if declared.built_in() {
            return Ok(Path::Ids);
        }
        if Self::clustered(declared.keys()) {
            return Ok(Path::Rows);
        }
        self.indexes
            .iter()
            .position(|held| held.name == name)
            .map(Path::Index)
            .ok_or_else(|| {
                StorageError::Unsatisfiable(format!("unknown index {name} on {}", def.name))
            })
    }

    pub(crate) fn columns(&self, path: Path) -> Vec<Column> {
        match path {
            Path::Rows => vec![Column::Time, Column::Id],
            Path::Ids => vec![Column::Id, Column::Time],
            Path::Index(at) => self.indexes[at]
                .columns
                .iter()
                .map(|source| match source {
                    Source::CreationTime => Column::Time,
                    Source::Id => Column::Id,
                    Source::Column(at) => Column::Value(self.data.column_ids(*at)),
                })
                .collect(),
        }
    }
}

fn minted(table: &str, id: &str) -> Option<[u8; 16]> {
    value::Minted::decode(id)
        .filter(|id| id.table == table)
        .map(|id| id.bits)
}

pub(crate) fn id_field(key: Key, table: &str, id: &str) -> Key {
    if let Some(bytes) = minted(table, id) {
        return key.tag(MINTED).fixed(&bytes);
    }
    match Hosted::decode(id) {
        Some(hosted) => key
            .tag(HOSTED)
            .ordinal(u64::from(hosted.table))
            .fixed(&hosted.internal),
        None => key.tag(NAMED).text(id),
    }
}

fn read_id_into(
    fields: &mut Fields<'_>,
    table: &str,
    out: &mut String,
) -> Result<(), StorageError> {
    match fields.tag()? {
        MINTED => {
            let bits = fields
                .fixed(16)?
                .try_into()
                .map_err(|_| decoded("a document id"))?;
            value::Minted { table, bits }.push(out);
            Ok(())
        }
        NAMED => fields.text_into(out),
        HOSTED => {
            let table = u32::try_from(fields.ordinal()?).map_err(|_| decoded("a document id"))?;
            let internal = fields
                .fixed(16)?
                .try_into()
                .map_err(|_| decoded("a document id"))?;
            Hosted { table, internal }.push(out);
            Ok(())
        }
        _ => Err(decoded("a document id")),
    }
}

fn skip_id(fields: &mut Fields<'_>) -> Result<(), StorageError> {
    match fields.tag()? {
        MINTED => fields.fixed(16).map(drop),
        NAMED => fields.skip(),
        HOSTED => {
            fields.ordinal()?;
            fields.fixed(16).map(drop)
        }
        _ => Err(decoded("a document id")),
    }
}

pub(crate) fn read_id(fields: &mut Fields<'_>, table: &str) -> Result<String, StorageError> {
    let mut id = String::new();
    read_id_into(fields, table, &mut id)?;
    Ok(id)
}

/// docs/spec/storage/layout.md, Documents
fn time(creation_time: f64) -> [u8; 8] {
    let bits = creation_time.to_bits();
    let key = if bits & 0x8000_0000_0000_0000 != 0 {
        !bits
    } else {
        bits ^ 0x8000_0000_0000_0000
    };
    key.to_be_bytes()
}

fn read_time(fields: &mut Fields<'_>) -> Result<f64, StorageError> {
    let mut key = [0u8; 9];
    key[0] = 0x03;
    key[1..].copy_from_slice(fields.fixed(8)?);
    match ColValue::decode_key(&key) {
        Some(ColValue::Real(creation_time)) => Ok(creation_time),
        _ => Err(decoded("a creation time")),
    }
}

// docs/spec/storage/layout.md, SortKey
fn column(key: Key, table: &str, column: &Column, value: &ColValue) -> Key {
    match (column, value) {
        (Column::Time, ColValue::Real(real)) => key.fixed(&time(*real)),
        (Column::Time, ColValue::Integer(int)) => key.fixed(&time(crate::clock::float(*int))),
        (Column::Time, ColValue::Undefined | ColValue::Null) => key.fixed(&[0; 8]),
        (Column::Time, _) => key.fixed(&[0xFF; 8]),
        (Column::Id, ColValue::Text(id)) => id_field(key, table, id),
        (Column::Id, ColValue::Undefined | ColValue::Null) => key.tag(0),
        (Column::Id, _) => key.tag(0xFF),
        (Column::Value(ids), _) => {
            let mut bytes = Vec::with_capacity(17);
            value.write_key_in(&mut bytes, ids.as_deref());
            key.bytes(&bytes)
        }
    }
}

impl Doc {
    fn decode(value: &[u8], codec: &Data) -> Result<Self, StorageError> {
        let (number, data) = codec.split(value)?;
        let mut doc = Self::of(stored_time(value)?, data);
        doc.number = number;
        Ok(doc)
    }

    fn of(creation_time: f64, data: &[u8]) -> Self {
        let mut bytes = Vec::with_capacity(8 + data.len());
        bytes.extend_from_slice(&creation_time.to_bits().to_be_bytes());
        bytes.extend_from_slice(data);
        Self {
            bytes,
            stored: 8 + data.len(),
            number: None,
        }
    }

    pub(crate) fn creation_time(&self) -> f64 {
        stored_time(&self.bytes).unwrap_or_default()
    }

    pub(crate) fn data(&self) -> &[u8] {
        self.bytes.get(8..self.stored).unwrap_or_default()
    }

    fn value(&self) -> &[u8] {
        self.bytes.get(..self.stored).unwrap_or_default()
    }

    /// docs/spec/storage/layout.md, Documents
    fn into_row(mut self, number: Option<u64>) -> Vec<u8> {
        self.bytes.truncate(self.stored);
        if let Some(number) = number {
            value::Writer::varint(&mut self.bytes, number);
            if let Some(tail) = self.bytes.get_mut(8..) {
                tail.rotate_right(value::Writer::width(number));
            }
        }
        self.bytes
    }

    fn col(&self, at: usize) -> &[u8] {
        let slot = self.stored + 8 * at;
        let word = |at: usize| {
            self.bytes
                .get(at..)
                .and_then(<[u8]>::first_chunk)
                .map_or_default(|word| u32::from_le_bytes(*word) as usize)
        };
        self.bytes
            .get(word(slot)..word(slot + 4))
            .unwrap_or_default()
    }

    pub(crate) fn slot(out: &mut [u8], slots: usize, at: usize, start: usize) {
        let end = out.len();
        let slot = slots + 8 * at;
        for (offset, word) in [(0, start), (4, end)] {
            let word = u32::try_from(word).unwrap_or(u32::MAX).to_le_bytes();
            if let Some(held) = out.get_mut(slot + offset..slot + offset + 4) {
                held.copy_from_slice(&word);
            }
        }
    }

    pub(crate) fn unset(out: &[u8], slots: usize, at: usize) -> bool {
        out.get(slots + 8 * at + 4..slots + 8 * at + 8) == Some(&[0; 4])
    }
}

fn stored_time(value: &[u8]) -> Result<f64, StorageError> {
    value
        .first_chunk()
        .map(|word| f64::from_bits(u64::from_be_bytes(*word)))
        .ok_or_else(|| decoded("a creation time"))
}

pub(crate) struct Stored {
    pub(crate) id: String,
    pub(crate) doc: Doc,
    pub(crate) key: Vec<u8>,
}

pub(crate) struct Documents<'k, 't> {
    keys: &'k mut Keys<'t>,
    layout: &'k Layout,
    table: &'k str,
    identity: &'k str,
    prefix: Option<Key>,
    rows: Option<Rows>,
}

impl Drop for Documents<'_, '_> {
    fn drop(&mut self) {
        if let Some(prefix) = self.prefix.take() {
            self.keys.done(prefix.into());
        }
        if let Some(rows) = self.rows.take() {
            self.keys.rows_write(rows);
        }
    }
}

pub(crate) fn filtered(key: &[u8]) -> bool {
    let ranged = || -> Result<bool, StorageError> {
        let mut fields = Fields::new(key, 1);
        for _ in 0..3 {
            fields.ordinal()?;
        }
        Ok(match fields.tag()? {
            ORDER | INDEX => true,
            SEARCH => {
                fields.ordinal()?;
                matches!(
                    fields.tag()?,
                    super::search::POSTINGS | super::search::FILTERS
                )
            }
            _ => false,
        })
    };
    key.first() != Some(&DOCUMENTS) || !ranged().unwrap_or(false)
}

fn generation_key(generation: i64) -> Key {
    Key::new(DOCUMENTS).ordinal(generation.cast_unsigned())
}

#[cfg(feature = "counters")]
pub fn keyed(n: u32, out: &mut String) -> u32 {
    let mut kept = 0;
    for at in 0..n {
        let mut internal = [0; 16];
        internal[..4].copy_from_slice(&at.to_le_bytes());
        let hosted = Hosted {
            table: 10_001 + at % 7,
            internal,
        };
        out.clear();
        hosted.push(out);
        kept += u32::from(Hosted::decode(out) == Some(hosted));
        let key = id_field(
            generation_key(1).tag(ROWS).ordinal(3).ordinal(5),
            "notes",
            out,
        );
        std::hint::black_box(key.ordinal(2));
    }
    kept
}

impl<'t> Keys<'t> {
    pub(crate) fn documents_watermark(
        &mut self,
        table: &str,
        identity: &str,
    ) -> Result<Option<f64>, StorageError> {
        let (Some(table), Some(identity)) = (
            self.name(Kind::Table, table)?,
            self.name(Kind::Identity, identity)?,
        ) else {
            return Ok(None);
        };
        let order = generation_key(self.generation)
            .ordinal(table)
            .ordinal(identity)
            .tag(ORDER);
        let last = self.scan(
            Bound::Included(order.as_bytes()),
            Bound::Excluded(&order.end()),
            lsm::Order::Desc,
            1,
        )?;
        last.first()
            .map(|(key, _)| read_time(&mut Fields::new(key, order.as_bytes().len())))
            .transpose()
    }

    pub(crate) fn documents_clear(
        &mut self,
        table: &str,
        identity: &str,
    ) -> Result<(), StorageError> {
        if let (Some(ordinal), Some(owner)) = (
            self.name(Kind::Table, table)?,
            self.name(Kind::Identity, identity)?,
        ) {
            let prefix = generation_key(self.generation)
                .ordinal(ordinal)
                .ordinal(owner);
            self.delete_range(prefix.as_bytes(), prefix.end());
        }
        self.rows_count_clear(identity, table)
    }

    pub(crate) fn documents<'k>(
        &'k mut self,
        table: &'k str,
        identity: &'k str,
        layout: &'k Layout,
    ) -> Documents<'k, 't> {
        Documents {
            keys: self,
            layout,
            table,
            identity,
            prefix: None,
            rows: None,
        }
    }

    pub(crate) fn documents_drop_generation(&mut self, generation: i64) {
        let prefix = generation_key(generation);
        self.delete_range(prefix.as_bytes(), prefix.end());
    }

    /// docs/spec/storage/layout.md, Documents
    pub(crate) fn documents_rows(
        &mut self,
        generation: i64,
        table: &str,
        after: Option<&[u8]>,
        bytes: usize,
        codec: &Data,
    ) -> Result<Option<(String, Vec<Stored>)>, StorageError> {
        let table_name = table;
        let Some(ordinal) = self.name(Kind::Table, table)? else {
            return Ok(None);
        };
        let table = generation_key(generation).ordinal(ordinal);
        let width = table.as_bytes().len();
        let identity = |key: &[u8]| Fields::new(key, width).ordinal();
        let mut seek = table.as_bytes().to_vec();
        if let Some(after) = after {
            let held = identity(after)?;
            let partition = table.clone().ordinal(held);
            let found = self.stored_rows(
                &partition,
                (table_name, codec),
                Bound::Excluded(after),
                bytes,
            )?;
            if !found.is_empty() {
                return Ok(Some((self.named(Kind::Identity, held)?, found)));
            }
            seek = partition.end();
        }
        loop {
            let Some((first, _)) = self
                .scan(
                    Bound::Included(&seek),
                    Bound::Excluded(&table.end()),
                    lsm::Order::Asc,
                    1,
                )?
                .into_iter()
                .next()
            else {
                return Ok(None);
            };
            let held = identity(&first)?;
            let partition = table.clone().ordinal(held);
            let start = partition.clone().tag(ROWS).into_bytes();
            let found = self.stored_rows(
                &partition,
                (table_name, codec),
                Bound::Included(&start),
                bytes,
            )?;
            if !found.is_empty() {
                return Ok(Some((self.named(Kind::Identity, held)?, found)));
            }
            seek = partition.end();
        }
    }

    fn stored_rows(
        &mut self,
        partition: &Key,
        (table, codec): (&str, &Data),
        lower: Bound<&[u8]>,
        bytes: usize,
    ) -> Result<Vec<Stored>, StorageError> {
        let rows = partition.clone().tag(ROWS);
        let width = rows.as_bytes().len();
        let end = rows.end();
        let mut out = Vec::new();
        let mut held = 0usize;
        if bytes == 0 {
            return Ok(out);
        }
        self.visit_read((lower, Bound::Excluded(&end)), &mut |key, value| {
            out.push(Stored {
                id: read_id(&mut Fields::new(key, width), table)?,
                doc: Doc::decode(value, codec)?,
                key: key.to_vec(),
            });
            held = held.saturating_add(key.len() + value.len());
            Ok(if held >= bytes {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            })
        })?;
        Ok(out)
    }
}

impl Documents<'_, '_> {
    #[cfg(feature = "counters")]
    pub(crate) fn space(tag: u8) -> String {
        match tag {
            ROWS => "Documents rows",
            ORDER => "Documents order",
            INDEX => "Documents index",
            SEARCH => "Documents search",
            _ => "Documents ?",
        }
        .to_owned()
    }

    fn partition(&mut self, create: bool) -> Result<Option<Key>, StorageError> {
        if let Some(prefix) = &self.prefix {
            return Ok(Some(self.keys.copy(prefix)));
        }
        let (table, identity) = if create {
            (
                self.keys.ordinal(Kind::Table, self.table)?,
                self.keys.ordinal(Kind::Identity, self.identity)?,
            )
        } else {
            let (Some(table), Some(identity)) = (
                self.keys.name(Kind::Table, self.table)?,
                self.keys.name(Kind::Identity, self.identity)?,
            ) else {
                return Ok(None);
            };
            (table, identity)
        };
        let prefix = Key::within(self.keys.spare_take(), DOCUMENTS)
            .ordinal(self.keys.generation.cast_unsigned())
            .ordinal(table)
            .ordinal(identity);
        let copy = self.keys.copy(&prefix);
        self.prefix = Some(prefix);
        Ok(Some(copy))
    }

    fn row_key(&self, prefix: &Key, id: &str) -> Key {
        id_field(self.keys.copy(prefix).tag(ROWS), self.table, id)
    }

    /// docs/spec/storage/ids.md, Decoded
    fn spelled<'k>(prefix: &Key, row: &'k Key) -> &'k [u8] {
        row.as_bytes()
            .get(prefix.as_bytes().len() + 1..)
            .unwrap_or_default()
    }

    fn order_key(&self, prefix: &Key, creation_time: f64, id: &[u8]) -> Key {
        self.keys
            .copy(prefix)
            .tag(ORDER)
            .fixed(&time(creation_time))
            .fixed(id)
    }

    fn index_prefix(
        &mut self,
        prefix: &Key,
        index: &Index,
        create: bool,
    ) -> Result<Option<Key>, StorageError> {
        let mut bytes = self.keys.spare_take();
        bytes.clear();
        let mut name = String::from_utf8(bytes).unwrap_or_default();
        name.push_str(self.table);
        name.push('\0');
        name.push_str(&index.name);
        let ordinal = if create {
            self.keys.ordinal(Kind::Index, &name).map(Some)
        } else {
            self.keys.name(Kind::Index, &name)
        };
        self.keys.spare_keep(name.into_bytes());
        Ok(ordinal?.map(|ordinal| self.keys.copy(prefix).tag(INDEX).ordinal(ordinal)))
    }

    fn index_key(base: Key, index: &Index, id: &[u8], doc: &Doc) -> Key {
        let mut key = base;
        for source in &index.columns {
            key = match source {
                Source::CreationTime => key.fixed(&time(doc.creation_time())),
                Source::Id => key.fixed(id),
                Source::Column(at) => key.bytes(doc.col(*at)),
            };
        }
        key
    }

    fn fetch(&mut self, prefix: &Key, id: &str) -> Result<Option<Doc>, StorageError> {
        let key = self.row_key(prefix, id);
        let codec = &self.layout.data;
        let mut doc = None;
        self.keys.read_with(key, &mut |value| {
            doc = Some(Doc::decode(value, codec));
        })?;
        doc.transpose()
    }

    #[expect(
        clippy::option_option,
        reason = "a row that holds the bytes and one that holds nothing differ"
    )]
    /// docs/spec/search/cost.yaml, Write
    fn fetch_keys(
        &mut self,
        key: &Key,
        unless: Option<&Doc>,
        held_by: (&mut Vec<bool>, &mut Held, &mut Was),
    ) -> Result<Option<Option<Doc>>, StorageError> {
        let layout = self.layout;
        let (kept, terms, was) = held_by;
        let mut held = None;
        self.keys.read_with(key, &mut |value| {
            held = Some(layout.compared(value, unless, (&mut *kept, &mut *terms, &mut *was)));
        })?;
        match held {
            Some(read) => read.map(|doc| doc.map(Some)),
            None => Ok(Some(None)),
        }
    }

    pub(crate) fn read(&mut self, id: &str) -> Result<Option<Doc>, StorageError> {
        match self.partition(false)? {
            Some(prefix) => self.fetch(&prefix, id),
            None => Ok(None),
        }
    }

    pub(crate) fn visit(
        &mut self,
        ids: &mut dyn Iterator<Item = &str>,
        found: &mut Visitor<'_>,
    ) -> Result<(), StorageError> {
        let Some(prefix) = self.partition(false)? else {
            return Ok(());
        };
        let codec = &self.layout.data;
        let mut key = prefix.tag(ROWS);
        let width = key.as_bytes().len();
        for id in ids {
            key = id_field(key, self.table, id);
            let mut visited = Ok(());
            self.keys.read_with(&key, &mut |value| {
                visited =
                    stored_time(value).and_then(|time| found(id, time, codec.split(value)?.1));
            })?;
            visited?;
            key.truncate(width);
        }
        Ok(())
    }

    /// docs/spec/storage/end.md, Corrupt
    #[cfg(feature = "counters")]
    pub(crate) fn remake(
        &mut self,
        id: &str,
        edit: &mut dyn FnMut(Option<Vec<u8>>) -> Option<Vec<u8>>,
    ) -> Result<(), StorageError> {
        let prefix = self
            .partition(true)?
            .ok_or_else(|| decoded("a partition"))?;
        let row = self.row_key(&prefix, id);
        self.keys.done(prefix.into());
        let mut held = None;
        self.keys
            .read_with(row.clone(), &mut |value| held = Some(value.to_vec()))?;
        match edit(held) {
            Some(value) => self.keys.write(row, value),
            None => self.keys.delete(row),
        }
        Ok(())
    }

    pub(crate) fn has(&mut self, id: &str) -> Result<bool, StorageError> {
        let Some(prefix) = self.partition(false)? else {
            return Ok(false);
        };
        let key = self.row_key(&prefix, id);
        self.keys.done(prefix.into());
        self.keys.read_with(key, &mut |_| {})
    }

    /// docs/spec/storage/layout.md, Documents
    pub(crate) fn write(
        &mut self,
        _: &Token,
        id: &str,
        doc: Doc,
        insert: bool,
    ) -> Result<(), StorageError> {
        let prefix = self
            .partition(true)?
            .ok_or_else(|| decoded("a partition"))?;
        let row = self.row_key(&prefix, id);
        let spelled = Self::spelled(&prefix, &row);
        let mut kept = Vec::new();
        let mut terms = Vec::new();
        let mut was = Vec::new();
        let old = if insert {
            None
        } else {
            // docs/spec/storage/layout.md, Documents
            let Some(old) = self.fetch_keys(&row, Some(&doc), (&mut kept, &mut terms, &mut was))?
            else {
                self.keys.done(row.into());
                self.keys.done(prefix.into());
                return Ok(());
            };
            old
        };
        for index in &self.layout.indexes {
            let base = self
                .index_prefix(&prefix, index, true)?
                .ok_or_else(|| decoded("an index"))?;
            let stale = old
                .as_ref()
                .map(|old| Self::index_key(self.keys.copy(&base), index, spelled, old));
            let entry = Self::index_key(base, index, spelled, &doc);
            match stale {
                Some(stale) if stale == entry => {
                    self.keys.done(stale.into());
                    self.keys.done(entry.into());
                    continue;
                }
                Some(stale) => self.keys.delete(stale),
                None => {}
            }
            self.keys.write(entry, Vec::new());
        }
        let creation_time = doc.creation_time();
        match old.as_ref().map(Doc::creation_time) {
            Some(held) if held.to_bits() == creation_time.to_bits() => {}
            Some(held) => {
                let stale = self.order_key(&prefix, held, spelled);
                self.keys.delete(stale);
                self.write_order(&prefix, spelled, creation_time);
            }
            None => self.write_order(&prefix, spelled, creation_time),
        }
        let number = if let Some(old) = &old {
            old.number
        } else {
            let number = self.rows_add(1)?;
            self.layout.data.numbered().then_some(number)
        };
        let written = Written {
            number,
            doc: Some(&doc),
            terms: &terms,
            kept: &kept,
            was: &was,
            insert,
        };
        self.search_write(&prefix, id, &written)?;
        self.vector_write(&prefix, id, &written)?;
        self.keys.write(row, doc.into_row(number));
        self.keys.done(prefix.into());
        Ok(())
    }

    fn write_order(&mut self, prefix: &Key, id: &[u8], creation_time: f64) {
        let key = self.order_key(prefix, creation_time, id);
        self.keys.write(key, Vec::new());
    }

    pub(crate) fn update_data(
        &mut self,
        _: &Token,
        id: &str,
        mut doc: Doc,
        held: &Doc,
    ) -> Result<bool, StorageError> {
        let Some(prefix) = self.partition(false)? else {
            return Ok(false);
        };
        if held.data() == doc.data() {
            return Ok(true);
        }
        let time = held.value().get(..8).unwrap_or_default();
        if let Some(into) = doc.bytes.get_mut(..8) {
            into.copy_from_slice(time);
        }
        let kept = self.layout.kept(&doc, time, held.data())?;
        let terms = self.layout.held(held.creation_time(), held.data(), &kept)?;
        let was = self.layout.was(held.data())?;
        let written = Written {
            number: held.number,
            doc: Some(&doc),
            terms: &terms,
            kept: &kept,
            was: &was,
            insert: false,
        };
        self.search_write(&prefix, id, &written)?;
        self.vector_write(&prefix, id, &written)?;
        let row = self.row_key(&prefix, id);
        self.keys.write(row, doc.into_row(held.number));
        Ok(true)
    }

    pub(crate) fn delete(&mut self, _: &Token, id: &str) -> Result<bool, StorageError> {
        let Some(prefix) = self.partition(false)? else {
            return Ok(false);
        };
        let row = self.row_key(&prefix, id);
        let mut terms = Vec::new();
        let mut was = Vec::new();
        let Some(old) = self
            .fetch_keys(&row, None, (&mut Vec::new(), &mut terms, &mut was))?
            .flatten()
        else {
            return Ok(false);
        };
        let spelled = Self::spelled(&prefix, &row);
        for index in &self.layout.indexes {
            if let Some(base) = self.index_prefix(&prefix, index, false)? {
                let entry = Self::index_key(base, index, spelled, &old);
                self.keys.delete(entry);
            }
        }
        let written = Written {
            number: old.number,
            doc: None,
            terms: &terms,
            kept: &[],
            was: &was,
            insert: false,
        };
        self.search_write(&prefix, id, &written)?;
        self.vector_write(&prefix, id, &written)?;
        let order = self.order_key(&prefix, old.creation_time(), spelled);
        self.keys.delete(order);
        self.keys.delete(row);
        self.keys.done(prefix.into());
        self.rows_add(-1)?;
        Ok(true)
    }

    fn rows_add(&mut self, delta: i64) -> Result<u64, StorageError> {
        let rows = match &mut self.rows {
            Some(rows) => rows,
            rows @ None => rows.insert(self.keys.rows_read(self.identity, self.table)?),
        };
        Ok(rows.add(delta))
    }

    pub(crate) fn count(&mut self) -> Result<usize, StorageError> {
        match &self.rows {
            Some(rows) => Ok(rows.held()),
            None => self.keys.rows_count(self.identity, self.table),
        }
    }

    pub(crate) fn scan(
        &mut self,
        scan: &Scan,
        bodies: usize,
        visit: &mut Bodies<'_>,
    ) -> Result<Found, StorageError> {
        let Some(prefix) = self.partition(false)? else {
            return Ok(Found::default());
        };
        let columns = self.layout.columns(scan.path);
        let base = match scan.path {
            Path::Rows => prefix.clone().tag(ORDER),
            Path::Ids => prefix.clone().tag(ROWS),
            Path::Index(at) => {
                let index = &self.layout.indexes[at];
                match self.index_prefix(&prefix, index, false)? {
                    Some(base) => base,
                    None => return Ok(Found::default()),
                }
            }
        };
        let (lower, upper) = range(&base, self.table, &columns, scan);
        let until = scan
            .until
            .as_ref()
            .map(|until| fold(&base, self.table, &columns, until, scan.path).into_bytes())
            .filter(|until| {
                let far = if scan.descending { &lower } else { &upper };
                match far {
                    Bound::Unbounded => true,
                    Bound::Included(far) | Bound::Excluded(far) => {
                        until != far && (until < far) != scan.descending
                    }
                }
            });
        let order = if scan.descending {
            lsm::Order::Desc
        } else {
            lsm::Order::Asc
        };
        let skip = base.as_bytes().len();
        let (table, path, codec) = (self.table, scan.path, &self.layout.data);
        let mut out = Found::new(&columns);
        let mut failed = None;
        let mut spent = 0usize;
        let visited = std::cell::Cell::new(0usize);
        let cut = std::cell::Cell::new(false);
        let mut each = |key: &[u8], value: &[u8]| {
            visited.set(visited.get() + 1);
            let on = out.hit(key, value, skip, table, path).and_then(|_| {
                if path != Path::Ids || out.read >= bodies {
                    return Ok(true);
                }
                if spent >= scan.budget {
                    return Ok(false);
                }
                let index = out.hits.len() - 1;
                let on = codec.split(value).and_then(|(_, data)| {
                    spent = spent.saturating_add(8 + data.len());
                    visit(&out, index, data)
                });
                out.read += 1;
                on
            });
            match on {
                Ok(true) => ControlFlow::Continue(()),
                Ok(false) => {
                    cut.set(true);
                    ControlFlow::Break(())
                }
                Err(error) => {
                    failed = Some(error);
                    cut.set(true);
                    ControlFlow::Break(())
                }
            }
        };
        match &until {
            None => self.keys.visit(
                as_slice(&lower),
                as_slice(&upper),
                order,
                scan.limit,
                &mut each,
            )?,
            Some(until) => {
                let (to, past) =
                    split((as_slice(&lower), as_slice(&upper)), until, scan.descending);
                self.keys.visit(to.0, to.1, order, scan.limit, &mut each)?;
                if !cut.get() && visited.get() < scan.limit {
                    self.keys.visit(past.0, past.1, order, 1, &mut each)?;
                }
            }
        }
        if let Some(error) = failed {
            return Err(error);
        }
        if path != Path::Ids {
            self.page_bodies(&prefix, &mut out, bodies, scan.budget, visit)?;
        }
        Ok(out)
    }

    /// docs/spec/queries/pagination.yaml, Budget
    fn page_bodies(
        &mut self,
        prefix: &Key,
        out: &mut Found,
        bodies: usize,
        budget: usize,
        visit: &mut Bodies<'_>,
    ) -> Result<(), StorageError> {
        let read = bodies.min(out.hits.len());
        let (bytes, ends) = self.row_keys(prefix, out, read);
        let keys = spans(&bytes, &ends);
        let (mut width, mut spent, mut going) = (1, 0usize, true);
        while going && out.read < read && spent < budget {
            let end = out.read.saturating_add(width).min(read);
            let (bytes, on) = self.bodies(out, &keys, end, visit)?;
            spent = spent.saturating_add(bytes);
            going = on;
            width = width.saturating_mul(2);
        }
        if out.read < read {
            out.hits.truncate(out.read + 1);
        }
        Ok(())
    }

    fn search_base(
        &mut self,
        prefix: &Key,
        index: &super::search::Layout,
        create: bool,
    ) -> Result<Option<Key>, StorageError> {
        let mut name = String::with_capacity(self.table.len() + 2 + index.name.len());
        name.push_str(self.table);
        name.push('\0');
        name.push_str(&index.name);
        let ordinal = if create {
            Some(self.keys.ordinal(Kind::Index, &name)?)
        } else {
            self.keys.name(Kind::Index, &name)?
        };
        Ok(ordinal.map(|ordinal| prefix.clone().tag(SEARCH).ordinal(ordinal)))
    }

    /// docs/spec/search/cost.yaml, Write, Retokenize
    fn search_write(
        &mut self,
        prefix: &Key,
        id: &str,
        written: &Written<'_>,
    ) -> Result<(), StorageError> {
        let layout = self.layout;
        if layout.search.is_empty() {
            return Ok(());
        }
        let doc = written.doc;
        let number = written
            .number
            .ok_or_else(|| decoded("a searched row's number"))?;
        let row = (number, id);
        let fields = doc.map(|doc| layout.data.entries(doc.data())).transpose()?;
        for (at, index) in layout.search.iter().enumerate() {
            if written.kept.get(at).copied().unwrap_or(false) {
                continue;
            }
            let Some(base) = self.search_base(prefix, index, doc.is_some())? else {
                continue;
            };
            let stored = if written.insert {
                None
            } else {
                super::search::Search::new(self.keys, base.clone(), self.table, self.identity)
                    .head(number)?
            };
            let entry = doc
                .zip(fields.clone())
                .map(|(doc, mut fields)| index.entry(&mut fields, doc.creation_time()))
                .transpose()?;
            let mut search = super::search::Search::new(self.keys, base, self.table, self.identity);
            let before = written
                .terms
                .get(at)
                .and_then(Option::as_deref)
                .unwrap_or_default();
            search.write(row, stored.as_ref(), before, entry.as_ref())?;
        }
        Ok(())
    }

    fn vector_base(
        &mut self,
        prefix: &Key,
        name: &str,
        create: bool,
    ) -> Result<Option<Key>, StorageError> {
        let mut named = String::with_capacity(self.table.len() + 1 + name.len());
        named.push_str(self.table);
        named.push('\0');
        named.push_str(name);
        let ordinal = if create {
            Some(self.keys.ordinal(Kind::Index, &named)?)
        } else {
            self.keys.name(Kind::Index, &named)?
        };
        Ok(ordinal.map(|ordinal| prefix.clone().tag(VECTOR).ordinal(ordinal)))
    }

    /// docs/spec/search/cost.yaml, Write; docs/spec/storage/layout.md, Vectors
    fn vector_write(
        &mut self,
        prefix: &Key,
        id: &str,
        written: &Written<'_>,
    ) -> Result<(), StorageError> {
        let layout = self.layout;
        if layout.vector.is_empty() {
            return Ok(());
        }
        let number = written
            .number
            .ok_or_else(|| decoded("a vector row's number"))?;
        let fields = written
            .doc
            .map(|doc| layout.data.entries(doc.data()))
            .transpose()?;
        for (at, index) in layout.vector.iter().enumerate() {
            let now = fields
                .clone()
                .map(|mut fields| index.entry(&mut fields))
                .transpose()?
                .flatten();
            let was = written.was.get(at).and_then(Option::as_ref);
            if was.is_none() && now.is_none() {
                continue;
            }
            let Some(base) = self.vector_base(prefix, &index.name, now.is_some())? else {
                continue;
            };
            super::vector::Vectors::new(self.keys, base, self.table, index.dimensions).write(
                (number, id),
                was,
                now.as_ref(),
            )?;
        }
        Ok(())
    }

    /// docs/spec/search/cost.yaml, Search
    pub(crate) fn vectors(
        &mut self,
        name: &str,
        work: &mut Searched<'_>,
    ) -> Result<(), StorageError> {
        let layout = self.layout;
        let Some(index) = layout.vector.iter().find(|index| index.name == name) else {
            return Err(StorageError::Unsatisfiable(format!(
                "unknown vector index {name} on {}",
                self.table
            )));
        };
        let base = match self.partition(false)? {
            Some(prefix) => self.vector_base(&prefix, name, false)?,
            None => None,
        };
        match base {
            Some(base) => work(
                index,
                Some(&mut super::vector::Vectors::new(
                    self.keys,
                    base,
                    self.table,
                    index.dimensions,
                )),
            ),
            None => work(index, None),
        }
    }

    /// docs/spec/search/vector.yaml, Score
    pub(crate) fn vector_of(
        &mut self,
        index: &super::vector::Layout,
        id: &str,
    ) -> Result<Option<Vec<f32>>, StorageError> {
        let layout = self.layout;
        let Some(prefix) = self.partition(false)? else {
            return Ok(None);
        };
        let key = self.row_key(&prefix, id);
        let mut held = Ok(None);
        self.keys.read_with(key, &mut |value| {
            held = layout
                .data
                .split(value)
                .and_then(|(_, data)| index.normalized(&mut layout.data.entries(data)?));
        })?;
        self.keys.done(prefix.into());
        held
    }

    pub(crate) fn indexed(
        &mut self,
        name: &str,
        id: &str,
    ) -> Result<Option<Indexed>, StorageError> {
        let layout = self.layout;
        let Some(index) = layout.search.iter().find(|index| index.name == name) else {
            return Ok(None);
        };
        let Some(prefix) = self.partition(false)? else {
            return Ok(None);
        };
        let key = self.row_key(&prefix, id);
        let mut indexed = Ok(None);
        self.keys.read_with(key, &mut |value| {
            indexed = layout.data.split(value).and_then(|(number, data)| {
                let mut fields = layout.data.entries(data)?;
                let terms = index.entry(&mut fields, stored_time(value)?)?.terms;
                Ok(number.map(|number| (number, terms)))
            });
        })?;
        indexed
    }

    pub(crate) fn search(
        &mut self,
        name: &str,
        work: &mut dyn FnMut(
            Option<&mut super::search::Search<'_, '_>>,
        ) -> Result<(), StorageError>,
    ) -> Result<(), StorageError> {
        let layout = self.layout;
        let Some(index) = layout.search.iter().find(|index| index.name == name) else {
            return Err(StorageError::Unsatisfiable(format!(
                "unknown search index {name} on {}",
                self.table
            )));
        };
        let base = match self.partition(false)? {
            Some(prefix) => self.search_base(&prefix, index, false)?,
            None => None,
        };
        match base {
            Some(base) => work(Some(&mut super::search::Search::new(
                self.keys,
                base,
                self.table,
                self.identity,
            ))),
            None => work(None),
        }
    }

    pub(crate) fn found(
        &mut self,
        found: &[(String, f64)],
        visit: &mut Bodies<'_>,
    ) -> Result<Found, StorageError> {
        let Some(prefix) = self.partition(false)? else {
            return Err(StorageError::Invariant(
                "a search result names a missing partition".to_owned(),
            ));
        };
        let mut out = Found::new(&[Column::Time, Column::Id]);
        for (id, creation_time) in found {
            let key = id_field(Key::default().fixed(&time(*creation_time)), self.table, id);
            let start = out.ids.len();
            out.ids.push_str(id);
            out.keep(&[key.as_bytes()], *creation_time, start);
        }
        let (bytes, ends) = self.row_keys(&prefix, &out, found.len());
        self.bodies(&mut out, &spans(&bytes, &ends), found.len(), visit)?;
        Ok(out)
    }

    fn row_keys(&self, prefix: &Key, found: &Found, end: usize) -> (Vec<u8>, Vec<usize>) {
        let hits = found.hits.get(..end).unwrap_or_default();
        let mut key = prefix.clone().tag(ROWS);
        let width = key.as_bytes().len();
        let mut bytes = Vec::with_capacity(hits.len() * (width + 20));
        let mut ends = Vec::with_capacity(hits.len());
        for hit in hits {
            key = id_field(key, self.table, found.id(hit));
            bytes.extend_from_slice(key.as_bytes());
            ends.push(bytes.len());
            key.truncate(width);
        }
        (bytes, ends)
    }

    fn bodies(
        &mut self,
        found: &mut Found,
        keys: &[&[u8]],
        end: usize,
        visit: &mut Bodies<'_>,
    ) -> Result<(usize, bool), StorageError> {
        let start = found.read;
        let held: &Found = found;
        let out = held.hits.get(start..end).unwrap_or_default();
        if out.is_empty() {
            return Ok((0, true));
        }
        let keys = keys.get(start..end).unwrap_or_default();
        let codec = &self.layout.data;
        let (mut failed, mut read, mut next, mut going) = (None, 0usize, 0usize, true);
        self.keys.read_many(keys, &mut |at, value| {
            if failed.is_some() || !going {
                return;
            }
            if at != next {
                failed = Some(missing(held.id(&out[next])));
                return;
            }
            next += 1;
            match codec.split(value).and_then(|(_, data)| {
                read = read.saturating_add(8 + data.len());
                visit(held, start + at, data)
            }) {
                Ok(on) => going = on,
                Err(error) => failed = Some(error),
            }
        })?;
        if let Some(error) = failed {
            return Err(error);
        }
        if going && next < out.len() {
            return Err(missing(held.id(&out[next])));
        }
        found.read = start + next;
        Ok((read, going))
    }
}

fn spans<'b>(bytes: &'b [u8], ends: &[usize]) -> Vec<&'b [u8]> {
    ends.iter()
        .scan(0, |start, &end| {
            let key = &bytes[*start..end];
            *start = end;
            Some(key)
        })
        .collect()
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn missing(id: &str) -> StorageError {
    StorageError::corrupt(
        "an index entry",
        format!("an index entry names a missing document {id}"),
    )
}

fn width(path: Path, columns: usize) -> usize {
    match path {
        Path::Ids => 1,
        _ => columns,
    }
}

fn range(
    base: &Key,
    table: &str,
    columns: &[Column],
    scan: &Scan,
) -> (Bound<Vec<u8>>, Bound<Vec<u8>>) {
    let at = |values: &[ColValue]| {
        values
            .iter()
            .zip(columns)
            .fold(base.clone(), |key, (value, physical)| {
                column(key, table, physical, value)
            })
    };
    let equal = at(&scan.equal);
    let mut lower = Bound::Included(equal.as_bytes().to_vec());
    let mut upper = Bound::Excluded(past(
        &equal,
        scan.equal
            .len()
            .checked_sub(1)
            .and_then(|last| columns.get(last)),
    ));
    let edge = |value: &ColValue| {
        let mut values = scan.equal.clone();
        values.push(value.clone());
        at(&values)
    };
    let ranged = columns.get(scan.equal.len());
    if let Some((value, inclusive)) = &scan.lower {
        let key = edge(value);
        lower = Bound::Included(if *inclusive {
            key.into_bytes()
        } else {
            past(&key, ranged)
        });
    }
    if let Some((value, inclusive)) = &scan.upper {
        let key = edge(value);
        upper = Bound::Excluded(if *inclusive {
            past(&key, ranged)
        } else {
            key.into_bytes()
        });
    }
    if let Some(after) = &scan.after {
        let key = fold(base, table, columns, after, scan.path).into_bytes();
        if scan.descending {
            upper = Bound::Excluded(key);
        } else {
            lower = Bound::Excluded(key);
        }
    }
    (lower, upper)
}

fn fold(base: &Key, table: &str, columns: &[Column], values: &[ColValue], path: Path) -> Key {
    values
        .get(..width(path, columns.len()))
        .unwrap_or(values)
        .iter()
        .zip(columns)
        .fold(base.clone(), |key, (value, physical)| {
            column(key, table, physical, value)
        })
}

/// docs/spec/storage/layout.md, Keys
fn past(key: &Key, last: Option<&Column>) -> Vec<u8> {
    match last {
        Some(Column::Value(_)) => {
            let mut out = key.as_bytes().to_vec();
            out.push(0xFF);
            out
        }
        _ => key.end(),
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn decoded(what: &'static str) -> StorageError {
    StorageError::corrupt(what, "another order key".to_owned())
}

fn as_slice(bound: &Bound<Vec<u8>>) -> Bound<&[u8]> {
    match bound {
        Bound::Included(key) => Bound::Included(key.as_slice()),
        Bound::Excluded(key) => Bound::Excluded(key.as_slice()),
        Bound::Unbounded => Bound::Unbounded,
    }
}
