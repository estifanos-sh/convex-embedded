//! The subset of SQL the store's keyed statements use, read into a statement the engine carries
//! out over table shapes:
//!
//! - `SELECT columns FROM table [INDEXED BY index] [WHERE filter] [ORDER BY columns] [LIMIT n]`,
//!   the columns being names, literals, or one of `MAX(column)`, `MIN(column)`, `COUNT(*)`, each
//!   maybe inside `COALESCE(…, literal)`;
//! - `INSERT [OR IGNORE | OR REPLACE] INTO table (columns) VALUES (values), …` with an optional
//!   `ON CONFLICT (…) DO NOTHING` or `DO UPDATE SET column = excluded.column | value, …`, and
//!   `REPLACE INTO`;
//! - `UPDATE table [INDEXED BY index] SET column = value, … [WHERE filter]`;
//! - `DELETE FROM table [INDEXED BY index] [WHERE filter]`;
//! - `BEGIN`, `COMMIT`, `ROLLBACK`; the catalog reads `sqlite_master` and `PRAGMA table_info`,
//!   `index_list`, `index_info`; a `PRAGMA` setting, which the engine has none of; and the DDL
//!   [`super::ddl`] reads.
//!
//! A filter is comparisons (`=`, `<>`, `<`, `<=`, `>`, `>=`, `IS [NOT] NULL`, `[NOT] IN (…)`)
//! joined by `AND` and `OR` with parentheses. A statement scans the key ([`super::path`]) its
//! top-level comparisons narrow best, and checks the whole filter on each row it reads. Anything
//! else is refused, and carries a hand-written plan instead.

use std::cmp::Ordering;
use std::sync::Arc;

use turso_core::{Numeric, Value};

