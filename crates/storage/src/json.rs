//! The one codec between the binary [`Value`] the store keeps and Convex JSON, whose tagged objects
//! carry what JSON cannot (`$integer`, `$float`, `$bytes`, `$commitTs`), and the one JSON reader
//! and writer: only the Convex sync protocol's frames speak JSON by contract. A value is read
//! from its text and written to it directly, never through a JSON tree, and written exactly as
//! `serde_json` writes the tree it would make, byte for byte.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use serde::de::{self, DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};
pub use serde_json::value::RawValue as Raw;
use serde_json::Number;
pub use serde_json::Value as Json;
use value::Value;

use crate::StorageError;

#[cold]
#[inline(never)]
fn invalid(what: &str) -> StorageError {
    StorageError::Decode {
        expected: "Convex JSON",
        index: 0,
        got: what.to_owned(),
    }
}

fn eight(text: &str) -> Result<[u8; 8], &'static str> {
    STANDARD
        .decode(text)
        .ok()
        .and_then(|bytes| <[u8; 8]>::try_from(bytes).ok())
        .ok_or("a tagged number is not eight base64 bytes")
}

/// The JSON `text` spells, its Convex JSON tags left as they are: a small field of a sync frame's
/// envelope.
pub fn read(text: &str) -> Result<Json, StorageError> {
    serde_json::from_str(text).map_err(|_| invalid("not JSON"))
}

/// The fields of the JSON object `text` spells, each the text of its value: an envelope read
/// field by field, each value parsed only as what it is.
pub fn object(text: &str) -> Result<BTreeMap<String, &Raw>, StorageError> {
    serde_json::from_str(text).map_err(|_| invalid("not a JSON object"))
}

/// The items of the JSON array `text` spells, each the text of its value.
pub fn array(text: &str) -> Result<Vec<&Raw>, StorageError> {
    serde_json::from_str(text).map_err(|_| invalid("not a JSON array"))
}

/// The settled value the Convex JSON `text` spells, read straight into a [`Value`].
pub fn value(text: &str) -> Result<Value, StorageError> {
    let mut reader = serde_json::Deserializer::from_str(text);
    let value = Seed { depth: 0 }
        .deserialize(&mut reader)
        .map_err(|error| invalid(&error.to_string()))?;
    reader.end().map_err(|_| invalid("JSON past the value"))?;
    Ok(value)
}

/// Reads one value as the `depth`th container down: past [`value::MAX_DEPTH`] the store could
/// write it but never read it back, so it is refused here.
#[derive(Clone, Copy)]
struct Seed {
    depth: usize,
}

impl Seed {
    fn nested<E: de::Error>(self) -> Result<Self, E> {
        if self.depth >= value::MAX_DEPTH {
            return Err(E::custom("a value nests past the depth limit"));
        }
        Ok(Self {
            depth: self.depth + 1,
        })
    }

    /// An object of one tagged field is the value its tag spells; any other is an object.
    fn object(fields: ::value::Object) -> Result<Value, &'static str> {
        if fields.len() == 1 {
            if let Some((key, tagged)) = fields.iter().next() {
                match (key, tagged) {
                    ("$integer", Value::String(text)) => {
                        return Ok(Value::Int64(i64::from_le_bytes(eight(text)?)));
                    }
                    ("$float", Value::String(text)) => {
                        return Ok(Value::Float64(f64::from_le_bytes(eight(text)?)));
                    }
                    ("$bytes", Value::String(text)) => {
                        return STANDARD
                            .decode(text)
                            .map(Value::Bytes)
                            .map_err(|_| "bytes are not base64");
                    }
                    ("$commitTs", Value::Null) => {
                        return Err("a settled value holds a pending commit timestamp");
                    }
                    _ => {}
                }
            }
        }
        Ok(Value::Object(fields))
    }
}

impl<'de> DeserializeSeed<'de> for Seed {
    type Value = Value;

    fn deserialize<D: Deserializer<'de>>(self, reader: D) -> Result<Value, D::Error> {
        reader.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Seed {
    type Value = Value;

    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("Convex JSON")
    }

    fn visit_unit<E: de::Error>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_bool<E: de::Error>(self, value: bool) -> Result<Value, E> {
        Ok(Value::Boolean(value))
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "a JSON number is a double, as Number::as_f64 reads it"
    )]
    fn visit_i64<E: de::Error>(self, value: i64) -> Result<Value, E> {
        Ok(Value::Float64(value as f64))
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "a JSON number is a double, as Number::as_f64 reads it"
    )]
    fn visit_u64<E: de::Error>(self, value: u64) -> Result<Value, E> {
        Ok(Value::Float64(value as f64))
    }

    fn visit_f64<E: de::Error>(self, value: f64) -> Result<Value, E> {
        Ok(Value::Float64(value))
    }

    fn visit_str<E: de::Error>(self, text: &str) -> Result<Value, E> {
        Ok(Value::String(text.to_owned()))
    }

    fn visit_string<E: de::Error>(self, text: String) -> Result<Value, E> {
        Ok(Value::String(text))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<Value, A::Error> {
        let nested = self.nested()?;
        let mut out = Vec::with_capacity(items.size_hint().unwrap_or(0));
        while let Some(item) = items.next_element_seed(nested)? {
            out.push(item);
        }
        Ok(Value::Array(out))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut entries: A) -> Result<Value, A::Error> {
        let nested = self.nested()?;
        let mut fields = Vec::with_capacity(entries.size_hint().unwrap_or(0));
        while let Some(key) = entries.next_key::<String>()? {
            let field = entries.next_value_seed(nested)?;
            fields.push((key, field));
        }
        Self::object(fields.into_iter().collect()).map_err(de::Error::custom)
    }
}

