use crate::error::StorageError;
use crate::types::{Bound, ColValue, CountSpec, Ident, Order, ReadSpec, TableDef};
use turso_core::Value;

const ID: &str = "id";
const IDENTITY_KEY: &str = "identity_key";
const CREATION_TIME: &str = "creation_time_ms";
const DATA: &str = "data";
const BY_CREATION_TIME: &str = "by_creation_time";
const BY_ID: &str = "by_id";

pub(crate) const RESERVED: [&str; 4] = [ID, IDENTITY_KEY, CREATION_TIME, DATA];

#[derive(Debug, Clone)]
pub(crate) struct ReadPlan {
    pub(crate) query: super::Dynamic,
    pub(crate) columns: Vec<String>,
}

/// A document scan as the log-structured engine runs it: the key it reads, its bounds' shapes and
/// the order columns its cursor names, with values in the SQL's parameters.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Scan {
    pub(crate) table: String,
    /// The index read, by table name; `None` for the primary key.
    pub(crate) index: Option<String>,
    pub(crate) columns: Vec<String>,
    pub(crate) bounds: Vec<Edges>,
    pub(crate) resume: bool,
    pub(crate) descending: bool,
    pub(crate) outputs: Vec<String>,
}

/// One bound's shape: an equality, or a range with each present edge's inclusiveness.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Edges {
    Equal,
    Range {
        lower: Option<bool>,
        upper: Option<bool>,
    },
}

fn edges(bounds: &[Bound]) -> Vec<Edges> {
    bounds
        .iter()
        .map(|bound| match bound {
            Bound::Eq { .. } => Edges::Equal,
            Bound::Range {
                lower,
                lower_inclusive,
                upper,
                upper_inclusive,
            } => Edges::Range {
                lower: lower.as_ref().map(|_| *lower_inclusive),
                upper: upper.as_ref().map(|_| *upper_inclusive),
            },
        })
        .collect()
}

/// The index a scan reads, as its SQL pins it: the named one, else the creation-order index when
/// the table declares one; `None` for the primary key.
fn scan_index(spec_index: Option<&str>, table: &TableDef) -> Option<String> {
    let creation = table
        .indexes
        .iter()
        .any(|index| index.name == BY_CREATION_TIME)
        .then_some(BY_CREATION_TIME);
    match spec_index.or(creation) {
        None | Some(BY_ID) => None,
        Some(index) => Some(index_name(&table.name, index)),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Projection {
    Docs,
    Keys,
}

fn quoted(name: &str) -> String {
    format!("\"{name}\"")
}

fn quoted_list<S: AsRef<str>>(names: &[S]) -> String {
    names
        .iter()
        .map(|name| quoted(name.as_ref()))
        .collect::<Vec<_>>()
        .join(", ")
}

/// `column op ?`, with the column quoted.
fn compare(column: &str, op: &str) -> String {
    format!("{} {op} ?", quoted(column))
}

fn bind_col(col: &str, value: &ColValue) -> Value {
    if col == CREATION_TIME || col == ID {
        value.clone().into()
    } else {
        Value::Blob(value.encode_key())
    }
}

fn bounds_values(bounds: Option<&[Bound]>) -> String {
    let Some(bounds) = bounds else {
        return String::new();
    };
    let mut out = String::new();
    for b in bounds {
        match b {
            Bound::Eq { value } => push_value_hex(&mut out, value),
            Bound::Range { lower, upper, .. } => {
                if let Some(lo) = lower {
                    push_value_hex(&mut out, lo);
                }
                if let Some(hi) = upper {
                    push_value_hex(&mut out, hi);
                }
            }
        }
        out.push('|');
    }
    out
}

fn push_value_hex(out: &mut String, value: &ColValue) {
    out.push_str(&merge::bytes::hex(&value.encode_key()));
    out.push('.');
}

fn plan_columns<'t>(
    index: Option<&str>,
    table: &'t TableDef,
) -> Result<&'t [String], StorageError> {
    match index {
        None => Ok(&[]),
        Some(name) => table
            .indexes
            .iter()
            .find(|i| i.name == name)
            .map(|def| def.columns.as_deref().unwrap_or(&def.fields))
            .ok_or_else(|| {
                StorageError::Unsatisfiable(format!("unknown index {name} on {}", table.name))
            }),
    }
}

