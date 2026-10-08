//! What one inline merge field's row projection may hold: a Convex document's bounds, which the
//! field's projection must fit alone (AGENTS.md, "Bounds"). The deployment measures the same way
//! (`packages/embedded/src/merge/limits.ts`).

use value::Value;

use crate::StorageError;

pub(crate) const MAX_OBJECT_FIELDS: usize = 1024;
pub(crate) const MAX_ARRAY_ITEMS: usize = 8192;
pub(crate) const MAX_PROJECTION_BYTES: usize = 1 << 20;

/// The bounds a projected value is measured against.
pub(crate) struct Bounds;

impl Bounds {
    /// Whether `value` fits every bound, measured as its Convex JSON text would be, walked without
    /// recursion and stopping at the first bound it crosses, so an oversized value costs the
    /// bound, not its size.
    pub(crate) fn fits(value: &Value) -> bool {
        // A tagged leaf (`{"$integer":"…"}` and the like): its braces, its key and colon, and
        // its quoted base64.
        let tagged = |tag: &str, bytes: usize| 2 + tag.len() + 4 + bytes.div_ceil(3) * 4 + 2;
        let mut bytes = 0;
        let mut stack = vec![value];
        while let Some(next) = stack.pop() {
            match next {
                Value::Array(items) => {
                    if items.len() > MAX_ARRAY_ITEMS {
                        return false;
                    }
                    bytes += 2 + items.len();
                    stack.extend(items);
                }
                Value::Object(entries) => {
                    if entries.len() > MAX_OBJECT_FIELDS {
                        return false;
                    }
                    bytes += 2;
                    for (key, item) in entries {
                        bytes += key.len() + 4;
                        stack.push(item);
                    }
                }
                Value::String(text) => bytes += Self::quoted(text),
                Value::Int64(_) => bytes += tagged("$integer", 8),
                Value::Float64(number) => {
                    bytes += serde_json::Number::from_f64(*number)
                        .filter(|_| number.to_bits() != (-0.0_f64).to_bits())
                        .map_or_else(|| tagged("$float", 8), |number| number.to_string().len());
                }
                Value::Bytes(data) => bytes += tagged("$bytes", data.len()),
                Value::Boolean(true) | Value::Null => bytes += 4,
                Value::Boolean(false) => bytes += 5,
                Value::CommitTs => bytes += tagged("$commitTs", 0),
            }
            if bytes > MAX_PROJECTION_BYTES {
                return false;
            }
        }
        true
    }

    /// `value`, or the typed `limitExceeded` when it crosses a bound: what a caller is handed in
    /// place of a projection no row could hold and no write could stage.
    pub(crate) fn checked(value: Value) -> Result<Value, StorageError> {
        if Self::fits(&value) {
            return Ok(value);
        }
        Err(StorageError::Inadmissible(merge::Refusal::LimitExceeded))
    }

    /// A string's length as JSON: its UTF-8 bytes, its quotes, and each escape.
    fn quoted(text: &str) -> usize {
        text.bytes()
            .map(|byte| match byte {
                b'"' | b'\\' | b'\n' | b'\r' | b'\t' | 0x08 | 0x0c => 2,
                0..0x20 => 6,
                _ => 1,
            })
            .sum::<usize>()
            + 2
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use value::Value;

    use super::{Bounds, MAX_ARRAY_ITEMS, MAX_OBJECT_FIELDS, MAX_PROJECTION_BYTES};

    #[test]
    fn each_bound_admits_its_edge_and_refuses_one_past_it() {
        let items = |count: usize| Value::Array(vec![Value::Float64(0.0); count]);
        assert!(Bounds::fits(&items(MAX_ARRAY_ITEMS)));
        assert!(!Bounds::fits(&items(MAX_ARRAY_ITEMS + 1)));
        let keys = |count: usize| {
            Value::Object(
                (0..count)
                    .map(|key| (key.to_string(), Value::Null))
                    .collect::<BTreeMap<_, _>>(),
            )
        };
        assert!(Bounds::fits(&keys(MAX_OBJECT_FIELDS)));
        assert!(!Bounds::fits(&keys(MAX_OBJECT_FIELDS + 1)));
        let text = |length: usize| Value::String("x".repeat(length));
        assert!(Bounds::fits(&text(MAX_PROJECTION_BYTES - 2)));
        assert!(!Bounds::fits(&text(MAX_PROJECTION_BYTES - 1)));
        assert!(!Bounds::fits(&Value::Object(BTreeMap::from([(
            "a".to_owned(),
            Value::Array(vec![
                text(MAX_PROJECTION_BYTES / 2),
                text(MAX_PROJECTION_BYTES / 2)
            ]),
        )]))));
    }
}
