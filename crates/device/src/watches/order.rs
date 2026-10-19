//! Convex's order over the values an index column holds, and a document's field as a column.

use std::cmp::Ordering;

use storage::ColValue;
use value::Value;

fn rank(value: &ColValue) -> u8 {
    match value {
        ColValue::Undefined => 0,
        ColValue::Null => 1,
        ColValue::Integer(_) | ColValue::PendingCommitTs => 2,
        ColValue::Real(_) => 3,
        ColValue::Bool(_) => 4,
        ColValue::Text(_) => 5,
    }
}

/// `memcmp` over two columns' order keys, without building them.
pub(super) fn compare(left: &ColValue, right: &ColValue) -> Ordering {
    match (left, right) {
        (ColValue::Integer(left), ColValue::Integer(right)) => left.cmp(right),
        (ColValue::PendingCommitTs, ColValue::PendingCommitTs) => Ordering::Equal,
        (ColValue::PendingCommitTs, ColValue::Integer(right)) => i64::MAX.cmp(right),
        (ColValue::Integer(left), ColValue::PendingCommitTs) => left.cmp(&i64::MAX),
        (ColValue::Real(left), ColValue::Real(right)) => left.total_cmp(right),
        (ColValue::Bool(left), ColValue::Bool(right)) => left.cmp(right),
        (ColValue::Text(left), ColValue::Text(right)) => left.cmp(right),
        (left, right) => rank(left).cmp(&rank(right)),
    }
}

/// The field at the dotted `path` of `document`: a missing field is `None`.
pub(super) fn field<'a>(document: &'a Value, path: &str) -> Option<&'a Value> {
    let mut cursor = document;
    for segment in path.split('.') {
        cursor = cursor.get(segment)?;
    }
    Some(cursor)
}

/// A document's field as an index column holds it; `None` for a value no column holds (bytes, an
/// array, an object), which no index key can name.
pub(super) fn column(document: &Value, path: &str) -> Option<ColValue> {
    match field(document, path) {
        None => Some(ColValue::Undefined),
        Some(Value::Null) => Some(ColValue::Null),
        Some(Value::Int64(value)) => Some(ColValue::Integer(*value)),
        Some(Value::Float64(value)) => Some(ColValue::Real(*value)),
        Some(Value::Boolean(value)) => Some(ColValue::Bool(*value)),
        Some(Value::String(value)) => Some(ColValue::Text(value.clone())),
        Some(Value::CommitTs) => Some(ColValue::PendingCommitTs),
        Some(Value::Bytes(_) | Value::Array(_) | Value::Object(_)) => None,
    }
}
