use super::core::{
    alias, all, any, blob_col, delete_where, eq, expr, gt, gte, is_bare_ident, json_col, lt, lte,
    merge, pin_index, placeholder_limit_sql, quote_ident, real_col, select_where, strict, text_col,
    validate_bare_ident, IDENTITY_KEY,
};
use crate::error::StorageError;
use crate::types::{Bound, ColValue, CountSpec, Order, ReadSpec, TableDef};
use sea_query::{
    Asterisk, Cond, Expr, Func, Index, Order as SqlOrder, Query, SqliteQueryBuilder, Table,
};
use turso_core::Value;

const ID: &str = "id";
const CREATION_TIME: &str = "creation_time_ms";
const DATA: &str = "data";

/// Column names every document table owns; user-declared columns may not collide with them.
pub(crate) const RESERVED: [&str; 4] = [ID, IDENTITY_KEY, CREATION_TIME, DATA];

pub(crate) fn create_doc_table(def: &TableDef) -> String {
    let mut table = Table::create();
    table
        .table(alias(doc_table(&def.name)))
        .if_not_exists()
        .col(text_col(ID))
        .col(text_col(IDENTITY_KEY))
        .col(real_col(CREATION_TIME))
        .col(json_col(DATA))
        .primary_key(Index::create().col(alias(IDENTITY_KEY)).col(alias(ID)));
    for c in &def.columns {
        table.col(blob_col(&c.name));
    }
    strict(&table.to_string(SqliteQueryBuilder))
}

pub(crate) fn doc_table_name(table: &str) -> Result<String, StorageError> {
    validate_bare_ident(table)?;
    let name = doc_table(table);
    validate_bare_ident(&name)?;
    Ok(name)
}

pub(crate) fn read_doc_columns(table: &str) -> Result<String, StorageError> {
    validate_bare_ident(table)?;
    let table = doc_table(table);
    validate_bare_ident(&table)?;
    Ok(format!("PRAGMA table_info({})", quote_ident(&table)))
}

pub(crate) fn read_doc_indexes(table: &str) -> Result<String, StorageError> {
    let table = doc_table_name(table)?;
    Ok(format!("PRAGMA index_list({})", quote_ident(&table)))
}

pub(crate) fn read_doc_index_columns(table: &str, index: &str) -> Result<String, StorageError> {
    validate_bare_ident(table)?;
    validate_bare_ident(index)?;
    let name = format!("ix__{table}__{index}");
    validate_bare_ident(&name)?;
    Ok(format!("PRAGMA index_info({})", quote_ident(&name)))
}

pub(crate) fn create_doc_index(
    table: &str,
    index: &str,
    columns: &[String],
) -> Result<String, StorageError> {
    validate_bare_ident(table)?;
    validate_bare_ident(index)?;
    let name = format!("ix__{table}__{index}");
    let table = doc_table(table);
    validate_bare_ident(&name)?;
    validate_bare_ident(&table)?;

    let mut indexed_columns = Vec::with_capacity(columns.len() + 1);
    indexed_columns.push(IDENTITY_KEY);
    for column in columns {
        validate_bare_ident(column)?;
        indexed_columns.push(column);
    }

    Ok(format!(
        "CREATE INDEX IF NOT EXISTS {} ON {} ({})",
        quote_ident(&name),
        quote_ident(&table),
        indexed_columns
            .iter()
            .map(|column| quote_ident(column))
            .collect::<Vec<_>>()
            .join(", ")
    ))
}

pub(crate) fn read_doc(table: &str) -> String {
    let sql = select_where(
        doc_table(table),
        [
            Expr::col(alias(ID)),
            Expr::col(alias(CREATION_TIME)),
            Expr::col(alias(DATA)),
        ],
        [eq(IDENTITY_KEY), eq(ID)],
    );
    let doc = doc_table(table);
    pin_index(&sql, &doc, &format!("ix__{table}__by_id"))
}

pub(crate) fn write_doc(def: &TableDef) -> String {
    let columns = doc_write_columns(def);
    for column in &columns {
        debug_assert!(is_bare_ident(column));
    }
    let table = doc_table(&def.name);
    debug_assert!(is_bare_ident(&table));
    let placeholders = std::iter::repeat_n("?", columns.len())
        .collect::<Vec<_>>()
        .join(", ");
    let assignments = columns
        .iter()
        .filter(|column| column.as_str() != ID && column.as_str() != IDENTITY_KEY)
        .map(|column| format!("{column} = excluded.{column}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "INSERT INTO {table} ({}) VALUES ({placeholders}) \
         ON CONFLICT({IDENTITY_KEY}, {ID}) DO UPDATE SET {assignments}",
        columns.join(", ")
    )
}

pub(crate) fn write_docs(def: &TableDef, count: usize) -> String {
    let columns = doc_write_columns(def);
    let row = format!(
        "({})",
        std::iter::repeat_n("?", columns.len())
            .collect::<Vec<_>>()
            .join(", ")
    );
    let values = std::iter::repeat_n(row, count)
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "INSERT INTO {} ({}) VALUES {values}",
        doc_table(&def.name),
        columns.join(", ")
    )
}

