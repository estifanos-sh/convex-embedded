use std::cmp::Ordering;
use std::fmt::Write as _;
use std::sync::{Arc, Weak};
#[cfg(not(target_arch = "wasm32"))]
use std::{fs, path::Path};

use rustc_hash::FxHashSet;
use sha2::{Digest, Sha256};
use turso_core::{types::Text, Value};

use crate::error::StorageError;
use crate::guarded::Guarded;
use crate::sql::documents::Projection;
use crate::types::{
    AuthoritativeRow, CommitOptions, DocWrite, RowChange, RowChangeOp, RowHead, ScheduledState,
    TableDef, WriteBatch,
};
pub(crate) use merge::bytes::hex;

use super::{documents::TableRuntime, PATH_LOCKS};

fn finite_clock(clock: f64) -> f64 {
    if clock.is_finite() {
        clock
    } else {
        0.0
    }
}

pub(crate) fn projection_logical_clock(
    record: &AuthoritativeRow,
    existing: Option<&RowHead>,
) -> f64 {
    record
        .logical_clock
        .filter(|clock| clock.is_finite())
        .or_else(|| existing.map(|state| finite_clock(state.logical_clock)))
        .unwrap_or(0.0)
}

#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
pub(crate) enum RecordOrder {
    Adopt,
    Known,
    Stale,
}

// Persisted logical clocks are bit-identical when they are the same clock, so a total order fits.
pub(crate) fn record_order(record: &AuthoritativeRow, existing: Option<&RowHead>) -> RecordOrder {
    let Some(existing) = existing else {
        return RecordOrder::Adopt;
    };
    let known = || {
        if record.projection_hash == existing.projection_hash {
            RecordOrder::Known
        } else {
            RecordOrder::Adopt
        }
    };
    let Some(clock) = record.logical_clock.filter(|clock| clock.is_finite()) else {
        return known();
    };
    if existing.server_base.is_none() {
        return RecordOrder::Adopt;
    }
    match clock.total_cmp(&finite_clock(existing.logical_clock)) {
        Ordering::Greater => RecordOrder::Adopt,
        Ordering::Equal => known(),
        Ordering::Less => RecordOrder::Stale,
    }
}

pub(crate) fn path_lock(path: &str) -> Arc<Guarded<()>> {
    let key = lock_key(path);
    let mut locks = PATH_LOCKS.lock();
    locks.retain(|_, lock| lock.strong_count() > 0);
    if let Some(existing) = locks.get(&key).and_then(Weak::upgrade) {
        return existing;
    }
    let new_lock = Arc::new(Guarded::new(()));
    locks.insert(key, Arc::downgrade(&new_lock));
    new_lock
}

pub(crate) fn commit_seq_key(path_key: &str, identity_key: &str) -> String {
    format!("{path_key}\0{identity_key}")
}
/// A `COUNT(*)` row as a count; a missing or negative value counts as nothing.
pub(crate) fn count(value: Option<i64>) -> usize {
    usize::try_from(value.unwrap_or(0)).unwrap_or(0)
}

pub(crate) fn changed_tables(batch: &WriteBatch) -> Vec<String> {
    if batch.local_field_writes.is_empty()
        && batch.local_field_deletes.is_empty()
        && batch.deletes.is_empty()
        && batch.doc_writes.len() == 1
    {
        return vec![batch.doc_writes[0].table.clone()];
    }
    if batch.local_field_writes.is_empty()
        && batch.local_field_deletes.is_empty()
        && batch.doc_writes.is_empty()
        && batch.deletes.len() == 1
    {
        return vec![batch.deletes[0].table.clone()];
    }
    let mut seen = FxHashSet::default();
    let mut tables = Vec::new();
    for table in batch
        .doc_writes
        .iter()
        .map(|doc_write| &doc_write.table)
        .chain(batch.deletes.iter().map(|delete| &delete.table))
        .chain(batch.local_field_writes.iter().map(|write| &write.table))
        .chain(batch.local_field_deletes.iter().map(|delete| &delete.table))
    {
        if seen.insert(table.as_str()) {
            tables.push(table.clone());
        }
    }
    tables
}

