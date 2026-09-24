//! The bridge envelope codec a cross-language property drives. Built only with the `testkit`
//! feature.

use serde_json::{json, Value};

use crate::wire::{
    decode_request, encode_request, encode_response, Request, Response, ResponseError,
};

fn buffers(value: &Value) -> Result<Vec<Vec<u8>>, String> {
    value
        .as_array()
        .ok_or("buffers is not an array")?
        .iter()
        .map(|buffer| {
            buffer
                .as_array()
                .ok_or("a buffer is not an array")?
                .iter()
                .map(|byte| {
                    byte.as_u64()
                        .and_then(|byte| u8::try_from(byte).ok())
                        .ok_or_else(|| "a buffer holds a non-byte".to_owned())
                })
                .collect()
        })
        .collect()
}

/// `input.direction` names the step: `decodeRequest` reads `input.text` as the native side reads
/// a request and answers its operation, JSON and buffers; `encodeRequest` and `encodeResponse`
/// spell the envelope the native side writes for `input` and answer its text.
pub fn envelope(input: &str) -> Result<String, String> {
    let input: Value = serde_json::from_str(input).map_err(|error| error.to_string())?;
    let text = |name: &str| {
        input
            .get(name)
            .and_then(Value::as_str)
            .ok_or_else(|| format!("missing {name}"))
    };
    match text("direction")? {
        "decodeRequest" => {
            let request =
                decode_request(text("text")?.as_bytes()).map_err(|error| error.to_string())?;
            Ok(json!({
                "operation": request.operation,
                "json": request.json,
                "buffers": request.buffers,
            })
            .to_string())
        }
        "encodeRequest" => {
            let request = Request::new(
                text("operation")?,
                text("json")?,
                buffers(input.get("buffers").ok_or("missing buffers")?)?,
            );
            String::from_utf8(encode_request(&request)).map_err(|error| error.to_string())
        }
        "encodeResponse" => {
            let error = input
                .get("error")
                .filter(|error| !error.is_null())
                .map(|error| ResponseError {
                    code: error["code"].as_str().unwrap_or_default().to_owned(),
                    message: error["message"].as_str().unwrap_or_default().to_owned(),
                });
            let response = Response::new(
                input
                    .get("ok")
                    .and_then(Value::as_bool)
                    .ok_or("missing ok")?,
                text("json")?.to_owned(),
                buffers(input.get("buffers").ok_or("missing buffers")?)?,
                error,
            );
            String::from_utf8(encode_response(&response)).map_err(|error| error.to_string())
        }
        other => Err(format!("no direction {other}")),
    }
}
