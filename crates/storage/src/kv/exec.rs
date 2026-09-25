use std::ops::Bound;
use std::sync::Arc;

use rustc_hash::FxHashMap;
use turso_core::Value;

use super::shape::{Filter, Index, Shape, ROWID_COLUMN};
use super::sql::Statement;
use super::tuple;
use crate::error::StorageError;
use crate::sql::bootstrap::generation_identifier;

/// Entries one engine scan reads before a table scan resumes past them.
const CHUNK: usize = 256;

/// One statement's work over the transaction it runs in: table rows kept with their indexes, and
/// the rows it answers.
pub(crate) struct Exec<'t> {
    txn: &'t mut lsm::Transaction,
    catalog: &'t mut FxHashMap<String, Arc<Shape>>,
    statements: &'t mut FxHashMap<String, Arc<Statement>>,
    generation: i64,
    /// Rows the statement wrote or deleted.
    pub(crate) changes: i64,
    /// Rows the statement answers.
    pub(crate) rows: Vec<Vec<Value>>,
    /// Engine keys the statement read and wrote: the work a cost gate counts.
    pub(crate) work: u64,
}

/// Where a scan starts or stops within a key: a run of its leading column values, and whether
/// the keys that begin with them are inside. An empty run is the whole key.
#[derive(Clone, Debug)]
pub(crate) enum Edge {
    Including(Vec<Value>),
    Excluding(Vec<Value>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Direction {
    Asc,
    Desc,
}

pub(crate) fn engine(error: lsm::Error) -> StorageError {
    match error {
        lsm::Error::Indeterminate => {
            StorageError::CommitIndeterminate(Box::new(StorageError::Engine(error)))
        }
        lsm::Error::Ended => StorageError::Ended,
        other => StorageError::Engine(other),
    }
}

impl<'t> Exec<'t> {
    pub(crate) fn new(
        txn: &'t mut lsm::Transaction,
        catalog: &'t mut FxHashMap<String, Arc<Shape>>,
        statements: &'t mut FxHashMap<String, Arc<Statement>>,
        generation: i64,
    ) -> Self {
        Self {
            txn,
            catalog,
            statements,
            generation,
            changes: 0,
            rows: Vec::new(),
            work: 0,
        }
    }

    pub(crate) fn emit(&mut self, row: Vec<Value>) {
        self.rows.push(row);
    }

    /// Runs a statement of the SQL subset within this one and answers its rows.
    pub(crate) fn sql(
        &mut self,
        sql: &str,
        params: &[Value],
    ) -> Result<Vec<Vec<Value>>, StorageError> {
        let statement = self.statement(sql)?;
        let outer = std::mem::take(&mut self.rows);
        let ran = statement.run(self, params);
        let rows = std::mem::replace(&mut self.rows, outer);
        ran.map(|()| rows)
    }

    /// `sql` as the engine reads it, read once per driver.
    pub(crate) fn statement(&mut self, sql: &str) -> Result<Arc<Statement>, StorageError> {
        if let Some(statement) = self.statements.get(sql) {
            return Ok(Arc::clone(statement));
        }
        let statement = Arc::new(Statement::read(sql)?);
        self.statements
            .insert(sql.to_owned(), Arc::clone(&statement));
        Ok(statement)
    }

    /// The name `table` has in the store's active generation.
    pub(crate) fn physical(&self, table: &str) -> String {
        generation_identifier(table, self.generation)
    }

    /// The table named `table` in the active generation.
    pub(crate) fn table(&mut self, table: &str) -> Result<Arc<Shape>, StorageError> {
        let name = self.physical(table);
        self.shape(&name)?
            .ok_or_else(|| StorageError::Unsatisfiable(format!("no such table: {name}")))
    }

    /// The table stored under exactly `name`, if the store holds it.
    pub(crate) fn shape(&mut self, name: &str) -> Result<Option<Arc<Shape>>, StorageError> {
        if let Some(shape) = self.catalog.get(name) {
            return Ok(Some(Arc::clone(shape)));
        }
        let Some(bytes) = self.txn.read(&Shape::catalog_key(name)).map_err(engine)? else {
            return Ok(None);
        };
        let shape = Arc::new(Shape::decode(&bytes)?);
        self.catalog.insert(name.to_owned(), Arc::clone(&shape));
        Ok(Some(shape))
    }

    /// Creates `shape` under its generation's name unless a table already holds that name.
    pub(crate) fn create(&mut self, shape: &Shape) -> Result<(), StorageError> {
        let shape = shape.named(self.physical(&shape.name));
        if self.shape(&shape.name)?.is_some() {
            return Ok(());
        }
        self.txn
            .write(Shape::catalog_key(&shape.name), shape.encode());
        self.catalog.insert(shape.name.clone(), Arc::new(shape));
        Ok(())
    }

    /// Adds an index to an existing table, entering every row it holds.
    pub(crate) fn create_index(
        &mut self,
        table: &str,
        index: &str,
        columns: &[String],
        unique: bool,
        filter: Vec<Filter<String>>,
    ) -> Result<(), StorageError> {
        let shape = self.table(table)?;
        let index = self.physical(index);
        if shape.indexes.iter().any(|held| held.name == index) {
            return Ok(());
        }
        let position = |column: &String| {
            shape.column(column).ok_or_else(|| {
                StorageError::Unsatisfiable(format!("no column {column} on {}", shape.name))
            })
        };
        let columns = columns
            .iter()
            .map(position)
            .collect::<Result<Vec<_>, _>>()?;
        let filter = filter
            .into_iter()
            .map(|clause| {
                let mut missing = None;
                let mapped = clause.map(|column| {
                    position(&column).unwrap_or_else(|error| {
                        missing = Some(error);
                        0
                    })
                });
                missing.map_or(Ok(mapped), Err)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut grown = (*shape).clone();
        grown.indexes.push(Index {
            name: index,
            columns,
            unique,
            filter,
        });
        let at = grown.indexes.len() - 1;
        let prefix = grown.rows();
        let mut after = None;
        loop {
            let lower = after
                .as_ref()
                .map_or(Bound::Included(prefix.as_slice()), |key: &Vec<u8>| {
                    Bound::Excluded(key.as_slice())
                });
            let upper = tuple::successor(&prefix);
            let chunk = self
                .txn
                .scan(
                    lower,
                    upper.as_deref().map_or(Bound::Unbounded, Bound::Excluded),
                    lsm::Order::Asc,
                    CHUNK,
                )
                .map_err(engine)?;
            for (_, value) in &chunk {
                let row = tuple::decode(value)?;
                if grown.indexes[at].holds(&row) {
                    self.txn.write(grown.index_key(at, &row), Vec::new());
                }
            }
            match chunk.last() {
                Some((key, _)) if chunk.len() == CHUNK => after = Some(key.clone()),
                _ => break,
            }
        }
        self.txn
            .write(Shape::catalog_key(&grown.name), grown.encode());
        self.catalog.insert(grown.name.clone(), Arc::new(grown));
        Ok(())
    }

    /// Deletes a table stored under exactly `name`, with its rows and indexes.
    pub(crate) fn drop_table(&mut self, name: &str) -> Result<(), StorageError> {
        let Some(shape) = self.shape(name)? else {
            return Ok(());
        };
        let rows = shape.rows();
        self.range_delete(&rows);
        for index in 0..shape.indexes.len() {
            self.range_delete(&shape.index_prefix(Some(index)));
        }
        self.txn.delete(Shape::catalog_key(name));
        self.catalog.remove(name);
        Ok(())
    }

    fn range_delete(&mut self, prefix: &[u8]) {
        match tuple::successor(prefix) {
            Some(upper) => self.txn.delete_range(prefix.to_vec(), upper),
            None => self
                .txn
                .delete_range(prefix.to_vec(), vec![0xFF; prefix.len() + 1]),
        }
    }

    /// Every table the store holds, by stored name.
    pub(crate) fn tables(&mut self) -> Result<Vec<String>, StorageError> {
        let lower = Shape::catalog_key("");
        let upper = Shape::catalog_end();
        self.txn
            .scan(
                Bound::Included(lower.get(..1).unwrap_or_default()),
                Bound::Excluded(upper.as_slice()),
                lsm::Order::Asc,
                usize::MAX,
            )
            .map_err(engine)?
            .iter()
            .map(|(key, _)| Shape::catalog_name(key))
            .collect()
    }

    pub(crate) fn get(
        &mut self,
        shape: &Shape,
        key: &[Value],
    ) -> Result<Option<Vec<Value>>, StorageError> {
        self.work += 1;
        self.txn
            .read(&shape.row_key(key))
            .map_err(engine)?
            .map(|bytes| tuple::decode(&bytes))
            .transpose()
    }

    /// Writes `row` over whatever its primary key held, keeping every index; answers what it
    /// replaced.
    pub(crate) fn put(
        &mut self,
        shape: &Shape,
        row: Vec<Value>,
    ) -> Result<Option<Vec<Value>>, StorageError> {
        let mut row: Vec<Value> = row
            .into_iter()
            .zip(&shape.types)
            .map(|(value, kind)| kind.convert(value))
            .collect();
        if let Some(at) = shape.column(ROWID_COLUMN) {
            if matches!(row[at], Value::Null) {
                row[at] = self.next_rowid(shape)?;
            }
        }
        let key = shape.row_key_of(&row);
        let old = if shape.indexes.is_empty() {
            None
        } else {
            self.txn
                .read(&key)
                .map_err(engine)?
                .map(|bytes| tuple::decode(&bytes))
                .transpose()?
        };
        for (index, held) in shape.indexes.iter().enumerate() {
            let entry = held.holds(&row).then(|| shape.index_key(index, &row));
            let stale = old
                .as_ref()
                .filter(|old| held.holds(old))
                .map(|old| shape.index_key(index, old));
            if entry == stale {
                continue;
            }
            if let Some(stale) = stale {
                self.txn.delete(stale);
            }
            if let Some(entry) = entry {
                self.txn.write(entry, Vec::new());
            }
        }
        self.txn.write(key, tuple::encode(&row));
        self.work += 1 + shape.indexes.len() as u64;
        self.changes += 1;
        Ok(old)
    }

    /// One past the largest row id the table holds, or 1.
    fn next_rowid(&mut self, shape: &Shape) -> Result<Value, StorageError> {
        let index = shape
            .indexes
            .iter()
            .position(|held| held.name == ROWID_COLUMN)
            .ok_or_else(|| {
                StorageError::Unsatisfiable(format!("{} keeps no row ids", shape.name))
            })?;
        let prefix = shape.index_prefix(Some(index));
        let upper = tuple::successor(&prefix);
        let last = self
            .txn
            .scan(
                Bound::Included(prefix.as_slice()),
                upper.as_deref().map_or(Bound::Unbounded, Bound::Excluded),
                lsm::Order::Desc,
                1,
            )
            .map_err(engine)?;
        let high = match last.first() {
            Some((key, _)) => match tuple::take(&key[prefix.len()..])?.0 {
                Value::Numeric(turso_core::Numeric::Integer(high)) => high,
                _ => 0,
            },
            None => 0,
        };
        Ok(Value::from_i64(high + 1))
    }

    /// Deletes the row under `key` with its index entries; answers what it held.
    pub(crate) fn delete(
        &mut self,
        shape: &Shape,
        key: &[Value],
    ) -> Result<Option<Vec<Value>>, StorageError> {
        let Some(old) = self.get(shape, key)? else {
            return Ok(None);
        };
        for (index, held) in shape.indexes.iter().enumerate() {
            if held.holds(&old) {
                self.txn.delete(shape.index_key(index, &old));
            }
        }
        self.txn.delete(shape.row_key(key));
        self.changes += 1;
        Ok(Some(old))
    }

    /// Rows of `shape` in the order of `index` (the primary key for `None`) between the edges,
    /// up to `limit`, each whole.
    pub(crate) fn scan(
        &mut self,
        shape: &Shape,
        index: Option<usize>,
        lower: &Edge,
        upper: &Edge,
        direction: Direction,
        limit: usize,
    ) -> Result<Vec<Vec<Value>>, StorageError> {
        let mut out = Vec::new();
        if limit == 0 {
            return Ok(out);
        }
        self.rows(shape, index, lower, upper, direction, |row| {
            out.push(row);
            Ok(out.len() < limit)
        })?;
        Ok(out)
    }

    /// Visits the rows of `shape` between the edges in the order of `index`, each whole, until
    /// `visit` answers `false`.
    pub(crate) fn rows(
        &mut self,
        shape: &Shape,
        index: Option<usize>,
        lower: &Edge,
        upper: &Edge,
        direction: Direction,
        mut visit: impl FnMut(Vec<Value>) -> Result<bool, StorageError>,
    ) -> Result<(), StorageError> {
        self.walk(shape, index, lower, upper, direction, |exec, entry| {
            visit(exec.entry_row(shape, index, entry)?)
        })
    }

    /// The primary keys of the rows `scan` would answer, without reading the rows.
    pub(crate) fn scan_keys(
        &mut self,
        shape: &Shape,
        index: Option<usize>,
        lower: &Edge,
        upper: &Edge,
        direction: Direction,
        limit: usize,
    ) -> Result<Vec<Vec<Value>>, StorageError> {
        let mut out = Vec::new();
        if limit == 0 {
            return Ok(out);
        }
        self.walk(shape, index, lower, upper, direction, |_, entry| {
            out.push(match index {
                None => {
                    let row = tuple::decode(&entry.1)?;
                    shape.key.iter().map(|&at| row[at].clone()).collect()
                }
                Some(index) => shape.index_entry_key(index, &entry.0)?,
            });
            Ok(out.len() < limit)
        })?;
        Ok(out)
    }

    fn entry_row(
        &mut self,
        shape: &Shape,
        index: Option<usize>,
        (key, value): &(Vec<u8>, Vec<u8>),
    ) -> Result<Vec<Value>, StorageError> {
        match index {
            None => tuple::decode(value),
            Some(index) => {
                let key = shape.index_entry_key(index, key)?;
                self.get(shape, &key)?.ok_or_else(|| {
                    StorageError::Unsatisfiable(format!(
                        "index {} of {} names a missing row",
                        shape.indexes[index].name, shape.name
                    ))
                })
            }
        }
    }

    /// Visits the entries between the edges in chunks, until `visit` answers `false`.
    fn walk(
        &mut self,
        shape: &Shape,
        index: Option<usize>,
        lower: &Edge,
        upper: &Edge,
        direction: Direction,
        mut visit: impl FnMut(&mut Self, &(Vec<u8>, Vec<u8>)) -> Result<bool, StorageError>,
    ) -> Result<(), StorageError> {
        let prefix = shape.index_prefix(index);
        let bound = |edge: &Edge, low: bool| -> Option<Bound<Vec<u8>>> {
            let at = |values: &[Value]| {
                let mut key = prefix.clone();
                for value in values {
                    tuple::push(&mut key, value);
                }
                key
            };
            Some(match (edge, low) {
                (Edge::Including(values), true) => Bound::Included(at(values)),
                (Edge::Including(values), false) => Bound::Excluded(tuple::successor(&at(values))?),
                (Edge::Excluding(values), true) => Bound::Included(tuple::successor(&at(values))?),
                (Edge::Excluding(values), false) => Bound::Excluded(at(values)),
            })
        };
        let mut low = bound(lower, true).unwrap_or(Bound::Unbounded);
        let mut high = bound(upper, false).unwrap_or(Bound::Unbounded);
        loop {
            let chunk = self
                .txn
                .scan(
                    as_slice(&low),
                    as_slice(&high),
                    match direction {
                        Direction::Asc => lsm::Order::Asc,
                        Direction::Desc => lsm::Order::Desc,
                    },
                    CHUNK,
                )
                .map_err(engine)?;
            for entry in &chunk {
                self.work += 1;
                if !visit(self, entry)? {
                    return Ok(());
                }
            }
            match chunk.last() {
                Some((key, _)) if chunk.len() == CHUNK => match direction {
                    Direction::Asc => low = Bound::Excluded(key.clone()),
                    Direction::Desc => high = Bound::Excluded(key.clone()),
                },
                _ => return Ok(()),
            }
        }
    }
}

fn as_slice(bound: &Bound<Vec<u8>>) -> Bound<&[u8]> {
    match bound {
        Bound::Included(key) => Bound::Included(key.as_slice()),
        Bound::Excluded(key) => Bound::Excluded(key.as_slice()),
        Bound::Unbounded => Bound::Unbounded,
    }
}