pub(crate) fn update_doc_data(table: &str) -> String {
    format!(
        "UPDATE {} INDEXED BY ix__{table}__by_id SET {DATA} = ? WHERE {IDENTITY_KEY} = ? AND {ID} = ?",
        doc_table(table)
    )
}

pub(crate) fn delete_doc(table: &str) -> String {
    delete_where(doc_table(table), [eq(IDENTITY_KEY), eq(ID)])
}

pub(crate) fn clear_docs(table: &str) -> String {
    delete_where(doc_table(table), [eq(IDENTITY_KEY)])
}

pub(crate) fn doc_watermark(table: &str) -> String {
    select_where(
        doc_table(table),
        [Expr::expr(Func::max(Expr::col(alias(CREATION_TIME))))],
        [eq(IDENTITY_KEY)],
    )
}

/// A compiled scan/count plan.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadPlan {
    pub sql: String,
    /// The physical order columns (`index columns…, creation_time_ms, id`). Empty for counts.
    pub columns: Vec<String>,
    /// Whether the SQL bounds represent the requested bounds exactly. Widened bounds
    /// over-approximate: fine for scans (callers re-check), disqualifying for counts.
    pub exact: bool,
}

/// Whether a scan decodes documents or only their keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Projection {
    Docs,
    Keys,
}

/// Compile a paged scan. `resume` is true when the scan resumes from a cursor/key (the keyset
/// predicate is appended). User index columns are BLOB order-keys (never SQL NULL) and system
/// columns are NOT NULL, so the keyset predicate is the textbook lexicographic form with no
/// null-mask.
pub(crate) fn compile_page_read(
    spec: &ReadSpec,
    table: &TableDef,
    projection: Projection,
    resume: bool,
) -> Result<ReadPlan, StorageError> {
    let cols = plan_columns(spec.index.as_deref(), table)?;
    let order_cols = order_columns(&cols);
    let bounds = bounds_condition(spec.bounds.as_deref().unwrap_or(&[]), &cols)?;

    let mut condition = all([eq(IDENTITY_KEY)]);
    condition = merge(condition, bounds.condition);
    if resume {
        condition = merge(condition, cursor_condition(&order_cols, spec.order));
    }

    let doc = doc_table(&table.name);
    let mut query = Query::select();
    for expr in select_list(projection, &order_cols) {
        query.expr(expr);
    }
    query.from(alias(&doc)).cond_where(condition);
    for column in &order_cols {
        query.order_by(
            alias(column),
            match spec.order {
                Order::Asc => SqlOrder::Asc,
                Order::Desc => SqlOrder::Desc,
            },
        );
    }
    query.limit(0);
    let mut sql = placeholder_limit_sql(&query.build(SqliteQueryBuilder).0);
    if let Some(index) = spec.index.as_deref() {
        validate_bare_ident(index)?;
        sql = pin_index(&sql, &doc, &format!("ix__{}__{index}", table.name));
    }
    Ok(ReadPlan {
        sql,
        columns: order_cols,
        exact: bounds.exact,
    })
}

/// Compile a count.
pub(crate) fn compile_count(spec: &CountSpec, table: &TableDef) -> Result<ReadPlan, StorageError> {
    let cols = plan_columns(spec.index.as_deref(), table)?;
    let bounds = bounds_condition(spec.bounds.as_deref().unwrap_or(&[]), &cols)?;
    let doc = doc_table(&table.name);
    let mut query = Query::select();
    query
        .expr_as(Func::count(Expr::col(Asterisk)), alias("n"))
        .from(alias(&doc))
        .cond_where(merge(all([eq(IDENTITY_KEY)]), bounds.condition));
    let mut sql = query.build(SqliteQueryBuilder).0;
    if let Some(index) = spec.index.as_deref() {
        validate_bare_ident(index)?;
        sql = pin_index(&sql, &doc, &format!("ix__{}__{index}", table.name));
    }
    Ok(ReadPlan {
        sql,
        columns: Vec::new(),
        exact: bounds.exact,
    })
}

/// The bound params for a scan in placeholder order: bounds, cursor key values, page limit.
/// Mirrors the placeholder order produced by `compile_page_read`. The limit fetches one past the
/// page so the store can detect a next page and mint its cursor. User index columns bind as
/// BLOB order-keys; system columns bind native.
pub(crate) fn read_page_params(
    spec: &ReadSpec,
    table: &TableDef,
    cursor_values: Option<&[ColValue]>,
    page_size: usize,
) -> Result<Vec<Value>, StorageError> {
    let cols = plan_columns(spec.index.as_deref(), table)?;
    let mut params = bounds_params(spec.bounds.as_deref().unwrap_or(&[]), &cols);
    if let Some(values) = cursor_values {
        params.extend(cursor_params(values, &order_columns(&cols)));
    }
    params.push(Value::from_i64(page_size as i64 + 1));
    Ok(params)
}

/// The bound params for a count.
pub(crate) fn read_count_params(
    spec: &CountSpec,
    table: &TableDef,
) -> Result<Vec<Value>, StorageError> {
    let cols = plan_columns(spec.index.as_deref(), table)?;
    Ok(bounds_params(spec.bounds.as_deref().unwrap_or(&[]), &cols))
}

