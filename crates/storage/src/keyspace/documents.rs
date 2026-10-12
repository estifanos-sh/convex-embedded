//! A table's documents, per generation and identity, in three keyspaces under one prefix
//! `[DOCUMENTS][generation][table][identity]`, each a [`Key::ordinal`] (the table and identity by
//! the ordinals [`super::names`] assigns them):
//!
//! - rows, by id: `[ROWS][id]` → the creation time's `f64` bits and the document's data, so a
//!   point read is one read;
//! - the default order: `[ORDER][creation time][id]` → empty, so reading a table in creation
//!   order is one scan of the entries and a read of each row;
//! - index entries: `[INDEX][index][column…]` → empty, the index by its ordinal and the columns
//!   being its physical ones, which end with the creation time and id, so an entry names its row.
//!
//! A creation time is its real's eight order-key bytes. An id the runtime minted for the table
//! (`<table>|<32 hex>`) is its sixteen bytes after a tag, and any other id its text after another
//! tag. A declared column is its value's order key (`ColValue::encode_key`) as a byte field, so
//! keys order as the values do. The row keeps no copy of its index keys: an update or delete
//! derives the old ones from the stored data, so an entry the write leaves unchanged is not
//! rewritten.

use std::ops::Bound;

use super::key::{Fields, Key};
use super::names::Kind;
use super::Keys;
use crate::data::Data;
use crate::error::StorageError;
use crate::types::{ColValue, TableDef};

const DOCUMENTS: u8 = 0x10;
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
    /// The table whose documents these are, and whose declared columns index them.
    def: TableDef,
    /// How the table's rows are encoded.
    pub(crate) data: Data,
}

/// A stored document: its creation time, data, and its declared columns' order keys, which only a
/// write carries; a read derives them from the data when it needs them.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Doc {
    pub(crate) creation_time: f64,
    pub(crate) data: Vec<u8>,
    pub(crate) cols: Vec<Vec<u8>>,
}

/// Where a document a scan found keeps its data in the scan's [`Found`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Body {
    start: usize,
    end: usize,
}

/// The documents a scan found, in its order, the first of them with their bodies. The bodies
/// share one buffer, so a page of rows costs one allocation for its data where it cost one a row.
#[derive(Debug, Default)]
pub(crate) struct Found {
    pub(crate) hits: Vec<(Hit, Option<Body>)>,
    bodies: Vec<u8>,
}

impl Found {
    /// The data of the document `body` holds, without its creation time.
    pub(crate) fn data(&self, body: Body) -> &[u8] {
        self.bodies.get(body.start..body.end).unwrap_or_default()
    }

    /// Keeps the data of the stored row `value`.
    fn hold(bodies: &mut Vec<u8>, value: &[u8]) -> Result<Body, StorageError> {
        stored_time(value)?;
        let start = bodies.len();
        bodies.extend_from_slice(value.get(8..).unwrap_or_default());
        Ok(Body {
            start,
            end: bodies.len(),
        })
    }
}

/// A stored row's creation time and its declared columns' order keys.
type RowKeys = (f64, Vec<Vec<u8>>);

/// What a visit hands a row it finds: its creation time and data.
pub(crate) type Visitor<'f> = dyn FnMut(f64, &[u8]) -> Result<(), StorageError> + 'f;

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
    pub(crate) descending: bool,
    pub(crate) limit: usize,
    /// The bytes of documents a scan reads before it stops reading bodies: it reads at least one,
    /// and the hit past the last body it read tells there are more.
    pub(crate) budget: usize,
}

/// One document a scan found: its creation time, and the path's column values, which hold its id.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Hit {
    pub(crate) creation_time: f64,
    pub(crate) columns: Vec<ColValue>,
    /// The column holding the id, which [`hit`] only builds as text.
    id_at: usize,
}

impl Hit {
    /// A document found by its id and creation time, as a default-order scan reads it.
    pub(crate) fn new(id: &str, creation_time: f64) -> Self {
        Self {
            creation_time,
            columns: vec![ColValue::Real(creation_time), ColValue::Text(id.to_owned())],
            id_at: 1,
        }
    }

    pub(crate) fn id(&self) -> &str {
        match &self.columns[self.id_at] {
            ColValue::Text(id) => id,
            _ => "",
        }
    }
}

