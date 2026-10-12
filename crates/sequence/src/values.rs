//! Convex values as a field holds them where they are plain: read by shape, compared by their one
//! encoding (`Value::encode`, which spells every NaN one way and keeps `-0` apart from `0`), and
//! digested as the visible digest names a value (protocol §2.5, `val(v) = H(value, encode(v))`).
//! `packages/embedded/src/sequence/values.ts` is the same.

use value::{Domain, Object, Value};

pub struct Values;

impl Values {
    #[must_use]
    pub fn object(value: &Value) -> Option<&Object> {
        match value {
            Value::Object(fields) => Some(fields),
            _ => None,
        }
    }

    #[must_use]
    pub fn get<'v>(value: &'v Value, key: &str) -> Option<&'v Value> {
        Self::object(value)?.get(key)
    }

    #[must_use]
    pub fn items(value: &Value) -> &[Value] {
        match value {
            Value::Array(items) => items,
            _ => &[],
        }
    }

    #[must_use]
    pub fn text(value: &Value) -> &str {
        match value {
            Value::String(text) => text,
            _ => "",
        }
    }

    /// Whether two values are one value as Convex holds them.
    #[must_use]
    pub fn same(left: &Value, right: &Value) -> bool {
        left.encode() == right.encode()
    }

    /// `val(v) = H(value, encode(v))`.
    #[must_use]
    pub fn digest(value: &Value) -> [u8; 32] {
        Domain::VISIBLE_VALUE.hash(&value.encode())
    }
}
