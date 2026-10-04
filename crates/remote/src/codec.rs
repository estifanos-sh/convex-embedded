use base64::Engine as _;
use serde::{de::Error as _, Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value as JsonValue;
use sha2::{Digest, Sha256};
use std::io::{self, Write};

use crate::{sync::Value, ConvexArgs, RemoteError, RemoteResult};

/// A wire number: JSON and JavaScript carry every number as a double.
pub struct Number;

impl Number {
    /// The integer an `f64` holds exactly, or `None`: a fraction or a magnitude past `i64` is
    /// not an integer at all.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the value is finite, integral, and inside i64's range on the line above"
    )]
    #[must_use]
    pub fn decode(value: f64) -> Option<i64> {
        const LIMIT: f64 = 9_223_372_036_854_775_808.0;
        (value.fract() == 0.0 && (-LIMIT..LIMIT).contains(&value)).then_some(value as i64)
    }

    /// A count as the double the wire carries; every count here is far below 2^53.
    #[expect(
        clippy::cast_precision_loss,
        reason = "ordinals, epochs, byte sizes, and milliseconds all sit far below 2^53"
    )]
    #[must_use]
    pub fn encode(value: i64) -> f64 {
        value as f64
    }
}

/// A typed response read back from the Convex value the deployment returned.
pub(crate) fn decode<T: serde::de::DeserializeOwned>(value: Value) -> RemoteResult<T> {
    serde_json::from_value(JsonValue::from(value))
        .map_err(|error| RemoteError::Protocol(error.to_string()))
}

/// A typed request as the Convex arguments it is sent with.
pub(crate) fn args(request: &impl Serialize) -> RemoteResult<ConvexArgs> {
    let json = serde_json::to_value(request)
        .map_err(|error| RemoteError::Protocol(format!("request could not be encoded: {error}")))?;
    object(json)
}

pub(crate) fn object(json: JsonValue) -> RemoteResult<ConvexArgs> {
    match Value::try_from(json) {
        Ok(Value::Object(fields)) => Ok(fields),
        Ok(_) => Err(RemoteError::protocol("request must be an object")),
        Err(error) => Err(RemoteError::Protocol(format!(
            "not a Convex value: {error}"
        ))),
    }
}

/// Convex bytes as JSON carries them: `{ "$bytes": base64 }`.
pub(crate) struct Bytes;

impl Bytes {
    pub(crate) fn decode<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Marker {
            #[serde(rename = "$bytes")]
            bytes: String,
        }
        let Marker { bytes } = Marker::deserialize(deserializer)?;
        base64::engine::general_purpose::STANDARD
            .decode(bytes)
            .map_err(D::Error::custom)
    }

    /// An optional bytes field, absent or `null` when the wire omits it.
    pub(crate) fn optional<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Vec<u8>>, D::Error> {
        #[derive(Deserialize)]
        struct Present(#[serde(deserialize_with = "Bytes::decode")] Vec<u8>);
        Ok(Option::<Present>::deserialize(deserializer)?.map(|Present(bytes)| bytes))
    }

    pub(crate) fn encode<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        JsonValue::from(Value::Bytes(bytes.to_vec())).serialize(serializer)
    }
}

/// An integral wire number: a double with no fraction, or a Convex `Int64` marker.
pub(crate) struct Integral;

impl Integral {
    pub(crate) fn decode<'de, D: Deserializer<'de>>(deserializer: D) -> Result<i64, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Wire {
            Number(f64),
            Int64 {
                #[serde(rename = "$integer")]
                integer: String,
            },
        }
        match Wire::deserialize(deserializer)? {
            Wire::Number(value) => Number::decode(value)
                .ok_or_else(|| D::Error::custom(format!("{value} is not an integer"))),
            Wire::Int64 { integer } => {
                match Value::try_from(serde_json::json!({ "$integer": integer })) {
                    Ok(Value::Int64(value)) => Ok(value),
                    _ => Err(D::Error::custom("invalid Int64 marker")),
                }
            }
        }
    }
}

/// A nonnegative ordinal or byte length on the wire.
pub(crate) struct Index;

impl Index {
    pub(crate) fn decode<'de, D: Deserializer<'de>>(deserializer: D) -> Result<usize, D::Error> {
        usize::try_from(Integral::decode(deserializer)?)
            .map_err(|_| D::Error::custom("ordinal must be nonnegative"))
    }
}

