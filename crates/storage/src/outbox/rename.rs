//! docs/spec/storage/outbox.md, Renames

use rustc_hash::FxHashMap;
use value::Value;

/// docs/spec/storage/outbox.md, Chained
pub(crate) fn resolve<'a>(names: &'a FxHashMap<String, String>, id: &'a str) -> &'a str {
    let mut current = id;
    for _ in 0..names.len() {
        match names.get(current) {
            Some(next) => current = next,
            None => break,
        }
    }
    current
}

/// docs/spec/storage/outbox.md, Chained
/// docs/spec/storage/outbox.md, Renames
pub(super) static UNBOUND: FxHashMap<String, String> =
    FxHashMap::with_hasher(rustc_hash::FxBuildHasher);

pub(crate) fn rename(value: &mut Value, names: &FxHashMap<String, String>) {
    renamed(value, names);
}

pub(super) fn renamed(value: &mut Value, names: &FxHashMap<String, String>) -> bool {
    match value {
        Value::String(text) => renamed_id(text, names),
        Value::Array(items) => items
            .iter_mut()
            .fold(false, |reached, item| renamed(item, names) | reached),
        Value::Object(fields) => fields
            .values_mut()
            .fold(false, |reached, field| renamed(field, names) | reached),
        _ => false,
    }
}

pub(super) fn renamed_id(id: &mut String, names: &FxHashMap<String, String>) -> bool {
    let current = resolve(names, id);
    if current == id.as_str() {
        return false;
    }
    *id = current.to_owned();
    true
}