pub(crate) fn require_terminal_mutation_call(
    options: &CommitOptions,
    mutation_id: &str,
) -> Result<(String, String), StorageError> {
    let call = options.terminal_call().ok_or_else(|| {
        StorageError::Unsatisfiable(format!(
            "mutation id {mutation_id} was committed before mutation_write"
        ))
    })?;
    Ok((call.name.clone(), call.args.clone()))
}

pub(crate) fn cols_are_in_table_order(doc_write: &DocWrite, table: &TableRuntime) -> bool {
    doc_write.cols.len() == table.def.columns.len()
        && table
            .def
            .columns
            .iter()
            .zip(&doc_write.cols)
            .all(|(column, (name, _))| column.name == *name)
}

pub(crate) fn replica_id_from_bytes(bytes: &[u8]) -> Result<[u8; 16], StorageError> {
    let replica: [u8; 16] = bytes.try_into().map_err(|_| {
        StorageError::IncompatibleStore(format!(
            "durable replica identity has invalid width {}; the store was preserved",
            bytes.len()
        ))
    })?;
    if replica == [0; 16] {
        return Err(StorageError::IncompatibleStore(
            "durable replica identity is all zero; the store was preserved".to_owned(),
        ));
    }
    Ok(replica)
}

pub(crate) fn create_replica_id() -> Result<[u8; 16], StorageError> {
    for _ in 0..16 {
        let replica = *uuid::Uuid::new_v4().as_bytes();
        if replica != [0; 16] {
            return Ok(replica);
        }
    }
    Err(StorageError::Unsatisfiable(
        "durable replica identity entropy exhausted".to_owned(),
    ))
}

pub(crate) fn row_changes(batch: &WriteBatch) -> Result<Vec<RowChange>, StorageError> {
    let mut changes = Vec::with_capacity(batch.doc_writes.len() + batch.deletes.len());
    for doc_write in &batch.doc_writes {
        changes.push(RowChange {
            op: RowChangeOp::Write,
            table: doc_write.table.clone(),
            id: doc_write.id.clone(),
            row: Some(doc_write_row(doc_write)?),
        });
    }
    for delete in &batch.deletes {
        changes.push(RowChange {
            op: RowChangeOp::Delete,
            table: delete.table.clone(),
            id: delete.id.clone(),
            row: None,
        });
    }
    Ok(changes)
}

pub(crate) fn doc_write_row(doc_write: &crate::types::DocWrite) -> Result<String, StorageError> {
    materialized_row(&doc_write.id, doc_write.creation_time, &doc_write.data)
}

pub(crate) fn materialized_row(
    id: &str,
    creation_time: f64,
    data: &str,
) -> Result<String, StorageError> {
    let body = data.strip_prefix('{').ok_or_else(|| StorageError::Decode {
        expected: "json object data",
        index: 2,
        got: data.chars().take(16).collect(),
    })?;
    let mut out = String::new();
    out.push_str("{\"_id\":");
    append_json_string(&mut out, id);
    out.push_str(",\"_creationTime\":");
    append_f64(&mut out, creation_time)?;
    if body == "}" {
        out.push('}');
    } else {
        out.push(',');
        out.push_str(body);
    }
    Ok(out)
}

pub(crate) fn remote_doc_encode(
    table: &TableDef,
    local_id: &str,
    row: &str,
    now_ms: i64,
) -> Result<crate::types::DocWrite, StorageError> {
    let value: serde_json::Value = serde_json::from_str(row).map_err(|e| StorageError::Decode {
        expected: "remote projection json",
        index: 0,
        got: e.to_string(),
    })?;
    let serde_json::Value::Object(mut object) = value else {
        return Err(StorageError::Decode {
            expected: "remote projection object",
            index: 0,
            got: row.chars().take(16).collect(),
        });
    };
    let creation_time = object
        .remove("_creationTime")
        .and_then(|value| value.as_f64())
        .unwrap_or(crate::clock::float(now_ms));
    object.remove("_id");
    let cols = crate::field::extract_cols(table, &object)?;
    let data = serde_json::to_string(&serde_json::Value::Object(object)).map_err(|e| {
        StorageError::Decode {
            expected: "remote projection data",
            index: 0,
            got: e.to_string(),
        }
    })?;
    Ok(crate::types::DocWrite {
        cols,
        creation_time,
        data,
        id: local_id.to_owned(),
        table: table.name.clone(),
    })
}