impl Layout {
    pub(crate) fn new(def: &TableDef) -> Self {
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
                    filters: index.fields.iter().skip(1).cloned().collect(),
                }
            })
            .collect();
        Self {
            indexes,
            search,
            def: def.clone(),
            data: Data::of(def),
        }
    }

    /// The declared columns' order keys a stored document's data holds.
    fn cols(&self, data: &[u8]) -> Result<Vec<Vec<u8>>, StorageError> {
        let fields = self.data.columns(data)?;
        Ok(Data::cols(&self.def, &fields)
            .unwrap_or_default()
            .iter()
            .map(|(_, value)| value.encode_key())
            .collect())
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

    /// The columns a path orders by, each a physical column name.
    pub(crate) fn columns<'a>(&self, def: &'a TableDef, path: Path) -> Vec<&'a str> {
        match path {
            Path::Rows => vec![CREATION_TIME, ID],
            Path::Ids => vec![ID, CREATION_TIME],
            Path::Index(at) => self.indexes[at]
                .columns
                .iter()
                .map(|source| match source {
                    Source::CreationTime => CREATION_TIME,
                    Source::Id => ID,
                    Source::Column(at) => def
                        .columns
                        .get(*at)
                        .map_or("", |column| column.name.as_str()),
                })
                .collect(),
        }
    }
}

/// The sixteen bytes of an id the runtime minted for `table`, if `id` is one.
fn minted(table: &str, id: &str) -> Option<[u8; 16]> {
    let hex = id.strip_prefix(table)?.strip_prefix('|')?.as_bytes();
    if hex.len() != 32 {
        return None;
    }
    let digit = |byte: u8| match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    };
    let mut out = [0u8; 16];
    for (at, pair) in hex.as_chunks::<2>().0.iter().enumerate() {
        out[at] = digit(pair[0])? << 4 | digit(pair[1])?;
    }
    Some(out)
}

pub(crate) fn id_field(key: Key, table: &str, id: &str) -> Key {
    match minted(table, id) {
        Some(bytes) => key.tag(MINTED).fixed(&bytes),
        None => key.tag(NAMED).text(id),
    }
}

pub(crate) fn read_id(fields: &mut Fields<'_>, table: &str) -> Result<String, StorageError> {
    match fields.tag()? {
        MINTED => {
            let bytes = fields.fixed(16)?;
            let mut id = String::with_capacity(table.len() + 33);
            id.push_str(table);
            id.push('|');
            for &byte in bytes {
                value::Hex::push(&mut id, byte);
            }
            Ok(id)
        }
        NAMED => String::from_utf8(fields.bytes()?).map_err(|_| decoded("a document id")),
        _ => Err(decoded("a document id")),
    }
}

