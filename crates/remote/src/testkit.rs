//! The wire boundary a cross-language property drives: each request this crate encodes, and each
//! response it decodes, reached by name with JSON in the Convex export spelling. Built only with
//! the `testkit` feature.

use serde_json::{json, Value as JsonValue};
use storage::{PendingUpload, UploadLease};

use crate::{
    driver, protocol, pull,
    push::{PushEnvelope, PushResponse, ReplicaId, RuntimeWireIdentity},
    sync::Value,
    upload, ConvexArgs,
};

pub const PUSH_REASON_MAX: usize = crate::push::PUSH_REASON_MAX;

impl PushEnvelope {
    /// The replay a push spelled as its JSON sends, its merge effects carrying their bytes.
    pub fn spelled(json: &str) -> crate::RemoteResult<Self> {
        Self::decode(
            storage::testkit::push(json)
                .map_err(|error| crate::RemoteError::protocol(&error.to_string()))?,
        )
    }
}

/// The standalone consumed-progress report a replica sends when no push carries the sequence.
pub fn progress(
    replica: &ReplicaId,
    consumed_seq: i64,
    runtime: &RuntimeWireIdentity,
) -> crate::RemoteResult<ConvexArgs> {
    replica.progress(consumed_seq, runtime)
}

fn field<'a>(input: &'a JsonValue, name: &str) -> Result<&'a JsonValue, String> {
    input.get(name).ok_or_else(|| format!("missing {name}"))
}

fn text<'a>(input: &'a JsonValue, name: &str) -> Result<&'a str, String> {
    field(input, name)?
        .as_str()
        .ok_or_else(|| format!("{name} is not a string"))
}

fn integer(input: &JsonValue, name: &str) -> Result<i64, String> {
    field(input, name)?
        .as_i64()
        .ok_or_else(|| format!("{name} is not an integer"))
}

fn runtime(input: &JsonValue) -> Result<RuntimeWireIdentity, String> {
    let runtime = field(input, "runtime")?;
    Ok(RuntimeWireIdentity {
        schema_hash: text(runtime, "schemaHash")?.to_owned(),
        module_graph_hash: text(runtime, "moduleGraphHash")?.to_owned(),
        contract_id: text(runtime, "contractId")?.to_owned(),
    })
}

fn replica(input: &JsonValue) -> Result<ReplicaId, String> {
    let hex = text(input, "replicaId")?;
    let bytes: Vec<u8> = (0..hex.len())
        .step_by(2)
        .map(|at| {
            hex.get(at..at + 2)
                .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                .ok_or_else(|| "a replica id is hex".to_owned())
        })
        .collect::<Result<_, _>>()?;
    let bytes: [u8; 16] = bytes
        .try_into()
        .map_err(|_| "a replica id is 16 bytes".to_owned())?;
    ReplicaId::decode(bytes).ok_or_else(|| "the zero replica id".to_owned())
}

fn args(args: ConvexArgs) -> JsonValue {
    crate::sync::json(&Value::Object(args))
}

fn value(input: &JsonValue) -> Result<Value, String> {
    crate::sync::decode(field(input, "json")?.clone()).map_err(|error| error.to_string())
}

/// Encodes the request `input.request` names, or decodes the response `input.response` names;
/// answers the request's arguments, `null` for a decoded response, or the refusal as an error.
pub fn envelope(input: &str) -> Result<String, String> {
    let input: JsonValue = serde_json::from_str(input).map_err(|error| error.to_string())?;
    let answer = if let Some(kind) = input.get("request").and_then(JsonValue::as_str) {
        request(kind, &input)?
    } else {
        response(text(&input, "response")?, &input)?;
        json!(null)
    };
    Ok(answer.to_string())
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "it maps a `Result`'s error, which `map_err` hands over by value"
)]
fn refusal(error: crate::RemoteError) -> String {
    error.to_string()
}

