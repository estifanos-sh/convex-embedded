//! docs/engineering/shape.yaml, Filter

use std::cmp::Ordering;

use value::Value;

#[must_use]
pub fn compare(left: Option<&Value>, right: Option<&Value>) -> Ordering {
    left.map(Ranked).cmp(&right.map(Ranked))
}

#[derive(Clone, Copy)]
pub(crate) struct Ranked<'v>(pub(crate) &'v Value);

impl<'v> Ranked<'v> {
    pub(super) const fn kind(value: &Value) -> (u8, &'static str) {
        match value {
            Value::Null => (1, "Null"),
            Value::Int64(_) | Value::CommitTs => (2, "Int64"),
            Value::Float64(_) => (3, "Float64"),
            Value::Boolean(_) => (4, "Boolean"),
            Value::String(_) => (5, "String"),
            Value::Bytes(_) => (6, "Bytes"),
            Value::Array(_) => (7, "Array"),
            Value::Object(_) => (10, "Object"),
        }
    }

    /// docs/spec/mutations/commit/timestamps.yaml, Written
    const fn integer(self) -> Option<i64> {
        match self.0 {
            Value::Int64(value) => Some(*value),
            Value::CommitTs => Some(i64::MAX),
            _ => None,
        }
    }

    fn field((name, value): (&'v str, &'v Value)) -> (&'v str, Self) {
        (name, Self(value))
    }
}

impl Ord for Ranked<'_> {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self.0, other.0) {
            (Value::Float64(left), Value::Float64(right)) => left.total_cmp(right),
            (Value::Boolean(left), Value::Boolean(right)) => left.cmp(right),
            (Value::String(left), Value::String(right)) => left.cmp(right),
            (Value::Bytes(left), Value::Bytes(right)) => left.cmp(right),
            (Value::Array(left), Value::Array(right)) => {
                left.iter().map(Ranked).cmp(right.iter().map(Ranked))
            }
            (Value::Object(left), Value::Object(right)) => {
                (left.iter().map(Ranked::field)).cmp(right.iter().map(Ranked::field))
            }
            (left, right) => (self.integer().zip(other.integer())).map_or_else(
                || Self::kind(left).0.cmp(&Self::kind(right).0),
                |(left, right)| left.cmp(&right),
            ),
        }
    }
}

impl PartialOrd for Ranked<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Ranked<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Ranked<'_> {}
