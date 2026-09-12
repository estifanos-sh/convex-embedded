use std::collections::BTreeMap;

use convex::Value;
use storage::{WIRE_ENDPOINT_PULL, WIRE_ENDPOINT_PUSH, WIRE_ENDPOINT_UPLOAD};

use crate::{config::RemoteFunction, ConvexArgs, RemoteResult};

pub(crate) const EMBEDDED_PULL: &str = WIRE_ENDPOINT_PULL;
pub(crate) const EMBEDDED_PUSH: &str = WIRE_ENDPOINT_PUSH;
pub(crate) const EMBEDDED_UPLOAD: &str = WIRE_ENDPOINT_UPLOAD;

pub(crate) fn pull_function() -> RemoteResult<RemoteFunction> {
    RemoteFunction::parse(EMBEDDED_PULL)
}

pub(crate) fn push_function() -> RemoteResult<RemoteFunction> {
    RemoteFunction::parse(EMBEDDED_PUSH)
}

pub(crate) fn upload_function() -> RemoteResult<RemoteFunction> {
    RemoteFunction::parse(EMBEDDED_UPLOAD)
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
