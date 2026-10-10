use std::collections::BTreeMap;

use crate::{codec::Number, sync::Value, RemoteError, RemoteResult};

/// A function result's fields, taken one at a time and each read as the one type it holds, so a
/// result decodes from the Convex value the sync protocol delivered, through this one reader.
pub(crate) struct Fields {
    map: BTreeMap<String, Value>,
    what: &'static str,
}

impl Fields {
    /// The fields of `value`, an object; `what` names it in a refusal.
    pub(crate) fn open(value: Value, what: &'static str) -> RemoteResult<Self> {
        match value {
            Value::Object(map) => Ok(Self { map, what }),
            _ => Err(Self::refuse(what, "", "an object")),
        }
    }

    /// The fields of `value`, an object naming no field outside `allowed`.
    pub(crate) fn exact(value: Value, what: &'static str, allowed: &[&str]) -> RemoteResult<Self> {
        let fields = Self::open(value, what)?;
        fields.only(allowed)?;
        Ok(fields)
    }

    /// Refuses a field outside `allowed` among those not yet taken.
    pub(crate) fn only(&self, allowed: &[&str]) -> RemoteResult<()> {
        match self.map.keys().find(|key| !allowed.contains(&key.as_str())) {
            Some(unknown) => Err(RemoteError::Protocol(format!(
                "{}: unknown field `{unknown}`",
                self.what
            ))),
            None => Ok(()),
        }
    }

    #[cold]
    #[inline(never)]
    fn refuse(what: &str, name: &str, expected: &str) -> RemoteError {
        RemoteError::Protocol(format!("{what}: {name}: expected {expected}"))
    }

    pub(crate) fn invalid(&self, name: &str, expected: &str) -> RemoteError {
        Self::refuse(self.what, name, expected)
    }

    /// Whether every field has been taken.
    pub(crate) fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// The field `name` without taking it.
    pub(crate) fn peek(&self, name: &str) -> Option<&Value> {
        self.map.get(name)
    }

    /// The field `name` as the result holds it, `None` when it is absent; `null` is a value.
    pub(crate) fn present(&mut self, name: &str) -> Option<Value> {
        self.map.remove(name)
    }

    /// The field `name`, `None` when it is absent or `null`.
    pub(crate) fn optional(&mut self, name: &str) -> Option<Value> {
        self.map
            .remove(name)
            .filter(|value| !matches!(value, Value::Null))
    }

    pub(crate) fn required(&mut self, name: &str) -> RemoteResult<Value> {
        self.map
            .remove(name)
            .ok_or_else(|| RemoteError::Protocol(format!("{}: missing field `{name}`", self.what)))
    }

    pub(crate) fn string(&mut self, name: &str) -> RemoteResult<String> {
        match self.required(name)? {
            Value::String(text) => Ok(text),
            _ => Err(self.invalid(name, "a string")),
        }
    }

    /// A string the result may omit, or spell as `null`.
    pub(crate) fn optional_string(&mut self, name: &str) -> RemoteResult<Option<String>> {
        match self.optional(name) {
            None => Ok(None),
            Some(Value::String(text)) => Ok(Some(text)),
            Some(_) => Err(self.invalid(name, "a string")),
        }
    }

    /// A string the result may omit but never spell as `null`.
    pub(crate) fn present_string(&mut self, name: &str) -> RemoteResult<Option<String>> {
        match self.present(name) {
            None => Ok(None),
            Some(Value::String(text)) => Ok(Some(text)),
            Some(_) => Err(self.invalid(name, "a string")),
        }
    }

    pub(crate) fn array(&mut self, name: &str) -> RemoteResult<Vec<Value>> {
        match self.required(name)? {
            Value::Array(items) => Ok(items),
            _ => Err(self.invalid(name, "an array")),
        }
    }

    /// An integral number, a double with no fraction or an `Int64`, that is nonnegative.
    pub(crate) fn index(&mut self, name: &str) -> RemoteResult<usize> {
        let integer = match self.required(name)? {
            Value::Float64(number) => Number::decode(number),
            Value::Int64(integer) => Some(integer),
            _ => None,
        };
        integer
            .and_then(|integer| usize::try_from(integer).ok())
            .ok_or_else(|| self.invalid(name, "a nonnegative integer"))
    }

    pub(crate) fn bytes(&mut self, name: &str) -> RemoteResult<Vec<u8>> {
        match self.required(name)? {
            Value::Bytes(bytes) => Ok(bytes),
            _ => Err(self.invalid(name, "bytes")),
        }
    }

    /// A SHA-256 digest or an id of its width.
    pub(crate) fn digest(&mut self, name: &str) -> RemoteResult<storage::Digest> {
        match self.required(name)? {
            Value::Bytes(bytes) => bytes.try_into().map_err(|_| self.invalid(name, "32 bytes")),
            _ => Err(self.invalid(name, "32 bytes")),
        }
    }

    /// Bytes the result may omit, or spell as `null`.
    pub(crate) fn optional_bytes(&mut self, name: &str) -> RemoteResult<Option<Vec<u8>>> {
        match self.optional(name) {
            None => Ok(None),
            Some(Value::Bytes(bytes)) => Ok(Some(bytes)),
            Some(_) => Err(self.invalid(name, "bytes")),
        }
    }

    pub(crate) fn boolean(&mut self, name: &str) -> RemoteResult<bool> {
        match self.required(name)? {
            Value::Boolean(value) => Ok(value),
            _ => Err(self.invalid(name, "a boolean")),
        }
    }

    /// A boolean the result may omit, or spell as `null`.
    pub(crate) fn optional_boolean(&mut self, name: &str) -> RemoteResult<Option<bool>> {
        match self.optional(name) {
            None => Ok(None),
            Some(Value::Boolean(value)) => Ok(Some(value)),
            Some(_) => Err(self.invalid(name, "a boolean")),
        }
    }

    /// A required wire identity: a string that is not empty.
    pub(crate) fn text(&mut self, name: &str) -> RemoteResult<String> {
        let text = self.string(name)?;
        if text.is_empty() {
            return Err(self.invalid(name, "a nonempty identity"));
        }
        Ok(text)
    }

    /// A cursor the result must name: `null`, or a nonempty string, never `""`.
    pub(crate) fn cursor(&mut self, name: &str) -> RemoteResult<Option<String>> {
        let value = self.required(name)?;
        self.cursor_of(name, value)
    }

    /// A cursor the result may omit: absent, `null`, or a nonempty string, never `""`.
    pub(crate) fn optional_cursor(&mut self, name: &str) -> RemoteResult<Option<String>> {
        match self.present(name) {
            None => Ok(None),
            Some(value) => self.cursor_of(name, value),
        }
    }

    fn cursor_of(&self, name: &str, value: Value) -> RemoteResult<Option<String>> {
        match value {
            Value::Null => Ok(None),
            Value::String(cursor) if !cursor.is_empty() => Ok(Some(cursor)),
            _ => Err(self.invalid(name, "a nonempty cursor")),
        }
    }

    pub(crate) fn kind(&mut self, name: &str) -> RemoteResult<storage::MergeFieldKind> {
        let text = self.string(name)?;
        storage::MergeFieldKind::decode(&text).ok_or_else(|| self.invalid(name, "a field kind"))
    }
}
