use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::{BridgeError, BridgeResult};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(Serialize))]
pub(crate) struct Request {
    #[serde(rename = "bridgeContractId")]
    bridge_contract_id: String,
    pub operation: String,
    pub json: String,
    #[serde(default, with = "base64_buffers")]
    pub buffers: Vec<Vec<u8>>,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(Deserialize))]
pub(crate) struct Response {
    pub ok: bool,
    pub json: String,
    #[serde(with = "base64_buffers")]
    pub buffers: Vec<Vec<u8>>,
    pub error: Option<ResponseError>,
    #[serde(rename = "bridgeContractId")]
    bridge_contract_id: String,
}

#[cfg(test)]
impl Request {
    pub(crate) fn new(operation: &str, json: &str, buffers: Vec<Vec<u8>>) -> Self {
        Self {
            bridge_contract_id: storage::CURRENT_MOBILE_BRIDGE_CONTRACT_ID.to_owned(),
            operation: operation.to_owned(),
            json: json.to_owned(),
            buffers,
        }
    }
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(Deserialize))]
pub(crate) struct ResponseError {
    pub code: String,
    pub message: String,
}

impl Response {
    fn new(ok: bool, json: String, buffers: Vec<Vec<u8>>, error: Option<ResponseError>) -> Self {
        Self {
            ok,
            json,
            buffers,
            error,
            bridge_contract_id: storage::CURRENT_MOBILE_BRIDGE_CONTRACT_ID.to_owned(),
        }
    }

    #[cfg(test)]
    pub(crate) fn decode(bytes: &[u8]) -> serde_json::Result<Self> {
        serde_json::from_slice(bytes)
    }

    pub(crate) fn value(value: &impl Serialize) -> BridgeResult<Self> {
        Self::with_buffers(value, Vec::new())
    }

