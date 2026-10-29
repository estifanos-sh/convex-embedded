//! A table's documents, per generation and identity, in three keyspaces under one prefix
//! `[DOCUMENTS][generation][table][identity]`, each a [`Key::ordinal`] (the table and identity by
//! the ordinals [`super::names`] assigns them):
//!
//! - rows, by id: `[ROWS][id]` → the creation time's `f64` bits, then, in a table a search index
//!   reads, the row's number as a varint (the number its search keys name it by, taken at insert
//!   beside the table's row count, [`super::counts`]), then the document's data, so a point read
//!   is one read;
//! - the default order: `[ORDER][creation time][id]` → empty, so reading a table in creation
//!   order is one scan of the entries and a read of each row;
//! - index entries: `[INDEX][index][column…]` → empty, the index by its ordinal and the columns
//!   being its physical ones, which end with the creation time and id, so an entry names its row.
//!
//! A creation time is its real's eight order-key bytes. An id the runtime minted for the table
//! ([`value::Minted`]) is its sixteen bytes after a tag, a deployment's id its table number and
//! sixteen bytes after another, and any other id its text after a third. A declared column is its value's order key (`ColValue::write_key_in`) as a byte field, so
//! keys order as the values do; in a column the schema types as ids of one table, an id that
//! table's runtime minted is its sixteen bytes there too, and any other text sorts among them as
//! its text does. The row keeps no copy of its index keys or search terms: an update or delete
//! derives the old ones from the stored data, so an entry the write leaves unchanged is not
//! rewritten. A search index over a collaborative text holds the terms of the field's rendered
//! text ([`Texts`]), which the row does not carry.

use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::ops::{Bound, ControlFlow};
use std::sync::Arc;

use super::hosted::Hosted;
use super::key::{Fields, Key};
use super::names::Kind;
use super::Keys;
use crate::data::Data;
use crate::error::StorageError;

/// The rendered text of the searched collaborative text `field` of row `id` (called with the
/// keys, the id and the field), which a search index over it holds the terms of; `None` while
/// the store holds no such field.
pub(crate) type Texts<'a> =
    dyn FnMut(&Keys<'_>, &str, &str) -> Result<Option<String>, StorageError> + 'a;

/// The terms each search index held of a row, as its stored bytes give them: `None` for an index
/// whose terms follow a collaborative text, or that the write leaves as it stands.
type Held = Vec<Option<Vec<(String, u32)>>>;

/// A stored row's number and the terms a search index holds of it.
pub(crate) type Indexed = (u64, Vec<(String, u32)>);
use crate::types::{ColValue, TableDef};

pub(crate) const DOCUMENTS: u8 = 0x10;
const ROWS: u8 = 0;
const ORDER: u8 = 1;
const INDEX: u8 = 2;
const SEARCH: u8 = 3;

const CREATION_TIME: &str = "creation_time_ms";
const ID: &str = "id";

/// An id minted for its own table, as sixteen bytes.
const MINTED: u8 = 1;
/// Any other id, as its text.
const NAMED: u8 = 2;
/// A deployment's id, as its table number and sixteen bytes.
const HOSTED: u8 = 3;

/// Where an index column's value comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    CreationTime,
    Id,
    /// A declared column, by position.
    Column(usize),
}

/// An index the documents keep entries for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Index {
    pub(crate) name: String,
    /// The physical columns: the declared keys, then the creation time and id.
    pub(crate) columns: Vec<Source>,
}

/// How a table's documents are kept: the indexes that hold entries. `by_id` is the rows' own
/// order and `by_creation_time` the default order, so neither holds entries.
#[derive(Clone, Debug)]
pub(crate) struct Layout {
    pub(crate) indexes: Vec<Index>,
    pub(crate) search: Vec<super::search::Layout>,
    /// How the table's rows are encoded.
    pub(crate) data: Data,
}

/// A stored document in one buffer: its creation time's eight bytes, then its data, and, for a
/// document a write or its index keys are read from, where each declared column's order key
/// starts and ends, four bytes each, then the keys; beside it, the number its row carries.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Doc {
    pub(crate) bytes: Vec<u8>,
    /// Where the creation time and data end and the columns begin.
    pub(crate) stored: usize,
    /// The row's number in its table, which a searched table's search keys name it by.
    pub(crate) number: Option<u64>,
}

/// What a read hands each document whose body it reads, in its hits' order, as it reads it: what
/// it has found, the hit's place among its hits, and the document's data without its creation
/// time. It answers whether to read on. A reader keeps no body: what it hands on is the only copy
/// it makes.
pub(crate) type Bodies<'b> = dyn FnMut(&Found, usize, &[u8]) -> Result<bool, StorageError> + 'b;

/// A column a path orders by and its hits' keys hold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Column {
    Time,
    Id,
    /// A declared column, with the table whose ids the schema types its values as, which its
    /// keys pack.
    Value(Option<Arc<str>>),
}

/// The documents a scan found, in its order, and how many of the first of them it read the bodies
/// of: the hit past the last body read tells there are more. The hits' keys and ids share one
/// buffer each, so a hit costs no allocation of its own.
#[derive(Debug, Default)]
pub(crate) struct Found {
    pub(crate) hits: Vec<Hit>,
    pub(crate) read: usize,
    /// The columns each hit's key holds, in order.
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

    /// The hit's key: its columns' fields as the store orders them, which [`fields`] spells for
    /// values.
    pub(crate) fn key(&self, hit: &Hit) -> &[u8] {
        self.keys.get(hit.key.0..hit.key.1).unwrap_or_default()
    }

    /// The hit's column values, read from its key.
    pub(crate) fn columns(&self, hit: &Hit) -> Result<Vec<ColValue>, StorageError> {
        let mut fields = Fields::new(self.key(hit), 0);
        self.columns
            .iter()
            .map(|column| match column {
                Column::Time => read_time(&mut fields).map(ColValue::Real),
                Column::Id => {
                    read_id(&mut fields, "")?;
                    Ok(ColValue::Text(self.id(hit).to_owned()))
                }
                Column::Value(ids) => ColValue::decode_key_in(&fields.bytes()?, ids.as_deref())
                    .ok_or_else(|| decoded("a document order key")),
            })
            .collect()
    }

