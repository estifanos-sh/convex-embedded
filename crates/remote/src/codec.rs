use convex::Value;
use sha2::{Digest, Sha256};

use crate::{RemoteError, RemoteResult};

pub(crate) fn expect_string(value: &Value, field: &'static str) -> RemoteResult<String> {
    match value {
        Value::String(text) => Ok(text.clone()),
        other => Err(RemoteError::Protocol(format!(
            "{field} must be a string, got {other:?}"
        ))),
    }
}

pub(crate) fn expect_integral_number(value: &Value, field: &'static str) -> RemoteResult<i64> {
    match value {
        Value::Int64(value) => Ok(*value),
        Value::Float64(value)
            if value.is_finite()
                && value.fract() == 0.0
                && *value >= i64::MIN as f64
                && *value <= i64::MAX as f64 =>
        {
            Ok(*value as i64)
        }
        other => Err(RemoteError::Protocol(format!(
            "{field} must be an integral number, got {other:?}"
        ))),
    }
}

pub(crate) fn row_json_string(
    fields: &Value,
    server_doc_id: String,
    creation_time: Option<&Value>,
) -> RemoteResult<String> {
    let serde_json::Value::Object(mut json) = serde_json::Value::from(fields.clone()) else {
        return Err(RemoteError::Protocol(format!(
            "projection fields must be an object, got {fields:?}"
        )));
    };
    json.insert("_id".to_owned(), serde_json::Value::String(server_doc_id));
    if let Some(value) = creation_time {
        json.insert(
            "_creationTime".to_owned(),
            serde_json::Value::from(value.clone()),
        );
    }
    serde_json::to_string(&json)
        .map_err(|e| RemoteError::Protocol(format!("invalid projection JSON: {e}")))
}

pub(crate) fn json_to_convex(value: serde_json::Value) -> RemoteResult<Value> {
    Value::try_from(value)
        .map_err(|error| RemoteError::Protocol(format!("not a Convex value: {error}")))
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// The hex SHA-256 of a JSON value with its object keys in sorted order.
pub(crate) fn sha256_value(value: &serde_json::Value) -> RemoteResult<String> {
    let bytes = serde_json::to_vec(&canonical_json(value))
        .map_err(|error| RemoteError::Protocol(format!("hash JSON encode failed: {error}")))?;
    Ok(sha256_hex(&bytes))
}

pub(crate) fn canonical_json(value: &serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Array(values) => {
            serde_json::Value::Array(values.iter().map(canonical_json).collect())
        }
        serde_json::Value::Object(fields) => {
            let mut ordered = serde_json::Map::new();
            let mut keys = fields.keys().collect::<Vec<_>>();
            keys.sort();
            for key in keys {
                ordered.insert(key.clone(), canonical_json(&fields[key]));
            }
            serde_json::Value::Object(ordered)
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
            expect_integral_number(&Value::Int64(-7), "epoch").expect("int64 passes through"),
            -7
        );
        assert_eq!(
            expect_integral_number(&Value::Float64(42.0), "epoch").expect("integral float admits"),
            42
        );

        for (value, why) in [
            (1.5_f64, "a fractional float is not an integer"),
            (f64::NAN, "NaN would cast to zero"),
            (f64::INFINITY, "an infinity has no integer value"),
            (f64::NEG_INFINITY, "an infinity has no integer value"),
            (1e300, "a magnitude above i64::MAX would saturate"),
            (-1e300, "a magnitude below i64::MIN would saturate"),
        ] {
            assert!(
                expect_integral_number(&Value::Float64(value), "epoch").is_err(),
                "{why}: {value} was admitted"
            );
        }
    }

    #[test]
    fn a_string_field_refuses_every_other_value() {
        assert_eq!(
            expect_string(&Value::String("id".to_owned()), "table").expect("string passes"),
            "id"
        );
        assert!(expect_string(&Value::Int64(1), "table").is_err());
    }

    #[test]
    fn hex_pads_every_byte_to_two_digits() {
        assert_eq!(hex(&[0x00, 0x0f, 0xa5, 0xff]), "000fa5ff");
        assert_eq!(hex(&[]), "");
    }
}