fn request(kind: &str, input: &JsonValue) -> Result<JsonValue, String> {
    let error = refusal;
    let held_by = || -> Result<pull::HeldBy<'_>, String> {
        Ok(pull::HeldBy {
            replica_id: text(input, "replicaId")?,
            epoch: integer(input, "epoch")?,
            page_id: text(input, "pageId")?,
        })
    };
    let cursor = || input.get("cursor").and_then(JsonValue::as_str);
    Ok(match kind {
        "identity" => {
            let ids: Vec<&str> = field(input, "contractIds")?
                .as_array()
                .ok_or("contractIds is not an array")?
                .iter()
                .filter_map(JsonValue::as_str)
                .collect();
            args(protocol::identity_args(&ids))
        }
        "checkpoint" => args(
            pull::checkpoint_args(
                &runtime(input)?,
                held_by()?,
                text(input, "table")?,
                text(input, "rowId")?,
                text(input, "field")?,
                text(input, "checkpointId")?,
                cursor(),
            )
            .map_err(error)?,
        ),
        "causal" => {
            let named = field(input, "reads")?
                .as_array()
                .ok_or("reads is not an array")?;
            let reads = named
                .iter()
                .map(|read| {
                    Ok(pull::CausalRead {
                        table: text(read, "table")?,
                        row_id: text(read, "rowId")?,
                        field: text(read, "field")?,
                        cursor: read.get("cursor").and_then(JsonValue::as_str),
                    })
                })
                .collect::<Result<Vec<_>, String>>()?;
            args(pull::causal_args(&runtime(input)?, held_by()?, &reads).map_err(error)?)
        }
        "progress" => args(
            replica(input)?
                .progress(integer(input, "consumedSeq")?, &runtime(input)?)
                .map_err(error)?,
        ),
        "mutation" => args(
            PushEnvelope::decode(
                storage::testkit::push(text(input, "envelope")?).map_err(|e| e.to_string())?,
            )
            .map_err(error)?
            .args(&replica(input)?, integer(input, "consumedSeq")?)
            .map_err(error)?,
        ),
        "upload" => args(
            upload::args(
                &PendingUpload {
                    local_storage_id: text(input, "localStorageId")?.to_owned(),
                    sha256: text(input, "sha256")?.to_owned(),
                    size: integer(input, "size")?,
                    content_type: input
                        .get("contentType")
                        .and_then(JsonValue::as_str)
                        .map(str::to_owned),
                    lease: UploadLease::Pending,
                    created_time: 0,
                    updated_time: 0,
                },
                &runtime(input)?,
            )
            .map_err(error)?,
        ),
        other => return Err(format!("no request {other}")),
    })
}

fn response(kind: &str, input: &JsonValue) -> Result<(), String> {
    let error = refusal;
    match kind {
        "identity" => {
            let ids: Vec<&str> = field(input, "contractIds")?
                .as_array()
                .ok_or("contractIds is not an array")?
                .iter()
                .filter_map(JsonValue::as_str)
                .collect();
            driver::session::parse_identity_response(&value(input)?, &ids)
                .map(|_| ())
                .map_err(error)?;
        }
        "checkpoint" => {
            pull::CheckpointAnswer::decode(value(input)?).map_err(error)?;
        }
        "causal" => {
            pull::CausalAnswer::decode_batch(value(input)?).map_err(error)?;
        }
        "push" => {
            PushResponse::decode(value(input)?).map_err(error)?;
        }
        "upload" => {
            upload::UploadUrl::decode(value(input)?).map_err(error)?;
        }
        other => return Err(format!("no response {other}")),
    }
    Ok(())
}

/// An uploader and downloader for an actor whose tests never move a file: every transfer fails as
/// a transport error.
pub struct Unreachable;

impl upload::RemoteUploader for Unreachable {
    fn upload(&mut self, _request: upload::RemoteUploadRequest) -> upload::RemoteUploadFuture<'_> {
        Box::pin(std::future::ready(Err(crate::RemoteError::Transport(
            "the test host uploads nothing".to_owned(),
        ))))
    }
}

impl crate::download::RemoteDownloader for Unreachable {
    fn download(&mut self, _url: String) -> crate::download::RemoteDownloadFuture<'_> {
        Box::pin(std::future::ready(Err(crate::RemoteError::Transport(
            "the test host downloads nothing".to_owned(),
        ))))
    }
}
