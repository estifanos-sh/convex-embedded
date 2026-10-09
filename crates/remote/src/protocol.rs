use std::collections::BTreeMap;

use storage::{WIRE_ENDPOINT_PAGE, WIRE_ENDPOINT_PULL, WIRE_ENDPOINT_PUSH, WIRE_ENDPOINT_UPLOAD};

use crate::{config::RemoteFunction, sync::Value, ConvexArgs, RemoteResult};

pub(crate) fn pull_function() -> RemoteResult<RemoteFunction> {
    RemoteFunction::parse(WIRE_ENDPOINT_PULL)
}

/// The row-sync endpoint a replica opens, re-runs and closes its pages through.
pub(crate) fn page_function() -> RemoteResult<RemoteFunction> {
    RemoteFunction::parse(WIRE_ENDPOINT_PAGE)
}

pub(crate) fn push_function() -> RemoteResult<RemoteFunction> {
    RemoteFunction::parse(WIRE_ENDPOINT_PUSH)
}

pub(crate) fn upload_function() -> RemoteResult<RemoteFunction> {
    RemoteFunction::parse(WIRE_ENDPOINT_UPLOAD)
}

pub(crate) fn identity_args(contract_ids: &[&str]) -> ConvexArgs {
    let request = BTreeMap::from([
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
    BTreeMap::from([("request".to_owned(), Value::Object(request))])
}