fn order_columns(cols: &[String]) -> Vec<String> {
    let mut out = cols.to_vec();
    for column in [CREATION_TIME, ID] {
        if !out.iter().any(|candidate| candidate == column) {
            out.push(column.to_owned());
        }
    }
    out
}

fn select_list(projection: Projection, order_cols: &[String]) -> String {
    let mut out = match projection {
        Projection::Docs => vec![quoted(ID), quoted(CREATION_TIME), quoted(DATA)],
        Projection::Keys => vec![quoted(ID), quoted(CREATION_TIME)],
    };
    for col in order_cols {
        if col != ID && col != CREATION_TIME {
            out.push(quoted(col));
        }
    }
    out.join(", ")
}

fn order_tag(order: Order) -> &'static str {
    match order {
        Order::Asc => "asc",
        Order::Desc => "desc",
    }
}

/// The bounds as one conjunction: `TRUE` for none, a bare comparison for one, and a
/// parenthesised `AND` chain otherwise.
fn bounds_condition(bounds: &[Bound], cols: &[String]) -> Result<String, StorageError> {
    let pk = [ID.to_owned()];
    let target: &[String] = if cols.is_empty() { &pk } else { cols };
    if bounds.len() > target.len() {
        return Err(StorageError::Unsatisfiable(
            "more bounds than indexed columns".to_owned(),
        ));
    }
    let mut conditions = Vec::new();
    let mut seen_range = false;
    for (i, b) in bounds.iter().enumerate() {
        if seen_range {
            return Err(StorageError::Unsatisfiable(
                "bound follows a range bound".to_owned(),
            ));
        }
        let col = &target[i];
        match b {
            Bound::Eq { .. } => conditions.push(compare(col, "=")),
            Bound::Range {
                lower,
                lower_inclusive,
                upper,
                upper_inclusive,
            } => {
                seen_range = true;
                if lower.is_some() {
                    conditions.push(compare(col, if *lower_inclusive { ">=" } else { ">" }));
                }
                if upper.is_some() {
                    conditions.push(compare(col, if *upper_inclusive { "<=" } else { "<" }));
                }
            }
        }
    }
    Ok(match conditions.len() {
        0 => "TRUE".to_owned(),
        1 => conditions.remove(0),
        _ => format!("({})", conditions.join(" AND ")),
    })
}

fn bounds_params(bounds: &[Bound], cols: &[String]) -> Vec<Value> {
    let pk = [ID.to_owned()];
    let target: &[String] = if cols.is_empty() { &pk } else { cols };
    let mut params = Vec::new();
    for (i, b) in bounds.iter().enumerate() {
        let col = &target[i];
        match b {
            Bound::Eq { value } => params.push(bind_col(col, value)),
            Bound::Range { lower, upper, .. } => {
                if let Some(lo) = lower {
                    params.push(bind_col(col, lo));
                }
                if let Some(hi) = upper {
                    params.push(bind_col(col, hi));
                }
            }
        }
    }
    params
}