pub(crate) fn remote_doc_id_encode(table: &str, server_document_id: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(b"embedded:projection-local-id");
    hash.update([0]);
    hash.update(table.as_bytes());
    hash.update([0]);
    hash.update(server_document_id.as_bytes());
    let digest = hash.finalize();
    format!("{table}|{}", hex(&digest[..16]))
}

pub(crate) fn key_positions(order_cols: &[String], projection: Projection) -> Vec<usize> {
    let mut next = match projection {
        Projection::Docs => 3,
        Projection::Keys => 2,
    };
    order_cols
        .iter()
        .map(|col| match col.as_str() {
            "id" => 0,
            "creation_time_ms" => 1,
            _ => {
                let position = next;
                next += 1;
                position
            }
        })
        .collect()
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn lock_key(path: &str) -> String {
    let path = Path::new(path);
    if let Ok(canonical) = fs::canonicalize(path) {
        return canonical.to_string_lossy().into_owned();
    }
    if let (Some(parent), Some(file_name)) = (path.parent(), path.file_name()) {
        if let Ok(parent) = fs::canonicalize(parent) {
            return parent.join(file_name).to_string_lossy().into_owned();
        }
    }
    path.to_string_lossy().into_owned()
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn lock_key(path: &str) -> String {
    path.to_owned()
}

/// A table, column, or index name the SQL layer can interpolate verbatim.
#[derive(Clone, Copy)]
pub(crate) struct Ident<'a>(&'a str);

impl std::ops::Deref for Ident<'_> {
    type Target = str;

    fn deref(&self) -> &str {
        self.0
    }
}

impl<'a> Ident<'a> {
    pub(crate) fn decode(name: &'a str) -> Result<Self, StorageError> {
        let bytes = name.as_bytes();
        let valid = !bytes.is_empty()
            && bytes.len() <= 64
            && !bytes[0].is_ascii_digit()
            && bytes
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || *b == b'_');
        valid
            .then_some(Self(name))
            .ok_or_else(|| StorageError::InvalidIdent(name.to_owned()))
    }
}

pub(crate) fn text_value(value: impl Into<String>) -> Value {
    Value::Text(Text::new(value.into()))
}

pub(crate) fn append_json_string(buf: &mut String, value: &str) {
    buf.push('"');
    if value.bytes().any(|b| b == b'"' || b == b'\\' || b < 0x20) {
        for c in value.chars() {
            match c {
                '"' => buf.push_str("\\\""),
                '\\' => buf.push_str("\\\\"),
                c if (c as u32) < 0x20 => {
                    write!(buf, "\\u{:04x}", c as u32).expect("writing to a String cannot fail");
                }
                c => buf.push(c),
            }
        }
    } else {
        buf.push_str(value);
    }
    buf.push('"');
}

pub(crate) fn append_f64(buf: &mut String, value: f64) -> Result<(), StorageError> {
    if !value.is_finite() {
        return Err(StorageError::Decode {
            expected: "finite creation time",
            index: 1,
            got: value.to_string(),
        });
    }
    write!(buf, "{value}").expect("writing to a String cannot fail");
    Ok(())
}

pub(crate) fn schedule_lease_params(identity_key: &str, now_ms: i64) -> Vec<Value> {
    vec![
        text_value(identity_key),
        text_value(ScheduledState::PENDING.to_owned()),
        Value::from_i64(now_ms),
        text_value(ScheduledState::RUNNING.to_owned()),
        Value::from_i64(now_ms),
    ]
}

pub(crate) fn max_commit_seq_params(identity_key: &str) -> Vec<Value> {
    vec![
        text_value(identity_key),
        text_value(identity_key),
        text_value(identity_key),
        text_value(identity_key),
    ]
}

pub(crate) fn combine_rollback(
    cause: StorageError,
    rollback: Result<(), StorageError>,
) -> StorageError {
    match rollback {
        Ok(()) => cause,
        Err(rb) => StorageError::Unsatisfiable(format!(
            "operation failed ({cause}) and ROLLBACK failed ({rb}); connection may be mid-transaction"
        )),
    }
}
