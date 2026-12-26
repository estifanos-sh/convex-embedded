use storage::{
    CURRENT_WIRE_CONTRACT_ID, WIRE_ENDPOINT_PULL, WIRE_ENDPOINT_PUSH, WIRE_TRANSPORT_MODULE,
    WIRE_TRANSPORT_RUN,
};

use crate::{
    ConvexArgs, RemoteResult,
    config::RemoteFunction,
    envelope::{Answered, PullRequest, Unshown},
    json::Json,
    sync::{ConvexError, SerializedArgs, Value},
};

pub(crate) fn pull_function() -> RemoteResult<RemoteFunction> {
    RemoteFunction::parse(WIRE_ENDPOINT_PULL)
}

pub(crate) fn push_function() -> RemoteResult<RemoteFunction> {
    RemoteFunction::parse(WIRE_ENDPOINT_PUSH)
}

/// docs/spec/mutations/replay.yaml, Transport
pub(crate) fn run_function(function: &str) -> RemoteResult<RemoteFunction> {
    let module = function
        .split_once(':')
        .map_or(function, |(module, _)| module);
    RemoteFunction::parse(&[WIRE_TRANSPORT_MODULE, "/", module, ":", WIRE_TRANSPORT_RUN].concat())
}

/// docs/spec/sync/drift.yaml, Diverged; docs/spec/sync/reset.md, Denied
pub(crate) fn identity_args(
    contract_ids: &[&str],
    answered: Option<&(sequence::Writer, Option<u64>, Vec<sequence::Writer>)>,
) -> SerializedArgs {
    let answered = answered.map(|(writer, through, retired)| Answered {
        writer: &writer.0,
        through: *through,
        retired: (!retired.is_empty())
            .then(|| retired.iter().map(|retired| &retired.0[..]).collect()),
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

/// docs/spec/fields/log.yaml, Owed
pub(crate) fn owed_args(rows: &[storage::Unshown]) -> ConvexArgs {
    let rows = rows
        .iter()
        .map(|row| Unshown {
            field: &row.field,
            replica: &row.replica,
            counter: row.counter,
        })
        .collect();
    PullRequest::Owed { rows }.args()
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
