//! A document's field at a dotted path.

use value::Value;

/// The field at the dotted `path` of `document`: a missing field is `None`.
pub(super) fn field<'a>(document: &'a Value, path: &str) -> Option<&'a Value> {
    let mut cursor = document;
    for segment in path.split('.') {
        cursor = cursor.get(segment)?;
    }
    Some(cursor)
}