/// The length of `value`'s Convex JSON, as [`write`] writes it.
#[must_use]
pub fn size(value: &Value) -> usize {
    match value {
        Value::Null | Value::Boolean(true) => 4,
        Value::Boolean(false) => 5,
        Value::Int64(_) => tagged_size("$integer", 8),
        Value::Float64(value) => float_size(*value),
        Value::String(text) => quoted(text),
        Value::Bytes(bytes) => tagged_size("$bytes", bytes.len()),
        Value::Array(items) => {
            2 + items.len().saturating_sub(1) + items.iter().map(size).sum::<usize>()
        }
        Value::Object(fields) => {
            2 + fields.len().saturating_sub(1)
                + fields
                    .iter()
                    .map(|(key, field)| quoted(key) + 1 + size(field))
                    .sum::<usize>()
        }
        Value::CommitTs => 2 + quoted("$commitTs") + 1 + 4,
    }
}

/// Appends the Convex JSON of `value` to `out`.
pub fn write(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Boolean(true) => out.push_str("true"),
        Value::Boolean(false) => out.push_str("false"),
        Value::Int64(value) => tagged(out, "$integer", &value.to_le_bytes()),
        Value::Float64(value) => match number(*value) {
            Some(number) => {
                write!(out, "{number}").unwrap_or_default();
            }
            None => tagged(out, "$float", &value.to_le_bytes()),
        },
        Value::String(text) => string(out, text),
        Value::Bytes(bytes) => tagged(out, "$bytes", bytes),
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write(item, out);
            }
            out.push(']');
        }
        Value::Object(fields) => {
            out.push('{');
            for (index, (key, field)) in fields.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                string(out, key);
                out.push(':');
                write(field, out);
            }
            out.push('}');
        }
        Value::CommitTs => out.push_str(r#"{"$commitTs":null}"#),
    }
}

/// Appends `text` as a JSON string, as [`write`] writes a string value.
pub fn write_text(text: &str, out: &mut String) {
    string(out, text);
}

/// The length of `text` as a JSON string, as [`write_text`] writes it.
#[must_use]
pub fn text_size(text: &str) -> usize {
    quoted(text)
}

/// Appends `bytes` as Convex JSON, as [`write`] writes a bytes value.
pub fn write_bytes(bytes: &[u8], out: &mut String) {
    tagged(out, "$bytes", bytes);
}

/// The length of `len` bytes as Convex JSON, as [`write_bytes`] writes them.
#[must_use]
pub fn bytes_size(len: usize) -> usize {
    tagged_size("$bytes", len)
}

/// `{"<tag>":"<base64 of bytes>"}`.
fn tagged(out: &mut String, tag: &str, bytes: &[u8]) {
    out.push('{');
    string(out, tag);
    out.push_str(":\"");
    STANDARD.encode_string(bytes, out);
    out.push_str("\"}");
}

/// A JSON string literal, escaped as `serde_json` escapes it.
fn string(out: &mut String, text: &str) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    out.push('"');
    let mut start = 0;
    for (at, byte) in text.bytes().enumerate() {
        let escape = match byte {
            b'"' => "\\\"",
            b'\\' => "\\\\",
            b'\n' => "\\n",
            b'\r' => "\\r",
            b'\t' => "\\t",
            0x08 => "\\b",
            0x0c => "\\f",
            0..0x20 => "",
            _ => continue,
        };
        out.push_str(&text[start..at]);
        if escape.is_empty() {
            out.push_str("\\u00");
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 0xf)]));
        } else {
            out.push_str(escape);
        }
        start = at + 1;
    }
    out.push_str(&text[start..]);
    out.push('"');
}

/// The length of a double as [`text`] writes it: a JSON number, or `{"$float":…}` where JSON
/// has none.
pub(crate) fn float_size(value: f64) -> usize {
    number(value).map_or_else(
        || tagged_size("$float", 8),
        |number| {
            let mut counter = Counter(0);
            if write!(counter, "{number}").is_ok() {
                counter.0
            } else {
                0
            }
        },
    )
}

struct Counter(usize);

impl std::fmt::Write for Counter {
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        self.0 += text.len();
        Ok(())
    }
}

/// `{"<tag>":"<base64 of len bytes>"}`.
fn tagged_size(tag: &str, len: usize) -> usize {
    2 + quoted(tag) + 1 + len.div_ceil(3) * 4 + 2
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

/// A float as JSON writes it, an integral one without a fraction as JavaScript does; `None` for
/// what JSON has no number for.
fn number(value: f64) -> Option<Number> {
    const SAFE: f64 = 9_007_199_254_740_991.0;
    if value == 0.0 && value.is_sign_negative() {
        return None;
    }
    if value.fract() == 0.0 && value.abs() <= SAFE {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "an integral float within 2^53"
        )]
        return Some(Number::from(value as i64));
    }
    Number::from_f64(value)
}
