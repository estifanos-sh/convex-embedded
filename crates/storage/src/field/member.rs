use merge::protocol::{CanonicalValue, Operation};
use merge::Refusal;
use value::Value;

use crate::error::StorageError;
use crate::field::hydrate::update_frames;

/// A set field's declared member validator: the `ValidatorJSON` the application wrote for it.
pub(crate) struct MemberSchema<'a> {
    validator: &'a Value,
}

impl<'a> MemberSchema<'a> {
    pub(crate) const fn new(validator: &'a Value) -> Self {
        Self { validator }
    }

    /// Refuses the whole update when any member it adds falls outside the declared schema, so no
    /// group of it is held.
    pub(crate) fn check(&self, update: &[u8]) -> Result<(), StorageError> {
        for frame in update_frames(update)? {
            let group = merge::decode_group(frame)
                .map_err(|error| StorageError::Inadmissible(error.refusal()))?;
            for operation in &group.operations {
                if let Operation::SetAdd { value, .. } = operation {
                    if !admits(self.validator, value) {
                        return Err(StorageError::Inadmissible(Refusal::MemberSchemaMismatch));
                    }
                }
            }
        }
        Ok(())
    }
}

fn admits(validator: &Value, value: &CanonicalValue) -> bool {
    let inner = validator.get("value");
    match (validator.get("type").and_then(Value::as_str), value) {
        (_, CanonicalValue::Container { .. }) => false,
        (Some("any"), _)
        | (Some("null"), CanonicalValue::Null)
        | (Some("boolean"), CanonicalValue::Boolean { .. })
        | (Some("string" | "id"), CanonicalValue::String { .. })
        | (Some("bigint"), CanonicalValue::Integer { .. })
        | (Some("number"), CanonicalValue::Float { .. } | CanonicalValue::Integer { .. })
        | (Some("bytes"), CanonicalValue::Bytes { .. }) => true,
        (Some("literal"), value) => inner.is_some_and(|literal| literal_equals(literal, value)),
        (Some("union"), value) => inner
            .and_then(Value::as_array)
            .is_some_and(|members| members.iter().any(|member| admits(member, value))),
        (Some("array"), CanonicalValue::Array { items }) => {
            inner.is_some_and(|item| items.iter().all(|value| admits(item, value)))
        }
        (Some("record"), CanonicalValue::Object { entries }) => validator
            .get("values")
            .and_then(|values| values.get("fieldType"))
            .is_some_and(|field| entries.iter().all(|entry| admits(field, &entry.value))),
        (Some("object"), CanonicalValue::Object { entries }) => {
            let Some(fields) = inner.and_then(Value::as_object) else {
                return false;
            };
            entries.iter().all(|entry| {
                fields
                    .get(&entry.key)
                    .and_then(|field| field.get("fieldType"))
                    .is_some_and(|field| admits(field, &entry.value))
            }) && fields.iter().all(|(key, field)| {
                field.get("optional").and_then(Value::as_bool) == Some(true)
                    || entries.iter().any(|entry| &entry.key == key)
            })
        }
        _ => false,
    }
}

fn literal_equals(literal: &Value, value: &CanonicalValue) -> bool {
    match (literal, value) {
        (Value::String(expected), CanonicalValue::String { value }) => expected == value,
        (Value::Boolean(expected), CanonicalValue::Boolean { value }) => expected == value,
        // `f64`'s `Display` writes an integral double as its full decimal digits, no fraction and
        // no exponent (https://doc.rust-lang.org/std/fmt/trait.Display.html#impl-Display-for-f64),
        // the spelling an integer's canonical value holds.
        (Value::Float64(expected), CanonicalValue::Integer { value }) => {
            expected.to_string() == *value
        }
        (Value::Float64(expected), CanonicalValue::Float { bits }) => {
            u64::from_str_radix(bits, 16).is_ok_and(|bits| expected.to_bits() == bits)
        }
        _ => false,
    }
}
