//! The one codec between the binary [`Value`] the store keeps and Convex JSON, whose tagged objects
//! carry what JSON cannot (`$integer`, `$float`, `$bytes`, `$commitTs`), and the one JSON reader
//! and writer: only the Convex sync protocol's frames speak JSON by contract.

use std::fmt::Write as _;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use serde_json::Number;
pub use serde_json::{Map, Value as Json};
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

fn eight(text: &str) -> Result<[u8; 8], StorageError> {
    STANDARD
        .decode(text)
        .ok()
        .and_then(|bytes| <[u8; 8]>::try_from(bytes).ok())
        .ok_or_else(|| invalid("a tagged number is not eight base64 bytes"))
}

/// The JSON `text` spells, its Convex JSON tags left as they are: a sync frame's envelope.
pub fn read(text: &str) -> Result<Json, StorageError> {
    serde_json::from_str(text).map_err(|_| invalid("not JSON"))
}

/// The settled value Convex JSON text encodes; a pending commit timestamp is refused.
pub fn parse(text: &str) -> Result<Value, StorageError> {
    decode(serde_json::from_str(text).map_err(|_| invalid("not JSON"))?)
}

/// The value Convex JSON text encodes, which may hold a pending commit timestamp.
pub fn parse_pending(text: &str) -> Result<Value, StorageError> {
    convert(
        serde_json::from_str(text).map_err(|_| invalid("not JSON"))?,
        true,
    )
}

/// The settled value `json` holds.
pub fn decode(json: Json) -> Result<Value, StorageError> {
    convert(json, false)
}

/// The value `json` holds, which may hold a pending commit timestamp.
pub fn decode_pending(json: Json) -> Result<Value, StorageError> {
    convert(json, true)
}

fn convert(json: Json, pending: bool) -> Result<Value, StorageError> {
    nested(json, pending, 0)
}

/// The value `json` spells as the `depth`th container down: past [`value::MAX_DEPTH`] the store
/// could write it but never read it back, so it is refused here.
fn nested(json: Json, pending: bool, depth: usize) -> Result<Value, StorageError> {
    Ok(match json {
        Json::Null => Value::Null,
        Json::Bool(value) => Value::Boolean(value),
        Json::Number(number) => Value::Float64(number.as_f64().ok_or_else(|| invalid("a number"))?),
        Json::String(text) => Value::String(text),
        Json::Array(_) | Json::Object(_) if depth >= value::MAX_DEPTH => {
            return Err(invalid("a value nests past the depth limit"));
        }
        Json::Array(items) => Value::Array(
            items
                .into_iter()
                .map(|item| nested(item, pending, depth + 1))
                .collect::<Result<_, _>>()?,
        ),
        Json::Object(fields) => object(fields, pending, depth)?,
    })
}

fn object(fields: Map<String, Json>, pending: bool, depth: usize) -> Result<Value, StorageError> {
    if fields.len() == 1 {
        if let Some((key, tagged)) = fields.iter().next() {
            match (key.as_str(), tagged) {
                ("$integer", Json::String(text)) => {
                    return Ok(Value::Int64(i64::from_le_bytes(eight(text)?)));
                }
                ("$float", Json::String(text)) => {
                    return Ok(Value::Float64(f64::from_le_bytes(eight(text)?)));
                }
                ("$bytes", Json::String(text)) => {
                    return STANDARD
                        .decode(text)
                        .map(Value::Bytes)
                        .map_err(|_| invalid("bytes are not base64"));
                }
                ("$commitTs", Json::Null) if pending => return Ok(Value::CommitTs),
                ("$commitTs", Json::Null) => {
                    return Err(invalid("a settled value holds a pending commit timestamp"));
                }
                _ => {}
            }
        }
    }
    Ok(Value::Object(
        fields
            .into_iter()
            .map(|(key, field)| Ok((key, nested(field, pending, depth + 1)?)))
            .collect::<Result<_, StorageError>>()?,
    ))
}

/// The Convex JSON text of `value`.
#[must_use]
pub fn text(value: &Value) -> String {
    encode(value).to_string()
}

/// The Convex JSON of `value`.
#[must_use]
pub fn encode(value: &Value) -> Json {
    match value {
        Value::Null => Json::Null,
        Value::Boolean(value) => Json::Bool(*value),
        Value::Int64(value) => tagged("$integer", STANDARD.encode(value.to_le_bytes())),
        Value::Float64(value) => number(*value).map_or_else(
            || tagged("$float", STANDARD.encode(value.to_le_bytes())),
            Json::Number,
        ),
        Value::String(text) => Json::String(text.clone()),
        Value::Bytes(bytes) => tagged("$bytes", STANDARD.encode(bytes)),
        Value::Array(items) => Json::Array(items.iter().map(encode).collect()),
        Value::Object(fields) => Json::Object(
            fields
                .iter()
                .map(|(key, field)| (key.clone(), encode(field)))
                .collect(),
        ),
        Value::CommitTs => {
            let mut fields = Map::new();
            fields.insert("$commitTs".to_owned(), Json::Null);
            Json::Object(fields)
        }
    }
}

/// The length of [`text`] of `value`, counted without writing it.
#[must_use]
pub fn size(value: &Value) -> usize {
    let mut bytes = 0;
    let mut stack = vec![value];
    while let Some(next) = stack.pop() {
        bytes += match next {
            Value::Null | Value::Boolean(true) => 4,
            Value::Boolean(false) => 5,
            Value::Int64(_) => tagged_size("$integer", 8),
            Value::Float64(value) => float_size(*value),
            Value::String(text) => quoted(text),
            Value::Bytes(bytes) => tagged_size("$bytes", bytes.len()),
            Value::Array(items) => {
                stack.extend(items);
                2 + items.len().saturating_sub(1)
            }
            Value::Object(fields) => {
                stack.extend(fields.values());
                2 + fields.len().saturating_sub(1)
                    + fields.keys().map(|key| quoted(key) + 1).sum::<usize>()
            }
            Value::CommitTs => 2 + quoted("$commitTs") + 1 + 4,
        };
    }
    bytes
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

fn tagged(tag: &str, text: String) -> Json {
    let mut fields = Map::new();
    fields.insert(tag.to_owned(), Json::String(text));
    Json::Object(fields)
}