/// A replica sequence, sent as a Convex `Int64` rather than a double.
pub(crate) struct Seq(pub(crate) i64);

impl Serialize for Seq {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        JsonValue::from(Value::Int64(self.0)).serialize(serializer)
    }
}

/// A value the wire may omit but never spell as `null`.
pub(crate) struct Present;

impl Present {
    pub(crate) fn decode<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
    where
        D: Deserializer<'de>,
        T: Deserialize<'de>,
    {
        T::deserialize(deserializer).map(Some)
    }
}

/// A cursor on the wire: absent, `null`, or a nonempty string, never `""`.
pub(crate) struct Cursor;

impl Cursor {
    pub(crate) fn decode<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<String>, D::Error> {
        match Option::<String>::deserialize(deserializer)? {
            Some(cursor) if cursor.is_empty() => Err(D::Error::custom("cursor is empty")),
            cursor => Ok(cursor),
        }
    }
}

/// A required wire identity: a string that is not empty.
pub(crate) struct Text;

impl Text {
    pub(crate) fn decode<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
        let value = String::deserialize(deserializer)?;
        if value.is_empty() {
            return Err(D::Error::custom("identity is empty"));
        }
        Ok(value)
    }
}

/// A field-epoch actor identity: 32 lowercase hex digits, nonzero.
pub(crate) struct ActorId;

impl ActorId {
    pub(crate) fn decode<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
        let value = String::deserialize(deserializer)?;
        (value.len() == 32 && lowercase_hex(&value) && value.bytes().any(|byte| byte != b'0'))
            .then_some(value)
            .ok_or_else(|| D::Error::custom("actorId must be a nonzero lowercase 32-hex actor"))
    }
}

/// A lowercase hex SHA-256 digest as the wire carries it.
pub(crate) struct Sha256Hex;

impl Sha256Hex {
    pub(crate) fn decode<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
        let value = String::deserialize(deserializer)?;
        (value.len() == 64 && lowercase_hex(&value))
            .then_some(value)
            .ok_or_else(|| D::Error::custom("hash must be a lowercase hex SHA-256"))
    }
}

fn lowercase_hex(value: &str) -> bool {
    value
        .bytes()
        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// The hex SHA-256 of a JSON value's canonical text: what `canonicalJson` in
/// `packages/embedded/src/lib/hash.ts` hashes for the same value.
pub(crate) fn sha256_value(value: &JsonValue) -> RemoteResult<String> {
    let mut text = String::new();
    canonical_text(value, &mut text)?;
    Ok(sha256_hex(text.as_bytes()))
}

/// One spelling of a JSON value both languages write: object keys in code-point order (the
/// byte order of their UTF-8), every number as ECMAScript's `Number.prototype.toString` prints
/// it, and strings escaped as `JSON.stringify` escapes them.
pub fn canonical_text(value: &JsonValue, out: &mut String) -> RemoteResult<()> {
    match value {
        JsonValue::Array(values) => {
            out.push('[');
            for (at, each) in values.iter().enumerate() {
                if at > 0 {
                    out.push(',');
                }
                canonical_text(each, out)?;
            }
            out.push(']');
        }
        JsonValue::Object(fields) => {
            let mut keys = fields.keys().collect::<Vec<_>>();
            keys.sort();
            out.push('{');
            for (at, key) in keys.into_iter().enumerate() {
                if at > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(key).map_err(|error| {
                    RemoteError::Protocol(format!("hash JSON encode failed: {error}"))
                })?);
                out.push(':');
                canonical_text(&fields[key], out)?;
            }
            out.push('}');
        }
        JsonValue::Number(number) => {
            let value = number.as_f64().ok_or_else(|| {
                RemoteError::protocol("a hashed JSON number is not a finite double")
            })?;
            out.push_str(&ecma_number(value)?);
        }
        scalar => {
            out.push_str(&serde_json::to_string(scalar).map_err(|error| {
                RemoteError::Protocol(format!("hash JSON encode failed: {error}"))
            })?);
        }
    }
    Ok(())
}

