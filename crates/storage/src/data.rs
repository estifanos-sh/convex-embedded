//! A document's data as the store keeps it: its fields in the binary value encoding, as a row
//! under its table's [`Shape`], without `_id` and `_creationTime`, which its key holds. Nothing on
//! the device path parses JSON: a read decodes the row once into the document [`Value`].

use std::collections::BTreeMap;

use value::{Shape, Value, Writer};

use crate::types::{ColValue, TableDef};
use crate::StorageError;

pub(crate) type Fields = BTreeMap<String, Value>;

const ID: &str = "_id";
const CREATION_TIME: &str = "_creationTime";

#[cold]
#[inline(never)]
fn refused(refusal: value::Refusal) -> StorageError {
    StorageError::Decode {
        expected: "a stored document",
        index: refusal.at,
        got: refusal.expected.to_owned(),
    }
}

#[cold]
#[inline(never)]
fn not_object() -> StorageError {
    StorageError::Unsatisfiable("stored document data must be an object".to_owned())
}

/// The codec of one table's rows.
#[derive(Clone, Debug, Default)]
pub(crate) struct Data {
    shape: Shape,
}

impl Data {
    /// The codec of `table`'s rows: the names its document validator declares, when it declares
    /// an object, are the shape its rows carry without them.
    pub(crate) fn of(table: &TableDef) -> Self {
        let names = table
            .document
            .as_ref()
            .filter(|document| {
                document.get("type").and_then(serde_json::Value::as_str) == Some("object")
            })
            .and_then(|document| document.get("value"))
            .and_then(serde_json::Value::as_object)
            .map(|fields| fields.keys().cloned().collect::<Vec<_>>())
            .unwrap_or_default();
        Self {
            shape: Shape::new(names),
        }
    }

    pub(crate) fn names(&self) -> &[String] {
        self.shape.names()
    }

    /// Appends a document to a page's rows as [`crate::Page::rows`] reads it.
    pub(crate) fn row(out: &mut Writer, id: &str, creation_time: f64, bytes: &[u8]) {
        out.str(id);
        out.f64(creation_time);
        out.bytes(bytes);
    }

    pub(crate) fn encode(&self, fields: &Fields) -> Vec<u8> {
        self.shape.encode(fields)
    }

    pub(crate) fn decode(&self, bytes: &[u8]) -> Result<Fields, StorageError> {
        self.shape.decode(bytes).map_err(refused)
    }

    /// The document a row materializes as: its fields beside its id and creation time.
    pub(crate) fn document(
        &self,
        id: &str,
        creation_time: f64,
        bytes: &[u8],
    ) -> Result<Value, StorageError> {
        let mut fields = self.decode(bytes)?;
        fields.insert(ID.to_owned(), Value::String(id.to_owned()));
        fields.insert(CREATION_TIME.to_owned(), Value::Float64(creation_time));
        Ok(Value::Object(fields))
    }

    /// The document's Convex JSON text, for what keeps documents as JSON.
    pub(crate) fn json(
        &self,
        id: &str,
        creation_time: f64,
        bytes: &[u8],
    ) -> Result<String, StorageError> {
        Ok(crate::json::text(&self.document(
            id,
            creation_time,
            bytes,
        )?))
    }

    /// The value at a dotted `path` of `fields`.
    pub(crate) fn path<'v>(fields: &'v Fields, path: &str) -> Option<&'v Value> {
        let mut segments = path.split('.');
        let mut current = fields.get(segments.next()?)?;
        for segment in segments {
            let Value::Object(object) = current else {
                return None;
            };
            current = object.get(segment)?;
        }
        Some(current)
    }

    /// The Convex JSON at a dotted `path` of an object's binary value encoding, as a merge seed
    /// reads a written document.
    pub(crate) fn json_path(
        bytes: &[u8],
        path: &str,
    ) -> Result<Option<serde_json::Value>, StorageError> {
        let Value::Object(fields) = Value::decode(bytes).map_err(refused)? else {
            return Err(not_object());
        };
        Ok(Self::path(&fields, path).map(crate::json::encode))
    }

    /// Removes the value at a dotted `path` of `fields`.
    pub(crate) fn remove(fields: &mut Fields, path: &str) {
        match path.split_once('.') {
            None => {
                fields.remove(path);
            }
            Some((head, rest)) => {
                if let Some(Value::Object(child)) = fields.get_mut(head) {
                    Self::remove(child, rest);
                }
            }
        }
    }

    /// Sets the value at a dotted `path` of `fields`, making each object on the way.
    pub(crate) fn set(fields: &mut Fields, path: &str, value: Value) {
        match path.split_once('.') {
            None => {
                fields.insert(path.to_owned(), value);
            }
            Some((head, rest)) => {
                let child = fields
                    .entry(head.to_owned())
                    .or_insert_with(|| Value::Object(Fields::new()));
                if !matches!(child, Value::Object(_)) {
                    *child = Value::Object(Fields::new());
                }
                if let Value::Object(child) = child {
                    Self::set(child, rest, value);
                }
            }
        }
    }

    /// The declared columns' values `fields` hold, in declaration order.
    pub(crate) fn cols(
        table: &TableDef,
        fields: &Fields,
    ) -> Result<Vec<(String, ColValue)>, StorageError> {
        table
            .columns
            .iter()
            .map(|column| {
                let field = column.field.as_ref().unwrap_or(&column.name);
                Ok((column.name.clone(), Self::col(Self::path(fields, field))?))
            })
            .collect()
    }

    pub(crate) fn col(value: Option<&Value>) -> Result<ColValue, StorageError> {
        Ok(match value {
            None => ColValue::Undefined,
            Some(Value::Null) => ColValue::Null,
            Some(Value::Boolean(value)) => ColValue::Bool(*value),
            Some(Value::String(value)) => ColValue::Text(value.clone()),
            Some(Value::Float64(value)) => ColValue::Real(*value),
            Some(Value::Int64(value)) => ColValue::Integer(*value),
            Some(Value::CommitTs) => ColValue::PendingCommitTs,
            Some(Value::Bytes(_) | Value::Array(_) | Value::Object(_)) => {
                return Err(StorageError::Unsatisfiable(
                    "indexed column value is not scalar".to_owned(),
                ));
            }
        })
    }

    /// `value` with every pending commit timestamp resolved to `timestamp`.
    pub(crate) fn resolve_commit_ts(value: &mut Value, timestamp: i64) {
        match value {
            Value::CommitTs => *value = Value::Int64(timestamp),
            Value::Array(items) => {
                for item in items {
                    Self::resolve_commit_ts(item, timestamp);
                }
            }
            Value::Object(fields) => {
                for item in fields.values_mut() {
                    Self::resolve_commit_ts(item, timestamp);
                }
            }
            _ => {}
        }
    }
}
