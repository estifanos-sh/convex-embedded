//! docs/spec/runtime/dispatch.yaml, Expressed

use value::Value;

/// docs/spec/runtime/dispatch.yaml, Expressed
pub(super) fn field<'a>(document: &'a Value, path: &str) -> Option<&'a Value> {
    let mut cursor = document;
    for segment in path.split('.') {
        cursor = cursor.get(segment)?;
    }
    Some(cursor)
}