/// A finite double as ECMAScript's `Number.prototype.toString` prints it (ECMA-262
/// `Number::toString`): the shortest digits that round-trip, positional between 1e-7 and 1e21
/// and exponential outside, with `-0` as `0`.
pub fn ecma_number(value: f64) -> RemoteResult<String> {
    if !value.is_finite() {
        return Err(RemoteError::protocol("a hashed JSON number is not finite"));
    }
    if value == 0.0 {
        return Ok("0".to_owned());
    }
    let sign = if value < 0.0 { "-" } else { "" };
    // `{:e}` writes the shortest round-tripping digits as `d[.ddd]e±x`.
    let scientific = format!("{:e}", value.abs());
    let (mantissa, exponent) = scientific
        .split_once('e')
        .ok_or_else(|| RemoteError::protocol("a double printed without an exponent"))?;
    let exponent: i64 = exponent
        .parse()
        .map_err(|_| RemoteError::protocol("a double printed a malformed exponent"))?;
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let digits = digits.trim_end_matches('0');
    let digits = if digits.is_empty() { "0" } else { digits };
    let count = i64::try_from(digits.len()).unwrap_or(i64::MAX);
    let point = exponent + 1;
    let text = if count <= point && point <= 21 {
        format!(
            "{digits}{}",
            "0".repeat(usize::try_from(point - count).unwrap_or(0))
        )
    } else if 0 < point && point <= 21 {
        let split = usize::try_from(point).unwrap_or(0);
        format!("{}.{}", &digits[..split], &digits[split..])
    } else if -6 < point && point <= 0 {
        format!(
            "0.{}{digits}",
            "0".repeat(usize::try_from(-point).unwrap_or(0))
        )
    } else {
        let shown = point - 1;
        let direction = if shown < 0 { "-" } else { "+" };
        let (first, rest) = digits.split_at(1);
        if rest.is_empty() {
            format!("{first}e{direction}{}", shown.abs())
        } else {
            format!("{first}.{rest}e{direction}{}", shown.abs())
        }
    };
    Ok(format!("{sign}{text}"))
}

pub(crate) fn sha256_serializable(value: &impl Serialize, domain: &[u8]) -> RemoteResult<String> {
    struct DigestWriter(Sha256);

    impl Write for DigestWriter {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.update(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    let mut writer = DigestWriter(Sha256::new());
    writer.0.update(domain);
    serde_json::to_writer(&mut writer, value)
        .map_err(|error| RemoteError::Protocol(format!("hash JSON encode failed: {error}")))?;
    Ok(hex(&writer.0.finalize()))
}

pub(crate) fn canonical_json(value: &JsonValue) -> JsonValue {
    match value {
        JsonValue::Array(values) => JsonValue::Array(values.iter().map(canonical_json).collect()),
        JsonValue::Object(fields) => {
            let mut keys = fields.keys().collect::<Vec<_>>();
            keys.sort();
            keys.into_iter()
                .map(|key| (key.clone(), canonical_json(&fields[key])))
                .collect()
        }
        scalar => scalar.clone(),
    }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_integral_number_is_exactly_an_exact_integer() {
        assert_eq!(
            Integral::decode(JsonValue::from(Value::Int64(-7))).unwrap(),
            -7
        );
        assert_eq!(Integral::decode(serde_json::json!(42.0)).unwrap(), 42);
        for (value, why) in [
            (1.5_f64, "a fractional float is not an integer"),
            (1e300, "a magnitude above i64::MAX would saturate"),
            (-1e300, "a magnitude below i64::MIN would saturate"),
        ] {
            assert!(Integral::decode(serde_json::json!(value)).is_err(), "{why}");
        }
        assert!(Integral::decode(JsonValue::String("7".to_owned())).is_err());
    }

    #[test]
    fn bytes_round_trip_the_convex_marker_and_refuse_bad_base64() {
        assert_eq!(
            Bytes::decode(serde_json::json!({ "$bytes": "AQID" })).unwrap(),
            vec![1, 2, 3]
        );
        assert!(Bytes::decode(serde_json::json!({ "$bytes": "not base64!" })).is_err());
        assert!(Bytes::decode(serde_json::json!([1, 2, 3])).is_err());
    }

    #[test]
    fn hex_pads_every_byte_to_two_digits() {
        assert_eq!(hex(&[0x00, 0x0f, 0xa5, 0xff]), "000fa5ff");
        assert_eq!(hex(&[]), "");
    }
}
