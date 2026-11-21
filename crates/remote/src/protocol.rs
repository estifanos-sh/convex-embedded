use storage::{CURRENT_WIRE_CONTRACT_ID, WIRE_ENDPOINT_PULL, WIRE_ENDPOINT_PUSH};

use crate::{
    ConvexArgs, RemoteError, RemoteResult,
    config::RemoteFunction,
    sync::{ConvexError, Value},
};

pub(crate) fn pull_function() -> RemoteResult<RemoteFunction> {
    RemoteFunction::parse(WIRE_ENDPOINT_PULL)
}

pub(crate) fn push_function() -> RemoteResult<RemoteFunction> {
    RemoteFunction::parse(WIRE_ENDPOINT_PUSH)
}

/// `answered`, the store's writer and the newest counter whose answer it holds
/// (docs/spec/sync/drift.yaml, Diverged).
pub(crate) fn identity_args(
    contract_ids: &[&str],
    answered: Option<(sequence::Writer, u64)>,
) -> ConvexArgs {
    let mut request = ::value::Object::from([
        ("kind".to_owned(), Value::String("identity".to_owned())),
        (
            "contractIds".to_owned(),
            Value::Array(
                contract_ids
                    .iter()
                    .map(|id| Value::String((*id).to_owned()))
                    .collect(),
            ),
        ),
    ]);
    if let Some((writer, through)) = answered {
        request.insert(
            "answered".to_owned(),
            crate::codec::Object::default()
                .value("writer", Value::Bytes(writer.0.to_vec()))
                .value("through", crate::push::count(through))
                .finish(),
        );
    }
    ::value::Object::from([("request".to_owned(), Value::Object(request))])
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
pub(crate) fn resetting(error: &ConvexError) -> bool {
    let Value::Object(data) = &error.data else {
        return false;
    };
    data.get("code") == Some(&Value::String("EMBEDDED_PROTOCOL_MISMATCH".to_owned()))
        && matches!(data.get("expected"), Some(Value::Array(expected))
            if expected.iter().any(|id| id.as_str() == Some(CURRENT_WIRE_CONTRACT_ID)))
}