    pub(crate) fn bytes(value: Option<Vec<u8>>) -> Self {
        let (json, buffers) = value.map_or_else(
            || ("null".to_owned(), Vec::new()),
            |bytes| (r#"{"$buffer":0}"#.to_owned(), vec![bytes]),
        );
        Self::new(true, json, buffers, None)
    }

    pub(crate) fn with_buffers(
        value: &impl Serialize,
        buffers: Vec<Vec<u8>>,
    ) -> BridgeResult<Self> {
        Ok(Self::new(
            true,
            serde_json::to_string(value)?,
            buffers,
            None,
        ))
    }

    pub(crate) fn failure(error: &BridgeError) -> Self {
        Self::new(
            false,
            "null".to_owned(),
            Vec::new(),
            Some(ResponseError {
                code: error.code().to_owned(),
                message: error.to_string(),
            }),
        )
    }
}

/// The envelope's buffers as base64 text, since JSON has no bytes of its own.
mod base64_buffers {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub(super) fn serialize<S: Serializer>(
        buffers: &[Vec<u8>],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        buffers
            .iter()
            .map(base64::encode)
            .collect::<Vec<_>>()
            .serialize(serializer)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<Vec<u8>>, D::Error> {
        Vec::<String>::deserialize(deserializer)?
            .iter()
            .map(|text| base64::decode(text).map_err(serde::de::Error::custom))
            .collect()
    }
}

pub(crate) fn decode_request(bytes: &[u8]) -> BridgeResult<Request> {
    let request: Request = serde_json::from_slice(bytes)
        .map_err(|error| BridgeError::Protocol(format!("invalid request envelope: {error}")))?;
    if request.bridge_contract_id != storage::CURRENT_MOBILE_BRIDGE_CONTRACT_ID {
        return Err(BridgeError::Protocol(
            "mobile bridge contract mismatch; rebuild the native application".to_owned(),
        ));
    }
    Ok(request)
}

// The envelope holds only text, flags, and base64, none of which serde_json can refuse.
pub(crate) fn encode_response(response: &Response) -> Vec<u8> {
    serde_json::to_vec(response).unwrap_or_default()
}

#[cfg(test)]
pub(crate) fn encode_request(request: &Request) -> Vec<u8> {
    serde_json::to_vec(request).expect("a request envelope serializes")
}

pub(crate) fn payload<T: DeserializeOwned>(request: &Request) -> BridgeResult<T> {
    let mut value: serde_json::Value = serde_json::from_str(&request.json)?;
    inflate(&mut value, &request.buffers)?;
    serde_json::from_value(value).map_err(BridgeError::from)
}

fn inflate(value: &mut serde_json::Value, buffers: &[Vec<u8>]) -> BridgeResult<()> {
    match value {
        serde_json::Value::Array(values) => {
            for value in values {
                inflate(value, buffers)?;
            }
        }
        serde_json::Value::Object(fields) => {
            if fields.len() == 1 {
                if let Some(index) = fields.get("$buffer").and_then(serde_json::Value::as_u64) {
                    let bytes = usize::try_from(index)
                        .ok()
                        .and_then(|index| buffers.get(index))
                        .ok_or_else(|| {
                            BridgeError::Protocol(format!("buffer index {index} is out of range"))
                        })?;
                    *value = serde_json::Value::Array(
                        bytes
                            .iter()
                            .copied()
                            .map(|byte| serde_json::Value::from(u64::from(byte)))
                            .collect(),
                    );
                    return Ok(());
                }
                if let Some(integer) = fields.get("$integer").and_then(serde_json::Value::as_str) {
                    *value = if integer.starts_with('-') {
                        serde_json::Value::from(integer.parse::<i64>().map_err(|error| {
                            BridgeError::Protocol(format!("invalid integer marker: {error}"))
                        })?)
                    } else {
                        serde_json::Value::from(integer.parse::<u64>().map_err(|error| {
                            BridgeError::Protocol(format!("invalid integer marker: {error}"))
                        })?)
                    };
                    return Ok(());
                }
            }
            for value in fields.values_mut() {
                inflate(value, buffers)?;
            }
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::{
        decode_request, encode_request, encode_response, payload, Request, Response, ResponseError,
    };

    #[derive(Deserialize)]
    struct Binary {
        bytes: Vec<u8>,
    }

    #[derive(Deserialize)]
    struct RequestVector {
        buffers: Vec<Vec<u8>>,
        text: String,
        json: serde_json::Value,
        operation: String,
    }

    #[derive(Deserialize)]
    struct RejectionVector {
        text: String,
    }

    #[derive(Deserialize)]
    struct ResponseErrorVector {
        code: String,
        message: String,
    }

    #[derive(Deserialize)]
    struct ResponseVector {
        buffers: Vec<Vec<u8>>,
        error: Option<ResponseErrorVector>,
        text: String,
        json: serde_json::Value,
        ok: bool,
    }

    #[derive(Deserialize)]
    struct Corpus {
        #[serde(rename = "contractRejections")]
        contract_rejections: Vec<RejectionVector>,
        malformed: Vec<RejectionVector>,
        requests: Vec<RequestVector>,
        responses: Vec<ResponseVector>,
    }

    #[test]
    fn request_round_trips_and_inflates_binary_marker() {
        let encoded = encode_request(&request(
            "blobWrite",
            r#"{"bytes":{"$buffer":0}}"#,
            vec![vec![1, 2, 3]],
        ));
        let request = decode_request(&encoded).expect("request should decode");
        assert_eq!(request.operation, "blobWrite");
        let binary: Binary = payload(&request).expect("buffer marker should inflate");
        assert_eq!(binary.bytes, vec![1, 2, 3]);
    }

    #[test]
    fn request_rejects_a_foreign_bridge_contract() {
        let mut encoded = encode_request(&request("setup", "[]", Vec::new()));
        let expected = storage::CURRENT_MOBILE_BRIDGE_CONTRACT_ID.as_bytes();
        let start = encoded
            .windows(expected.len())
            .position(|window| window == expected)
            .expect("contract id is in the envelope");
        encoded[start] ^= 1;
        assert!(decode_request(&encoded).is_err());
    }

    #[test]
    fn payload_preserves_non_finite_float_bits() {
        let request = request(
            "commit",
            r#"{"real":{"$float":"fff0000000000000"}}"#,
            Vec::new(),
        );
        let value: storage::ColValue = payload(&request).expect("float marker should decode");
        let storage::ColValue::Real(real) = value else {
            panic!("float marker should decode as a real");
        };
        assert_eq!(real.to_bits(), f64::NEG_INFINITY.to_bits());
    }

    #[test]
    fn payload_preserves_full_unsigned_integer_range() {
        let request = request(
            "setup",
            r#"{"value":{"$integer":"18446744073709551615"}}"#,
            Vec::new(),
        );
        let value: serde_json::Value = payload(&request).expect("u64 marker should decode");
        assert_eq!(value["value"].as_u64(), Some(u64::MAX));
    }

    #[test]
    fn request_corpus_decodes_current_typescript_frames() {
        let corpus = request_corpus();
        for vector in corpus.requests {
            let request =
                decode_request(vector.text.as_bytes()).expect("request vector should decode");
            assert_eq!(request.operation, vector.operation);
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&request.json)
                    .expect("request JSON should parse"),
                vector.json
            );
            assert_eq!(request.buffers, vector.buffers);
        }
    }

    #[test]
    fn request_corpus_rejects_malformed_and_foreign_contract_frames() {
        let corpus = request_corpus();
        for vector in corpus
            .malformed
            .iter()
            .chain(corpus.contract_rejections.iter())
        {
            assert!(decode_request(vector.text.as_bytes()).is_err());
        }
    }

    #[test]
    fn response_corpus_matches_current_rust_encoder() {
        let corpus = request_corpus();
        for vector in corpus.responses {
            let response = Response::new(
                vector.ok,
                serde_json::to_string(&vector.json).expect("response JSON should encode"),
                vector.buffers,
                vector.error.map(|error| ResponseError {
                    code: error.code,
                    message: error.message,
                }),
            );
            assert_eq!(encode_response(&response), vector.text.as_bytes());
        }
    }

    #[test]
    fn response_constructors_keep_the_buffer_side_channel() {
        let bytes = Response::bytes(Some(vec![4, 5]));
        assert_eq!(bytes.json, r#"{"$buffer":0}"#);
        assert_eq!(bytes.buffers, [vec![4, 5]]);
        assert_eq!(Response::bytes(None).json, "null");
        let failure = Response::failure(&crate::BridgeError::Storage(
            storage::StorageError::Unsatisfiable("write rejected".to_owned()),
        ));
        assert_eq!(
            failure.error.expect("failure error").code,
            "EMBEDDED_STORAGE"
        );
    }

    fn request_corpus() -> Corpus {
        serde_json::from_str(include_str!("../../../protocol/mobile/envelopes.json"))
            .expect("mobile envelope corpus should parse")
    }

    fn request(operation: &str, json: &str, buffers: Vec<Vec<u8>>) -> Request {
        Request::new(operation, json, buffers)
    }
}
