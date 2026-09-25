//! Values as the store keeps them until it keeps this encoding: Convex JSON text, whose tagged
//! objects carry what JSON cannot (`$integer`, `$float`, `$bytes`, `$commitTs`).

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use serde_json::{Map, Number, Value as Json};

use crate::{Failure, Value};

#[cold]
#[inline(never)]
fn invalid(what: &str) -> Failure {
    Failure(format!("stored value is not Convex JSON: {what}"))
}

fn eight(text: &str) -> Result<[u8; 8], Failure> {
    STANDARD
        .decode(text)
        .ok()
        .and_then(|bytes| <[u8; 8]>::try_from(bytes).ok())
        .ok_or_else(|| invalid("a tagged number is not eight base64 bytes"))
}

/// The value Convex JSON text encodes.
pub(crate) fn value(text: &str) -> Result<Value, Failure> {
    let json: Json = serde_json::from_str(text).map_err(|_| invalid("not JSON"))?;
    convert(json, true)
}

/// A value the store holds as settled, which no pending commit timestamp may be left in.
pub(crate) fn stored(text: &str) -> Result<Value, Failure> {
    let json: Json = serde_json::from_str(text).map_err(|_| invalid("not JSON"))?;
    convert(json, false)
}

/// The settled value `json` holds.
pub(crate) fn from_json(json: Json) -> Result<Value, Failure> {
    convert(json, false)
}

fn convert(json: Json, pending: bool) -> Result<Value, Failure> {
    Ok(match json {
        Json::Null => Value::Null,
        Json::Bool(value) => Value::Boolean(value),
        Json::Number(number) => Value::Float64(number.as_f64().ok_or_else(|| invalid("a number"))?),
        Json::String(text) => Value::String(text),
        Json::Array(items) => Value::Array(
            items
                .into_iter()
                .map(|item| convert(item, pending))
                .collect::<Result<_, _>>()?,
        ),
        Json::Object(fields) => object(fields, pending)?,
    })
}

fn object(fields: Map<String, Json>, pending: bool) -> Result<Value, Failure> {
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
            .map(|(key, field)| Ok((key, convert(field, pending)?)))
            .collect::<Result<_, Failure>>()?,
    ))
}

/// The Convex JSON text of `value`.
pub(crate) fn text(value: &Value) -> String {
    to_json(value).to_string()
}

pub(crate) fn to_json(value: &Value) -> Json {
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
        Value::Array(items) => Json::Array(items.iter().map(to_json).collect()),
        Value::Object(fields) => Json::Object(
            fields
                .iter()
                .map(|(key, field)| (key.clone(), to_json(field)))
                .collect(),
        ),
        Value::CommitTs => {
            let mut fields = Map::new();
            fields.insert("$commitTs".to_owned(), Json::Null);
            Json::Object(fields)
        }
    }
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