    /// Writes the hit's columns into `out` as [`ColValue::encode_key`] encodes them, one entry
    /// each, reusing the entries it holds.
    pub(crate) fn write_keys(&self, hit: &Hit, out: &mut Vec<Vec<u8>>) -> Result<(), StorageError> {
        out.resize_with(self.columns.len(), Vec::new);
        let mut fields = Fields::new(self.key(hit), 0);
        for (column, key) in self.columns.iter().zip(out.iter_mut()) {
            key.clear();
            match column {
                Column::Time => ColValue::Real(read_time(&mut fields)?).write_key(key),
                Column::Id => {
                    read_id(&mut fields, "")?;
                    ColValue::write_text_in(key, self.id(hit).as_bytes(), None);
                }
                Column::Value(ids) => ColValue::decode_key_in(&fields.bytes()?, ids.as_deref())
                    .ok_or_else(|| decoded("a document order key"))?
                    .write_key(key),
            }
        }
        Ok(())
    }

    /// Keeps the document whose key's fields are `key`'s parts, created at `creation_time`, its id
    /// the text after `id` in the ids.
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

    /// Keeps the document an entry of `path` names, its key's fields after `skip` bytes.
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
            // An id's key holds no creation time: its hit's key holds it after the id, as the
            // path orders it.
            let creation_time = stored_time(value)?;
            return Ok(self.keep(&[fields, &time(creation_time)], creation_time, id));
        }
        let creation_time = creation_time.ok_or_else(|| decoded("a creation time"))?;
        Ok(self.keep(&[fields], creation_time, id))
    }
}

/// What a visit hands a row it finds: its id, creation time and data.
pub(crate) type Visitor<'f> = dyn FnMut(&str, f64, &[u8]) -> Result<(), StorageError> + 'f;

/// The key a document scan reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Path {
    /// The default order, in creation order: columns `(creation time, id)`.
    Rows,
    /// The rows, in id order: columns `(id)`.
    Ids,
    /// An index's entries, by its position in the layout.
    Index(usize),
}

/// One edge of a scan's range on the column after its equalities: the value, and whether keys
/// holding it are inside.
pub(crate) type Edge = Option<(ColValue, bool)>;

/// A bounded read of one table's documents.
#[derive(Clone, Debug)]
pub(crate) struct Scan {
    pub(crate) path: Path,
    /// Values of the path's leading columns, each an equality.
    pub(crate) equal: Vec<ColValue>,
    /// A range on the column after them.
    pub(crate) lower: Edge,
    pub(crate) upper: Edge,
    /// Resume strictly past this key, one value per column of the path.
    pub(crate) after: Option<Vec<ColValue>>,
    /// The key a pinned page ends at, as `after`: the scan reads to it and the one key past it,
    /// which tells the walk it stopped there, never the keys beyond.
    pub(crate) until: Option<Vec<ColValue>>,
    pub(crate) descending: bool,
    pub(crate) limit: usize,
    /// The bytes of documents a scan reads before it stops reading bodies: it reads at least one,
    /// and the hit past the last body it read tells there are more.
    pub(crate) budget: usize,
}

/// A hit of an `_id`-bounded scan by its key in creation order, ranked in the scan's direction.
struct Ranked {
    key: Vec<u8>,
    at: usize,
    descending: bool,
}

impl Ord for Ranked {
    fn cmp(&self, other: &Self) -> Ordering {
        let order = self.key.cmp(&other.key);
        if self.descending {
            order.reverse()
        } else {
            order
        }
    }
}

impl PartialOrd for Ranked {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Ranked {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

impl Eq for Ranked {}

/// How the key of `created` then `id` orders against `other`, without joining them.
type Bounds<'a> = (Bound<&'a [u8]>, Bound<&'a [u8]>);

/// The bounds up to and including `until` in scan order, and those past it.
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

fn cmp_created(created: &[u8], id: &[u8], other: &[u8]) -> Ordering {
    let head = other.get(..created.len()).unwrap_or(other);
    created
        .cmp(head)
        .then_with(|| id.cmp(other.get(created.len()..).unwrap_or_default()))
}

/// A row write as its search indexes take it: the row's number and the document written, or
/// `None` for a delete; the terms the stored row gave each index ([`Layout::held`]); which indexes
/// it leaves as they stand; and whether it inserts.
struct Written<'w> {
    number: Option<u64>,
    doc: Option<&'w Doc>,
    terms: &'w Held,
    kept: &'w [bool],
    insert: bool,
}

/// One document a scan found: its creation time, and where its key and its id lie in the scan's
/// [`Found`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Hit {
    pub(crate) creation_time: f64,
    key: (usize, usize),
    id: (usize, usize),
}

impl Layout {
    /// Which search indexes hold of a row written as `doc` what they hold of it stored with the
    /// creation time's eight bytes `time` and `data`: each whose creation time and the fields it
    /// reads stand as they were. Compared on the bytes, so nothing is tokenized or read.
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

    /// The terms each search index `kept` does not mark holds of the row stored created at `time`
    /// with `data`, derived by [`super::search::Layout::entry`], the function that indexed those
    /// bytes.
    fn held(&self, time: f64, data: &[u8], kept: &[bool]) -> Result<Held, StorageError> {
        if self.search.is_empty() {
            return Ok(Vec::new());
        }
        let fields = self.data.entries(data)?;
        Ok(self
            .search
            .iter()
            .enumerate()
            .map(|(at, index)| {
                (!index.merged && !kept.get(at).copied().unwrap_or(false))
                    .then(|| index.entry(&mut fields.clone(), time, None).terms)
            })
            .collect())
    }

