use storage::{
    CURRENT_WIRE_CONTRACT_ID, WIRE_ENDPOINT_PULL, WIRE_ENDPOINT_PUSH, WIRE_TRANSPORT_MODULE,
    WIRE_TRANSPORT_RUN,
};

use crate::{
    ConvexArgs, RemoteError, RemoteResult,
    config::RemoteFunction,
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
    answered: Option<(sequence::Writer, Option<u64>, Vec<sequence::Writer>)>,
) -> SerializedArgs {
    let mut request = Vec::with_capacity(3);
    if let Some((writer, through, retired)) = answered {
        let mut answered = Vec::with_capacity(3);
        if !retired.is_empty() {
            answered.push((
                "retired",
                Json::Owned(Value::Array(
                    retired
                        .iter()
                        .map(|retired| Value::Bytes(retired.0.to_vec()))
                        .collect(),
                )),
            ));
        }
        if let Some(through) = through {
            answered.push(("through", Json::Owned(crate::push::count(through))));
        }
        answered.push(("writer", Json::Owned(Value::Bytes(writer.0.to_vec()))));
        request.push(("answered", Json::Object(answered)));
    }
    request.push((
        "contractIds",
        Json::List(contract_ids.iter().map(|id| Json::Text(id)).collect()),
    ));
    request.push(("kind", Json::Text("identity")));
    written(&Json::Object(vec![("request", Json::Object(request))]))
}

/// docs/spec/sync/contracts.yaml, Said; docs/spec/sync/upgrade.yaml, Envelope, Negotiated
pub(crate) fn contract_args() -> SerializedArgs {
    written(&Json::Object(vec![(
        "request",
        Json::Object(vec![("kind", Json::Text("contract"))]),
    )]))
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
pub(crate) fn owed_args(rows: &[storage::Unshown]) -> RemoteResult<ConvexArgs> {
    let rows = rows
        .iter()
        .map(|row| {
            let counter = i64::try_from(row.counter)
                .map_err(|_| RemoteError::protocol("an owed row's counter is past an i64"))?;
            Ok(crate::codec::Object::default()
                .text("field", &row.field)
                .text("replica", &row.replica)
                .number("counter", counter)
                .finish())
        })
        .collect::<RemoteResult<Vec<_>>>()?;
    let request = crate::codec::Object::default()
        .text("kind", "owed")
        .value("rows", Value::Array(rows))
        .finish();
    Ok(::value::Object::from([("request".to_owned(), request)]))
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
