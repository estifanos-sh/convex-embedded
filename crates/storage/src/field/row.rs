//! The row-revision snapshot.
//!
//! A rev's state is a *derived* projection of the materialized row, not a merge site. Every write
//! rebuilds it from the row's current value and replaces the previous state wholesale; no code path
//! imports one rev's state into another, forks a rev, or reconciles two writers. So the snapshot is
//! the canonical encoding of a Convex value and the frontier is its content hash — there is no causal history here to
//! encode, and `RevState::log` has no producer.
//!
//! Collaborative values live only in their field causal log (`merge/field.rs`). The row snapshot
//! retains ordinary fields; read/restore overlays merge values at its boundary.

use sha2::{Digest, Sha256};
use value::Value;

use super::state::hex;
use crate::data::Fields;
use crate::error::StorageError;
use crate::types::{RevLifecycle, RevState, RowKey, TableDef};

const DELETED: &str = "deleted";
const FIELDS: &str = "fields";
const CREATION_TIME: &str = "creationTime";

pub(crate) fn projection_to_state(
    row: &RowKey,
    table: Option<&TableDef>,
    projection: Option<&Value>,
    now_ms: i64,
) -> Result<RevState, StorageError> {
    let mut root = Fields::new();
    match projection {
        Some(Value::Object(materialized)) => {
            root.insert(DELETED.to_owned(), Value::Boolean(false));
            if let Some(value) = materialized.get("_creationTime") {
                root.insert(CREATION_TIME.to_owned(), value.clone());
            }
            root.insert(
                FIELDS.to_owned(),
                Value::Object(ordinary_fields(materialized, table, "")),
            );
        }
        Some(_) => {
            return Err(StorageError::Unsatisfiable(
                "a row projection must be an object".to_owned(),
            ));
        }
        None => {
            root.insert(DELETED.to_owned(), Value::Boolean(true));
        }
    }
    let snapshot = Value::Object(root).encode();
    Ok(RevState {
        frontier: sha256_prefixed([snapshot.as_slice()]).into_bytes(),
        key: crate::types::RevKey {
            rev_id: "main".to_owned(),
            row: row.clone(),
        },
        snapshot,
        lifecycle: RevLifecycle::Current,
        updated_time: now_ms,
    })
}

/// The row's ordinary fields: system fields and every declared merge field dropped, descending into
/// an object that holds a merge field deeper down so the surviving siblings are kept.
fn ordinary_fields(data: &Fields, table: Option<&TableDef>, prefix: &str) -> Fields {
    let mut out = Fields::new();
    for (key, value) in data {
        if is_system_field(key) {
            continue;
        }
        let path = if prefix.is_empty() {
            key.clone()
        } else {
            format!("{prefix}.{key}")
        };
        if is_merge_field(table, &path) {
            continue;
        }
        match value {
            Value::Object(object) if has_merge_descendant(table, &path) => {
                out.insert(
                    key.clone(),
                    Value::Object(ordinary_fields(object, table, &path)),
                );
            }
            value => {
                out.insert(key.clone(), value.clone());
            }
        }
    }
    out
}

fn is_merge_field(table: Option<&TableDef>, field: &str) -> bool {
    table.is_some_and(|table| {
        table
            .merge_fields
            .iter()
            .any(|candidate| candidate.field == field)
    })
}

fn has_merge_descendant(table: Option<&TableDef>, prefix: &str) -> bool {
    let Some(table) = table else {
        return false;
    };
    let prefix = format!("{prefix}.");
    table
        .merge_fields
        .iter()
        .any(|field| field.field.starts_with(&prefix))
}

fn is_system_field(key: &str) -> bool {
    key == "_id" || key == "_creationTime"
}

/// A rev's snapshot as the value it encodes: `{ deleted, creationTime?, fields? }`.
pub(crate) fn rev_snapshot(state: &RevState) -> Result<Fields, StorageError> {
    if state.snapshot.is_empty() {
        return Ok(Fields::new());
    }
    match Value::decode(&state.snapshot) {
        Ok(Value::Object(root)) => Ok(root),
        Ok(_) => Err(StorageError::Unsatisfiable(
            "a rev snapshot must be an object".to_owned(),
        )),
        Err(refusal) => Err(StorageError::Decode {
            expected: "a rev snapshot",
            index: refusal.at,
            got: refusal.expected.to_owned(),
        }),
    }
}

/// Materialize the visible row (`{_id, _creationTime, ...fields}`) from a rev's snapshot, or
/// `None` if the rev is a tombstone. Total + deterministic for any rev (including bare fork/import
/// revs) because `_creationTime` lives in the snapshot, not a separate row.
pub(crate) fn rev_doc_read(
    state: &RevState,
    document_id: &str,
) -> Result<Option<Value>, StorageError> {
    let mut root = rev_snapshot(state)?;
    if matches!(root.get(DELETED), Some(Value::Boolean(true))) {
        return Ok(None);
    }
    let mut row = match root.remove(FIELDS) {
        Some(Value::Object(fields)) => fields,
        _ => Fields::new(),
    };
    row.insert("_id".to_owned(), Value::String(document_id.to_owned()));
    if let Some(value) = root.remove(CREATION_TIME) {
        row.insert("_creationTime".to_owned(), value);
    }
    Ok(Some(Value::Object(row)))
}

/// A stable, content-addressed rev id (`<prefix>:<hash>`). Re-deriving from the same state yields
/// the same id (idempotent); distinct states get distinct ids.
fn content_rev_id(prefix: &str, frontier: &[u8]) -> String {
    let digest = sha256_prefixed([frontier]);
    format!("{prefix}:{}", &digest[7..23])
}

/// Rev id for an archived copy of a rev's state (a reset loser).
pub(crate) fn archive_rev_id(frontier: &[u8]) -> String {
    content_rev_id("archive", frontier)
}

/// Rev id for the version a refused write kept of one row: named by the write and the row, never
/// by the content, since two refused writes can leave rows that differ only in a collaborative
/// field, which a row's frontier does not cover.
pub(crate) fn refused_rev_id(mutation_id: &str, table: &str, document_id: &str) -> String {
    let key = [mutation_id, table, document_id].join("\u{0}");
    content_rev_id("archive", key.as_bytes())
}

pub(crate) fn sha256_prefixed<'a>(parts: impl IntoIterator<Item = &'a [u8]>) -> String {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update(part);
    }
    format!("sha256:{}", hex(&hash.finalize()))
}