    /// [`Documents::fetch_keys`] of the row stored as `value`.
    fn compared(
        &self,
        value: &[u8],
        unless: Option<&Doc>,
        kept: &mut Vec<bool>,
        terms: &mut Held,
    ) -> Result<Option<Doc>, StorageError> {
        let (_, data) = self.data.split(value)?;
        let (bytes, time) = (value.get(..8).unwrap_or_default(), stored_time(value)?);
        match unless {
            None => *terms = self.held(time, data, &[])?,
            Some(doc) if doc.value().get(..8) == Some(bytes) && doc.data() == data => {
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
                    merged: def.merge_fields.iter().any(|held| {
                        held.field == field && held.kind == crate::types::MergeFieldKind::Text
                    }),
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
        Self {
            indexes,
            search,
            data: Data::of(def, document),
        }
    }

    /// Whether an index with these keys orders exactly as the rows do.
    pub(crate) fn clustered(keys: &[String]) -> bool {
        matches!(keys, [key] if key == CREATION_TIME)
    }

    /// The path a read of `index` takes, when the table declares it.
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

    /// The columns a path orders by.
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

/// The sixteen bytes of an id the runtime minted for `table`, if `id` is one.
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

/// Appends the id the field holds to `out`, as `table` names it.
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

/// The id the field holds, as `table` names it.
pub(crate) fn read_id(fields: &mut Fields<'_>, table: &str) -> Result<String, StorageError> {
    let mut id = String::new();
    read_id_into(fields, table, &mut id)?;
    Ok(id)
}

/// A creation time's eight order-key bytes.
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

/// `key` extended by `value` as the physical column `column` of `table` holds it. A bound of
/// another type than the column holds sorts below or above every key, as its type does.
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
    /// The document a row of a table whose rows `codec` encodes stores as `value`.
    fn decode(value: &[u8], codec: &Data) -> Result<Self, StorageError> {
        let (number, data) = codec.split(value)?;
        let mut doc = Self::of(stored_time(value)?, data);
        doc.number = number;
        Ok(doc)
    }

    /// The document `data` holds, created at `creation_time`, with no column keys.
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

    /// Its creation time's eight bytes, then its data.
    fn value(&self) -> &[u8] {
        self.bytes.get(..self.stored).unwrap_or_default()
    }

    /// The value its row holds: its creation time, the row's `number` when it has one, then its
    /// data.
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

    /// The order key of the declared column `at`.
    fn col(&self, at: usize) -> &[u8] {
        let slot = self.stored + 8 * at;
        let word = |at: usize| {
            self.bytes
                .get(at..at + 4)
                .and_then(|word| word.try_into().ok())
                .map_or(0, |word| u32::from_le_bytes(word) as usize)
        };
        self.bytes
            .get(word(slot)..word(slot + 4))
            .unwrap_or_default()
    }

    /// Records in `out`, whose column slots start at `slots`, that column `at`'s key runs from
    /// `start` to the end of `out`.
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

    /// Whether column `at`'s slot in `out`, whose slots start at `slots`, holds no key yet.
    pub(crate) fn unset(out: &[u8], slots: usize, at: usize) -> bool {
        out.get(slots + 8 * at + 4..slots + 8 * at + 8) == Some(&[0; 4])
    }
}

/// The creation time a row's value starts with.
fn stored_time(value: &[u8]) -> Result<f64, StorageError> {
    value
        .get(..8)
        .and_then(|word| word.try_into().ok())
        .map(|word| f64::from_bits(u64::from_be_bytes(word)))
        .ok_or_else(|| decoded("a creation time"))
}

/// A document as a generation stores it, with the key that resumes a read past it.
pub(crate) struct Stored {
    pub(crate) id: String,
    pub(crate) doc: Doc,
    pub(crate) key: Vec<u8>,
}

/// One table's documents in one identity's partition of the active generation.
pub(crate) struct Documents<'k, 't> {
    keys: &'k mut Keys<'t>,
    layout: &'k Layout,
    table: &'k str,
    identity: &'k str,
    /// The partition's prefix, once its names have ordinals.
    prefix: Option<Key>,
}

/// The prefix of `generation`'s documents.
/// Whether the engine's Bloom filters hold `key`: every key but those of the documents' range
/// keyspaces, the creation order, index entries and search postings, which reads scan and never
/// look up one at a time but for an edit's postings of a searched collaborative text.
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
                fields.tag()? == super::search::POSTINGS
            }
            _ => false,
        })
    };
    key.first() != Some(&DOCUMENTS) || !ranged().unwrap_or(false)
}

fn generation_key(generation: i64) -> Key {
    Key::new(DOCUMENTS).ordinal(generation.cast_unsigned())
}

/// The bench's probe of a row's key path: `n` deployment ids each spelled into `out`, read back,
/// and built into the key of one of its row's fields, as a read or write of a row does. Answers
/// how many read back as the id they were spelled from.
#[cfg(feature = "bench")]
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
        }
    }

    /// Deletes every document of every table in `generation`.
    pub(crate) fn documents_drop_generation(&mut self, generation: i64) {
        let prefix = generation_key(generation);
        self.delete_range(prefix.as_bytes().to_vec(), prefix.end());
    }

    /// The documents of `table` in `generation`, whose rows `codec` encodes, past `after`, the key
    /// of a document an earlier page returned, until they reach `bytes` (at least one), all in one
    /// identity's partition, with that identity; `None` past the last. Partitions go in order and each one's rows in id order: its rows are one range,
    /// and its order and index entries are skipped by one seek past the partition.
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
        let mut failed = None;
        if bytes == 0 {
            return Ok(out);
        }
        self.visit(
            lower,
            Bound::Excluded(&end),
            lsm::Order::Asc,
            usize::MAX,
            &mut |key, value| {
                let stored = read_id(&mut Fields::new(key, width), table).and_then(|id| {
                    Ok(Stored {
                        id,
                        doc: Doc::decode(value, codec)?,
                        key: key.to_vec(),
                    })
                });
                match stored {
                    Ok(stored) => {
                        held = held.saturating_add(key.len() + value.len());
                        out.push(stored);
                        if held >= bytes {
                            return ControlFlow::Break(());
                        }
                        ControlFlow::Continue(())
                    }
                    Err(error) => {
                        failed = Some(error);
                        ControlFlow::Break(())
                    }
                }
            },
        )?;
        failed.map_or(Ok(out), Err)
    }

    /// Deletes every document in every generation.
    pub(crate) fn documents_drop_all(&mut self) {
        let prefix = Key::new(DOCUMENTS);
        self.delete_range(prefix.as_bytes().to_vec(), prefix.end());
    }
}

