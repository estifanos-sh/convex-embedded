//! docs/spec/fields/log.yaml

use sequence::fold::Fold;
use sequence::{Kind, Step, Writer};
use value::{Domain, Hasher, Hex, Value};

use crate::data::at_path;
use crate::error::StorageError;
use crate::fields::engine;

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

/// docs/spec/fields/log.yaml, Removed
pub(in crate::store) fn stays(value: Value) -> Option<Value> {
    (!matches!(value, Value::Null)).then_some(value)
}

pub(in crate::store) fn empty(kind: &Kind) -> Result<Value, StorageError> {
    Fold::new(kind.clone(), Fold::TOP)
        .value(None)
        .map_err(engine)
}

/// docs/spec/fields/log.yaml, Seeded
pub(super) fn seeds(kind: &Kind, value: &Value) -> Result<Option<bool>, StorageError> {
    let deployment = Writer::deployment();
    match Fold::new(kind.clone(), Fold::TOP).write(None, (&deployment, 1), (&deployment, 1), value)
    {
        Ok(ops) => Ok(Some(ops.iter().any(|op| !Step::present(&op.path)))),
        Err(sequence::Error::Invalid(_)) => Ok(None),
        Err(error) => Err(engine(error)),
    }
}

pub(super) fn digest_of(value: &Value) -> String {
    let mut hasher = Hasher::new(Domain::PLAIN);
    hasher.value(value);
    Hex::encode(&hasher.finish())
}
