//! What one inline merge field's row projection may hold: a Convex document's bounds, which the
//! field's projection must fit alone (AGENTS.md, "Bounds"). The deployment measures the same way
//! (`packages/embedded/src/merge/limits.ts`).

use serde_json::Value as JsonValue;

use crate::StorageError;

pub(crate) const MAX_OBJECT_FIELDS: usize = 1024;
pub(crate) const MAX_ARRAY_ITEMS: usize = 8192;
pub(crate) const MAX_PROJECTION_BYTES: usize = 1 << 20;

/// The bounds a projected value is measured against.
pub(crate) struct Bounds;

impl Bounds {
    /// Whether `value` fits every bound, walked without recursion and stopping at the first bound
    /// it crosses, so an oversized value costs the bound, not its size.
    pub(crate) fn fits(value: &JsonValue) -> bool {
        let mut bytes = 0;
        let mut stack = vec![value];
        while let Some(next) = stack.pop() {
            match next {
                JsonValue::Array(items) => {
                    if items.len() > MAX_ARRAY_ITEMS {
                        return false;
                    }
                    bytes += 2 + items.len();
                    stack.extend(items);
                }
                JsonValue::Object(entries) => {
                    if entries.len() > MAX_OBJECT_FIELDS {
                        return false;
                    }
                    bytes += 2;
                    for (key, item) in entries {
                        bytes += key.len() + 4;
                        stack.push(item);
                    }
                }
                JsonValue::String(text) => bytes += Self::quoted(text),
                JsonValue::Number(number) => bytes += number.to_string().len(),
                JsonValue::Bool(true) | JsonValue::Null => bytes += 4,
                JsonValue::Bool(false) => bytes += 5,
            }
            if bytes > MAX_PROJECTION_BYTES {
                return false;
            }
        }
        true
    }

    /// `value`, or the typed `limitExceeded` when it crosses a bound: what a caller is handed in
    /// place of a projection no row could hold and no write could stage.
    pub(crate) fn checked(value: JsonValue) -> Result<JsonValue, StorageError> {
        if Self::fits(&value) {
            return Ok(value);
        }
        super::drop_json_iteratively(value);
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
    use serde_json::json;

    use super::{Bounds, MAX_ARRAY_ITEMS, MAX_OBJECT_FIELDS, MAX_PROJECTION_BYTES};

    #[test]
    fn each_bound_admits_its_edge_and_refuses_one_past_it() {
        let items = |count: usize| json!(vec![0; count]);
        assert!(Bounds::fits(&items(MAX_ARRAY_ITEMS)));
        assert!(!Bounds::fits(&items(MAX_ARRAY_ITEMS + 1)));
        let keys = |count: usize| {
            json!((0..count)
                .map(|key| (key.to_string(), json!(null)))
                .collect::<serde_json::Map<_, _>>())
        };
        assert!(Bounds::fits(&keys(MAX_OBJECT_FIELDS)));
        assert!(!Bounds::fits(&keys(MAX_OBJECT_FIELDS + 1)));
        let text = |length: usize| json!("x".repeat(length));
        assert!(Bounds::fits(&text(MAX_PROJECTION_BYTES - 2)));
        assert!(!Bounds::fits(&text(MAX_PROJECTION_BYTES - 1)));
        assert!(!Bounds::fits(
            &json!({ "a": [text(MAX_PROJECTION_BYTES / 2), text(MAX_PROJECTION_BYTES / 2)] })
        ));
    }
}