impl Documents<'_, '_> {
    /// The name of the documents keyspace `tag` names, for a tally of the store's entries.
    #[cfg(feature = "bench")]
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

    /// The partition's prefix; `None` when it holds nothing and `create` is not set, else with
    /// its names assigned ordinals.
    fn partition(&mut self, create: bool) -> Result<Option<Key>, StorageError> {
        if let Some(prefix) = &self.prefix {
            return Ok(Some(prefix.clone()));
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
        let prefix = generation_key(self.keys.generation)
            .ordinal(table)
            .ordinal(identity);
        self.prefix = Some(prefix.clone());
        Ok(Some(prefix))
    }

    fn row_key(&self, prefix: &Key, id: &str) -> Key {
        id_field(prefix.clone().tag(ROWS), self.table, id)
    }

    fn order_key(&self, prefix: &Key, creation_time: f64, id: &str) -> Key {
        let key = prefix.clone().tag(ORDER).fixed(&time(creation_time));
        id_field(key, self.table, id)
    }

    fn index_name(&self, index: &Index) -> String {
        let mut name = String::with_capacity(self.table.len() + 1 + index.name.len());
        name.push_str(self.table);
        name.push('\0');
        name.push_str(&index.name);
        name
    }

    /// The prefix of `index`'s entries; `None` when it has none and `create` is not set.
    fn index_prefix(
        &mut self,
        prefix: &Key,
        index: &Index,
        create: bool,
    ) -> Result<Option<Key>, StorageError> {
        let name = self.index_name(index);
        let ordinal = if create {
            Some(self.keys.ordinal(Kind::Index, &name)?)
        } else {
            self.keys.name(Kind::Index, &name)?
        };
        Ok(ordinal.map(|ordinal| prefix.clone().tag(INDEX).ordinal(ordinal)))
    }

    /// The key of `index`'s entry for the row `id` that `doc` holds.
    fn index_key(&self, base: Key, index: &Index, id: &str, doc: &Doc) -> Key {
        let mut key = base;
        for source in &index.columns {
            key = match source {
                Source::CreationTime => key.fixed(&time(doc.creation_time())),
                Source::Id => id_field(key, self.table, id),
                Source::Column(at) => key.bytes(doc.col(*at)),
            };
        }
        key
    }

    fn fetch(&mut self, prefix: &Key, id: &str) -> Result<Option<Doc>, StorageError> {
        let key = self.row_key(prefix, id);
        let codec = &self.layout.data;
        let mut doc = None;
        self.keys.read_with(key.as_bytes(), &mut |value| {
            doc = Some(Doc::decode(value, codec));
        })?;
        doc.transpose()
    }

    /// The number the row `id` carries, when the store holds it.
    fn number(&mut self, prefix: &Key, id: &str) -> Result<Option<u64>, StorageError> {
        let key = self.row_key(prefix, id);
        let codec = &self.layout.data;
        let mut number = Ok(None);
        self.keys.read_with(key.as_bytes(), &mut |value| {
            number = codec.split(value).map(|(number, _)| number);
        })?;
        number
    }

    /// The creation time and declared columns' order keys of the row at `key`, read from the
    /// stored bytes where the engine keeps them, never copied out whole. With `unless`, `None`
    /// when the row holds exactly those bytes, and `Some(None)` when it holds none.
    #[expect(
        clippy::option_option,
        reason = "a row that holds the bytes and one that holds nothing differ"
    )]
    /// With `unless`, `kept` is set to which search indexes hold of `unless` what they hold of
    /// the row ([`Layout::kept`]); `terms` to the terms each other one holds of it.
    fn fetch_keys(
        &mut self,
        key: &Key,
        unless: Option<&Doc>,
        kept: &mut Vec<bool>,
        terms: &mut Held,
    ) -> Result<Option<Option<Doc>>, StorageError> {
        let layout = self.layout;
        let mut held = None;
        self.keys.read_with(key.as_bytes(), &mut |value| {
            held = Some(layout.compared(value, unless, kept, terms));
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

    /// Hands `found` the id, creation time and data of each row `ids` names that a row holds, in
    /// their order, read where the engine keeps them, never copied out. Every key is built in one
    /// buffer.
    pub(crate) fn visit(
        &mut self,
        ids: &[String],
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
            self.keys.read_with(key.as_bytes(), &mut |value| {
                visited =
                    stored_time(value).and_then(|time| found(id, time, codec.split(value)?.1));
            })?;
            visited?;
            key.truncate(width);
        }
        Ok(())
    }

    pub(crate) fn has(&mut self, id: &str) -> Result<bool, StorageError> {
        Ok(self.read(id)?.is_some())
    }

    /// Writes `doc` under `id`, replacing what the id held; of its index and order entries, only
    /// those whose keys change are deleted and written. An insert names an id the runtime minted
    /// in this transaction, which no row holds, so nothing is read.
    pub(crate) fn write(
        &mut self,
        id: &str,
        doc: Doc,
        insert: bool,
        texts: &mut Texts<'_>,
    ) -> Result<(), StorageError> {
        let prefix = self
            .partition(true)?
            .ok_or_else(|| decoded("a partition"))?;
        let row = self.row_key(&prefix, id);
        let mut kept = Vec::new();
        let mut terms = Vec::new();
        let old = if insert {
            None
        } else {
            // A write of the bytes the row holds (a collaborative field's edit, which the row
            // does not carry) changes no entry: nothing is written.
            let Some(old) = self.fetch_keys(&row, Some(&doc), &mut kept, &mut terms)? else {
                return Ok(());
            };
            old
        };
        for index in &self.layout.indexes {
            let base = self
                .index_prefix(&prefix, index, true)?
                .ok_or_else(|| decoded("an index"))?;
            let entry = self.index_key(base.clone(), index, id, &doc);
            if let Some(old) = &old {
                let stale = self.index_key(base, index, id, old);
                if stale == entry {
                    continue;
                }
                self.keys.delete(stale.into_bytes());
            }
            self.keys.write(entry.into_bytes(), Vec::new());
        }
        let creation_time = doc.creation_time();
        match old.as_ref().map(Doc::creation_time) {
            Some(held) if held.to_bits() == creation_time.to_bits() => {}
            Some(held) => {
                let stale = self.order_key(&prefix, held, id);
                self.keys.delete(stale.into_bytes());
                self.write_order(&prefix, id, creation_time);
            }
            None => self.write_order(&prefix, id, creation_time),
        }
        let number = if let Some(old) = &old {
            old.number
        } else {
            let number = self.keys.rows_count_add(self.identity, self.table, 1)?;
            self.layout.data.numbered().then_some(number)
        };
        let written = Written {
            number,
            doc: Some(&doc),
            terms: &terms,
            kept: &kept,
            insert,
        };
        self.search_write(&prefix, id, &written, texts)?;
        self.keys.write(row.into_bytes(), doc.into_row(number));
        Ok(())
    }

    fn write_order(&mut self, prefix: &Key, id: &str, creation_time: f64) {
        let key = self.order_key(prefix, creation_time, id);
        self.keys.write(key.into_bytes(), Vec::new());
    }

    /// Writes every index entry of `doc`, which the row holds, for a partition whose entries were
    /// dropped.
    pub(crate) fn index(
        &mut self,
        id: &str,
        doc: &Doc,
        texts: &mut Texts<'_>,
    ) -> Result<(), StorageError> {
        let prefix = self
            .partition(true)?
            .ok_or_else(|| decoded("a partition"))?;
        for index in &self.layout.indexes {
            let base = self
                .index_prefix(&prefix, index, true)?
                .ok_or_else(|| decoded("an index"))?;
            let entry = self.index_key(base, index, id, doc);
            self.keys.write(entry.into_bytes(), Vec::new());
        }
        let terms = self.layout.held(doc.creation_time(), doc.data(), &[])?;
        let written = Written {
            number: self.number(&prefix, id)?,
            doc: Some(doc),
            terms: &terms,
            kept: &[],
            insert: false,
        };
        self.search_write(&prefix, id, &written, texts)
    }

    /// Replaces the data of the document `id` holds, keeping its columns; `false` when it holds
    /// none.
    pub(crate) fn update_data(
        &mut self,
        id: &str,
        data: &[u8],
        texts: &mut Texts<'_>,
    ) -> Result<bool, StorageError> {
        let Some(prefix) = self.partition(false)? else {
            return Ok(false);
        };
        let Some(held) = self.fetch(&prefix, id)? else {
            return Ok(false);
        };
        if held.data() == data {
            return Ok(true);
        }
        let doc = Doc::of(held.creation_time(), data);
        let time = held.value().get(..8).unwrap_or_default();
        let kept = self.layout.kept(&doc, time, held.data())?;
        let terms = self.layout.held(held.creation_time(), held.data(), &kept)?;
        let written = Written {
            number: held.number,
            doc: Some(&doc),
            terms: &terms,
            kept: &kept,
            insert: false,
        };
        self.search_write(&prefix, id, &written, texts)?;
        let row = self.row_key(&prefix, id);
        self.keys.write(row.into_bytes(), doc.into_row(held.number));
        Ok(true)
    }

    /// Deletes the document `id` holds with its index and order entries; `false` when it holds
    /// none.
    pub(crate) fn delete(&mut self, id: &str, texts: &mut Texts<'_>) -> Result<bool, StorageError> {
        let Some(prefix) = self.partition(false)? else {
            return Ok(false);
        };
        let row = self.row_key(&prefix, id);
        let mut terms = Vec::new();
        let Some(old) = self
            .fetch_keys(&row, None, &mut Vec::new(), &mut terms)?
            .flatten()
        else {
            return Ok(false);
        };
        for index in &self.layout.indexes {
            if let Some(base) = self.index_prefix(&prefix, index, false)? {
                let entry = self.index_key(base, index, id, &old);
                self.keys.delete(entry.into_bytes());
            }
        }
        let written = Written {
            number: old.number,
            doc: None,
            terms: &terms,
            kept: &[],
            insert: false,
        };
        self.search_write(&prefix, id, &written, texts)?;
        let order = self.order_key(&prefix, old.creation_time(), id);
        self.keys.delete(order.into_bytes());
        let row = self.row_key(&prefix, id);
        self.keys.delete(row.into_bytes());
        self.keys.rows_count_add(self.identity, self.table, -1)?;
        Ok(true)
    }

    /// Deletes every document of the partition.
    pub(crate) fn clear(&mut self) -> Result<(), StorageError> {
        if let Some(prefix) = self.partition(false)? {
            self.keys
                .delete_range(prefix.as_bytes().to_vec(), prefix.end());
        }
        self.keys.rows_count_clear(self.identity, self.table)
    }

    /// The rows the partition holds, read from its counter.
    pub(crate) fn count(&mut self) -> Result<usize, StorageError> {
        self.keys.rows_count(self.identity, self.table)
    }

    /// The latest creation time any document of the partition holds.
    pub(crate) fn watermark(&mut self) -> Result<Option<f64>, StorageError> {
        let Some(prefix) = self.partition(false)? else {
            return Ok(None);
        };
        let order = prefix.tag(ORDER);
        let last = self.keys.scan(
            Bound::Included(order.as_bytes()),
            Bound::Excluded(&order.end()),
            lsm::Order::Desc,
            1,
        )?;
        last.first()
            .map(|(key, _)| read_time(&mut Fields::new(key, order.as_bytes().len())))
            .transpose()
    }

    /// The documents a scan finds, in its order, the first `bodies` of them read into `visit`.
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
                // An id scan finds each body in the row it visits, and hands it on there.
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

    /// Reads the bodies of the first `bodies` hits of `out` in its order into `visit`, in batches
    /// that double, until `budget` bytes are spent or `visit` stops: a page of large documents
    /// stops early, and one of small ones reads in few batches. It reads at least one, and keeps
    /// the hit past the last body it read, which tells there are more.
    fn page_bodies(
        &mut self,
        prefix: &Key,
        out: &mut Found,
        bodies: usize,
        budget: usize,
        visit: &mut Bodies<'_>,
    ) -> Result<(), StorageError> {
        let read = bodies.min(out.hits.len());
        let (mut width, mut spent, mut going) = (1, 0usize, true);
        while going && out.read < read && spent < budget {
            let end = out.read.saturating_add(width).min(read);
            let (bytes, on) = self.bodies(prefix, out, end, visit)?;
            spent = spent.saturating_add(bytes);
            going = on;
            width = width.saturating_mul(2);
        }
        if out.read < read {
            out.hits.truncate(out.read + 1);
        }
        Ok(())
    }

    /// The documents a default-order scan bounded on `_id` finds, up to `limit`, in creation
    /// order, the first `bodies` of them with their bodies: the rows whose ids lie within `lower`
    /// and `upper` (each a text id) are found in id order as heads alone, ordered by creation time
    /// and cut past the scan's cursor and to its limit, and only then are bodies read, in result
    /// order and under the scan's byte budget, as every other scan reads them. A named id is its
    /// text, so its range is exact; a minted id is its sixteen bytes, and a bound that is not one
    /// narrows the minted ids only where the text order decides it, so `admits` keeps exactly the
    /// ids the bound holds. The work is the heads within the bound and the bodies the page holds,
    /// never the table.
    pub(crate) fn scan_id_bounded(
        &mut self,
        scan: &Scan,
        lower: Option<(&str, bool)>,
        upper: Option<(&str, bool)>,
        admits: &dyn Fn(&str) -> bool,
        bodies: usize,
        visit: &mut Bodies<'_>,
    ) -> Result<Found, StorageError> {
        let Some(prefix) = self.partition(false)? else {
            return Ok(Found::default());
        };
        let rows = prefix.clone().tag(ROWS);
        let skip = rows.as_bytes().len();
        let table = self.table;
        let mut found = Found::new(&[Column::Id, Column::Time]);
        for tag in [MINTED, NAMED, HOSTED] {
            let base = rows.clone().tag(tag);
            let spans = if tag == HOSTED {
                hosted_spans(&base, lower, upper)
            } else {
                id_span(table, &base, tag, lower, upper)
                    .into_iter()
                    .collect()
            };
            for (from, to) in spans {
                let mut failed = None;
                self.keys.visit(
                    as_slice(&from),
                    as_slice(&to),
                    lsm::Order::Asc,
                    usize::MAX,
                    &mut |key, value| match found.hit(key, value, skip, table, Path::Ids) {
                        Ok(_) => ControlFlow::Continue(()),
                        Err(error) => {
                            failed = Some(error);
                            ControlFlow::Break(())
                        }
                    },
                )?;
                if let Some(error) = failed {
                    return Err(error);
                }
            }
        }
        let after = scan.after.as_ref().map(|after| {
            after
                .iter()
                .zip([Column::Time, Column::Id])
                .fold(Key::default(), |key, (value, physical)| {
                    column(key, table, &physical, value)
                })
                .into_bytes()
        });
        // A hit's key in creation order is its creation time's bytes, which its hit's key ends
        // with, then its id's. The page's rows are the `limit` first of them past the cursor, so
        // a heap of that many holds the worst kept at its top and a hit no better than it is
        // never keyed.
        let mut kept: BinaryHeap<Ranked> = BinaryHeap::new();
        for (at, hit) in found.hits.iter().enumerate() {
            if scan.limit == 0 {
                break;
            }
            let hit_key = found.key(hit);
            let (id, created) = hit_key.split_at(hit_key.len() - 8);
            let rank = |other: &[u8]| {
                let order = cmp_created(created, id, other);
                if scan.descending {
                    order.reverse()
                } else {
                    order
                }
            };
            if after.as_ref().is_some_and(|after| rank(after).is_le()) || !admits(found.id(hit)) {
                continue;
            }
            if kept.len() == scan.limit {
                if kept.peek().is_none_or(|worst| rank(&worst.key).is_ge()) {
                    continue;
                }
                kept.pop();
            }
            kept.push(Ranked {
                key: [created, id].concat(),
                at,
                descending: scan.descending,
            });
        }
        let mut out = Found::new(&[Column::Time, Column::Id]);
        for ranked in kept.into_sorted_vec() {
            let hit = &found.hits[ranked.at];
            let id = out.ids.len();
            out.ids.push_str(found.id(hit));
            out.keep(&[&ranked.key], hit.creation_time, id);
        }
        self.page_bodies(&prefix, &mut out, bodies, scan.budget, visit)?;
        Ok(out)
    }

    /// The base of the search index `index`'s keys; `None` when it has none and `create` is not
    /// set.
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

    /// Makes every search index hold `written.doc` for `id`, or nothing once it is `None`; an
    /// insert's row holds no entry to read. An index `kept` marks ([`Layout::kept`]) is left as it
    /// stands, unread. A plain index's old terms are those the stored row gave (`terms`); an index
    /// over a collaborative text holds its rendered text's terms, which a write of the row keeps:
    /// they are read from the text only as the row's entry is made or dropped.
    fn search_write(
        &mut self,
        prefix: &Key,
        id: &str,
        written: &Written<'_>,
        texts: &mut Texts<'_>,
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
            let text = if index.merged && stored.is_some() != doc.is_some() {
                texts(self.keys, id, &index.field)?
            } else {
                None
            };
            let entry = doc.zip(fields.clone()).map(|(doc, mut fields)| {
                index.entry(
                    &mut fields,
                    doc.creation_time(),
                    index.merged.then(|| text.as_deref().unwrap_or_default()),
                )
            });
            let mut search = super::search::Search::new(self.keys, base, self.table, self.identity);
            if index.merged {
                if let (Some(entry), Some(stored)) = (&entry, &stored) {
                    let head = super::search::Head {
                        length: stored.length,
                        ..entry.head.clone()
                    };
                    search.change(row, Some(stored), Some(&head), &[], &[])?;
                } else {
                    let (before, _) = super::search::terms(text.as_deref().unwrap_or_default());
                    search.write(row, stored.as_ref(), &before, entry.as_ref())?;
                }
                continue;
            }
            let before = written
                .terms
                .get(at)
                .and_then(Option::as_deref)
                .unwrap_or_default();
            search.write(row, stored.as_ref(), before, entry.as_ref())?;
        }
        Ok(())
    }

    /// Moves the terms of the collaborative text `field` of `id` by what `moved` says its rendered
    /// text did, in every search index over it that holds the row: by the windows its edits
    /// changed, reading and writing only the terms whose count moved.
    pub(crate) fn search_moved(
        &mut self,
        field: &str,
        id: &str,
        moved: &super::search::Moved,
    ) -> Result<(), StorageError> {
        let layout = self.layout;
        let super::search::Moved::Edits(windows) = moved;
        let (delta, length) = super::search::Moved::delta(windows);
        if delta.is_empty() && length == 0 {
            return Ok(());
        }
        let Some(prefix) = self.partition(false)? else {
            return Ok(());
        };
        let mut number = None;
        for index in layout
            .search
            .iter()
            .filter(|index| index.merged && index.field == field)
        {
            let Some(base) = self.search_base(&prefix, index, false)? else {
                continue;
            };
            if number.is_none() {
                number = self.number(&prefix, id)?;
            }
            let Some(number) = number else {
                return Ok(());
            };
            super::search::Search::new(self.keys, base, self.table, self.identity).adjust(
                (number, id),
                &delta,
                length,
            )?;
        }
        Ok(())
    }

    /// The number of row `id` and the terms the search index `name` holds of it, while the store
    /// holds the row: the terms the stored row gives ([`super::search::Layout::entry`] over its
    /// bytes), or, over a collaborative text, those of the text `texts` renders.
    pub(crate) fn indexed(
        &mut self,
        name: &str,
        id: &str,
        texts: &mut Texts<'_>,
    ) -> Result<Option<Indexed>, StorageError> {
        let layout = self.layout;
        let Some(index) = layout.search.iter().find(|index| index.name == name) else {
            return Ok(None);
        };
        let Some(prefix) = self.partition(false)? else {
            return Ok(None);
        };
        if index.merged {
            let Some(number) = self.number(&prefix, id)? else {
                return Ok(None);
            };
            let text = texts(self.keys, id, &index.field)?;
            return Ok(Some((
                number,
                super::search::terms(text.as_deref().unwrap_or_default()).0,
            )));
        }
        let key = self.row_key(&prefix, id);
        let mut indexed = Ok(None);
        self.keys.read_with(key.as_bytes(), &mut |value| {
            indexed = layout.data.split(value).and_then(|(number, data)| {
                let mut fields = layout.data.entries(data)?;
                let terms = index.entry(&mut fields, stored_time(value)?, None).terms;
                Ok(number.map(|number| (number, terms)))
            });
        })?;
        indexed
    }

    /// Runs `work` on the search index named `name` of this partition; `None` when the partition
    /// or the index holds nothing.
    pub(crate) fn search(
        &mut self,
        name: &str,
        work: &mut dyn FnMut(&mut super::search::Search<'_, '_>) -> Result<(), StorageError>,
    ) -> Result<Option<()>, StorageError> {
        let layout = self.layout;
        let Some(index) = layout.search.iter().find(|index| index.name == name) else {
            return Err(StorageError::Unsatisfiable(format!(
                "unknown search index {name} on {}",
                self.table
            )));
        };
        let Some(prefix) = self.partition(false)? else {
            return Ok(None);
        };
        let Some(base) = self.search_base(&prefix, index, false)? else {
            return Ok(None);
        };
        work(&mut super::search::Search::new(
            self.keys,
            base,
            self.table,
            self.identity,
        ))
        .map(Some)
    }

    /// The documents `found` names, each by id and creation time, read in order into `visit`.
    pub(crate) fn found(
        &mut self,
        found: &[(String, f64)],
        visit: &mut Bodies<'_>,
    ) -> Result<Found, StorageError> {
        let Some(prefix) = self.partition(false)? else {
            return Err(StorageError::Unsatisfiable(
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
        self.bodies(&prefix, &mut out, found.len(), visit)?;
        Ok(out)
    }

    /// Reads the bodies of the hits of `found` from the first unread one up to `end` in one batched
    /// read, handing each to `visit` in the hits' order; the bytes they were stored as, and whether
    /// `visit` reads on. The keys share one buffer, so a row costs no allocation of its own here.
    fn bodies(
        &mut self,
        prefix: &Key,
        found: &mut Found,
        end: usize,
        visit: &mut Bodies<'_>,
    ) -> Result<(usize, bool), StorageError> {
        let start = found.read;
        let held: &Found = found;
        let out = held.hits.get(start..end).unwrap_or_default();
        if out.is_empty() {
            return Ok((0, true));
        }
        let mut key = prefix.clone().tag(ROWS);
        let width = key.as_bytes().len();
        let mut bytes = Vec::with_capacity(out.len() * (width + 20));
        let mut ends = Vec::with_capacity(out.len());
        for hit in out {
            key = id_field(key, self.table, held.id(hit));
            bytes.extend_from_slice(key.as_bytes());
            ends.push(bytes.len());
            key.truncate(width);
        }
        let keys: Vec<&[u8]> = ends
            .iter()
            .scan(0, |start, &end| {
                let key = &bytes[*start..end];
                *start = end;
                Some(key)
            })
            .collect();
        let codec = &self.layout.data;
        let (mut failed, mut read, mut next, mut going) = (None, 0usize, 0usize, true);
        self.keys.read_many(&keys, &mut |at, value| {
            if failed.is_some() || !going {
                return;
            }
            // The read hands the keys it finds in the order they were asked for, so one it
            // skipped names no document.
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

#[cold]
#[inline(never)]
fn missing(id: &str) -> StorageError {
    StorageError::Unsatisfiable(format!("an index entry names a missing document {id}"))
}

/// The keys a range reads from and to.
type KeyRange = (Bound<Vec<u8>>, Bound<Vec<u8>>);

/// The keys under `base`, the rows of ids tagged `tag`, that ids within `lower` and `upper` can
/// hold; `None` when none can.
fn id_span(
    table: &str,
    base: &Key,
    tag: u8,
    lower: Option<(&str, bool)>,
    upper: Option<(&str, bool)>,
) -> Option<KeyRange> {
    let minted_prefix = format!("{table}|");
    // Where a text bound falls among the minted ids: below them all, above them all, or among
    // them (`None` when it is no minted id, and every minted id is kept on that side).
    let among = |id: &str| -> Result<Option<[u8; 16]>, std::cmp::Ordering> {
        if let Some(bytes) = minted(table, id) {
            return Ok(Some(bytes));
        }
        if id.starts_with(&minted_prefix) {
            return Ok(None);
        }
        Err(id.cmp(minted_prefix.as_str()))
    };
    let from = match lower {
        None => Bound::Included(base.as_bytes().to_vec()),
        Some((id, inclusive)) if tag == NAMED => {
            let key = base.clone().text(id).into_bytes();
            if inclusive {
                Bound::Included(key)
            } else {
                Bound::Excluded(key)
            }
        }
        Some((id, inclusive)) => match among(id) {
            Ok(Some(bytes)) => {
                let key = base.clone().fixed(&bytes).into_bytes();
                if inclusive {
                    Bound::Included(key)
                } else {
                    Bound::Excluded(key)
                }
            }
            Ok(None) | Err(std::cmp::Ordering::Less | std::cmp::Ordering::Equal) => {
                Bound::Included(base.as_bytes().to_vec())
            }
            Err(std::cmp::Ordering::Greater) => return None,
        },
    };
    let to = match upper {
        None => Bound::Excluded(base.end()),
        Some((id, inclusive)) if tag == NAMED => {
            let key = base.clone().text(id);
            Bound::Excluded(if inclusive {
                key.end()
            } else {
                key.into_bytes()
            })
        }
        Some((id, inclusive)) => match among(id) {
            Ok(Some(bytes)) => {
                let key = base.clone().fixed(&bytes);
                Bound::Excluded(if inclusive {
                    key.end()
                } else {
                    key.into_bytes()
                })
            }
            Ok(None) | Err(std::cmp::Ordering::Greater) => Bound::Excluded(base.end()),
            Err(std::cmp::Ordering::Less | std::cmp::Ordering::Equal) => return None,
        },
    };
    Some((from, to))
}

/// The keys under `base`, the rows of hosted ids, that ids within `lower` and `upper` can hold.
/// The ids of one table number order as their text does, so bounds that are ids of one number
/// narrow that number's ids; the ids of any other number, which a table holds only across its
/// incarnations, and every id under a bound of any other text, are read whole for `admits` to
/// decide.
fn hosted_spans(
    base: &Key,
    lower: Option<(&str, bool)>,
    upper: Option<(&str, bool)>,
) -> Vec<KeyRange> {
    let whole = || {
        (
            Bound::Included(base.as_bytes().to_vec()),
            Bound::Excluded(base.end()),
        )
    };
    let decode = |bound: Option<(&str, bool)>| match bound {
        None => Ok(None),
        Some((id, inclusive)) => Hosted::decode(id)
            .map(|hosted| Some((hosted, inclusive)))
            .ok_or(()),
    };
    let (Ok(lower), Ok(upper)) = (decode(lower), decode(upper)) else {
        return vec![whole()];
    };
    let number = match (lower, upper) {
        (Some((low, _)), Some((high, _))) if low.table != high.table => return vec![whole()],
        (Some((hosted, _)), _) | (None, Some((hosted, _))) => hosted.table,
        (None, None) => return vec![whole()],
    };
    let group = base.clone().ordinal(u64::from(number));
    let from = match lower {
        Some((hosted, true)) => Bound::Included(group.clone().fixed(&hosted.internal).into_bytes()),
        Some((hosted, false)) => {
            Bound::Excluded(group.clone().fixed(&hosted.internal).into_bytes())
        }
        None => Bound::Included(group.as_bytes().to_vec()),
    };
    let to = match upper {
        Some((hosted, true)) => Bound::Excluded(group.clone().fixed(&hosted.internal).end()),
        Some((hosted, false)) => {
            Bound::Excluded(group.clone().fixed(&hosted.internal).into_bytes())
        }
        None => Bound::Excluded(group.end()),
    };
    vec![
        (
            Bound::Included(base.as_bytes().to_vec()),
            Bound::Excluded(group.as_bytes().to_vec()),
        ),
        (from, to),
        (Bound::Included(group.end()), Bound::Excluded(base.end())),
    ]
}

/// How many of a path's columns its keys hold: a row holds the id, and its value the creation
/// time.
fn width(path: Path, columns: usize) -> usize {
    match path {
        Path::Ids => 1,
        _ => columns,
    }
}

/// The keys a scan reads: its equalities and range under `base`, narrowed past its cursor.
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

/// The key `values` spell under `base`, one per column of `path`.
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

/// The first key past every key that holds `key`'s fields, its last the column `last`. A value's
/// field ends at its terminator, and a longer value holding a zero byte there escapes it as the
/// terminator then `0xFF`, which no field after a value starts with: so the keys holding exactly
/// the value end below that byte, where the next byte up would pass over the longer values.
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
#[inline(never)]
fn decoded(what: &'static str) -> StorageError {
    StorageError::Decode {
        expected: what,
        index: 0,
        got: "another order key".to_owned(),
    }
}

fn as_slice(bound: &Bound<Vec<u8>>) -> Bound<&[u8]> {
    match bound {
        Bound::Included(key) => Bound::Included(key.as_slice()),
        Bound::Excluded(key) => Bound::Excluded(key.as_slice()),
        Bound::Unbounded => Bound::Unbounded,
    }
}
