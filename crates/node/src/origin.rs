//! The origin receiver: the records a migration generation was built from.

use base64::Engine as _;
use napi::Env;
use napi_derive::napi;
use storage::{OriginCursor, OriginPage, StorageError};

use crate::lane::{Lane, Reply};

#[napi]
pub struct Origin {
    pub(crate) lane: Lane,
}

#[napi]
impl Origin {
    #[napi]
    pub fn page_read(
        &self,
        env: Env,
        generation: i64,
        cursor_json: Option<String>,
        page_size: u32,
    ) -> napi::Result<Reply<String>> {
        let cursor = cursor_json
            .map(|json| origin_cursor_from_json(&json))
            .transpose()?;
        let page_size = usize::try_from(page_size)
            .map_err(|_| napi::Error::from_reason("origin page size must fit the platform"))?;
        self.lane.run(env, move |store| {
            let page = store
                .origin()
                .page()
                .read(generation, cursor.as_ref(), page_size)?;
            origin_page_json(&page)
        })
    }
}

fn origin_page_json(page: &OriginPage) -> Result<String, StorageError> {
    serde_json::to_string(&serde_json::json!({
        "records": page.records.iter().map(|record| serde_json::json!({
            "identityKey": record.identity_key,
            "kind": record.kind,
            "recordKey": base64::engine::general_purpose::STANDARD.encode(&record.record_key),
            "flags": record.flags,
            "payload": base64::engine::general_purpose::STANDARD.encode(&record.payload),
            "payloadHash": base64::engine::general_purpose::STANDARD.encode(&record.payload_hash),
        })).collect::<Vec<_>>(),
        "cursor": page.cursor.as_ref().map(|cursor| serde_json::json!({
            "identityKey": cursor.identity_key,
            "kind": cursor.kind,
            "recordKey": base64::engine::general_purpose::STANDARD.encode(&cursor.record_key),
        })),
    }))
    .map_err(|error| StorageError::Unsatisfiable(error.to_string()))
}

fn origin_cursor_from_json(json: &str) -> napi::Result<OriginCursor> {
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|error| napi::Error::from_reason(error.to_string()))?;
    Ok(OriginCursor {
        identity_key: json_string(&value, "identityKey")?,
        kind: json_i64(&value, "kind")?,
        record_key: base64::engine::general_purpose::STANDARD
            .decode(json_str(&value, "recordKey")?)
            .map_err(|error| napi::Error::from_reason(error.to_string()))?,
    })
}

fn json_str<'a>(value: &'a serde_json::Value, field: &str) -> napi::Result<&'a str> {
    value
        .get(field)
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| napi::Error::from_reason(format!("missing string field {field}")))
}

fn json_string(value: &serde_json::Value, field: &str) -> napi::Result<String> {
    json_str(value, field).map(str::to_owned)
}

fn json_i64(value: &serde_json::Value, field: &str) -> napi::Result<i64> {
    value
        .get(field)
        .and_then(serde_json::Value::as_i64)
        .ok_or_else(|| napi::Error::from_reason(format!("missing integer field {field}")))
}
