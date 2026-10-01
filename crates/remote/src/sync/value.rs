use std::{cmp::Ordering, collections::BTreeMap, num::FpCategory};

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{Map, Number, Value as JsonValue};

use crate::{RemoteError, RemoteResult};

/// The single keys that make a JSON object one Convex scalar rather than an object.
const MARKERS: [&str; 5] = ["$bytes", "$integer", "$float", "$set", "$map"];

/// A Convex value, as function arguments and results carry it.
#[derive(Clone, Debug)]
pub enum Value {
    Null,
    Int64(i64),
    Float64(f64),
    Boolean(bool),
    String(String),
    Bytes(Vec<u8>),
    Array(Vec<Value>),
    Object(BTreeMap<String, Value>),
}

/// Floats compare by their total order, so a value equals itself even when it holds a NaN.
impl PartialEq for Value {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Null, Self::Null) => true,
            (Self::Int64(a), Self::Int64(b)) => a == b,
            (Self::Float64(a), Self::Float64(b)) => a.total_cmp(b) == Ordering::Equal,
            (Self::Boolean(a), Self::Boolean(b)) => a == b,
            (Self::String(a), Self::String(b)) => a == b,
            (Self::Bytes(a), Self::Bytes(b)) => a == b,
            (Self::Array(a), Self::Array(b)) => a == b,
            (Self::Object(a), Self::Object(b)) => a == b,
            _ => false,
        }
    }
}

impl Eq for Value {}

impl Value {
    /// The eight little-endian bytes the `$integer` and `$float` markers carry, base64-encoded.
    fn eight(bytes: [u8; 8]) -> String {
        STANDARD.encode(bytes)
    }

    fn tag(key: &str, text: String) -> JsonValue {
        let mut map = Map::with_capacity(1);
        map.insert(key.to_owned(), JsonValue::String(text));
        JsonValue::Object(map)
    }

    fn uneight(value: JsonValue) -> RemoteResult<[u8; 8]> {
        let JsonValue::String(text) = value else {
            return Err(RemoteError::protocol("a Convex marker must hold a string"));
        };
        STANDARD
            .decode(text)
            .ok()
            .and_then(|bytes| <[u8; 8]>::try_from(bytes).ok())
            .ok_or_else(|| RemoteError::protocol("a Convex number marker must hold eight bytes"))
    }

    /// A float JSON cannot spell as a number: a NaN, an infinity, or negative zero.
    fn special(value: f64) -> bool {
        value.total_cmp(&-0.0) == Ordering::Equal
            || matches!(value.classify(), FpCategory::Infinite | FpCategory::Nan)
    }

    fn untag(key: &str, value: JsonValue) -> RemoteResult<Self> {
        Ok(match key {
            "$bytes" => {
                let JsonValue::String(text) = value else {
                    return Err(RemoteError::protocol("$bytes must hold a string"));
                };
                Self::Bytes(
                    STANDARD
                        .decode(text)
                        .map_err(|_| RemoteError::protocol("$bytes is not base64"))?,
                )
            }
            "$integer" => Self::Int64(i64::from_le_bytes(Self::uneight(value)?)),
            "$float" => {
                let float = f64::from_le_bytes(Self::uneight(value)?);
                if !Self::special(float) {
                    return Err(RemoteError::protocol(
                        "a finite nonzero Float64 must be encoded as a number",
                    ));
                }
                Self::Float64(float)
            }
            _ => {
                return Err(RemoteError::protocol(
                    "Set and Map are no longer Convex types",
                ))
            }
        })
    }

    fn object(map: Map<String, JsonValue>, depth: usize) -> RemoteResult<Self> {
        let marker = map.len() == 1 && map.keys().all(|key| MARKERS.contains(&key.as_str()));
        let mut fields = BTreeMap::new();
        for (key, value) in map {
            if marker {
                return Self::untag(&key, value);
            }
            let value = Self::nested(value, depth + 1)?;
            fields.insert(key, value);
        }
        Ok(Self::Object(fields))
    }

    /// The value `value` spells as the `depth`th container down, refused past the depth the store
    /// can read back.
    fn nested(value: JsonValue, depth: usize) -> RemoteResult<Self> {
        Ok(match value {
            JsonValue::Null => Self::Null,
            JsonValue::Bool(b) => Self::Boolean(b),
            JsonValue::Number(n) => Self::Float64(
                n.as_f64()
                    .ok_or_else(|| RemoteError::protocol("a JSON number is not a double"))?,
            ),
            JsonValue::String(s) => Self::String(s),
            JsonValue::Array(_) | JsonValue::Object(_) if depth >= ::value::MAX_DEPTH => {
                return Err(RemoteError::protocol("a value nests past the depth limit"));
            }
            JsonValue::Array(values) => Self::Array(
                values
                    .into_iter()
                    .map(|value| Self::nested(value, depth + 1))
                    .collect::<RemoteResult<_>>()?,
            ),
            JsonValue::Object(map) => Self::object(map, depth)?,
        })
    }
}

impl From<Value> for JsonValue {
    fn from(value: Value) -> Self {
        match value {
            Value::Null => Self::Null,
            Value::Int64(n) => Value::tag("$integer", Value::eight(n.to_le_bytes())),
            Value::Float64(n) => match Number::from_f64(n).filter(|_| !Value::special(n)) {
                Some(number) => Self::Number(number),
                None => Value::tag("$float", Value::eight(n.to_le_bytes())),
            },
            Value::Boolean(b) => Self::Bool(b),
            Value::String(s) => Self::String(s),
            Value::Bytes(b) => Value::tag("$bytes", STANDARD.encode(b)),
            Value::Array(values) => Self::Array(values.into_iter().map(Self::from).collect()),
            Value::Object(fields) => Self::Object(
                fields
                    .into_iter()
                    .map(|(key, value)| (key, Self::from(value)))
                    .collect(),
            ),
        }
    }
}

impl TryFrom<JsonValue> for Value {
    type Error = RemoteError;

    fn try_from(value: JsonValue) -> RemoteResult<Self> {
        Self::nested(value, 0)
    }
}

/// A function's application error: a message and the data the function threw.
#[derive(Clone, PartialEq, Eq)]
pub struct ConvexError {
    pub message: String,
    pub data: Value,
}

impl std::fmt::Debug for ConvexError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:#?}", self.message)
    }
}
