//! A table as the key-value backend keeps it: every row under its primary key, and every index
//! entry as a key alone. Keys are tuples ([`super::tuple`]) behind a one-byte space:
//!
//! - catalog: `[CATALOG][table]` → the table's shape
//! - row: `[ROW][table][primary key…]` → every column
//! - index: `[INDEX][table][index][indexed columns…][primary key…]` → empty
//!
//! so a table, an index, or any leading run of an index's columns is one contiguous key range.

use turso_core::Value;

use super::tuple;
use crate::error::StorageError;

/// The hidden column and index a table keeps its SQLite row ids in (see `super::ddl`).
pub(crate) const ROWID_COLUMN: &str = "rowid";

const CATALOG: u8 = 0x01;
const ROW: u8 = 0x02;
const INDEX: u8 = 0x03;

/// The columns of a table, which of them form its primary key, and its indexes, by position.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Shape {
    pub(crate) name: String,
    pub(crate) columns: Vec<String>,
    /// Each column's declared type, which a written value is converted to as a STRICT table does.
    pub(crate) types: Vec<Affinity>,
    pub(crate) key: Vec<usize>,
    pub(crate) indexes: Vec<Index>,
}

/// A column's declared type, as it converts what a statement writes there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Affinity {
    Integer,
    Real,
    Any,
}

impl Affinity {
    pub(crate) fn of(declared: &str) -> Self {
        match declared.to_ascii_uppercase().as_str() {
            "INTEGER" | "INT" => Self::Integer,
            "REAL" => Self::Real,
            _ => Self::Any,
        }
    }

    const fn tag(self) -> usize {
        match self {
            Self::Integer => 1,
            Self::Real => 2,
            Self::Any => 0,
        }
    }

    const fn from_tag(tag: usize) -> Self {
        match tag {
            1 => Self::Integer,
            2 => Self::Real,
            _ => Self::Any,
        }
    }

    /// `value` as a column of this type holds it: an integer in a `REAL` column becomes a
    /// float, and an integral float in an `INTEGER` column an integer.
    pub(crate) fn convert(self, value: Value) -> Value {
        match (self, &value) {
            (Self::Real, Value::Numeric(turso_core::Numeric::Integer(int))) => {
                Value::from_f64(crate::clock::float(*int))
            }
            (Self::Integer, Value::Numeric(turso_core::Numeric::Float(float))) => {
                let real = f64::from(*float);
                #[expect(
                    clippy::cast_possible_truncation,
                    reason = "kept only when the float is exactly this integer"
                )]
                let int = real as i64;
                if crate::clock::float(int).to_bits() == real.to_bits() {
                    Value::from_i64(int)
                } else {
                    value
                }
            }
            _ => value,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Index {
    pub(crate) name: String,
    pub(crate) columns: Vec<usize>,
    /// Two rows may not share the indexed values; checked by the plans that write the table.
    pub(crate) unique: bool,
    /// A partial index holds only the rows every clause admits.
    pub(crate) filter: Vec<Filter>,
}

/// One clause of a partial index's `WHERE`, by column.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Filter<C = usize> {
    NotNull(C),
    Equal(C, String),
    NotEqual(C, String),
}

impl<C> Filter<C> {
    pub(crate) fn map<D>(self, column: impl FnOnce(C) -> D) -> Filter<D> {
        match self {
            Self::NotNull(at) => Filter::NotNull(column(at)),
            Self::Equal(at, text) => Filter::Equal(column(at), text),
            Self::NotEqual(at, text) => Filter::NotEqual(column(at), text),
        }
    }
}

impl Filter {
    fn admits(&self, row: &[Value]) -> bool {
        let text = |at: &usize| match &row[*at] {
            Value::Text(text) => Some(text.as_str()),
            _ => None,
        };
        match self {
            Self::NotNull(at) => !matches!(row[*at], Value::Null),
            Self::Equal(at, want) => text(at) == Some(want.as_str()),
            // `NULL <> 'x'` is not true in SQL, so a null row stays out.
            Self::NotEqual(at, want) => text(at).is_some_and(|held| held != want),
        }
    }
}

impl Index {
    pub(crate) fn holds(&self, row: &[Value]) -> bool {
        self.filter.iter().all(|clause| clause.admits(row))
    }
}

impl Shape {
    pub(crate) fn column(&self, name: &str) -> Option<usize> {
        self.columns.iter().position(|column| column == name)
    }

    /// The same table under another name, as a generation prefixes it.
    pub(crate) fn named(&self, name: String) -> Self {
        Self {
            name,
            ..self.clone()
        }
    }

    pub(crate) fn catalog_key(name: &str) -> Vec<u8> {
        let mut out = vec![CATALOG];
        tuple::push(&mut out, &Value::build_text(name.to_owned()));
        out
    }

    /// The first key after every catalog entry.
    pub(crate) fn catalog_end() -> Vec<u8> {
        vec![CATALOG + 1]
    }

    /// The table a catalog key names.
    pub(crate) fn catalog_name(key: &[u8]) -> Result<String, StorageError> {
        match tuple::take(key.get(1..).unwrap_or_default())? {
            (Value::Text(text), _) => Ok(text.as_str().to_owned()),
            _ => Err(StorageError::Decode {
                expected: "catalog table name",
                index: 0,
                got: "a non-text key".to_owned(),
            }),
        }
    }

