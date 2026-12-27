use storage::{CURRENT_WIRE_CONTRACT_ID, WIRE_ENDPOINT_PUSH};

use crate::{
    ConvexArgs, RemoteResult,
    config::RemoteFunction,
    envelope::{Answered, PullRequest},
    json::Json,
    sync::{ConvexError, SerializedArgs, Value},
};

/// docs/spec/sync/drift.yaml, Diverged
pub(crate) const IDENTITY: &str = "_embedded/identity:read";

/// docs/spec/mutations/replay.yaml, Transport
pub(crate) const WRITE_MODULE: &str = "_embedded/write";

/// docs/spec/mutations/admission.yaml, Asked
pub(crate) const ASK: &str = "_embedded/writer:ask";

/// docs/spec/sync/contracts.yaml, Said
pub(crate) const WIRE: &str = "_embedded/wire:read";

/// docs/spec/fields/sealed.yaml, Looked
pub(crate) const LOOKUP: &str = "_embedded/lookup:read";

/// docs/spec/sync/contracts.yaml, Wire
pub const PULLS: [&str; 7] = [IDENTITY, WIRE, LOOKUP, STATUS, MARKERS, DIRECTORY, HOMES];

pub(crate) const STATUS: &str = "_embedded/peers:status";

pub(crate) const MARKERS: &str = "_embedded/peers:markers";

pub(crate) const DIRECTORY: &str = "_embedded/peers:directory";

pub(crate) const HOMES: &str = "_embedded/peers:homes";

pub(crate) type Pulled = (RemoteFunction, ConvexArgs);

/// docs/spec/sync/pages.yaml, Transport
pub(crate) fn pull(request: PullRequest<'_>) -> RemoteResult<Pulled> {
    let path = match &request {
        PullRequest::Identity { .. } => IDENTITY,
        PullRequest::Contract => WIRE,
        PullRequest::Lookup { .. } => LOOKUP,
        PullRequest::Status { .. } => STATUS,
        PullRequest::Markers { .. } => MARKERS,
        PullRequest::Directory { .. } => DIRECTORY,
        PullRequest::Homes { .. } => HOMES,
    };
    Ok((RemoteFunction::parse(path)?, request.args()))
}

pub(crate) fn push_function() -> RemoteResult<RemoteFunction> {
    RemoteFunction::parse(WIRE_ENDPOINT_PUSH)
}

/// docs/spec/mutations/replay.yaml, Transport
pub(crate) fn write_function(function: &str) -> RemoteResult<RemoteFunction> {
    RemoteFunction::parse(&[WRITE_MODULE, "/", function].concat())
}

/// docs/spec/sync/drift.yaml, Diverged
pub(crate) fn identity_args(
    contract_ids: &[&str],
    answered: Option<&(sequence::Writer, Option<u64>)>,
) -> SerializedArgs {
    let answered = answered.map(|(writer, through)| Answered {
        writer: &writer.0,
        through: *through,
    });
    serialized(PullRequest::Identity {
        contract_ids: contract_ids.to_vec(),
        answered,
    })
}

/// docs/spec/sync/contracts.yaml, Said; docs/spec/sync/upgrade.yaml, Envelope, Negotiated
pub(crate) fn contract_args() -> SerializedArgs {
    serialized(PullRequest::Contract)
}

fn serialized(request: PullRequest<'_>) -> SerializedArgs {
    written(&Json::Owned(Value::Object(request.args())))
}

/// docs/spec/sync/link.yaml, Written
fn written(json: &Json<'_>) -> SerializedArgs {
    let mut out = String::with_capacity(json.size() + 2);
    out.push('[');
    json.write(&mut out);
    out.push(']');
    SerializedArgs::new(out)
}

/// docs/spec/sync/reset.md, Refused
pub(crate) fn reset_refusal(error: &ConvexError) -> bool {
    let Value::Object(data) = &error.data else {
        return false;
    };
    data.get("code") == Some(&Value::String("EMBEDDED_PROTOCOL_MISMATCH".to_owned()))
        && matches!(data.get("expected"), Some(Value::Array(expected))
            if expected.iter().any(|id| id.as_str() == Some(CURRENT_WIRE_CONTRACT_ID)))
}
