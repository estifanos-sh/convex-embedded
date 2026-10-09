use base64::Engine as _;
use serde_json::{Map, Value as JsonValue};

use crate::{codec::Number, sync::Value, RemoteError, RemoteResult};

/// A wire object's fields, taken one at a time and each read as the one type it holds, so a
/// message decodes through this one reader rather than through serde's code for every type.
pub(crate) struct Fields {
    map: Map<String, JsonValue>,
    what: &'static str,
}

impl Fields {
    /// The fields of `value`, an object; `what` names it in a refusal.
    pub(crate) fn open(value: JsonValue, what: &'static str) -> RemoteResult<Self> {
        match value {
            JsonValue::Object(map) => Ok(Self { map, what }),
            _ => Err(Self::refuse(what, "", "an object")),
        }
    }

    /// The fields of `value`, an object naming no field outside `allowed`.
    pub(crate) fn exact(
        value: JsonValue,
        what: &'static str,
        allowed: &[&str],
    ) -> RemoteResult<Self> {
        let fields = Self::open(value, what)?;
        if let Some(unknown) = fields
            .map
            .keys()
            .find(|key| !allowed.contains(&key.as_str()))
        {
            return Err(RemoteError::Protocol(format!(
                "{what}: unknown field `{unknown}`"
            )));
        }
        Ok(fields)
    }

    #[cold]
    #[inline(never)]
    fn refuse(what: &str, name: &str, expected: &str) -> RemoteError {
        RemoteError::Protocol(format!("{what}: {name}: expected {expected}"))
    }

    fn invalid(&self, name: &str, expected: &str) -> RemoteError {
        Self::refuse(self.what, name, expected)
    }

    /// The field `name` as the wire holds it, `None` when it is absent; `null` is a value.
    pub(crate) fn present(&mut self, name: &str) -> Option<JsonValue> {
        self.map.remove(name)
    }

    /// The field `name`, `None` when it is absent or `null`.
    pub(crate) fn optional(&mut self, name: &str) -> Option<JsonValue> {
        self.map.remove(name).filter(|value| !value.is_null())
    }

    pub(crate) fn required(&mut self, name: &str) -> RemoteResult<JsonValue> {
        self.map
            .remove(name)
            .ok_or_else(|| RemoteError::Protocol(format!("{}: missing field `{name}`", self.what)))
    }

    pub(crate) fn string(&mut self, name: &str) -> RemoteResult<String> {
        match self.required(name)? {
            JsonValue::String(text) => Ok(text),
            _ => Err(self.invalid(name, "a string")),
        }
    }

    /// A string the wire may omit, or spell as `null`.
    pub(crate) fn optional_string(&mut self, name: &str) -> RemoteResult<Option<String>> {
        match self.optional(name) {
            None => Ok(None),
            Some(JsonValue::String(text)) => Ok(Some(text)),
            Some(_) => Err(self.invalid(name, "a string")),
        }
    }

    /// A string the wire may omit but never spell as `null`.
    pub(crate) fn present_string(&mut self, name: &str) -> RemoteResult<Option<String>> {
        match self.present(name) {
            None => Ok(None),
            Some(JsonValue::String(text)) => Ok(Some(text)),
            Some(_) => Err(self.invalid(name, "a string")),
        }
    }

    pub(crate) fn array(&mut self, name: &str) -> RemoteResult<Vec<JsonValue>> {
        match self.required(name)? {
            JsonValue::Array(items) => Ok(items),
            _ => Err(self.invalid(name, "an array")),
        }
    }

    /// An integral wire number, a double with no fraction or a Convex `Int64` marker, that is
    /// nonnegative.
    pub(crate) fn index(&mut self, name: &str) -> RemoteResult<usize> {
        let integer = match self.required(name)? {
            JsonValue::Number(number) => number.as_f64().and_then(Number::decode),
            JsonValue::Object(mut marker) => match marker.remove("$integer") {
                Some(JsonValue::String(text)) => {
                    let mut tagged = Map::new();
                    tagged.insert("$integer".to_owned(), JsonValue::String(text));
                    match Value::try_from(JsonValue::Object(tagged)) {
                        Ok(Value::Int64(value)) => Some(value),
                        _ => None,
                    }
                }
                _ => None,
            },
            _ => None,
        };
        integer
            .and_then(|integer| usize::try_from(integer).ok())
            .ok_or_else(|| self.invalid(name, "a nonnegative integer"))
    }

    /// Convex bytes as JSON carries them: `{ "$bytes": base64 }`.
    pub(crate) fn bytes(&mut self, name: &str) -> RemoteResult<Vec<u8>> {
        let value = self.required(name)?;
        self.marker(name, value)
    }

    /// Bytes the wire may omit, or spell as `null`.
    pub(crate) fn optional_bytes(&mut self, name: &str) -> RemoteResult<Option<Vec<u8>>> {
        self.optional(name)
            .map(|value| self.marker(name, value))
            .transpose()
    }

    fn marker(&self, name: &str, value: JsonValue) -> RemoteResult<Vec<u8>> {
        let mut marker = Self::exact(value, self.what, &["$bytes"])?;
        let text = marker.string("$bytes")?;
        base64::engine::general_purpose::STANDARD
            .decode(text)
            .map_err(|_| self.invalid(name, "base64 bytes"))
    }

    pub(crate) fn boolean(&mut self, name: &str) -> RemoteResult<bool> {
        self.required(name)?
            .as_bool()
            .ok_or_else(|| self.invalid(name, "a boolean"))
    }

    /// A boolean the wire may omit, or spell as `null`.
    pub(crate) fn optional_boolean(&mut self, name: &str) -> RemoteResult<Option<bool>> {
        self.optional(name)
            .map(|value| {
                value
                    .as_bool()
                    .ok_or_else(|| self.invalid(name, "a boolean"))
            })
            .transpose()
    }

    /// A required wire identity: a string that is not empty.
    pub(crate) fn text(&mut self, name: &str) -> RemoteResult<String> {
        let text = self.string(name)?;
        if text.is_empty() {
            return Err(self.invalid(name, "a nonempty identity"));
        }
        Ok(text)
    }

    /// A cursor the wire must name: `null`, or a nonempty string, never `""`.
    pub(crate) fn cursor(&mut self, name: &str) -> RemoteResult<Option<String>> {
        let value = self.required(name)?;
        self.cursor_of(name, value)
    }

    /// A cursor the wire may omit: absent, `null`, or a nonempty string, never `""`.
    pub(crate) fn optional_cursor(&mut self, name: &str) -> RemoteResult<Option<String>> {
        match self.present(name) {
            None => Ok(None),
            Some(value) => self.cursor_of(name, value),
        }
    }

    fn cursor_of(&self, name: &str, value: JsonValue) -> RemoteResult<Option<String>> {
        match value {
            JsonValue::Null => Ok(None),
            JsonValue::String(cursor) if !cursor.is_empty() => Ok(Some(cursor)),
            _ => Err(self.invalid(name, "a nonempty cursor")),
        }
    }

    pub(crate) fn kind(&mut self, name: &str) -> RemoteResult<storage::MergeFieldKind> {
        let text = self.string(name)?;
        storage::MergeFieldKind::decode(&text).ok_or_else(|| self.invalid(name, "a field kind"))
    }
}
