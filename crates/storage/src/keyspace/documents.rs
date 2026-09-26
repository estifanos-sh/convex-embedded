//! A table's documents, per generation and identity, in three keyspaces under one prefix
//! `[DOCUMENTS][generation][table][identity]`:
//!
//! - rows, clustered in creation order: `[ROWS][creation time][id]` → the document's data alone,
//!   so reading a table in creation order is one sequential scan;
//! - ids: `[IDS][id]` → the creation time, so a point read is two point reads;
//! - index entries: `[INDEX][index][column…]` → empty, the columns being the index's physical
//!   ones, which end with the creation time and id, so an entry names its row without a lookup.
//!
//! A creation time is its real's eight order-key bytes. An id the runtime minted for the table
//! (`<table>|<32 hex>`) is its sixteen bytes after a tag, and any other id its text after another
//! tag. A declared column is its value's order key (`ColValue::encode_key`) as a byte field, so
//! keys order as the values do. The row keeps no copy of its index keys: an update or delete
//! derives the old ones from the stored data, so an entry the write leaves unchanged is not
//! rewritten.

use std::ops::Bound;

use super::key::{Fields, Key};
use super::Keys;
use crate::error::StorageError;
use crate::types::{ColValue, TableDef};

const DOCUMENTS: u8 = 0x10;
const ROWS: u8 = 0;
const IDS: u8 = 1;
const INDEX: u8 = 2;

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

/// How a table's documents are kept: the indexes that hold entries. `by_id` is the id keyspace
/// and `by_creation_time` the rows' own order, so neither holds entries.
#[derive(Clone, Debug)]
pub(crate) struct Layout {
    pub(crate) indexes: Vec<Index>,
    /// The table whose documents these are, and whose declared columns index them.
    def: TableDef,
}

/// A stored document: its creation time, data, and its declared columns' order keys, which only a
/// write carries; a read derives them from the data when it needs them.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Doc {
    pub(crate) creation_time: f64,
    pub(crate) data: String,
    pub(crate) cols: Vec<Vec<u8>>,
}

/// The key a document scan reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Path {
    /// The rows, in creation order: columns `(creation time, id)`.
    Rows,
    /// The ids, in id order: columns `(id)`.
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
}

