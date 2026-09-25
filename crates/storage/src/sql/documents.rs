use crate::error::StorageError;
use crate::types::{Bound, ColValue, Ident, Order, ReadSpec, TableDef};

const ID: &str = "id";
const IDENTITY_KEY: &str = "identity_key";
const CREATION_TIME: &str = "creation_time_ms";
const DATA: &str = "data";
const BY_ID: &str = "by_id";

pub(crate) const RESERVED: [&str; 4] = [ID, IDENTITY_KEY, CREATION_TIME, DATA];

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

fn order_tag(order: Order) -> &'static str {
    match order {
        Order::Asc => "asc",
        Order::Desc => "desc",
    }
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
