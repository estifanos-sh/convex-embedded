//! The row-revision snapshot.
//!
//! A rev's state is a *derived* projection of the materialized row, not a merge site. Every write
//! rebuilds it from the row's current value and replaces the previous state wholesale; no code path
//! imports one rev's state into another, forks a rev, or reconciles two writers. So the snapshot is
//! the canonical encoding of a Convex value and the frontier is its content hash — there is no causal history here to
//! encode, and `RevState::log` has no producer.
//!
//! Collaborative values live only in the field store (`crate::fields`). The row snapshot retains
//! ordinary fields; read/restore overlays collaborative values at its boundary.

use value::{Tag, Value, Writer};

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
    let snapshot = match projection {
        Some(Value::Object(materialized)) => {
            row_snapshot(table, materialized, materialized.get("_creationTime"))
        }
        Some(_) => {
            return Err(StorageError::Unsatisfiable(
                "a row projection must be an object".to_owned(),
            ));
        }
        None => deleted_snapshot(),
    };
    Ok(RevState {
        key: crate::types::RevKey {
            rev_id: "main".to_owned(),
            row: row.clone(),
        },
        snapshot,
        lifecycle: RevLifecycle::Current,
        updated_time: now_ms,
    })
}

/// The snapshot of a row holding `fields`, created at `creation`: its system fields come from
/// `creation` alone, whatever `fields` holds of them. Written as `Value::Object` encodes
/// `{ creationTime?, deleted: false, fields }`, names in their sorted order, without building it.
pub(crate) fn row_snapshot(
    table: Option<&TableDef>,
    fields: &Fields,
    creation: Option<&Value>,
) -> Vec<u8> {
    let mut measured = Writer::measure();
    write_row(&mut measured, table, fields, creation);
    let mut out = Writer::with_capacity(measured.size());
    write_row(&mut out, table, fields, creation);
    out.finish()
}

fn write_row(
    out: &mut Writer,
    table: Option<&TableDef>,
    fields: &Fields,
    creation: Option<&Value>,
) {
    out.byte(Tag::OBJECT);
    out.count(2 + usize::from(creation.is_some()));
    if let Some(value) = creation {
        out.str(CREATION_TIME);
        value.write(out);
    }
    out.str(DELETED);
    out.byte(Tag::FALSE);
    out.str(FIELDS);
    write_ordinary(out, fields, table, "");
}

/// The snapshot of a deleted row.
pub(crate) fn deleted_snapshot() -> Vec<u8> {
    let mut out = Writer::with_capacity(DELETED.len() + 4);
    out.byte(Tag::OBJECT);
    out.count(1);
    out.str(DELETED);
    out.byte(Tag::TRUE);
    out.finish()
}

/// The row's ordinary fields under `prefix`: system fields and every declared merge field
/// dropped, descending into an object that holds a merge field deeper down so the surviving
/// siblings are kept.
fn write_ordinary(out: &mut Writer, data: &Fields, table: Option<&TableDef>, prefix: &str) {
    let kept = |key: &str| !is_system_field(key) && !is_merge_field(table, prefix, key);
    out.byte(Tag::OBJECT);
    out.count(data.keys().filter(|key| kept(key)).count());
    for (key, value) in data.iter() {
        if !kept(key) {
            continue;
        }
        out.str(key);
        match value {
            Value::Object(object) if has_merge_descendant(table, prefix, key) => {
                let path = if prefix.is_empty() {
                    key.to_owned()
                } else {
                    format!("{prefix}.{key}")
                };
                write_ordinary(out, object, table, &path);
            }
            value => value.write(out),
        }
    }
}

/// The part of `field` past the path `prefix` and its separator, the whole of it at the root.
fn below<'a>(field: &'a str, prefix: &str) -> Option<&'a str> {
    if prefix.is_empty() {
        Some(field)
    } else {
        field.strip_prefix(prefix)?.strip_prefix('.')
    }
}

fn is_merge_field(table: Option<&TableDef>, prefix: &str, key: &str) -> bool {
    table.is_some_and(|table| {
        table
            .merge_fields
            .iter()
            .any(|candidate| below(&candidate.field, prefix) == Some(key))
    })
}

fn has_merge_descendant(table: Option<&TableDef>, prefix: &str, key: &str) -> bool {
    table.is_some_and(|table| {
        table.merge_fields.iter().any(|field| {
            below(&field.field, prefix)
                .and_then(|rest| rest.strip_prefix(key))
                .is_some_and(|rest| rest.starts_with('.'))
        })
    })
}

fn is_system_field(key: &str) -> bool {
    key == "_id" || key == "_creationTime"
}

/// A rev's snapshot as the value it encodes: `{ deleted, creationTime?, fields? }`.
fn rev_snapshot(state: &RevState) -> Result<Fields, StorageError> {
    if state.snapshot.is_empty() {
        return Ok(Fields::new());
    }
    match Value::decode(&state.snapshot) {
        Ok(Value::Object(root)) => Ok(root),
        Ok(_) => Err(StorageError::Invariant(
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

/// Rev id for an archived copy of a rev's state (a reset loser): content-addressed by its
/// snapshot's frontier, so re-deriving from the same state yields the same id and distinct states
/// get distinct ids.
pub(crate) fn archive_rev_id(snapshot: &[u8]) -> String {
    let mut hasher = value::Hasher::new(value::Domain::ARCHIVE);
    hasher.bytes(&value::Domain::SNAPSHOT.hash(snapshot));
    archived(&hasher.finish())
}

/// Rev id for the version a refused write kept of one row: named by the write and the row, never
/// by the content, since two refused writes can leave rows that differ only in a collaborative
/// field, which a row's frontier does not cover.
pub(crate) fn refused_rev_id(mutation_id: &str, table: &str, document_id: &str) -> String {
    let mut hasher = value::Hasher::new(value::Domain::REFUSED);
    hasher
        .bytes(mutation_id.as_bytes())
        .bytes(table.as_bytes())
        .bytes(document_id.as_bytes());
    archived(&hasher.finish())
}

/// An archive id: `archive:` and the digest's first 128 bits.
fn archived(digest: &value::Digest) -> String {
    const ARCHIVE: &str = "archive:";
    let mut id = String::with_capacity(ARCHIVE.len() + 32);
    id.push_str(ARCHIVE);
    for &byte in &digest[..16] {
        value::Hex::push(&mut id, byte);
    }
    id
}