/// One document a scan found: its id, creation time, and the path's column values.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Hit {
    pub(crate) id: String,
    pub(crate) creation_time: f64,
    pub(crate) columns: Vec<ColValue>,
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
        Self {
            indexes,
            def: def.clone(),
        }
    }

    /// The declared columns' order keys a stored document's data holds.
    fn cols(&self, data: &str) -> Result<Vec<Vec<u8>>, StorageError> {
        let fields = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(data)
            .map_err(|_| decoded("a stored document object"))?;
        Ok(crate::field::extract_cols(&self.def, &fields)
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
    pub(crate) fn columns(&self, def: &TableDef, path: Path) -> Vec<String> {
        match path {
            Path::Rows => vec![CREATION_TIME.to_owned(), ID.to_owned()],
            Path::Ids => vec![ID.to_owned(), CREATION_TIME.to_owned()],
            Path::Index(at) => self.indexes[at]
                .columns
                .iter()
                .map(|source| match source {
                    Source::CreationTime => CREATION_TIME.to_owned(),
                    Source::Id => ID.to_owned(),
                    Source::Column(at) => def
                        .columns
                        .get(*at)
                        .map_or_else(String::new, |column| column.name.clone()),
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

fn id_field(key: Key, table: &str, id: &str) -> Key {
    match minted(table, id) {
        Some(bytes) => key.tag(MINTED).fixed(&bytes),
        None => key.tag(NAMED).text(id),
    }
}

fn read_id(fields: &mut Fields<'_>, table: &str) -> Result<String, StorageError> {
    match fields.tag()? {
        MINTED => {
            let bytes = fields.fixed(16)?;
            let mut id = String::with_capacity(table.len() + 33);
            id.push_str(table);
            id.push('|');
            for byte in bytes {
                id.push(char::from(b"0123456789abcdef"[usize::from(byte >> 4)]));
                id.push(char::from(b"0123456789abcdef"[usize::from(byte & 0xF)]));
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
        self.data.as_bytes().to_vec()
    }

    fn decode(creation_time: f64, bytes: &[u8]) -> Result<Self, StorageError> {
        Ok(Self {
            creation_time,
            data: String::from_utf8(bytes.to_vec()).map_err(|_| decoded("a stored document"))?,
            cols: Vec::new(),
        })
    }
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
    prefix: Key,
}

impl<'t> Keys<'t> {
    pub(crate) fn documents<'k>(
        &'k mut self,
        table: &'k str,
        identity: &str,
        layout: &'k Layout,
    ) -> Documents<'k, 't> {
        let prefix = Key::new(DOCUMENTS)
            .int(self.generation)
            .text(table)
            .text(identity);
        Documents {
            keys: self,
            layout,
            table,
            prefix,
        }
    }

    /// Deletes every document of every table in `generation`.
    pub(crate) fn documents_drop_generation(&mut self, generation: i64) {
        let prefix = Key::new(DOCUMENTS).int(generation);
        self.delete_range(prefix.as_bytes().to_vec(), prefix.end());
    }

    /// Up to `limit` documents of `table` in `generation` past `after`, the key of a document an
    /// earlier page returned, all in one identity's partition, with that identity; `None` past
    /// the last. Partitions go in order and each one's rows in creation order: its rows are one
    /// range, and its id and index entries are skipped by one seek past the partition.
    pub(crate) fn documents_rows(
        &mut self,
        generation: i64,
        table: &str,
        after: Option<&[u8]>,
        limit: usize,
    ) -> Result<Option<(String, Vec<Stored>)>, StorageError> {
        let table_name = table;
        let table = Key::new(DOCUMENTS).int(generation).text(table);
        let width = table.as_bytes().len();
        let identity = |key: &[u8]| -> Result<String, StorageError> {
            String::from_utf8(Fields::new(key, width).bytes()?).map_err(|_| decoded("a partition"))
        };
        let mut seek = table.as_bytes().to_vec();
        if let Some(after) = after {
            let held = identity(after)?;
            let partition = table.clone().text(&held);
            let found = self.stored_rows(&partition, table_name, Bound::Excluded(after), limit)?;
            if !found.is_empty() {
                return Ok(Some((held, found)));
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
            let partition = table.clone().text(&held);
            let start = partition.clone().tag(ROWS).into_bytes();
            let found = self.stored_rows(&partition, table_name, Bound::Included(&start), limit)?;
            if !found.is_empty() {
                return Ok(Some((held, found)));
            }
            seek = partition.end();
        }
    }

    fn stored_rows(
        &mut self,
        partition: &Key,
        table: &str,
        lower: Bound<&[u8]>,
        limit: usize,
    ) -> Result<Vec<Stored>, StorageError> {
        let rows = partition.clone().tag(ROWS);
        let width = rows.as_bytes().len();
        self.scan(lower, Bound::Excluded(&rows.end()), lsm::Order::Asc, limit)?
            .into_iter()
            .map(|(key, value)| {
                let mut fields = Fields::new(&key, width);
                let creation_time = read_time(&mut fields)?;
                let id = read_id(&mut fields, table)?;
                Ok(Stored {
                    id,
                    doc: Doc::decode(creation_time, &value)?,
                    key,
                })
            })
            .collect()
    }

    /// Deletes every document of `generation` except those of `kept` tables.
    pub(crate) fn documents_drop_except(&mut self, generation: i64, kept: &[&str]) {
        let prefix = Key::new(DOCUMENTS).int(generation);
        let mut tables: Vec<Key> = kept
            .iter()
            .map(|table| prefix.clone().text(table))
            .collect();
        tables.sort();
        let mut lower = prefix.as_bytes().to_vec();
        for table in tables {
            self.delete_range(lower, table.as_bytes().to_vec());
            lower = table.end();
        }
        self.delete_range(lower, prefix.end());
    }

    /// Deletes the index entries of one identity's partition of `table` in `generation`.
    pub(crate) fn documents_unindex(&mut self, generation: i64, table: &str, identity: &str) {
        let entries = Key::new(DOCUMENTS)
            .int(generation)
            .text(table)
            .text(identity)
            .tag(INDEX);
        self.delete_range(entries.as_bytes().to_vec(), entries.end());
    }

    /// Deletes every document in every generation.
    pub(crate) fn documents_drop_all(&mut self) {
        let prefix = Key::new(DOCUMENTS);
        self.delete_range(prefix.as_bytes().to_vec(), prefix.end());
    }
}

impl Documents<'_, '_> {
    fn row_key(&self, creation_time: f64, id: &str) -> Key {
        let key = self.prefix.clone().tag(ROWS).fixed(&time(creation_time));
        id_field(key, self.table, id)
    }

    fn id_key(&self, id: &str) -> Key {
        id_field(self.prefix.clone().tag(IDS), self.table, id)
    }

    fn index_prefix(&self, index: &Index) -> Key {
        self.prefix.clone().tag(INDEX).text(&index.name)
    }

    fn index_key(&self, index: &Index, id: &str, doc: &Doc) -> Key {
        let mut key = self.index_prefix(index);
        for source in &index.columns {
            key = match source {
                Source::CreationTime => key.fixed(&time(doc.creation_time)),
                Source::Id => id_field(key, self.table, id),
                Source::Column(at) => {
                    key.bytes(doc.cols.get(*at).map_or(&[0x00][..], Vec::as_slice))
                }
            };
        }
        key
    }

    fn creation_time(&mut self, id: &str) -> Result<Option<f64>, StorageError> {
        let key = self.id_key(id);
        Ok(self.keys.read(key.as_bytes())?.and_then(|bytes| {
            Some(f64::from_bits(u64::from_be_bytes(
                bytes.get(..8)?.try_into().ok()?,
            )))
        }))
    }

    fn fetch(&mut self, creation_time: f64, id: &str) -> Result<Option<Doc>, StorageError> {
        let key = self.row_key(creation_time, id);
        self.keys
            .read(key.as_bytes())?
            .map(|bytes| Doc::decode(creation_time, &bytes))
            .transpose()
    }

    pub(crate) fn read(&mut self, id: &str) -> Result<Option<Doc>, StorageError> {
        match self.creation_time(id)? {
            Some(creation_time) => self.fetch(creation_time, id),
            None => Ok(None),
        }
    }

    pub(crate) fn has(&mut self, id: &str) -> Result<bool, StorageError> {
        Ok(self.creation_time(id)?.is_some())
    }

    /// Writes `doc` under `id`, replacing what the id held; of its index entries, only those whose
    /// keys change are deleted and written.
    pub(crate) fn write(&mut self, id: &str, doc: &Doc) -> Result<(), StorageError> {
        let held = self.creation_time(id)?;
        let old = match held {
            Some(creation_time) if !self.layout.indexes.is_empty() => self
                .fetch(creation_time, id)?
                .map(|old| self.with_cols(old))
                .transpose()?,
            _ => None,
        };
        for index in &self.layout.indexes {
            let entry = self.index_key(index, id, doc);
            if let Some(old) = &old {
                let stale = self.index_key(index, id, old);
                if stale == entry {
                    continue;
                }
                self.keys.delete(stale.into_bytes());
            }
            self.keys.write(entry.into_bytes(), Vec::new());
        }
        match held {
            Some(creation_time) if creation_time.to_bits() == doc.creation_time.to_bits() => {}
            Some(creation_time) => {
                let stale = self.row_key(creation_time, id);
                self.keys.delete(stale.into_bytes());
                self.write_id(id, doc.creation_time);
            }
            None => self.write_id(id, doc.creation_time),
        }
        let row = self.row_key(doc.creation_time, id);
        self.keys.write(row.into_bytes(), doc.encode());
        Ok(())
    }

    fn write_id(&mut self, id: &str, creation_time: f64) {
        let key = self.id_key(id);
        self.keys.write(
            key.into_bytes(),
            creation_time.to_bits().to_be_bytes().to_vec(),
        );
    }

    /// Writes every index entry of `doc`, for a partition whose entries were dropped.
    pub(crate) fn index(&mut self, id: &str, doc: &Doc) {
        for index in &self.layout.indexes {
            let entry = self.index_key(index, id, doc);
            self.keys.write(entry.into_bytes(), Vec::new());
        }
    }

    fn unindex(&mut self, id: &str, doc: &Doc) {
        for index in &self.layout.indexes {
            let entry = self.index_key(index, id, doc);
            self.keys.delete(entry.into_bytes());
        }
    }

    /// `doc` with the order keys its data holds, which its index entries were written under.
    fn with_cols(&self, mut doc: Doc) -> Result<Doc, StorageError> {
        doc.cols = self.layout.cols(&doc.data)?;
        Ok(doc)
    }

    /// Replaces the data of the document `id` holds, keeping its columns; `false` when it holds
    /// none.
    pub(crate) fn update_data(&mut self, id: &str, data: String) -> Result<bool, StorageError> {
        let Some(mut doc) = self.read(id)? else {
            return Ok(false);
        };
        doc.data = data;
        let row = self.row_key(doc.creation_time, id);
        self.keys.write(row.into_bytes(), doc.encode());
        Ok(true)
    }

    /// Deletes the document `id` holds with its index entries; `false` when it holds none.
    pub(crate) fn delete(&mut self, id: &str) -> Result<bool, StorageError> {
        let Some(doc) = self.read(id)? else {
            return Ok(false);
        };
        if !self.layout.indexes.is_empty() {
            let doc = self.with_cols(doc.clone())?;
            self.unindex(id, &doc);
        }
        let row = self.row_key(doc.creation_time, id);
        self.keys.delete(row.into_bytes());
        let key = self.id_key(id);
        self.keys.delete(key.into_bytes());
        Ok(true)
    }

    /// Deletes every document of the partition.
    pub(crate) fn clear(&mut self) {
        self.keys
            .delete_range(self.prefix.as_bytes().to_vec(), self.prefix.end());
    }

    /// The latest creation time any document of the partition holds.
    pub(crate) fn watermark(&mut self) -> Result<Option<f64>, StorageError> {
        let rows = self.prefix.clone().tag(ROWS);
        let last = self.keys.scan(
            Bound::Included(rows.as_bytes()),
            Bound::Excluded(&rows.end()),
            lsm::Order::Desc,
            1,
        )?;
        last.first()
            .map(|(key, _)| read_time(&mut Fields::new(key, rows.as_bytes().len())))
            .transpose()
    }

    /// The documents a scan finds, in its order, with their bodies when `bodies`.
    pub(crate) fn scan(
        &mut self,
        def: &TableDef,
        scan: &Scan,
        bodies: bool,
    ) -> Result<Vec<(Hit, Option<Doc>)>, StorageError> {
        let columns = self.layout.columns(def, scan.path);
        let base = match scan.path {
            Path::Rows => self.prefix.clone().tag(ROWS),
            Path::Ids => self.prefix.clone().tag(IDS),
            Path::Index(at) => self.index_prefix(&self.layout.indexes[at]),
        };
        let (lower, upper) = range(&base, self.table, &columns, scan);
        let order = if scan.descending {
            lsm::Order::Desc
        } else {
            lsm::Order::Asc
        };
        let entries = self
            .keys
            .scan(as_slice(&lower), as_slice(&upper), order, scan.limit)?;
        let mut out = Vec::with_capacity(entries.len());
        for (key, value) in entries {
            let hit = hit(
                &key,
                &value,
                base.as_bytes().len(),
                self.table,
                &columns,
                scan.path,
            )?;
            let doc = match (bodies, scan.path) {
                (false, _) => None,
                (true, Path::Rows) => Some(Doc::decode(hit.creation_time, &value)?),
                (true, _) => Some(self.fetch(hit.creation_time, &hit.id)?.ok_or_else(|| {
                    StorageError::Unsatisfiable(format!(
                        "an index entry names a missing document {}",
                        hit.id
                    ))
                })?),
            };
            out.push((hit, doc));
        }
        Ok(out)
    }
}

/// How many of a path's columns its keys hold: an id entry holds the id, and its value the
/// creation time.
fn width(path: Path, columns: &[String]) -> usize {
    match path {
        Path::Ids => 1,
        _ => columns.len(),
    }
}

/// The keys a scan reads: its equalities and range under `base`, narrowed past its cursor.
fn range(
    base: &Key,
    table: &str,
    columns: &[String],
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
    columns: &[String],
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
            .position(|held| held == name)
            .and_then(|at| values.get(at))
            .cloned()
    };
    let Some(ColValue::Text(id)) = named(ID) else {
        return Err(decoded("a document id"));
    };
    let creation_time = match (path, named(CREATION_TIME)) {
        (Path::Ids, _) => f64::from_bits(u64::from_be_bytes(
            value
                .get(..8)
                .and_then(|word| word.try_into().ok())
                .ok_or_else(|| decoded("a creation time"))?,
        )),
        (_, Some(ColValue::Real(creation_time))) => creation_time,
        _ => return Err(decoded("a creation time")),
    };
    if path == Path::Ids {
        values.push(ColValue::Real(creation_time));
    }
    Ok(Hit {
        id,
        creation_time,
        columns: values,
    })
}

fn as_slice(bound: &Bound<Vec<u8>>) -> Bound<&[u8]> {
    match bound {
        Bound::Included(key) => Bound::Included(key.as_slice()),
        Bound::Excluded(key) => Bound::Excluded(key.as_slice()),
        Bound::Unbounded => Bound::Unbounded,
    }
}
