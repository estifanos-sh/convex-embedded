//! A table's documents, per generation and identity, in three keyspaces under one prefix
//! `[DOCUMENTS][generation][table][identity]`:
//!
//! - rows, clustered in creation order: `[ROWS][creation time][id]` → the document's data and its
//!   declared columns' index keys, so reading a table in creation order is one sequential scan;
//! - ids: `[IDS][id]` → the creation time, so a point read is two point reads;
//! - index entries: `[INDEX][index][column…]` → empty, the columns being the index's physical
//!   ones, which end with the creation time and id, so an entry names its row without a lookup.
//!
//! Every column is its value's order key (`ColValue::encode_key`) as a byte field, so keys order
//! as the values do; a creation time is always a real and an id always text.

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
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Layout {
    pub(crate) indexes: Vec<Index>,
}

/// A stored document: its creation time, data, and its declared columns' order keys.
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
        Self { indexes }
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

/// `value` as a column of `name` holds it: a creation time is a real and an id text.
fn column(name: &str, value: &ColValue) -> ColValue {
    match (name, value) {
        (CREATION_TIME, ColValue::Integer(int)) => ColValue::Real(crate::clock::float(*int)),
        _ => value.clone(),
    }
}

impl Doc {
    fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(
            8 + self.data.len() + self.cols.iter().map(|col| 4 + col.len()).sum::<usize>(),
        );
        out.extend_from_slice(&length(self.data.len()).to_le_bytes());
        out.extend_from_slice(self.data.as_bytes());
        out.extend_from_slice(&length(self.cols.len()).to_le_bytes());
        for col in &self.cols {
            out.extend_from_slice(&length(col.len()).to_le_bytes());
            out.extend_from_slice(col);
        }
        out
    }

    fn decode(creation_time: f64, bytes: &[u8]) -> Result<Self, StorageError> {
        let corrupt = || decoded("a stored document");
        let mut rest = bytes;
        let take = |rest: &mut &[u8]| -> Result<Vec<u8>, StorageError> {
            let size = rest.get(..4).ok_or_else(corrupt)?;
            let size = u32::from_le_bytes(size.try_into().map_err(|_| corrupt())?) as usize;
            let field = rest.get(4..4 + size).ok_or_else(corrupt)?.to_vec();
            *rest = &rest[4 + size..];
            Ok(field)
        };
        let data = String::from_utf8(take(&mut rest)?).map_err(|_| corrupt())?;
        let count = rest.get(..4).ok_or_else(corrupt)?;
        let count = u32::from_le_bytes(count.try_into().map_err(|_| corrupt())?) as usize;
        rest = &rest[4..];
        let cols = (0..count)
            .map(|_| take(&mut rest))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            creation_time,
            data,
            cols,
        })
    }
}

fn length(size: usize) -> u32 {
    u32::try_from(size).unwrap_or(u32::MAX)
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
    prefix: Key,
}