fn bounds_shape(bounds: Option<&[Bound]>) -> String {
    let Some(bounds) = bounds else {
        return String::new();
    };
    bounds
        .iter()
        .map(|b| match b {
            Bound::Eq { value } => {
                if matches!(value, ColValue::Null) {
                    "eqn".to_owned()
                } else {
                    "eq".to_owned()
                }
            }
            Bound::Range {
                lower,
                lower_inclusive,
                upper,
                upper_inclusive,
            } => {
                let lo = match lower {
                    Some(ColValue::Null) => "N",
                    Some(_) if *lower_inclusive => "L",
                    Some(_) => "l",
                    None => "",
                };
                let hi = match upper {
                    Some(ColValue::Null) => "N",
                    Some(_) if *upper_inclusive => "U",
                    Some(_) => "u",
                    None => "",
                };
                format!("r{lo}{hi}")
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// Strictly after the cursor's key tuple in scan order, with the leading column bounded so the
/// index seeks instead of scanning.
fn cursor_condition(cols: &[String], order: Order) -> String {
    let (after, from) = match order {
        Order::Asc => (">", ">="),
        Order::Desc => ("<", "<="),
    };
    let last = cols.len() - 1;
    let mut chain = compare(&cols[last], after);
    for i in (0..last).rev() {
        chain = format!(
            "({} OR ({} AND {chain}))",
            compare(&cols[i], after),
            compare(&cols[i], "=")
        );
    }
    format!("({} AND {chain})", compare(&cols[0], from))
}

fn cursor_params(values: &[ColValue], cols: &[String]) -> Vec<Value> {
    let mut params = vec![bind_col(&cols[0], &values[0])];
    let last = values.len() - 1;
    for (i, value) in values.iter().enumerate() {
        params.push(bind_col(&cols[i], value));
        if i != last {
            params.push(bind_col(&cols[i], value));
        }
    }
    params
}

fn doc_write_columns(def: &TableDef) -> Vec<String> {
    let mut columns = vec![
        ID.to_owned(),
        IDENTITY_KEY.to_owned(),
        CREATION_TIME.to_owned(),
        DATA.to_owned(),
    ];
    columns.extend(def.columns.iter().map(|c| c.name.clone()));
    columns
}

fn doc_table(table: &str) -> String {
    format!("doc__{table}")
}

fn index_name(table: &str, index: &str) -> String {
    if index == BY_ID {
        return primary_key(table);
    }
    format!("ix__{table}__{index}")
}

/// The index the table's `PRIMARY KEY (identity_key, id)` builds, which `by_id` reads name. Point
/// statements pin it: the planner would otherwise seek only `identity_key` through a secondary
/// index that shares it and filter the whole partition for the id.
fn primary_key(table: &str) -> String {
    format!("sqlite_autoindex_{}_1", doc_table(table))
}

pub(crate) fn drop_table(table: &str) -> String {
    format!("DROP TABLE IF EXISTS {}", quoted(table))
}

pub(crate) fn create_doc_table(def: &TableDef) -> String {
    let mut columns = vec![
        format!("{} TEXT NOT NULL", quoted(ID)),
        format!("{} TEXT NOT NULL", quoted(IDENTITY_KEY)),
        format!("{} REAL NOT NULL", quoted(CREATION_TIME)),
        format!("{} TEXT NOT NULL", quoted(DATA)),
    ];
    columns.extend(
        def.columns
            .iter()
            .map(|c| format!("{} BLOB NOT NULL", quoted(&c.name))),
    );
    format!(
        "CREATE TABLE IF NOT EXISTS {} ( {}, PRIMARY KEY ({}, {}) ) STRICT",
        quoted(&doc_table(&def.name)),
        columns.join(", "),
        quoted(IDENTITY_KEY),
        quoted(ID)
    )
}

pub(crate) fn doc_table_name(table: &str) -> Result<String, StorageError> {
    Ident::decode(table)?;
    let name = doc_table(table);
    Ident::decode(&name)?;
    Ok(name)
}

pub(crate) fn read_doc_columns(table: &str) -> Result<String, StorageError> {
    Ok(format!(
        "PRAGMA table_info({})",
        quoted(&doc_table_name(table)?)
    ))
}

pub(crate) fn read_doc_indexes(table: &str) -> Result<String, StorageError> {
    Ok(format!(
        "PRAGMA index_list({})",
        quoted(&doc_table_name(table)?)
    ))
}

pub(crate) fn read_doc_index_columns(table: &str, index: &str) -> Result<String, StorageError> {
    Ident::decode(table)?;
    Ident::decode(index)?;
    let name = index_name(table, index);
    Ident::decode(&name)?;
    Ok(format!("PRAGMA index_info({})", quoted(&name)))
}

pub(crate) fn create_doc_index(
    table: &str,
    index: &str,
    columns: &[String],
) -> Result<String, StorageError> {
    Ident::decode(table)?;
    Ident::decode(index)?;
    let name = index_name(table, index);
    let table = doc_table(table);
    Ident::decode(&name)?;
    Ident::decode(&table)?;
    let mut indexed_columns = Vec::with_capacity(columns.len() + 1);
    indexed_columns.push(IDENTITY_KEY);
    for column in columns {
        Ident::decode(column)?;
        indexed_columns.push(column);
    }
    Ok(format!(
        "CREATE INDEX IF NOT EXISTS {} ON {} ({})",
        quoted(&name),
        quoted(&table),
        quoted_list(&indexed_columns)
    ))
}

pub(crate) fn read_doc(table: &str) -> String {
    format!(
        "SELECT {}, {}, {} FROM {} INDEXED BY {} WHERE {} AND {}",
        quoted(ID),
        quoted(CREATION_TIME),
        quoted(DATA),
        quoted(&doc_table(table)),
        index_name(table, "by_id"),
        compare(IDENTITY_KEY, "="),
        compare(ID, "=")
    )
}

pub(crate) fn write_doc(def: &TableDef) -> String {
    let columns = doc_write_columns(def);
    let placeholders = super::values("?", columns.len());
    let assignments = columns
        .iter()
        .filter(|column| column.as_str() != ID && column.as_str() != IDENTITY_KEY)
        .map(|column| format!("{column} = excluded.{column}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "INSERT INTO {} ({}) VALUES ({placeholders}) \
         ON CONFLICT({IDENTITY_KEY}, {ID}) DO UPDATE SET {assignments}",
        doc_table(&def.name),
        columns.join(", ")
    )
}

pub(crate) fn update_doc_data(table: &str) -> String {
    format!(
        "UPDATE {} INDEXED BY {} SET {DATA} = ? WHERE {IDENTITY_KEY} = ? AND {ID} = ?",
        doc_table(table),
        index_name(table, "by_id")
    )
}

pub(crate) fn delete_doc(table: &str) -> String {
    format!(
        "DELETE FROM {} INDEXED BY {} WHERE {} AND {}",
        quoted(&doc_table(table)),
        index_name(table, "by_id"),
        compare(IDENTITY_KEY, "="),
        compare(ID, "=")
    )
}

pub(crate) fn clear_docs(table: &str) -> String {
    format!(
        "DELETE FROM {} WHERE {}",
        quoted(&doc_table(table)),
        compare(IDENTITY_KEY, "=")
    )
}

pub(crate) fn doc_watermark(table: &str) -> String {
    format!(
        "SELECT MAX({}) FROM {} WHERE {}",
        quoted(CREATION_TIME),
        quoted(&doc_table(table)),
        compare(IDENTITY_KEY, "=")
    )
}

/// `FROM <table>` pinned to the scan's index when one is named, else to the creation-order index
/// when the table declares it: a default-order scan resumed past a cursor otherwise sorts the whole
/// partition for every page.
fn from_clause(spec_index: Option<&str>, table: &TableDef) -> Result<String, StorageError> {
    let doc = quoted(&doc_table(&table.name));
    let creation = table
        .indexes
        .iter()
        .any(|index| index.name == BY_CREATION_TIME)
        .then_some(BY_CREATION_TIME);
    match spec_index.or(creation) {
        None => Ok(doc),
        Some(index) => {
            Ident::decode(index)?;
            Ok(format!(
                "{doc} INDEXED BY {}",
                index_name(&table.name, index)
            ))
        }
    }
}

pub(crate) fn compile_page_read(
    spec: &ReadSpec,
    table: &TableDef,
    projection: Projection,
    resume: bool,
) -> Result<ReadPlan, StorageError> {
    let cols = plan_columns(spec.index.as_deref(), table)?;
    let order_cols = order_columns(cols);
    let mut condition = format!(
        "{} AND {}",
        compare(IDENTITY_KEY, "="),
        bounds_condition(spec.bounds.as_deref().unwrap_or(&[]), cols)?
    );
    if resume {
        condition.push_str(" AND ");
        condition.push_str(&cursor_condition(&order_cols, spec.order));
    }
    let direction = match spec.order {
        Order::Asc => "ASC",
        Order::Desc => "DESC",
    };
    let order = order_cols
        .iter()
        .map(|column| format!("{} {direction}", quoted(column)))
        .collect::<Vec<_>>()
        .join(", ");
    let outputs = select_list(projection, &order_cols)
        .split(", ")
        .map(|column| column.trim_matches('"').to_owned())
        .collect();
    let scan = Scan {
        table: doc_table(&table.name),
        index: scan_index(spec.index.as_deref(), table),
        columns: order_cols.clone(),
        bounds: edges(spec.bounds.as_deref().unwrap_or(&[])),
        resume,
        descending: spec.order == Order::Desc,
        outputs,
    };
    Ok(ReadPlan {
        query: super::Dynamic::new(
            format!(
                "SELECT {} FROM {} WHERE {condition} ORDER BY {order} LIMIT ?",
                select_list(projection, &order_cols),
                from_clause(spec.index.as_deref(), table)?
            ),
            super::Built::Page(scan),
        ),
        columns: order_cols,
    })
}

pub(crate) fn compile_count(spec: &CountSpec, table: &TableDef) -> Result<ReadPlan, StorageError> {
    let cols = plan_columns(spec.index.as_deref(), table)?;
    let scan = Scan {
        table: doc_table(&table.name),
        index: scan_index(spec.index.as_deref(), table),
        columns: order_columns(cols),
        bounds: edges(spec.bounds.as_deref().unwrap_or(&[])),
        resume: false,
        descending: false,
        outputs: Vec::new(),
    };
    Ok(ReadPlan {
        query: super::Dynamic::new(
            format!(
                "SELECT COUNT(*) AS \"n\" FROM {} WHERE {} AND {}",
                from_clause(spec.index.as_deref(), table)?,
                compare(IDENTITY_KEY, "="),
                bounds_condition(spec.bounds.as_deref().unwrap_or(&[]), cols)?
            ),
            super::Built::Count(scan),
        ),
        columns: Vec::new(),
    })
}

pub(crate) fn read_page_params(
    spec: &ReadSpec,
    table: &TableDef,
    cursor_values: Option<&[ColValue]>,
    page_size: usize,
) -> Result<Vec<Value>, StorageError> {
    let cols = plan_columns(spec.index.as_deref(), table)?;
    let mut params = bounds_params(spec.bounds.as_deref().unwrap_or(&[]), cols);
    if let Some(values) = cursor_values {
        params.extend(cursor_params(values, &order_columns(cols)));
    }
    params.push(Value::from_i64(super::page_limit(page_size)? + 1));
    Ok(params)
}

pub(crate) fn read_count_params(
    spec: &CountSpec,
    table: &TableDef,
) -> Result<Vec<Value>, StorageError> {
    let cols = plan_columns(spec.index.as_deref(), table)?;
    Ok(bounds_params(spec.bounds.as_deref().unwrap_or(&[]), cols))
}

#[must_use]
pub(crate) fn read_page_shape(spec: &ReadSpec) -> String {
    format!(
        "{}|{}|{}|{}|{}",
        spec.table,
        spec.index.as_deref().unwrap_or("@pk"),
        bounds_shape(spec.bounds.as_deref()),
        bounds_values(spec.bounds.as_deref()),
        order_tag(spec.order),
    )
}

#[must_use]
pub(crate) fn read_page_key(spec: &ReadSpec, projection: Projection, resume: bool) -> String {
    let proj = match projection {
        Projection::Docs => "d",
        Projection::Keys => "k",
    };
    format!(
        "s|{}|{}|{}|{}|{proj}|{}",
        spec.table,
        spec.index.as_deref().unwrap_or("@pk"),
        bounds_shape(spec.bounds.as_deref()),
        order_tag(spec.order),
        if resume { "r" } else { "" },
    )
}

#[must_use]
pub(crate) fn read_count_key(spec: &CountSpec) -> String {
    format!(
        "c|{}|{}|{}",
        spec.table,
        spec.index.as_deref().unwrap_or("@pk"),
        bounds_shape(spec.bounds.as_deref()),
    )
}

#[must_use]
pub(crate) fn encode_cursor(shape: &str, values: &[ColValue]) -> String {
    let mut out = format!("ec2:{}:{shape}", shape.len());
    for value in values {
        match value {
            ColValue::Undefined => out.push('u'),
            ColValue::Null => out.push('n'),
            ColValue::Integer(n) => {
                out.push('i');
                out.push_str(&n.to_string());
                out.push(';');
            }
            ColValue::PendingCommitTs => {
                out.push('i');
                out.push_str(&i64::MAX.to_string());
                out.push(';');
            }
            ColValue::Bool(b) => {
                out.push('b');
                out.push(if *b { '1' } else { '0' });
            }
            ColValue::Real(f) => {
                use std::fmt::Write;
                out.push('f');
                write!(out, "{:016x}", f.to_bits()).expect("writing to a String cannot fail");
            }
            ColValue::Text(s) => {
                out.push('s');
                out.push_str(&s.len().to_string());
                out.push(':');
                out.push_str(s);
            }
        }
    }
    out
}

pub(crate) fn decode_cursor(
    cursor: &str,
    expected_shape: &str,
) -> Result<Vec<ColValue>, StorageError> {
    let invalid = |what: &str| StorageError::InvalidCursor(what.to_owned());
    let rest = cursor
        .strip_prefix("ec2:")
        .ok_or_else(|| invalid("bad prefix"))?;
    let (len, rest) = rest
        .split_once(':')
        .ok_or_else(|| invalid("missing shape length"))?;
    let len: usize = len.parse().map_err(|_| invalid("bad shape length"))?;
    if rest.len() < len || !rest.is_char_boundary(len) {
        return Err(invalid("truncated shape"));
    }
    let (shape, mut rest) = rest.split_at(len);
    if shape != expected_shape {
        return Err(StorageError::InvalidCursor(format!(
            "cursor was minted for a different scan shape: {shape:?}"
        )));
    }
    let mut values = Vec::new();
    while !rest.is_empty() {
        let tag = rest.as_bytes()[0];
        if !rest.is_char_boundary(1) {
            return Err(invalid("unknown value tag"));
        }
        rest = &rest[1..];
        match tag {
            b'u' => values.push(ColValue::Undefined),
            b'n' => values.push(ColValue::Null),
            b'b' => {
                let value = match rest.as_bytes().first().copied() {
                    Some(b'1') => true,
                    Some(b'0') => false,
                    _ => return Err(invalid("bad bool")),
                };
                rest = &rest[1..];
                values.push(ColValue::Bool(value));
            }
            b'i' => {
                let (digits, tail) = rest
                    .split_once(';')
                    .ok_or_else(|| invalid("unterminated integer"))?;
                values.push(ColValue::Integer(
                    digits.parse().map_err(|_| invalid("bad integer"))?,
                ));
                rest = tail;
            }
            b'f' => {
                if rest.len() < 16 || !rest.is_char_boundary(16) {
                    return Err(invalid("truncated real"));
                }
                let (hex, tail) = rest.split_at(16);
                let bits = u64::from_str_radix(hex, 16).map_err(|_| invalid("bad real"))?;
                values.push(ColValue::Real(f64::from_bits(bits)));
                rest = tail;
            }
            b's' => {
                let (len, tail) = rest
                    .split_once(':')
                    .ok_or_else(|| invalid("missing text length"))?;
                let len: usize = len.parse().map_err(|_| invalid("bad text length"))?;
                if tail.len() < len || !tail.is_char_boundary(len) {
                    return Err(invalid("truncated text"));
                }
                let (text, tail) = tail.split_at(len);
                values.push(ColValue::Text(text.to_owned()));
                rest = tail;
            }
            _ => return Err(invalid("unknown value tag")),
        }
    }
    Ok(values)
}