/// A creation time's eight order-key bytes.
fn time(creation_time: f64) -> [u8; 8] {
    let key = ColValue::Real(creation_time).encode_key();
    let mut out = [0u8; 8];
    out.copy_from_slice(&key[1..9]);
    out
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

/// `key` extended by `value` as the physical column `name` of `table` holds it. A bound of
/// another type than the column holds sorts below or above every key, as its type does.
fn column(key: Key, table: &str, name: &str, value: &ColValue) -> Key {
    match (name, value) {
        (CREATION_TIME, ColValue::Real(real)) => key.fixed(&time(*real)),
        (CREATION_TIME, ColValue::Integer(int)) => key.fixed(&time(crate::clock::float(*int))),
        (CREATION_TIME, ColValue::Undefined | ColValue::Null) => key.fixed(&[0; 8]),
        (CREATION_TIME, _) => key.fixed(&[0xFF; 8]),
        (ID, ColValue::Text(id)) => id_field(key, table, id),
        (ID, ColValue::Undefined | ColValue::Null) => key.tag(0),
        (ID, _) => key.tag(0xFF),
        _ => key.bytes(&value.encode_key()),
    }
}

/// The value of the physical column `name` at the start of `fields`.
fn read_column(fields: &mut Fields<'_>, table: &str, name: &str) -> Result<ColValue, StorageError> {
    match name {
        CREATION_TIME => read_time(fields).map(ColValue::Real),
        ID => read_id(fields, table).map(ColValue::Text),
        _ => ColValue::decode_key(&fields.bytes()?).ok_or_else(|| decoded("a document order key")),
    }
}

impl Doc {
    fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + self.data.len());
        out.extend_from_slice(&self.creation_time.to_bits().to_be_bytes());
        out.extend_from_slice(&self.data);
        out
    }

    fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        Ok(Self {
            creation_time: stored_time(bytes)?,
            data: bytes[8..].to_vec(),
            cols: Vec::new(),
        })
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
fn generation_key(generation: i64) -> Key {
    Key::new(DOCUMENTS).ordinal(generation.cast_unsigned())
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

    /// The documents of `table` in `generation` past `after`, the key of a document an earlier
    /// page returned, until they reach `bytes` (at least one), all in one identity's partition,
    /// with that identity; `None` past the last. Partitions go in order and each one's rows in id order: its rows are one range,
    /// and its order and index entries are skipped by one seek past the partition.
    pub(crate) fn documents_rows(
        &mut self,
        generation: i64,
        table: &str,
        after: Option<&[u8]>,
        bytes: usize,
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
            let found = self.stored_rows(&partition, table_name, Bound::Excluded(after), bytes)?;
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
            let found = self.stored_rows(&partition, table_name, Bound::Included(&start), bytes)?;
            if !found.is_empty() {
                return Ok(Some((self.named(Kind::Identity, held)?, found)));
            }
            seek = partition.end();
        }
    }

    fn stored_rows(
        &mut self,
        partition: &Key,
        table: &str,
        lower: Bound<&[u8]>,
        bytes: usize,
    ) -> Result<Vec<Stored>, StorageError> {
        let rows = partition.clone().tag(ROWS);
        let width = rows.as_bytes().len();
        let end = rows.end();
        let mut out = Vec::new();
        let mut held = 0usize;
        let mut failed = None;
        let mut from = lower;
        let mut last: Vec<u8>;
        loop {
            let before = out.len();
            self.visit(
                from,
                Bound::Excluded(&end),
                lsm::Order::Asc,
                64,
                &mut |key, value| {
                    if failed.is_some() || held >= bytes {
                        return;
                    }
                    let stored = read_id(&mut Fields::new(key, width), table).and_then(|id| {
                        Ok(Stored {
                            id,
                            doc: Doc::decode(value)?,
                            key: key.to_vec(),
                        })
                    });
                    match stored {
                        Ok(stored) => {
                            held = held.saturating_add(key.len() + value.len());
                            out.push(stored);
                        }
                        Err(error) => failed = Some(error),
                    }
                },
            )?;
            if let Some(error) = failed {
                return Err(error);
            }
            if held >= bytes || out.len() - before < 64 {
                return Ok(out);
            }
            last = out
                .last()
                .map_or_else(Vec::new, |stored: &Stored| stored.key.clone());
            from = Bound::Excluded(&last);
        }
    }

    /// Deletes every document in every generation.
    pub(crate) fn documents_drop_all(&mut self) {
        let prefix = Key::new(DOCUMENTS);
        self.delete_range(prefix.as_bytes().to_vec(), prefix.end());
    }
}

impl Documents<'_, '_> {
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

    /// The key of `index`'s entry for the row `id` created at `creation_time` whose declared
    /// columns' order keys are `cols`.
    fn index_key(
        &self,
        base: Key,
        index: &Index,
        id: &str,
        creation_time: f64,
        cols: &[Vec<u8>],
    ) -> Key {
        let mut key = base;
        for source in &index.columns {
            key = match source {
                Source::CreationTime => key.fixed(&time(creation_time)),
                Source::Id => id_field(key, self.table, id),
                Source::Column(at) => key.bytes(cols.get(*at).map_or(&[0x00][..], Vec::as_slice)),
            };
        }
        key
    }

    fn fetch(&mut self, prefix: &Key, id: &str) -> Result<Option<Doc>, StorageError> {
        let key = self.row_key(prefix, id);
        let mut doc = None;
        self.keys
            .read_with(key.as_bytes(), &mut |value| doc = Some(Doc::decode(value)))?;
        doc.transpose()
    }

