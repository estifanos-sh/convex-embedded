//! docs/spec/storage/layout.md, Data

use value::Value;

use super::{Fields, unpulled};
use crate::StorageError;

pub(super) fn split(path: &str) -> (&str, Option<&str>) {
    path.split_once('.').map_or((path, None), |(head, rest)| {
        (head, Some(rest).filter(|rest| !rest.is_empty()))
    })
}

pub(crate) fn within<'o, 's>(
    object: &'o Fields,
    mut segments: impl Iterator<Item = &'s str>,
) -> Option<&'o Value> {
    let first = object.get(segments.next()?)?;
    segments.try_fold(first, |held, segment| match held {
        Value::Object(object) => object.get(segment),
        _ => None,
    })
}

pub(crate) fn at_path<'o>(object: &'o Fields, path: &str) -> Option<&'o Value> {
    within(object, path.split('.'))
}

pub(super) fn place(held: &mut Option<Value>, rest: Option<&str>, value: Option<Value>) -> bool {
    let Some(rest) = rest else {
        *held = value;
        return true;
    };
    if value.is_some() && !matches!(held, Some(Value::Object(_))) {
        *held = Some(Value::Object(Fields::new()));
    }
    let Some(Value::Object(object)) = held else {
        return false;
    };
    put_path(object, rest, value);
    true
}

pub(crate) fn put_path(object: &mut Fields, path: &str, value: Option<Value>) {
    let Some((head, rest)) = path.split_once('.') else {
        match value {
            Some(value) => object.insert(path, value),
            None => object.remove(path),
        };
        return;
    };
    if value.is_some() && !matches!(object.get(head), Some(Value::Object(_))) {
        object.insert(head, Value::Object(Fields::new()));
    }
    if let Some(Value::Object(inner)) = object.get_mut(head) {
        put_path(inner, rest, value);
    }
}

pub(crate) fn put_paths(
    row: &value::Shared,
    edits: Vec<(&str, Option<Value>)>,
) -> Result<Option<value::Shared>, StorageError> {
    if edits.is_empty() {
        return Ok(None);
    }
    let mut tops: Vec<(&str, Option<Value>)> = Vec::with_capacity(edits.len());
    for (path, value) in edits {
        let (top, rest) = split(path);
        let at = tops.iter().position(|(held, _)| *held == top);
        let at = at.map_or_else(
            || {
                let held = value::Entries::new(row.bytes())
                    .and_then(|mut fields| {
                        (fields.find(|(name, _)| *name == top))
                            .map(|(_, held)| Value::decode(held))
                            .transpose()
                    })
                    .map_err(unpulled)?;
                tops.push((top, held));
                Ok::<_, StorageError>(tops.len() - 1)
            },
            Ok,
        )?;
        place(&mut tops[at].1, rest, value);
    }
    let encoded: Vec<_> = (tops.iter())
        .map(|(top, value)| (*top, value.as_ref().map(Value::encode)))
        .collect();
    let mut patch: Vec<_> = (encoded.iter())
        .map(|(top, value)| (*top, value.as_deref()))
        .collect();
    let bytes = row.patched(&mut patch).map_err(unpulled)?;
    Ok(Some(value::Shared::new(bytes)))
}
