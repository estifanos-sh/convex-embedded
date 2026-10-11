//! What one inline merge field's row projection may hold: a Convex document's bounds, which the
//! field's projection must fit alone (AGENTS.md, "Bounds"), its JSON measured as the wire carries
//! it. The deployment measures the same, byte for byte (`packages/embedded/src/merge/limits.ts`).

use value::{Limits, Value};

use crate::StorageError;

/// The bounds a projected value is measured against.
pub(crate) struct Bounds;

impl Bounds {
    /// Whether `value` fits every bound, its Convex JSON measured as [`crate::json::size`]
    /// measures it, walked without recursion and stopping at the first bound it crosses, so an
    /// oversized value costs the bound, not its size.
    pub(crate) fn fits(value: &Value) -> bool {
        let mut bytes = 0;
        let mut stack = vec![value];
        while let Some(next) = stack.pop() {
            match next {
                Value::Array(items) if items.len() > Limits::ARRAY_ITEMS => return false,
                Value::Object(fields) if fields.len() > Limits::OBJECT_FIELDS => return false,
                Value::Array(items) => stack.extend(items),
                Value::Object(fields) => stack.extend(fields.values()),
                _ => {}
            }
            bytes += crate::json::node_size(next);
            if bytes > Limits::DOCUMENT_BYTES {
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
}
