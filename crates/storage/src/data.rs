//! A document's data as the store keeps it: its fields in the binary value encoding, as a row
//! under its table's [`Shape`], without `_id` and `_creationTime`, which its key holds. Nothing on
//! the device path parses JSON: a read decodes the row once into the document [`Value`].

use std::sync::Arc;

use value::{Shape, Value, Writer};

use crate::types::{ColValue, TableDef};
use crate::StorageError;

pub(crate) type Fields = value::Object;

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
            .filter(|document| document.get("type").and_then(Value::as_str) == Some("object"))
            .and_then(|document| document.get("value"))
            .and_then(Value::as_object)
            .map_or_default(|fields| {
                fields
                    .entries()
                    .map(|(name, _)| Arc::clone(name))
                    .collect::<Vec<_>>()
            });
        Self {
            shape: Shape::new(names),
        }
    }

    pub(crate) fn names(&self) -> &[Arc<str>] {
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

    /// The row `fields` encode with each top-level field `skip` names left out.
    pub(crate) fn encode_without(&self, fields: &Fields, skip: &dyn Fn(&str) -> bool) -> Vec<u8> {
        self.shape.encode_without(fields, skip)
    }

    /// The fields of a stored row its declared columns read, every other field read past.
    pub(crate) fn columns(&self, table: &TableDef, bytes: &[u8]) -> Result<Fields, StorageError> {
        let heads = table
            .columns
            .iter()
            .map(|column| {
                let field = column.field.as_deref().unwrap_or(&column.name);
                field.split('.').next().unwrap_or(field)
            })
            .collect::<Vec<_>>();
        self.shape
            .select(bytes, &|name| heads.contains(&name))
            .map_err(refused)
    }

    pub(crate) fn decode(&self, bytes: &[u8]) -> Result<Fields, StorageError> {
        self.shape.decode(bytes).map_err(refused)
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

    /// The fields of a document value.
    pub(crate) fn fields(data: Value) -> Result<Fields, StorageError> {
        match data {
            Value::Object(fields) => Ok(fields),
            _ => Err(not_object()),
        }
    }

    /// The value at a dotted `path` of a written document, as a merge seed reads it.
    pub(crate) fn value_at(data: &Value, path: &str) -> Result<Option<Value>, StorageError> {
        let Value::Object(fields) = data else {
            return Err(not_object());
        };
        Ok(Self::path(fields, path).cloned())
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

    /// A copy of `fields` without the values at the dotted `paths`, each left out rather than
    /// copied and removed.
    pub(crate) fn without(fields: &Fields, paths: &[&str]) -> Fields {
        fields
            .iter()
            .filter_map(|(key, value)| {
                let mut nested = Vec::new();
                for path in paths {
                    match path.split_once('.') {
                        None if *path == key => return None,
                        Some((head, rest)) if head == key => nested.push(rest),
                        _ => {}
                    }
                }
                let value = match value {
                    Value::Object(child) if !nested.is_empty() => {
                        Value::Object(Self::without(child, &nested))
                    }
                    _ => value.clone(),
                };
                Some((key, value))
            })
            .collect()
    }

    /// Sets the value at each dotted path of `values` in `fields`, making each object on the way,
    /// a later value of one path winning. One merge per object level, so setting `k` paths costs
    /// the object's fields once plus `k log k`, never their product.
    pub(crate) fn set(fields: &mut Fields, values: Vec<(String, Value)>) {
        let mut top: Vec<(String, Value)> = Vec::with_capacity(values.len());
        let mut nested: Vec<(String, String, Value)> = Vec::new();
        for (path, value) in values {
            match path.split_once('.') {
                None => top.push((path, value)),
                Some((head, rest)) => nested.push((head.to_owned(), rest.to_owned(), value)),
            }
        }
        // Stable, so a later path under one head stays later.
        nested.sort_by(|left, right| left.0.cmp(&right.0));
        let mut nested = nested.into_iter().peekable();
        while let Some((head, rest, value)) = nested.next() {
            let mut under = vec![(rest, value)];
            while let Some((_, rest, value)) = nested.next_if(|next| next.0 == head) {
                under.push((rest, value));
            }
            let mut child = match fields.get_mut(&head) {
                Some(Value::Object(child)) => std::mem::take(child),
                _ => Fields::new(),
            };
            Self::set(&mut child, under);
            top.push((head, Value::Object(child)));
        }
        fields.extend(top);
    }

    /// The declared columns' values `fields` hold, in declaration order, each positional (named
    /// `""`), so no row copies the column names.
    pub(crate) fn cols(
        table: &TableDef,
        fields: &Fields,
    ) -> Result<Vec<(String, ColValue)>, StorageError> {
        table
            .columns
            .iter()
            .map(|column| {
                let field = column.field.as_ref().unwrap_or(&column.name);
                Ok((String::new(), Self::col(Self::path(fields, field))?))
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