use super::exec::{Direction, Edge, Exec};
use super::parser::Parser;
use super::path::Path;
use super::shape::Shape;
use crate::error::StorageError;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Arg {
    Param(usize),
    Literal(Value),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Op {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Null,
    NotNull,
    In,
    NotIn,
}

#[derive(Clone, Debug)]
pub(crate) struct Cond {
    pub(crate) column: String,
    pub(crate) op: Op,
    pub(crate) arg: Option<Arg>,
    /// The values of `IN` and `NOT IN`.
    pub(crate) list: Vec<Arg>,
}

impl Cond {
    pub(crate) const fn new(column: String, op: Op, arg: Option<Arg>) -> Self {
        Self {
            column,
            op,
            arg,
            list: Vec::new(),
        }
    }

    pub(crate) const fn listed(column: String, op: Op, list: Vec<Arg>) -> Self {
        Self {
            column,
            op,
            arg: None,
            list,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) enum Expr {
    Cond(Cond),
    And(Vec<Expr>),
    Or(Vec<Expr>),
}

/// A lexicographic bound `(c0, …, cn) > (v0, …, vn)`, or `<`, as a cursor writes it:
/// `c0 > v0 OR (c0 = v0 AND (… cn > vn))`, the equalities naming the same values again.
#[derive(Clone, Debug)]
pub(crate) struct Tuple {
    pub(crate) columns: Vec<String>,
    pub(crate) values: Vec<Arg>,
    /// Each equality's value, with the position of the strict value it must repeat.
    repeats: Vec<(usize, Arg)>,
    pub(crate) op: Op,
}

impl Tuple {
    fn read(expr: &Expr) -> Option<Self> {
        match expr {
            Expr::Cond(cond) if matches!(cond.op, Op::Gt | Op::Lt) => Some(Self {
                columns: vec![cond.column.clone()],
                values: vec![cond.arg.clone()?],
                repeats: Vec::new(),
                op: cond.op,
            }),
            Expr::Or(terms) => {
                let [Expr::Cond(first), Expr::And(rest)] = terms.as_slice() else {
                    return None;
                };
                let [Expr::Cond(equal), inner] = rest.as_slice() else {
                    return None;
                };
                if !matches!(first.op, Op::Gt | Op::Lt)
                    || equal.op != Op::Eq
                    || equal.column != first.column
                {
                    return None;
                }
                let inner = Self::read(inner)?;
                if inner.op != first.op {
                    return None;
                }
                let mut columns = vec![first.column.clone()];
                columns.extend(inner.columns);
                let mut values = vec![first.arg.clone()?];
                values.extend(inner.values);
                let mut repeats = vec![(0, equal.arg.clone()?)];
                repeats.extend(inner.repeats.into_iter().map(|(at, arg)| (at + 1, arg)));
                Some(Self {
                    columns,
                    values,
                    repeats,
                    op: first.op,
                })
            }
            _ => None,
        }
    }

    /// Whether the equalities repeat the strict values, as the bound needs them to.
    pub(crate) fn holds(&self, params: &[Value]) -> Result<bool, StorageError> {
        for (at, arg) in &self.repeats {
            let strict = value(&self.values[*at], params)?;
            if compare(&value(arg, params)?, &strict) != Ordering::Equal {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// A statement's filter: its top-level comparisons, which a key can narrow on, the rest of its
/// conjunction, and a lexicographic bound among that rest.
#[derive(Clone, Debug, Default)]
pub(crate) struct Where {
    pub(crate) conds: Vec<Cond>,
    rest: Vec<Expr>,
    pub(crate) tuple: Option<Tuple>,
}

impl Where {
    pub(crate) fn new(expr: Expr) -> Self {
        let mut filter = Self::default();
        let factors = match expr {
            Expr::And(factors) => factors,
            other => vec![other],
        };
        for factor in factors {
            match factor {
                Expr::Cond(cond) => filter.conds.push(cond),
                Expr::And(inner) => {
                    for expr in inner {
                        filter.rest.push(expr);
                    }
                }
                other @ Expr::Or(_) => {
                    if filter.tuple.is_none() {
                        filter.tuple = Tuple::read(&other);
                    }
                    filter.rest.push(other);
                }
            }
        }
        filter
    }

    fn with(&self, cond: Cond) -> Self {
        let mut filter = self.clone();
        filter.conds.push(cond);
        filter
    }

    /// Whether `row` of `shape` passes the whole filter.
    fn admits(&self, shape: &Shape, row: &[Value], params: &[Value]) -> Result<bool, StorageError> {
        for cond in &self.conds {
            if !admits(cond, &row[column_of(shape, &cond.column)?], params)? {
                return Ok(false);
            }
        }
        for expr in &self.rest {
            if !holds(expr, shape, row, params)? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

fn holds(
    expr: &Expr,
    shape: &Shape,
    row: &[Value],
    params: &[Value],
) -> Result<bool, StorageError> {
    Ok(match expr {
        Expr::Cond(cond) => admits(cond, &row[column_of(shape, &cond.column)?], params)?,
        Expr::And(terms) => {
            for term in terms {
                if !holds(term, shape, row, params)? {
                    return Ok(false);
                }
            }
            true
        }
        Expr::Or(terms) => {
            for term in terms {
                if holds(term, shape, row, params)? {
                    return Ok(true);
                }
            }
            false
        }
    })
}

/// What an `UPDATE` sets a column to: a value, or a column plus or minus one.
#[derive(Clone, Debug)]
pub(crate) enum Assign {
    Value(Arg),
    /// `column + value`, or `column - value` when negative.
    Offset(String, bool, Arg),
}

/// One column an `ON CONFLICT DO UPDATE` sets: to the incoming row's column, or to a value.
#[derive(Clone, Debug)]
pub(crate) enum Set {
    Excluded(String, String),
    Value(String, Arg),
}

#[derive(Clone, Debug)]
pub(crate) enum Conflict {
    Fail,
    Ignore,
    Replace,
    Update(Vec<Set>),
}

#[derive(Clone, Debug)]
pub(crate) enum Output {
    Column(String),
    /// `*`: every column, in the table's order.
    All,
    Literal(Value),
    /// An aggregate, and the `COALESCE` default it answers over no rows.
    Aggregate(Aggregate, Option<Value>),
}

#[derive(Clone, Debug)]
pub(crate) enum Aggregate {
    Max(String),
    Min(String),
    Count,
}

/// A statement of the subset, read once and run many times.
#[derive(Clone, Debug)]
pub(crate) enum Statement {
    Ddl(String),
    /// A `PRAGMA` setting: the engine keeps no settings, so it does nothing.
    Nothing,
    /// `SELECT name FROM sqlite_master …`: every table's stored name.
    Tables,
    /// `PRAGMA table_info(table)`: `(cid, name)` of each column.
    TableInfo(String),
    /// `PRAGMA index_list(table)`: `(seq, name)` of each index.
    IndexList(String),
    /// `PRAGMA index_info(index)`: `(seqno, cid, name)` of each indexed column.
    IndexInfo(String),
    Begin,
    Commit,
    Rollback,
    Select {
        table: String,
        index: Option<String>,
        /// `SELECT DISTINCT`: each output row once.
        distinct: bool,
        outputs: Vec<Output>,
        filter: Where,
        order: Vec<(String, Direction)>,
        limit: Option<Arg>,
    },
    Insert {
        table: String,
        columns: Vec<String>,
        rows: Vec<Vec<Arg>>,
        conflict: Conflict,
    },
    Update {
        table: String,
        index: Option<String>,
        sets: Vec<(String, Assign)>,
        filter: Where,
    },
    Delete {
        table: String,
        index: Option<String>,
        filter: Where,
    },
}

impl Statement {
    /// Reads `sql`, or refuses it when it is outside the subset.
    pub(crate) fn read(sql: &str) -> Result<Self, StorageError> {
        let mut parser = Parser::new(sql);
        let reader = &mut parser.reader;
        let statement = if reader.keyword("CREATE") || reader.keyword("DROP") {
            return Ok(Self::Ddl(sql.to_owned()));
        } else if reader.keyword("PRAGMA") {
            let pragma = reader.name()?.to_ascii_lowercase();
            if reader.peek() == Some(&super::reader::Token::Other('=')) {
                return Ok(Self::Nothing);
            }
            let names = reader.names()?;
            let [name] = <[String; 1]>::try_from(names).map_err(|_| parser.reader.refused())?;
            match pragma.as_str() {
                "table_info" => Self::TableInfo(name),
                "index_list" => Self::IndexList(name),
                "index_info" => Self::IndexInfo(name),
                _ => return Err(parser.reader.refused()),
            }
        } else if reader.keyword("BEGIN") {
            Self::Begin
        } else if reader.keyword("COMMIT") {
            Self::Commit
        } else if reader.keyword("ROLLBACK") {
            Self::Rollback
        } else if reader.keyword("SELECT") {
            match parser.select()? {
                Self::Select { table, .. } if table == "sqlite_master" => Self::Tables,
                select => select,
            }
        } else if reader.keyword("REPLACE") {
            parser.insert(Conflict::Replace)?
        } else if reader.keyword("INSERT") {
            let conflict = if parser.reader.keyword("OR") {
                if parser.reader.keyword("IGNORE") {
                    Conflict::Ignore
                } else {
                    parser.reader.expect("REPLACE")?;
                    Conflict::Replace
                }
            } else {
                Conflict::Fail
            };
            parser.insert(conflict)?
        } else if reader.keyword("UPDATE") {
            parser.update()?
        } else if reader.keyword("DELETE") {
            parser.reader.expect("FROM")?;
            let table = parser.reader.name()?;
            let index = parser.index()?;
            let filter = parser.filter()?;
            Self::Delete {
                table,
                index,
                filter,
            }
        } else {
            return Err(parser.reader.refused());
        };
        if !parser.reader.done() {
            return Err(parser.reader.refused());
        }
        Ok(statement)
    }

    /// The catalog a `sqlite_master` read or a `PRAGMA` names, as rows.
    #[inline(never)]
    fn catalog(&self, exec: &mut Exec<'_>) -> Result<(), StorageError> {
        match self {
            Self::Tables => {
                for name in exec.tables()? {
                    exec.emit(vec![Value::build_text(name)]);
                }
                Ok(())
            }
            Self::TableInfo(table) => {
                let shape = exec.table(table)?;
                for (at, column) in shape.columns.iter().enumerate() {
                    exec.emit(vec![number(at), Value::build_text(column.clone())]);
                }
                Ok(())
            }
            Self::IndexList(table) => {
                let shape = exec.table(table)?;
                for (at, index) in shape.indexes.iter().enumerate() {
                    exec.emit(vec![number(at), Value::build_text(index.name.clone())]);
                }
                Ok(())
            }
            Self::IndexInfo(index) => {
                let name = exec.physical(index);
                for table in exec.tables()? {
                    let Some(shape) = exec.shape(&table)? else {
                        continue;
                    };
                    let Some(held) = shape
                        .indexes
                        .iter()
                        .find(|held| held.name.eq_ignore_ascii_case(&name))
                    else {
                        continue;
                    };
                    for (seq, &at) in held.columns.iter().enumerate() {
                        exec.emit(vec![
                            number(seq),
                            number(at),
                            Value::build_text(shape.columns[at].clone()),
                        ]);
                    }
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// Carries the statement out with `params`.
    pub(crate) fn run(&self, exec: &mut Exec<'_>, params: &[Value]) -> Result<(), StorageError> {
        match self {
            Self::Ddl(sql) => super::ddl::run(exec, sql),
            Self::Nothing => Ok(()),
            Self::Tables | Self::TableInfo(_) | Self::IndexList(_) | Self::IndexInfo(_) => {
                self.catalog(exec)
            }
            Self::Begin | Self::Commit | Self::Rollback => Err(StorageError::Unsatisfiable(
                "a transaction statement reached a plan".to_owned(),
            )),
            Self::Select {
                table,
                index,
                distinct,
                outputs,
                filter,
                order,
                limit,
            } => {
                let shape = exec.table(table)?;
                let limit = match limit {
                    None => usize::MAX,
                    Some(arg) => match value(arg, params)? {
                        Value::Numeric(Numeric::Integer(n)) => usize::try_from(n).unwrap_or(0),
                        _ => return Err(refused("a non-integer LIMIT")),
                    },
                };
                let read = Read {
                    shape: &shape,
                    index: index.as_deref(),
                    filter,
                    params,
                };
                read.select(exec, *distinct, outputs, order, limit)
            }
            Self::Insert {
                table,
                columns,
                rows,
                conflict,
            } => {
                let shape = exec.table(table)?;
                let positions = columns
                    .iter()
                    .map(|column| column_of(&shape, column))
                    .collect::<Result<Vec<_>, _>>()?;
                for row in rows {
                    let mut full = vec![Value::Null; shape.columns.len()];
                    for (at, arg) in positions.iter().zip(row) {
                        full[*at] = value(arg, params)?;
                    }
                    insert(exec, &shape, full, conflict, params)?;
                }
                Ok(())
            }
            Self::Update {
                table,
                index,
                sets,
                filter,
            } => {
                let shape = exec.table(table)?;
                let sets = sets
                    .iter()
                    .map(|(column, assign)| Ok((column_of(&shape, column)?, assign)))
                    .collect::<Result<Vec<_>, StorageError>>()?;
                let read = Read {
                    shape: &shape,
                    index: index.as_deref(),
                    filter,
                    params,
                };
                read.update(exec, &sets)
            }
            Self::Delete {
                table,
                index,
                filter,
            } => {
                let shape = exec.table(table)?;
                let read = Read {
                    shape: &shape,
                    index: index.as_deref(),
                    filter,
                    params,
                };
                for row in read.rows(exec, &[], usize::MAX)? {
                    let key = shape
                        .key
                        .iter()
                        .map(|&at| row[at].clone())
                        .collect::<Vec<_>>();
                    exec.delete(&shape, &key)?;
                }
                Ok(())
            }
        }
    }
}

/// `held` plus or minus `by`, as SQL adds numbers; NULL when either is not a number.
fn offset(held: &Value, by: &Value, negative: bool) -> Value {
    match (held, by) {
        (Value::Numeric(Numeric::Integer(a)), Value::Numeric(Numeric::Integer(b))) => {
            let sum = if negative {
                a.checked_sub(*b)
            } else {
                a.checked_add(*b)
            };
            sum.map_or(Value::Null, Value::from_i64)
        }
        (Value::Numeric(a), Value::Numeric(b)) => {
            let b = if negative { -real(b) } else { real(b) };
            Value::from_f64(real(a) + b)
        }
        _ => Value::Null,
    }
}

fn number(value: usize) -> Value {
    Value::from_i64(i64::try_from(value).unwrap_or(i64::MAX))
}

fn refused(what: &str) -> StorageError {
    StorageError::Unsatisfiable(format!("the log-structured engine cannot run {what}"))
}

pub(crate) fn value(arg: &Arg, params: &[Value]) -> Result<Value, StorageError> {
    match arg {
        Arg::Literal(value) => Ok(value.clone()),
        Arg::Param(at) => params
            .get(*at)
            .cloned()
            .ok_or_else(|| refused("a statement missing a parameter")),
    }
}

fn column_of(shape: &Shape, column: &str) -> Result<usize, StorageError> {
    shape
        .column(column)
        .ok_or_else(|| StorageError::Unsatisfiable(format!("no column {column} on {}", shape.name)))
}

/// SQLite's order of two values: NULL, then numbers by value, then text, then blobs.
pub(crate) fn compare(left: &Value, right: &Value) -> Ordering {
    fn rank(value: &Value) -> u8 {
        match value {
            Value::Null => 0,
            Value::Numeric(_) => 1,
            Value::Text(_) => 2,
            Value::Blob(_) => 3,
        }
    }
    match (left, right) {
        (Value::Numeric(Numeric::Integer(a)), Value::Numeric(Numeric::Integer(b))) => a.cmp(b),
        (Value::Numeric(a), Value::Numeric(b)) => {
            real(a).partial_cmp(&real(b)).unwrap_or(Ordering::Equal)
        }
        (Value::Text(a), Value::Text(b)) => a.as_str().cmp(b.as_str()),
        (Value::Blob(a), Value::Blob(b)) => a.cmp(b),
        _ => rank(left).cmp(&rank(right)),
    }
}

fn real(value: &Numeric) -> f64 {
    match value {
        Numeric::Integer(int) => crate::clock::float(*int),
        Numeric::Float(float) => f64::from(*float),
    }
}

fn admits(cond: &Cond, held: &Value, params: &[Value]) -> Result<bool, StorageError> {
    let null = matches!(held, Value::Null);
    Ok(match cond.op {
        Op::Null => null,
        Op::NotNull => !null,
        Op::In | Op::NotIn => {
            if null {
                return Ok(false);
            }
            let mut found = false;
            for arg in &cond.list {
                let want = value(arg, params)?;
                if !matches!(want, Value::Null) && compare(held, &want) == Ordering::Equal {
                    found = true;
                    break;
                }
            }
            found == (cond.op == Op::In)
        }
        op => {
            let want = value(
                cond.arg
                    .as_ref()
                    .ok_or_else(|| refused("a bare comparison"))?,
                params,
            )?;
            if null || matches!(want, Value::Null) {
                return Ok(false);
            }
            let order = compare(held, &want);
            match op {
                Op::Eq => order == Ordering::Equal,
                Op::Ne => order != Ordering::Equal,
                Op::Lt => order == Ordering::Less,
                Op::Le => order != Ordering::Greater,
                Op::Gt => order == Ordering::Greater,
                _ => order != Ordering::Less,
            }
        }
    })
}

/// The rows a statement reads: its table, the key it names, its filter and parameters.
struct Read<'a> {
    shape: &'a Arc<Shape>,
    index: Option<&'a str>,
    filter: &'a Where,
    params: &'a [Value],
}

impl Read<'_> {
    /// Every row the filter admits, in `order`, up to `limit`.
    fn rows(
        &self,
        exec: &mut Exec<'_>,
        order: &[(usize, Direction)],
        limit: usize,
    ) -> Result<Vec<Vec<Value>>, StorageError> {
        let path = Path::choose(exec, self.shape, self.index, self.filter, self.params)?;
        if let Some(key) = path.point(self.shape) {
            let row = exec.get(self.shape, &key)?;
            return Ok(match row {
                Some(row) if limit > 0 && self.filter.admits(self.shape, &row, self.params)? => {
                    vec![row]
                }
                _ => Vec::new(),
            });
        }
        let direction = path.serves(order);
        let bounded = if direction.is_some() {
            limit
        } else {
            usize::MAX
        };
        let edges = match &path.fan {
            None => vec![(path.lower.clone(), path.upper.clone())],
            Some(values) => values
                .iter()
                .map(|value| {
                    let (Edge::Including(prefix) | Edge::Excluding(prefix)) = &path.lower;
                    let mut edge = prefix.clone();
                    edge.push(value.clone());
                    (Edge::Including(edge.clone()), Edge::Including(edge))
                })
                .collect(),
        };
        let mut rows = Vec::new();
        for (lower, upper) in &edges {
            if rows.len() >= bounded {
                break;
            }
            let mut failed = None;
            exec.rows(
                self.shape,
                path.index,
                lower,
                upper,
                direction.unwrap_or(Direction::Asc),
                |row| match self.filter.admits(self.shape, &row, self.params) {
                    Ok(true) => {
                        rows.push(row);
                        Ok(rows.len() < bounded)
                    }
                    Ok(false) => Ok(true),
                    Err(error) => {
                        failed = Some(error);
                        Ok(false)
                    }
                },
            )?;
            if let Some(error) = failed {
                return Err(error);
            }
        }
        if direction.is_none() {
            rows.sort_by(|a, b| {
                order
                    .iter()
                    .map(|(at, direction)| {
                        let by = compare(&a[*at], &b[*at]);
                        if *direction == Direction::Desc {
                            by.reverse()
                        } else {
                            by
                        }
                    })
                    .find(|by| *by != Ordering::Equal)
                    .unwrap_or(Ordering::Equal)
            });
            rows.truncate(limit);
        }
        Ok(rows)
    }

    // Kept out of `Statement::run`, which would otherwise pass the 16 KiB size rule.
    #[inline(never)]
    fn select(
        &self,
        exec: &mut Exec<'_>,
        distinct: bool,
        outputs: &[Output],
        order: &[(String, Direction)],
        limit: usize,
    ) -> Result<(), StorageError> {
        if outputs
            .iter()
            .any(|output| matches!(output, Output::Aggregate(..)))
        {
            let row = outputs
                .iter()
                .map(|output| match output {
                    Output::Aggregate(aggregate, default) => {
                        self.aggregate(exec, aggregate, default.as_ref())
                    }
                    Output::Literal(value) => Ok(value.clone()),
                    Output::Column(_) | Output::All => Err(refused("a column beside an aggregate")),
                })
                .collect::<Result<Vec<_>, _>>()?;
            exec.emit(row);
            return Ok(());
        }
        let mut columns = Vec::new();
        for output in outputs {
            match output {
                Output::Column(column) => columns.push(Ok(column_of(self.shape, column)?)),
                Output::All => columns.extend((0..self.shape.columns.len()).map(Ok)),
                Output::Literal(value) => columns.push(Err(value.clone())),
                Output::Aggregate(..) => columns.push(Err(Value::Null)),
            }
        }
        let order = order
            .iter()
            .map(|(column, direction)| Ok((column_of(self.shape, column)?, *direction)))
            .collect::<Result<Vec<_>, StorageError>>()?;
        let bound = if distinct { usize::MAX } else { limit };
        let mut seen = std::collections::BTreeSet::new();
        for row in self.rows(exec, &order, bound)? {
            let output: Vec<Value> = columns
                .iter()
                .map(|column| match column {
                    Ok(at) => row[*at].clone(),
                    Err(literal) => literal.clone(),
                })
                .collect();
            if distinct && (exec.rows.len() >= limit || !seen.insert(super::tuple::encode(&output)))
            {
                continue;
            }
            exec.emit(output);
        }
        Ok(())
    }

    #[inline(never)]
    fn update(&self, exec: &mut Exec<'_>, sets: &[(usize, &Assign)]) -> Result<(), StorageError> {
        for mut row in self.rows(exec, &[], usize::MAX)? {
            let key = self
                .shape
                .key
                .iter()
                .map(|&at| row[at].clone())
                .collect::<Vec<_>>();
            let before = row.clone();
            for (at, assign) in sets {
                row[*at] = match assign {
                    Assign::Value(arg) => value(arg, self.params)?,
                    Assign::Offset(source, negative, arg) => offset(
                        &before[column_of(self.shape, source)?],
                        &value(arg, self.params)?,
                        *negative,
                    ),
                };
            }
            if self
                .shape
                .key
                .iter()
                .any(|&at| sets.iter().any(|(set, _)| *set == at))
            {
                exec.delete(self.shape, &key)?;
                exec.changes -= 1;
            }
            exec.put(self.shape, row)?;
        }
        Ok(())
    }

    /// One aggregate over the rows the filter admits: `MAX` and `MIN` read one row of their
    /// column's order, skipping nulls as SQL does; `COUNT(*)` counts every row.
    fn aggregate(
        &self,
        exec: &mut Exec<'_>,
        aggregate: &Aggregate,
        default: Option<&Value>,
    ) -> Result<Value, StorageError> {
        let (column, direction) = match aggregate {
            Aggregate::Count => {
                let count = self.rows(exec, &[], usize::MAX)?.len();
                return Ok(number(count));
            }
            Aggregate::Max(column) => (column, Direction::Desc),
            Aggregate::Min(column) => (column, Direction::Asc),
        };
        let at = column_of(self.shape, column)?;
        let filter = self
            .filter
            .with(Cond::new(column.clone(), Op::NotNull, None));
        let read = Read {
            filter: &filter,
            ..*self
        };
        let rows = read.rows(exec, &[(at, direction)], 1)?;
        Ok(rows
            .first()
            .map(|row| row[at].clone())
            .or_else(|| default.cloned())
            .unwrap_or(Value::Null))
    }
}

/// Writes one row of an `INSERT`, keeping its conflict rule on the primary key and on every
/// unique index.
fn insert(
    exec: &mut Exec<'_>,
    shape: &Arc<Shape>,
    mut row: Vec<Value>,
    conflict: &Conflict,
    params: &[Value],
) -> Result<(), StorageError> {
    let key: Vec<Value> = shape.key.iter().map(|&at| row[at].clone()).collect();
    if let Some(held) = exec.get(shape, &key)? {
        match conflict {
            Conflict::Ignore => return Ok(()),
            Conflict::Fail => {
                return Err(StorageError::Unsatisfiable(format!(
                    "UNIQUE constraint failed: {}",
                    shape.name
                )))
            }
            Conflict::Replace => {}
            Conflict::Update(sets) => {
                let mut merged = held;
                for set in sets {
                    match set {
                        Set::Excluded(column, source) => {
                            merged[column_of(shape, column)?] =
                                row[column_of(shape, source)?].clone();
                        }
                        Set::Value(column, arg) => {
                            merged[column_of(shape, column)?] = value(arg, params)?;
                        }
                    }
                }
                row = merged;
            }
        }
    }
    for (index, held) in shape.indexes.iter().enumerate() {
        if !held.unique || !held.holds(&row) {
            continue;
        }
        let values: Vec<Value> = held.columns.iter().map(|&at| row[at].clone()).collect();
        if values.iter().any(|value| matches!(value, Value::Null)) {
            continue;
        }
        let others = exec.scan_keys(
            shape,
            Some(index),
            &Edge::Including(values.clone()),
            &Edge::Including(values),
            Direction::Asc,
            usize::MAX,
        )?;
        for other in others.into_iter().filter(|other| *other != key) {
            match conflict {
                Conflict::Replace => {
                    exec.delete(shape, &other)?;
                }
                Conflict::Ignore => return Ok(()),
                Conflict::Fail | Conflict::Update(_) => {
                    return Err(StorageError::Unsatisfiable(format!(
                        "UNIQUE constraint failed: {}",
                        held.name
                    )))
                }
            }
        }
    }
    exec.put(shape, row)?;
    Ok(())
}
