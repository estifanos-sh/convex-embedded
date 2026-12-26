//! docs/spec/fields/base.yaml, Device

use value::Value;

use crate::data::at_path;
use crate::error::StorageError;

pub(super) fn paged(row: &value::Shared, path: &str) -> Result<Option<Value>, StorageError> {
    let refused =
        |refusal: value::Refusal| StorageError::undecoded("a pulled row", refusal.to_string());
    entry_at(value::Entries::new(row.bytes()).map_err(refused)?, path).map_err(refused)
}

pub(in crate::store) fn entry_at<'a>(
    mut entries: impl Iterator<Item = (&'a str, &'a [u8])>,
    path: &str,
) -> Result<Option<Value>, value::Refusal> {
    let (top, rest) = path
        .split_once('.')
        .map_or((path, None), |(top, rest)| (top, Some(rest)));
    let Some((_, bytes)) = entries.find(|(name, _)| *name == top) else {
        return Ok(None);
    };
    let value = Value::decode(bytes)?;
    Ok(match (rest, value) {
        (None, value) => Some(value),
        (Some(rest), Value::Object(inner)) => at_path(&inner, rest).cloned(),
        _ => None,
    })
}

/// docs/spec/fields/base.yaml, Device
pub(in crate::store) fn stays(value: Value) -> Option<Value> {
    (!matches!(value, Value::Null)).then_some(value)
}