impl<'t> Keys<'t> {
    pub(crate) fn documents<'k>(
        &'k mut self,
        table: &str,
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
        let table = Key::new(DOCUMENTS).int(generation).text(table);
        let width = table.as_bytes().len();
        let identity = |key: &[u8]| -> Result<String, StorageError> {
            String::from_utf8(Fields::new(key, width).bytes()?).map_err(|_| decoded("a partition"))
        };
        let mut seek = table.as_bytes().to_vec();
        if let Some(after) = after {
            let held = identity(after)?;
            let partition = table.clone().text(&held);
            let found = self.stored_rows(&partition, Bound::Excluded(after), limit)?;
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
            let found = self.stored_rows(&partition, Bound::Included(&start), limit)?;
            if !found.is_empty() {
                return Ok(Some((held, found)));
            }
            seek = partition.end();
        }
    }

    fn stored_rows(
        &mut self,
        partition: &Key,
        lower: Bound<&[u8]>,
        limit: usize,
    ) -> Result<Vec<Stored>, StorageError> {
        let rows = partition.clone().tag(ROWS);
        let width = rows.as_bytes().len();
        self.scan(lower, Bound::Excluded(&rows.end()), lsm::Order::Asc, limit)?
            .into_iter()
            .map(|(key, value)| {
                let mut fields = Fields::new(&key, width);
                let Some(ColValue::Real(creation_time)) = ColValue::decode_key(&fields.bytes()?)
                else {
                    return Err(decoded("a creation time"));
                };
                let Some(ColValue::Text(id)) = ColValue::decode_key(&fields.bytes()?) else {
                    return Err(decoded("a document id"));
                };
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
        self.prefix
            .clone()
            .tag(ROWS)
            .bytes(&ColValue::Real(creation_time).encode_key())
            .bytes(&ColValue::Text(id.to_owned()).encode_key())
    }

    fn id_key(&self, id: &str) -> Key {
        self.prefix
            .clone()
            .tag(IDS)
            .bytes(&ColValue::Text(id.to_owned()).encode_key())
    }

    fn index_prefix(&self, index: &Index) -> Key {
        self.prefix.clone().tag(INDEX).text(&index.name)
    }

    fn index_key(&self, index: &Index, id: &str, doc: &Doc) -> Key {
        let mut key = self.index_prefix(index);
        for source in &index.columns {
            key = match source {
                Source::CreationTime => key.bytes(&ColValue::Real(doc.creation_time).encode_key()),
                Source::Id => key.bytes(&ColValue::Text(id.to_owned()).encode_key()),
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

    /// Writes `doc` under `id`, replacing what the id held and every index entry it had.
    pub(crate) fn write(&mut self, id: &str, doc: &Doc) -> Result<(), StorageError> {
        if let Some(old) = self.read(id)? {
            self.unindex(id, &old);
            if old.creation_time.to_bits() != doc.creation_time.to_bits() {
                let stale = self.row_key(old.creation_time, id);
                self.keys.delete(stale.into_bytes());
            }
        }
        let row = self.row_key(doc.creation_time, id);
        self.keys.write(row.into_bytes(), doc.encode());
        let key = self.id_key(id);
        self.keys.write(
            key.into_bytes(),
            doc.creation_time.to_bits().to_be_bytes().to_vec(),
        );
        for index in &self.layout.indexes {
            let entry = self.index_key(index, id, doc);
            self.keys.write(entry.into_bytes(), Vec::new());
        }
        Ok(())
    }

    fn unindex(&mut self, id: &str, doc: &Doc) {
        for index in &self.layout.indexes {
            let entry = self.index_key(index, id, doc);
            self.keys.delete(entry.into_bytes());
        }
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
        self.unindex(id, &doc);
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
            .map(|(key, _)| {
                let mut fields = Fields::new(key, rows.as_bytes().len());
                match ColValue::decode_key(&fields.bytes()?) {
                    Some(ColValue::Real(creation_time)) => Ok(creation_time),
                    _ => Err(StorageError::Decode {
                        expected: "a creation time",
                        index: 0,
                        got: "another order key".to_owned(),
                    }),
                }
            })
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
        let (lower, upper) = range(&base, &columns, scan);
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
            let hit = hit(&key, &value, base.as_bytes().len(), &columns, scan.path)?;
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
fn range(base: &Key, columns: &[String], scan: &Scan) -> (Bound<Vec<u8>>, Bound<Vec<u8>>) {
    let at = |values: &[ColValue]| {
        values
            .iter()
            .zip(columns)
            .fold(base.clone(), |key, (value, name)| {
                key.bytes(&column(name, value).encode_key())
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
    columns: &[String],
    path: Path,
) -> Result<Hit, StorageError> {
    let mut fields = Fields::new(key, skip);
    let mut values = Vec::with_capacity(columns.len());
    for _ in 0..width(path, columns) {
        values.push(
            ColValue::decode_key(&fields.bytes()?)
                .ok_or_else(|| decoded("a document order key"))?,
        );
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