    /// The creation time of the row `id` holds and, when the table has indexes, its declared
    /// columns' order keys, read from the stored bytes where the engine keeps them, never
    /// copied out whole.
    /// The creation time and column keys of the row at `key`. With `unless`, `None` when the row
    /// holds exactly those bytes, and `Some(None)` when it holds none.
    #[expect(
        clippy::option_option,
        reason = "a row that holds the bytes and one that holds nothing differ"
    )]
    fn fetch_keys(
        &mut self,
        key: &Key,
        unless: Option<&[u8]>,
    ) -> Result<Option<Option<RowKeys>>, StorageError> {
        let indexed = !self.layout.indexes.is_empty();
        let layout = &self.layout;
        let mut held = None;
        let mut same = false;
        self.keys.read_with(key.as_bytes(), &mut |value| {
            if unless == Some(value) {
                same = true;
                return;
            }
            held = Some(stored_time(value).and_then(|time| {
                let cols = if indexed {
                    layout.cols(value.get(8..).unwrap_or_default())?
                } else {
                    Vec::new()
                };
                Ok((time, cols))
            }));
        })?;
        if same {
            return Ok(None);
        }
        held.transpose().map(Some)
    }

    pub(crate) fn read(&mut self, id: &str) -> Result<Option<Doc>, StorageError> {
        match self.partition(false)? {
            Some(prefix) => self.fetch(&prefix, id),
            None => Ok(None),
        }
    }

    /// Hands `found` the creation time and data of the row `id` holds, read where the engine
    /// keeps them, never copied out; answers whether a row was found.
    pub(crate) fn visit(
        &mut self,
        id: &str,
        found: &mut Visitor<'_>,
    ) -> Result<bool, StorageError> {
        let Some(prefix) = self.partition(false)? else {
            return Ok(false);
        };
        let key = self.row_key(&prefix, id);
        let mut visited = Ok(false);
        self.keys.read_with(key.as_bytes(), &mut |value| {
            visited = stored_time(value).and_then(|time| {
                found(time, value.get(8..).unwrap_or_default())?;
                Ok(true)
            });
        })?;
        visited
    }

    pub(crate) fn has(&mut self, id: &str) -> Result<bool, StorageError> {
        Ok(self.read(id)?.is_some())
    }

    /// Writes `doc` under `id`, replacing what the id held; of its index and order entries, only
    /// those whose keys change are deleted and written.
    pub(crate) fn write(&mut self, id: &str, doc: &Doc) -> Result<(), StorageError> {
        let prefix = self
            .partition(true)?
            .ok_or_else(|| decoded("a partition"))?;
        let encoded = doc.encode();
        let row = self.row_key(&prefix, id);
        // A write of the bytes the row holds (a collaborative field's edit, which the row does
        // not carry) changes no entry: nothing is written.
        let Some(old) = self.fetch_keys(&row, Some(&encoded))? else {
            return Ok(());
        };
        for index in &self.layout.indexes {
            let base = self
                .index_prefix(&prefix, index, true)?
                .ok_or_else(|| decoded("an index"))?;
            let entry = self.index_key(base.clone(), index, id, doc.creation_time, &doc.cols);
            if let Some((creation_time, cols)) = &old {
                let stale = self.index_key(base, index, id, *creation_time, cols);
                if stale == entry {
                    continue;
                }
                self.keys.delete(stale.into_bytes());
            }
            self.keys.write(entry.into_bytes(), Vec::new());
        }
        match &old {
            Some((creation_time, _)) if creation_time.to_bits() == doc.creation_time.to_bits() => {}
            Some((creation_time, _)) => {
                let stale = self.order_key(&prefix, *creation_time, id);
                self.keys.delete(stale.into_bytes());
                self.write_order(&prefix, id, doc.creation_time);
            }
            None => self.write_order(&prefix, id, doc.creation_time),
        }
        self.search_write(&prefix, id, Some(doc))?;
        self.keys.write(row.into_bytes(), encoded);
        Ok(())
    }

    fn write_order(&mut self, prefix: &Key, id: &str, creation_time: f64) {
        let key = self.order_key(prefix, creation_time, id);
        self.keys.write(key.into_bytes(), Vec::new());
    }

    /// Writes every index entry of `doc`, for a partition whose entries were dropped.
    pub(crate) fn index(&mut self, id: &str, doc: &Doc) -> Result<(), StorageError> {
        let prefix = self
            .partition(true)?
            .ok_or_else(|| decoded("a partition"))?;
        for index in &self.layout.indexes {
            let base = self
                .index_prefix(&prefix, index, true)?
                .ok_or_else(|| decoded("an index"))?;
            let entry = self.index_key(base, index, id, doc.creation_time, &doc.cols);
            self.keys.write(entry.into_bytes(), Vec::new());
        }
        self.search_write(&prefix, id, Some(doc))
    }

    /// Replaces the data of the document `id` holds, keeping its columns; `false` when it holds
    /// none.
    pub(crate) fn update_data(&mut self, id: &str, data: Vec<u8>) -> Result<bool, StorageError> {
        let Some(prefix) = self.partition(false)? else {
            return Ok(false);
        };
        let Some(mut doc) = self.fetch(&prefix, id)? else {
            return Ok(false);
        };
        if doc.data == data {
            return Ok(true);
        }
        doc.data = data;
        self.search_write(&prefix, id, Some(&doc))?;
        let row = self.row_key(&prefix, id);
        self.keys.write(row.into_bytes(), doc.encode());
        Ok(true)
    }

    /// Deletes the document `id` holds with its index and order entries; `false` when it holds
    /// none.
    pub(crate) fn delete(&mut self, id: &str) -> Result<bool, StorageError> {
        let Some(prefix) = self.partition(false)? else {
            return Ok(false);
        };
        let row = self.row_key(&prefix, id);
        let Some((creation_time, cols)) = self.fetch_keys(&row, None)?.flatten() else {
            return Ok(false);
        };
        for index in &self.layout.indexes {
            if let Some(base) = self.index_prefix(&prefix, index, false)? {
                let entry = self.index_key(base, index, id, creation_time, &cols);
                self.keys.delete(entry.into_bytes());
            }
        }
        self.search_write(&prefix, id, None)?;
        let order = self.order_key(&prefix, creation_time, id);
        self.keys.delete(order.into_bytes());
        let row = self.row_key(&prefix, id);
        self.keys.delete(row.into_bytes());
        Ok(true)
    }

    /// Deletes every document of the partition.
    pub(crate) fn clear(&mut self) -> Result<(), StorageError> {
        if let Some(prefix) = self.partition(false)? {
            self.keys
                .delete_range(prefix.as_bytes().to_vec(), prefix.end());
        }
        Ok(())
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

    /// The documents a scan finds, in its order, the first `bodies` of them with their bodies.
    pub(crate) fn scan(
        &mut self,
        def: &TableDef,
        scan: &Scan,
        bodies: usize,
    ) -> Result<Found, StorageError> {
        let Some(prefix) = self.partition(false)? else {
            return Ok(Found::default());
        };
        let columns = self.layout.columns(def, scan.path);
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
        let order = if scan.descending {
            lsm::Order::Desc
        } else {
            lsm::Order::Asc
        };
        let skip = base.as_bytes().len();
        let (table, path) = (self.table, scan.path);
        let mut out = Found::default();
        let mut failed = None;
        let mut spent = 0usize;
        let mut cut = false;
        self.keys.visit(
            as_slice(&lower),
            as_slice(&upper),
            order,
            scan.limit,
            &mut |key, value| {
                if failed.is_some() || cut {
                    return;
                }
                let found = hit(key, value, skip, table, &columns, path).and_then(|hit| {
                    let body = match path {
                        Path::Ids if bodies > 0 && spent < scan.budget => {
                            spent = spent.saturating_add(value.len());
                            Some(Found::hold(&mut out.bodies, value)?)
                        }
                        Path::Ids if bodies > 0 => {
                            cut = true;
                            None
                        }
                        _ => None,
                    };
                    Ok((hit, body))
                });
                match found {
                    Ok(found) => out.hits.push(found),
                    Err(error) => failed = Some(error),
                }
            },
        )?;
        if let Some(error) = failed {
            return Err(error);
        }
        if path != Path::Ids {
            self.page_bodies(&prefix, &mut out, bodies, scan.budget)?;
        }
        Ok(out)
    }

    /// Reads the bodies of the first `bodies` hits of `out` in its order, in batches that double,
    /// until `budget` bytes are spent: a page of large documents stops early, and one of small ones
    /// reads in few batches. It reads at least one, and keeps the hit past the last body it read,
    /// which tells there are more.
    fn page_bodies(
        &mut self,
        prefix: &Key,
        out: &mut Found,
        bodies: usize,
        budget: usize,
    ) -> Result<(), StorageError> {
        let read = bodies.min(out.hits.len());
        let (mut start, mut width, mut spent) = (0, 1, 0usize);
        while start < read && spent < budget {
            let end = start.saturating_add(width).min(read);
            spent = spent.saturating_add(self.bodies(prefix, out, start..end)?);
            start = end;
            width = width.saturating_mul(2);
        }
        if start < read {
            out.hits.truncate(start + 1);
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
    ) -> Result<Found, StorageError> {
        let Some(prefix) = self.partition(false)? else {
            return Ok(Found::default());
        };
        let rows = prefix.clone().tag(ROWS);
        let skip = rows.as_bytes().len();
        let table = self.table;
        let columns = [ID, CREATION_TIME];
        let mut found = Vec::new();
        for tag in [MINTED, NAMED] {
            let base = rows.clone().tag(tag);
            let Some((from, to)) = id_span(table, &base, tag, lower, upper) else {
                continue;
            };
            let mut failed = None;
            self.keys.visit(
                as_slice(&from),
                as_slice(&to),
                lsm::Order::Asc,
                usize::MAX,
                &mut |key, value| {
                    if failed.is_some() {
                        return;
                    }
                    match hit(key, value, skip, table, &columns, Path::Ids) {
                        Ok(hit) if admits(hit.id()) => found.push(hit),
                        Ok(_) => {}
                        Err(error) => failed = Some(error),
                    }
                },
            )?;
            if let Some(error) = failed {
                return Err(error);
            }
        }
        let order = |hit: &Hit| {
            column(
                Key::default().fixed(&time(hit.creation_time)),
                table,
                ID,
                &ColValue::Text(hit.id().to_owned()),
            )
            .into_bytes()
        };
        let mut keyed: Vec<(Vec<u8>, Hit)> = found
            .into_iter()
            .map(|hit| {
                let hit = Hit {
                    creation_time: hit.creation_time,
                    columns: vec![
                        ColValue::Real(hit.creation_time),
                        ColValue::Text(hit.id().to_owned()),
                    ],
                    id_at: 1,
                };
                (order(&hit), hit)
            })
            .collect();
        keyed.sort_unstable_by(|left, right| left.0.cmp(&right.0));
        if scan.descending {
            keyed.reverse();
        }
        let after = scan.after.as_ref().map(|after| {
            after
                .iter()
                .zip([CREATION_TIME, ID])
                .fold(Key::default(), |key, (value, name)| {
                    column(key, table, name, value)
                })
                .into_bytes()
        });
        let hits = keyed
            .into_iter()
            .filter(|(key, _)| {
                after.as_ref().is_none_or(|after| {
                    if scan.descending {
                        key < after
                    } else {
                        key > after
                    }
                })
            })
            .take(scan.limit)
            .map(|(_, hit)| (hit, None))
            .collect();
        let mut out = Found {
            hits,
            bodies: Vec::new(),
        };
        self.page_bodies(&prefix, &mut out, bodies, scan.budget)?;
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

    /// Makes every search index hold `doc` for `id`, or nothing once it is `None`.
    fn search_write(
        &mut self,
        prefix: &Key,
        id: &str,
        doc: Option<&Doc>,
    ) -> Result<(), StorageError> {
        let layout = self.layout;
        if layout.search.is_empty() {
            return Ok(());
        }
        let fields = doc.map(|doc| layout.data.decode(&doc.data)).transpose()?;
        for index in &layout.search {
            let Some(base) = self.search_base(prefix, index, doc.is_some())? else {
                continue;
            };
            let entry = doc
                .zip(fields.as_ref())
                .map(|(doc, fields)| index.entry(fields, doc.creation_time));
            let mut search = super::search::Search::new(self.keys, base, self.table);
            let stored = search.head(id)?;
            // A collaborative text's terms follow its edits; a write of its row moves the head.
            if let (Some(entry), Some(stored), true) = (&entry, &stored, index.merged) {
                let head = super::search::Head {
                    length: stored.length,
                    ..entry.head.clone()
                };
                search.change(id, Some(stored), Some(&head), &[], &[])?;
                continue;
            }
            search.write(id, stored.as_ref(), entry.as_ref())?;
        }
        Ok(())
    }

    /// Moves the terms of the collaborative field `field` of `id` by what an edit `changed`: each
    /// pair's words before and after, counted apart, in every search index over it that holds the
    /// row.
    pub(crate) fn search_edit(
        &mut self,
        field: &str,
        id: &str,
        changed: &[(String, String)],
    ) -> Result<(), StorageError> {
        self.search_edit_run(field, id, changed)
    }

    fn search_edit_run(
        &mut self,
        field: &str,
        id: &str,
        changed: &[(String, String)],
    ) -> Result<(), StorageError> {
        let layout = self.layout;
        let Some(prefix) = self.partition(false)? else {
            return Ok(());
        };
        let mut words: Vec<(String, i64)> = Vec::new();
        for (before, after) in changed {
            for (text, sign) in [(before, -1i64), (after, 1)] {
                words.extend(
                    super::search::tokens(text)
                        .into_iter()
                        .map(|word| (word, sign)),
                );
            }
        }
        let length = words.iter().map(|(_, sign)| sign).sum::<i64>();
        words.sort_unstable_by(|left, right| left.0.cmp(&right.0));
        let mut delta: Vec<(String, i64)> = Vec::new();
        for (word, sign) in words {
            match delta.last_mut() {
                Some((last, by)) if *last == word => *by += sign,
                _ => delta.push((word, sign)),
            }
        }
        delta.retain(|(_, by)| *by != 0);
        if delta.is_empty() && length == 0 {
            return Ok(());
        }
        for index in layout
            .search
            .iter()
            .filter(|index| index.merged && index.field == field)
        {
            let Some(base) = self.search_base(&prefix, index, false)? else {
                continue;
            };
            super::search::Search::new(self.keys, base, self.table).adjust(id, &delta, length)?;
        }
        Ok(())
    }

    /// Indexes `text` as the rendered text of the collaborative field `field` of `id`, in every
    /// search index over it that holds the row.
    pub(crate) fn search_text(
        &mut self,
        field: &str,
        id: &str,
        text: &str,
    ) -> Result<(), StorageError> {
        self.search_text_run(field, id, text)
    }

    fn search_text_run(&mut self, field: &str, id: &str, text: &str) -> Result<(), StorageError> {
        let layout = self.layout;
        let Some(prefix) = self.partition(false)? else {
            return Ok(());
        };
        for index in layout
            .search
            .iter()
            .filter(|index| index.merged && index.field == field)
        {
            let Some(base) = self.search_base(&prefix, index, false)? else {
                continue;
            };
            let mut search = super::search::Search::new(self.keys, base, self.table);
            if let Some(head) = search.head(id)? {
                let entry =
                    super::search::Entry::new(text, head.creation_time, head.filters.clone());
                search.write(id, Some(&head), Some(&entry))?;
            }
        }
        Ok(())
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
        work(&mut super::search::Search::new(self.keys, base, self.table)).map(Some)
    }

    /// The documents `found` names, each by id and creation time, with their bodies, in order.
    pub(crate) fn found(&mut self, found: &[(String, f64)]) -> Result<Found, StorageError> {
        let Some(prefix) = self.partition(false)? else {
            return Err(StorageError::Unsatisfiable(
                "a search result names a missing partition".to_owned(),
            ));
        };
        let mut out = Found {
            hits: found
                .iter()
                .map(|(id, creation_time)| (Hit::new(id, *creation_time), None))
                .collect(),
            bodies: Vec::new(),
        };
        self.bodies(&prefix, &mut out, 0..found.len())?;
        Ok(out)
    }

    /// Reads the document each hit names in one batched read, its keys in ascending order so
    /// neighbouring rows share their engine seeks. The keys share one buffer, so a row costs no
    /// allocation of its own here.
    /// Reads the body of each hit of `out`; the bytes they were stored as.
    fn bodies(
        &mut self,
        prefix: &Key,
        found: &mut Found,
        range: std::ops::Range<usize>,
    ) -> Result<usize, StorageError> {
        let Found { hits, bodies } = found;
        let out = hits.get_mut(range).unwrap_or_default();
        if out.is_empty() {
            return Ok(0);
        }
        let mut key = prefix.clone().tag(ROWS);
        let width = key.as_bytes().len();
        let mut bytes = Vec::with_capacity(out.len() * (width + 20));
        let mut ends = Vec::with_capacity(out.len());
        for (hit, _) in out.iter() {
            key = id_field(key, self.table, hit.id());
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
        let mut order: Vec<usize> = (0..keys.len()).collect();
        // A creation-order scan of ids minted in order already reads its rows in key order.
        if !keys.windows(2).all(|pair| pair[0] <= pair[1]) {
            order.sort_unstable_by(|left, right| keys[*left].cmp(keys[*right]));
        }
        let sorted: Vec<&[u8]> = order.iter().map(|at| keys[*at]).collect();
        let mut failed = None;
        let mut read = 0usize;
        self.keys.read_many(&sorted, &mut |at, value| {
            read = read.saturating_add(value.len());
            match Found::hold(bodies, value) {
                Ok(body) => out[order[at]].1 = Some(body),
                Err(error) => failed = Some(error),
            }
        })?;
        if let Some(error) = failed {
            return Err(error);
        }
        match out.iter().find(|(_, doc)| doc.is_none()) {
            Some((hit, _)) => Err(StorageError::Unsatisfiable(format!(
                "an index entry names a missing document {}",
                hit.id()
            ))),
            None => Ok(read),
        }
    }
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

/// How many of a path's columns its keys hold: a row holds the id, and its value the creation
/// time.
fn width(path: Path, columns: &[&str]) -> usize {
    match path {
        Path::Ids => 1,
        _ => columns.len(),
    }
}

/// The keys a scan reads: its equalities and range under `base`, narrowed past its cursor.
fn range(
    base: &Key,
    table: &str,
    columns: &[&str],
    scan: &Scan,
) -> (Bound<Vec<u8>>, Bound<Vec<u8>>) {
    let at = |values: &[ColValue]| {
        values
            .iter()
            .zip(columns)
            .fold(base.clone(), |key, (value, name)| {
                column(key, table, name, value)
            })
    };
    let equal = at(&scan.equal);
    let mut lower = Bound::Included(equal.as_bytes().to_vec());
    let mut upper = Bound::Excluded(equal.end());
    let edge = |value: &ColValue| {
        let mut values = scan.equal.clone();
        values.push(value.clone());
        at(&values)
    };
    if let Some((value, inclusive)) = &scan.lower {
        let key = edge(value);
        lower = Bound::Included(if *inclusive {
            key.into_bytes()
        } else {
            key.end()
        });
    }
    if let Some((value, inclusive)) = &scan.upper {
        let key = edge(value);
        upper = Bound::Excluded(if *inclusive {
            key.end()
        } else {
            key.into_bytes()
        });
    }
    if let Some(after) = &scan.after {
        let key = at(after.get(..width(scan.path, columns)).unwrap_or(after)).into_bytes();
        if scan.descending {
            upper = Bound::Excluded(key);
        } else {
            lower = Bound::Excluded(key);
        }
    }
    (lower, upper)
}

#[cold]
fn decoded(what: &'static str) -> StorageError {
    StorageError::Decode {
        expected: what,
        index: 0,
        got: "another order key".to_owned(),
    }
}

/// The document an entry of `path` names, with the path's column values.
fn hit(
    key: &[u8],
    value: &[u8],
    skip: usize,
    table: &str,
    columns: &[&str],
    path: Path,
) -> Result<Hit, StorageError> {
    let mut fields = Fields::new(key, skip);
    let mut values = Vec::with_capacity(columns.len());
    for name in columns.iter().take(width(path, columns)) {
        values.push(read_column(&mut fields, table, name)?);
    }
    let named = |name: &str| {
        columns
            .iter()
            .position(|held| *held == name)
            .filter(|at| *at < values.len())
    };
    let Some(id_at) = named(ID).filter(|at| matches!(values[*at], ColValue::Text(_))) else {
        return Err(decoded("a document id"));
    };
    let creation_time = match (path, named(CREATION_TIME).map(|at| &values[at])) {
        (Path::Ids, _) => stored_time(value)?,
        (_, Some(ColValue::Real(creation_time))) => *creation_time,
        _ => return Err(decoded("a creation time")),
    };
    if path == Path::Ids {
        values.push(ColValue::Real(creation_time));
    }
    Ok(Hit {
        creation_time,
        columns: values,
        id_at,
    })
}

fn as_slice(bound: &Bound<Vec<u8>>) -> Bound<&[u8]> {
    match bound {
        Bound::Included(key) => Bound::Included(key.as_slice()),
        Bound::Excluded(key) => Bound::Excluded(key.as_slice()),
        Bound::Unbounded => Bound::Unbounded,
    }
}
