use std::fmt;

use base64::Engine as _;
use serde::de::{DeserializeSeed, MapAccess, SeqAccess, Visitor};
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

    /// The JSON `text` spells, refusing an object that names one key twice, as a decode straight
    /// into a struct would.
    pub(crate) fn parse(text: &str, what: &'static str) -> RemoteResult<JsonValue> {
        let mut deserializer = serde_json::Deserializer::from_str(text);
        Strict
            .deserialize(&mut deserializer)
            .and_then(|value| deserializer.end().map(|()| value))
            .map_err(|error| RemoteError::Protocol(format!("{what}: {error}")))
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

    pub(crate) fn strings(&mut self, name: &str) -> RemoteResult<Vec<String>> {
        let items = self.array(name)?;
        self.texts(name, items)
    }

    /// A list of strings the wire may omit.
    pub(crate) fn optional_strings(&mut self, name: &str) -> RemoteResult<Vec<String>> {
        match self.present(name) {
            None => Ok(Vec::new()),
            Some(JsonValue::Array(items)) => self.texts(name, items),
            Some(_) => Err(self.invalid(name, "an array")),
        }
    }

    fn texts(&self, name: &str, items: Vec<JsonValue>) -> RemoteResult<Vec<String>> {
        items
            .into_iter()
            .map(|item| match item {
                JsonValue::String(text) => Ok(text),
                _ => Err(self.invalid(name, "an array of strings")),
            })
            .collect()
    }

    pub(crate) fn array(&mut self, name: &str) -> RemoteResult<Vec<JsonValue>> {
        match self.required(name)? {
            JsonValue::Array(items) => Ok(items),
            _ => Err(self.invalid(name, "an array")),
        }
    }

    pub(crate) fn f64(&mut self, name: &str) -> RemoteResult<f64> {
        self.required(name)?
            .as_f64()
            .ok_or_else(|| self.invalid(name, "a number"))
    }

    pub(crate) fn i64(&mut self, name: &str) -> RemoteResult<i64> {
        self.required(name)?
            .as_i64()
            .ok_or_else(|| self.invalid(name, "an integer"))
    }

    pub(crate) fn usize(&mut self, name: &str) -> RemoteResult<usize> {
        self.required(name)?
            .as_u64()
            .and_then(|number| usize::try_from(number).ok())
            .ok_or_else(|| self.invalid(name, "a nonnegative integer"))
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
        let mut marker = Self::exact(value, self.what, &["$bytes"])?;
        let text = marker.string("$bytes")?;
        base64::engine::general_purpose::STANDARD
            .decode(text)
            .map_err(|_| self.invalid(name, "base64 bytes"))
    }

    pub(crate) fn kind(&mut self, name: &str) -> RemoteResult<storage::MergeFieldKind> {
        let text = self.string(name)?;
        storage::MergeFieldKind::decode(&text).ok_or_else(|| self.invalid(name, "a field kind"))
    }

    /// A lowercase hex string of exactly `digits` digits; `nonzero` refuses all zeros.
    pub(crate) fn hex(&mut self, name: &str, digits: usize, nonzero: bool) -> RemoteResult<String> {
        let text = self.string(name)?;
        (text.len() == digits
            && text
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            && (!nonzero || text.bytes().any(|byte| byte != b'0')))
        .then_some(text)
        .ok_or_else(|| self.invalid(name, "lowercase hex"))
    }
}

/// Builds a JSON value as `serde_json` does, but refuses a key an object names twice.
struct Strict;

impl<'de> DeserializeSeed<'de> for Strict {
    type Value = JsonValue;

    fn deserialize<D: serde::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<JsonValue, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Strict {
    type Value = JsonValue;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("JSON")
    }

    fn visit_bool<E>(self, value: bool) -> Result<JsonValue, E> {
        Ok(JsonValue::Bool(value))
    }

    fn visit_i64<E>(self, value: i64) -> Result<JsonValue, E> {
        Ok(JsonValue::from(value))
    }

    fn visit_u64<E>(self, value: u64) -> Result<JsonValue, E> {
        Ok(JsonValue::from(value))
    }

    fn visit_f64<E>(self, value: f64) -> Result<JsonValue, E> {
        Ok(JsonValue::from(value))
    }

    fn visit_str<E>(self, value: &str) -> Result<JsonValue, E> {
        Ok(JsonValue::String(value.to_owned()))
    }

    fn visit_string<E>(self, value: String) -> Result<JsonValue, E> {
        Ok(JsonValue::String(value))
    }

    fn visit_unit<E>(self) -> Result<JsonValue, E> {
        Ok(JsonValue::Null)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<JsonValue, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = seq.next_element_seed(Strict)? {
            items.push(item);
        }
        Ok(JsonValue::Array(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<JsonValue, A::Error> {
        let mut fields = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if fields.contains_key(&key) {
                return Err(serde::de::Error::custom(format!("duplicate field `{key}`")));
            }
            let value = map.next_value_seed(Strict)?;
            fields.insert(key, value);
        }
        Ok(JsonValue::Object(fields))
    }
}
