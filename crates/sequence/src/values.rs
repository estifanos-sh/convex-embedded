//! Convex values as a field holds them where they are plain: read by shape, compared by their one
//! encoding (`Value::encode`, which spells every NaN one way and keeps `-0` apart from `0`), and
//! digested as the visible digest names a value (`val(v) = H(value, encode(v))`).
//! `packages/embedded/src/sequence/values.ts` is the same.

use value::{Domain, Hasher, Object, Value};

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

    /// Whether `value` holds a commit timestamp placeholder anywhere.
    #[must_use]
    pub fn pending(value: &Value) -> bool {
        let mut stack = match value {
            Value::CommitTs => return true,
            Value::Array(_) | Value::Object(_) => vec![value],
            _ => return false,
        };
        while let Some(next) = stack.pop() {
            match next {
                Value::CommitTs => return true,
                Value::Array(items) => stack.extend(items),
                Value::Object(fields) => stack.extend(fields.values()),
                _ => {}
            }
        }
        false
    }

    /// Whether two values are one value as Convex holds them: equal encodings, compared in place.
    #[must_use]
    pub fn same(left: &Value, right: &Value) -> bool {
        match (left, right) {
            (Value::Float64(left), Value::Float64(right)) => {
                (left.is_nan() && right.is_nan()) || left.to_bits() == right.to_bits()
            }
            (Value::Array(left), Value::Array(right)) => {
                left.len() == right.len()
                    && left
                        .iter()
                        .zip(right)
                        .all(|(left, right)| Self::same(left, right))
            }
            (Value::Object(left), Value::Object(right)) => {
                left.len() == right.len()
                    && left
                        .iter()
                        .zip(right.iter())
                        .all(|(left, right)| left.0 == right.0 && Self::same(left.1, right.1))
            }
            (Value::Array(_) | Value::Object(_) | Value::Float64(_), _)
            | (_, Value::Array(_) | Value::Object(_) | Value::Float64(_)) => false,
            (left, right) => left == right,
        }
    }

    /// `val(v) = H(value, encode(v))`, the encoding fed to the hash as it is written.
    #[must_use]
    pub fn digest(value: &Value) -> [u8; 32] {
        let mut hasher = Hasher::new(Domain::VISIBLE_VALUE);
        hasher.value(value);
        hasher.finish()
    }
}
