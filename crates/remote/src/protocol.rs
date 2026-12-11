use storage::{CURRENT_WIRE_CONTRACT_ID, WIRE_ENDPOINT_PULL, WIRE_ENDPOINT_PUSH};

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

/// `answered`, the store's writer and the newest counter whose answer it holds, absent while it
/// holds none (docs/spec/sync/drift.yaml, Diverged), and the writers it retired whose records a
/// field holds yet (docs/spec/sync/reset.md, Denied), written straight to its JSON.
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

/// docs/spec/sync/contracts.yaml, Said: the standing read naming `contract_id`, written straight
/// to its JSON, as it is subscribed once a session.
pub(crate) fn contract_args(contract_id: &str) -> SerializedArgs {
    written(&Json::Object(vec![(
        "request",
        Json::Object(vec![
            ("contract", Json::Text(contract_id)),
            ("kind", Json::Text("contract")),
        ]),
    )]))
}

/// A function's arguments as the wire carries them, a one-element array.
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

/// docs/spec/fields/log.yaml, Owed, Hold: a `held` record's row key alone.
pub(crate) fn owed_row_args(wait: &crate::push::Wait) -> ConvexArgs {
    let row = crate::codec::Object::default()
        .text("table", &wait.table)
        .text("rowId", &wait.row_id)
        .value("ts", Value::Int64(wait.ts))
        .number("seq", wait.seq)
        .finish();
    let request = crate::codec::Object::default()
        .text("kind", "owed")
        .value("rows", Value::Array(Vec::new()))
        .value("row", row)
        .finish();
    ::value::Object::from([("request".to_owned(), request)])
}

/// docs/spec/fields/log.yaml, Spent
pub(crate) fn unlogged_args(rows: &[storage::Asked]) -> RemoteResult<ConvexArgs> {
    let rows = rows
        .iter()
        .map(|row| {
            let counter = i64::try_from(row.counter)
                .map_err(|_| RemoteError::protocol("an asked row's counter is past an i64"))?;
            Ok(crate::codec::Object::default()
                .text("field", &row.field)
                .text("writer", &row.writer)
                .number("counter", counter)
                .finish())
        })
        .collect::<RemoteResult<Vec<_>>>()?;
    let request = crate::codec::Object::default()
        .text("kind", "unlogged")
        .value("rows", Value::Array(rows))
        .finish();
    Ok(::value::Object::from([("request".to_owned(), request)]))
}

/// Whether a refusal is the deployment's state being reset to the contract this build speaks
/// (docs/spec/sync/reset.md, Refused): `EMBEDDED_PROTOCOL_MISMATCH` expecting this contract, which
/// a query answers until the reset's last slice re-runs it.
pub(crate) fn reset_refusal(error: &ConvexError) -> bool {
    let Value::Object(data) = &error.data else {
        return false;
    };
    data.get("code") == Some(&Value::String("EMBEDDED_PROTOCOL_MISMATCH".to_owned()))
        && matches!(data.get("expected"), Some(Value::Array(expected))
            if expected.iter().any(|id| id.as_str() == Some(CURRENT_WIRE_CONTRACT_ID)))
}