    fn space(&self, space: u8) -> Vec<u8> {
        let mut out = vec![space];
        tuple::push(&mut out, &Value::build_text(self.name.clone()));
        out
    }

    /// The prefix every row key of the table shares.
    pub(crate) fn rows(&self) -> Vec<u8> {
        self.space(ROW)
    }

    /// The row key of `key`, the primary key's values in order.
    pub(crate) fn row_key<'a>(&self, key: impl IntoIterator<Item = &'a Value>) -> Vec<u8> {
        let mut out = self.rows();
        for value in key {
            tuple::push(&mut out, value);
        }
        out
    }

    pub(crate) fn row_key_of(&self, row: &[Value]) -> Vec<u8> {
        self.row_key(self.key.iter().map(|&at| &row[at]))
    }

    /// The prefix every entry of `index` shares; `None` for the primary key.
    pub(crate) fn index_prefix(&self, index: Option<usize>) -> Vec<u8> {
        match index {
            None => self.rows(),
            Some(index) => {
                let mut out = self.space(INDEX);
                tuple::push(
                    &mut out,
                    &Value::build_text(self.indexes[index].name.clone()),
                );
                out
            }
        }
    }

    pub(crate) fn index_key(&self, index: usize, row: &[Value]) -> Vec<u8> {
        let mut out = self.index_prefix(Some(index));
        for &at in self.indexes[index].columns.iter().chain(self.key.iter()) {
            tuple::push(&mut out, &row[at]);
        }
        out
    }

    /// The primary key an index entry names, after its indexed columns.
    pub(crate) fn index_entry_key(
        &self,
        index: usize,
        entry: &[u8],
    ) -> Result<Vec<Value>, StorageError> {
        let mut rest = entry
            .get(self.index_prefix(Some(index)).len()..)
            .unwrap_or_default();
        for _ in &self.indexes[index].columns {
            rest = tuple::take(rest)?.1;
        }
        tuple::decode(rest)
    }

    pub(crate) fn encode(&self) -> Vec<u8> {
        let number = |value: usize| Value::from_i64(count(value));
        let text = |value: &str| Value::build_text(value.to_owned());
        let mut values = vec![text(&self.name), number(self.columns.len())];
        values.extend(self.columns.iter().map(|column| text(column)));
        values.extend(self.types.iter().map(|kind| number(kind.tag())));
        values.push(number(self.key.len()));
        values.extend(self.key.iter().map(|&at| number(at)));
        for index in &self.indexes {
            values.push(text(&index.name));
            values.push(number(usize::from(index.unique)));
            values.push(number(index.columns.len()));
            values.extend(index.columns.iter().map(|&at| number(at)));
            values.push(number(index.filter.len()));
            for clause in &index.filter {
                match clause {
                    Filter::NotNull(at) => values.extend([number(0), number(*at), text("")]),
                    Filter::Equal(at, want) => values.extend([number(1), number(*at), text(want)]),
                    Filter::NotEqual(at, want) => {
                        values.extend([number(2), number(*at), text(want)]);
                    }
                }
            }
        }
        tuple::encode(&values)
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let values = tuple::decode(bytes)?;
        let mut cells = Cells(values.iter());
        let name = cells.text()?;
        let columns = (0..cells.number()?)
            .map(|_| cells.text())
            .collect::<Result<Vec<_>, _>>()?;
        let types = columns
            .iter()
            .map(|_| cells.number().map(Affinity::from_tag))
            .collect::<Result<Vec<_>, _>>()?;
        let key = (0..cells.number()?)
            .map(|_| cells.number())
            .collect::<Result<Vec<_>, _>>()?;
        let mut indexes = Vec::new();
        while !cells.done() {
            let name = cells.text()?;
            let unique = cells.number()? == 1;
            let columns = (0..cells.number()?)
                .map(|_| cells.number())
                .collect::<Result<Vec<_>, _>>()?;
            let filter = (0..cells.number()?)
                .map(|_| {
                    let kind = cells.number()?;
                    let at = cells.number()?;
                    let want = cells.text()?;
                    Ok(match kind {
                        0 => Filter::NotNull(at),
                        1 => Filter::Equal(at, want),
                        _ => Filter::NotEqual(at, want),
                    })
                })
                .collect::<Result<Vec<_>, StorageError>>()?;
            indexes.push(Index {
                name,
                columns,
                unique,
                filter,
            });
        }
        Ok(Self {
            name,
            columns,
            types,
            key,
            indexes,
        })
    }
}

/// The values of a stored shape, read in order.
struct Cells<'a>(std::slice::Iter<'a, Value>);

impl Cells<'_> {
    fn bad() -> StorageError {
        StorageError::Decode {
            expected: "catalog shape",
            index: 0,
            got: "a malformed shape".to_owned(),
        }
    }

    fn done(&self) -> bool {
        self.0.len() == 0
    }

    fn text(&mut self) -> Result<String, StorageError> {
        match self.0.next() {
            Some(Value::Text(text)) => Ok(text.as_str().to_owned()),
            _ => Err(Self::bad()),
        }
    }

    fn number(&mut self) -> Result<usize, StorageError> {
        match self.0.next() {
            Some(Value::Numeric(turso_core::Numeric::Integer(int))) => {
                usize::try_from(*int).map_err(|_| Self::bad())
            }
            _ => Err(Self::bad()),
        }
    }
}

fn count(value: usize) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}
