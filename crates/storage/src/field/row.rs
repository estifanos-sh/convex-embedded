//! The row-revision snapshot.
//!
//! A rev's state is a *derived* projection of the materialized row, not a merge site. Every write
//! rebuilds it from the row's current JSON and replaces the previous state wholesale; no code path
//! imports one rev's state into another, forks a rev, or reconciles two writers. So the snapshot is
//! plain canonical JSON and the frontier is its content hash — there is no causal history here to
//! encode, and `RevState::log` has no producer.
//!
//! Collaborative values live only in their field causal log (`merge/field.rs`). The row snapshot
//! retains ordinary fields; read/restore overlays merge values at its boundary.

use base64::Engine as _;
use serde_json::{Map as JsonMap, Value as JsonValue};
use sha2::{Digest, Sha256};

use super::state::hex;
use crate::error::StorageError;
use crate::types::{ColValue, RevLifecycle, RevState, RowKey, TableDef};

const DELETED: &str = "deleted";
const FIELDS: &str = "fields";
const CREATION_TIME: &str = "creationTime";

pub(crate) fn projection_to_state(
    row: &RowKey,
    table: Option<&TableDef>,
    projection: Option<&str>,
    now_ms: i64,
) -> Result<RevState, StorageError> {
    let mut root = JsonMap::new();
    match projection {
        Some(json) => {
            let materialized = parse_json_object(json)?;
            root.insert(DELETED.to_owned(), JsonValue::Bool(false));
            if let Some(value) = materialized.get("_creationTime") {
                root.insert(CREATION_TIME.to_owned(), value.clone());
            }
            root.insert(
                FIELDS.to_owned(),
                JsonValue::Object(ordinary_fields(&materialized, table, "")),
            );
        }
        None => {
            root.insert(DELETED.to_owned(), JsonValue::Bool(true));
        }
    }
    let snapshot = serde_json::to_vec(&JsonValue::Object(root)).map_err(|e| json_error(&e))?;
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
fn ordinary_fields(
    data: &JsonMap<String, JsonValue>,
    table: Option<&TableDef>,
    prefix: &str,
) -> JsonMap<String, JsonValue> {
    let mut out = JsonMap::new();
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
            JsonValue::Object(object) if has_merge_descendant(table, &path) => {
                out.insert(
                    key.clone(),
                    JsonValue::Object(ordinary_fields(object, table, &path)),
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

/// Materialize the visible row JSON (`{_id, _creationTime, ...fields}`) from a rev's snapshot, or
/// `None` if the rev is a tombstone. Total + deterministic for any rev (including bare fork/import
/// revs) because `_creationTime` lives in the snapshot, not a separate row.
pub(crate) fn rev_doc_read(
    state: &RevState,
    document_id: &str,
) -> Result<Option<String>, StorageError> {
    let root = if state.snapshot.is_empty() {
        JsonMap::new()
    } else {
        let text = std::str::from_utf8(&state.snapshot).map_err(|error| StorageError::Decode {
            expected: "utf-8 rev snapshot",
            index: 0,
            got: error.to_string(),
        })?;
        parse_json_object(text)?
    };
    if matches!(root.get(DELETED), Some(JsonValue::Bool(true))) {
        return Ok(None);
    }
    let mut json = match root.get(FIELDS) {
        Some(JsonValue::Object(fields)) => fields.clone(),
        _ => JsonMap::new(),
    };
    json.insert("_id".to_owned(), JsonValue::String(document_id.to_owned()));
    if let Some(value) = root.get(CREATION_TIME) {
        json.insert("_creationTime".to_owned(), value.clone());
    }
    serde_json::to_string(&JsonValue::Object(json))
        .map(Some)
        .map_err(|e| json_error(&e))
}

pub(crate) fn extract_cols(
    table: &TableDef,
    data: &JsonMap<String, JsonValue>,
) -> Result<Vec<(String, ColValue)>, StorageError> {
    table
        .columns
        .iter()
        .map(|column| {
            let field = column.field.as_ref().unwrap_or(&column.name);
            Ok((column.name.clone(), json_to_col(read_field(data, field))?))
        })
        .collect()
}

fn read_field<'a>(data: &'a JsonMap<String, JsonValue>, field: &str) -> Option<&'a JsonValue> {
    let mut current = None;
    for (index, segment) in field.split('.').enumerate() {
        current = if index == 0 {
            data.get(segment)
        } else {
            current?.as_object()?.get(segment)
        };
    }
    current
}

fn json_to_col(value: Option<&JsonValue>) -> Result<ColValue, StorageError> {
    let Some(value) = value else {
        return Ok(ColValue::Undefined);
    };
    match value {
        JsonValue::Null => Ok(ColValue::Null),
        JsonValue::Bool(value) => Ok(ColValue::Bool(*value)),
        JsonValue::String(value) => Ok(ColValue::Text(value.clone())),
        JsonValue::Number(value) => {
            // A bare Convex JSON number is a float64; an int64 is tagged `$integer`.
            if let Some(n) = value.as_f64() {
                Ok(ColValue::Real(n))
            } else {
                Err(StorageError::Decode {
                    expected: "number",
                    index: 0,
                    got: value.to_string(),
                })
            }
        }
        JsonValue::Object(value) => {
            if let Some(JsonValue::String(integer)) = value.get("$integer") {
                return decode_i64_base64(integer).map(ColValue::Integer);
            }
            if let Some(JsonValue::String(real)) = value.get("$float") {
                return decode_f64_base64(real).map(ColValue::Real);
            }
            Err(StorageError::Unsatisfiable(
                "indexed column value is not scalar".to_owned(),
            ))
        }
        JsonValue::Array(_) => Err(StorageError::Unsatisfiable(
            "indexed column value is not scalar".to_owned(),
        )),
    }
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

fn parse_json_object(value: &str) -> Result<JsonMap<String, JsonValue>, StorageError> {
    match serde_json::from_str::<JsonValue>(value).map_err(|e| json_error(&e))? {
        JsonValue::Object(map) => Ok(map),
        value => Err(StorageError::Decode {
            expected: "json object",
            index: 0,
            got: value.to_string(),
        }),
    }
}

fn json_error(error: &serde_json::Error) -> StorageError {
    StorageError::Unsatisfiable(format!("json: {error}"))
}

pub(crate) fn sha256_prefixed<'a>(parts: impl IntoIterator<Item = &'a [u8]>) -> String {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update(part);
    }
    format!("sha256:{}", hex(&hash.finalize()))
}

fn decode_i64_base64(value: &str) -> Result<i64, StorageError> {
    Ok(i64::from_le_bytes(decode_base64_8(value, "base64 int64")?))
}

fn decode_f64_base64(value: &str) -> Result<f64, StorageError> {
    Ok(f64::from_le_bytes(decode_base64_8(
        value,
        "base64 float64",
    )?))
}

fn decode_base64_8(value: &str, expected: &'static str) -> Result<[u8; 8], StorageError> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(value)
        .map_err(|e| StorageError::Decode {
            expected,
            index: 0,
            got: e.to_string(),
        })?;
    bytes
        .try_into()
        .map_err(|bytes: Vec<u8>| StorageError::Decode {
            expected: "8 decoded bytes",
            index: 0,
            got: format!("{} bytes", bytes.len()),
        })
}