/// Bind a value for a target order column: user-extracted columns store BLOB order-keys; the
/// system columns `creation_time_ms` (REAL) and `id` (TEXT) bind native.
fn bind_col(col: &str, value: &ColValue) -> Value {
    if col == CREATION_TIME || col == ID {
        value.clone().into()
    } else {
        Value::Blob(value.encode_key())
    }
}

/// The canonical descriptor of a scan's plan shape: table, index, bounds shape AND values, order.
/// Baked into the cursor and checked on decode, so a cursor minted under one set of bound values
/// is rejected by a scan with different values of the same structural shape.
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

/// Shape-keyed cache key for a scan plan. Includes order, projection, and whether the scan resumes
/// from a cursor: each changes the SQL text. The bound-value fingerprint is not in the cache key
/// — same-shape different-value scans reuse one cached statement (only the binds differ) — but it
/// IS in the cursor shape so cursors cannot cross value sets.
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

/// A fingerprint of the bound VALUES (order-key bytes, hex) folded into the cursor shape.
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
    use std::fmt::Write as _;
    for b in value.encode_key() {
        write!(out, "{b:02x}").expect("writing to a String cannot fail");
    }
    out.push('.');
}

/// Shape-keyed cache key for a count plan.
#[must_use]
pub(crate) fn read_count_key(spec: &CountSpec) -> String {
    format!(
        "c|{}|{}|{}",
        spec.table,
        spec.index.as_deref().unwrap_or("@pk"),
        bounds_shape(spec.bounds.as_deref()),
    )
}

fn plan_columns(index: Option<&str>, table: &TableDef) -> Result<Vec<String>, StorageError> {
    match index {
        None => Ok(Vec::new()),
        Some(name) => table
            .indexes
            .iter()
            .find(|i| i.name == name)
            .map(|def| def.columns.clone().unwrap_or_else(|| def.fields.clone()))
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

fn select_list(projection: Projection, order_cols: &[String]) -> Vec<Expr> {
    let mut out = match projection {
        Projection::Docs => vec![
            Expr::col(alias(ID)),
            Expr::col(alias(CREATION_TIME)),
            Expr::col(alias(DATA)),
        ],
        Projection::Keys => vec![Expr::col(alias(ID)), Expr::col(alias(CREATION_TIME))],
    };
    for col in order_cols {
        if col != ID && col != CREATION_TIME {
            out.push(Expr::col(alias(col)));
        }
    }
    out
}

fn order_tag(order: Order) -> &'static str {
    match order {
        Order::Asc => "asc",
        Order::Desc => "desc",
    }
}

struct BoundsCondition {
    condition: Cond,
    exact: bool,
}

fn bounds_condition(bounds: &[Bound], cols: &[String]) -> Result<BoundsCondition, StorageError> {
    let pk = [ID.to_owned()];
    let target: &[String] = if cols.is_empty() { &pk } else { cols };
    if bounds.len() > target.len() {
        return Err(StorageError::Unsatisfiable(
            "more bounds than indexed columns".to_owned(),
        ));
    }
    let mut condition = Cond::all();
    let mut seen_range = false;
    for (i, b) in bounds.iter().enumerate() {
        if seen_range {
            return Err(StorageError::Unsatisfiable(
                "bound follows a range bound".to_owned(),
            ));
        }
        let col = &target[i];
        match b {
            Bound::Eq { .. } => {
                condition = condition.add(eq(col));
            }
            Bound::Range {
                lower,
                lower_inclusive,
                upper,
                upper_inclusive,
            } => {
                seen_range = true;
                if lower.is_some() {
                    condition = condition.add(if *lower_inclusive { gte(col) } else { gt(col) });
                }
                if upper.is_some() {
                    condition = condition.add(if *upper_inclusive { lte(col) } else { lt(col) });
                }
            }
        }
    }
    Ok(BoundsCondition {
        condition,
        exact: true,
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
            // A pending timestamp is never stored or returned as a cursor key. This defensive
            // projection only matters for an invalid direct binding call before commit.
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

/// The keyset "strictly after the cursor key" predicate, plus a redundant leading sargable bound
/// on the first column so the planner seeks the index near the cursor. No null revs: user
/// columns are BLOB order-keys and system columns are NOT NULL, so no order column is ever SQL
/// NULL. `cursor_params` mirrors this placeholder order exactly.
fn cursor_condition(cols: &[String], order: Order) -> Cond {
    let after = |col: &str| -> Cond {
        match order {
            Order::Asc => expr(gt(col)),
            Order::Desc => expr(lt(col)),
        }
    };
    let last = cols.len() - 1;
    let mut chain = after(&cols[last]);
    for i in (0..last).rev() {
        chain = any([after(&cols[i]), all([expr(eq(&cols[i])), chain])]);
    }
    let leading = match order {
        Order::Asc => expr(gte(&cols[0])),
        Order::Desc => expr(lte(&cols[0])),
    };
    all([leading, chain])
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
