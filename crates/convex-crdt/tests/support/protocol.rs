// Each integration-test crate consumes a different slice of the shared conformance model. Keeping
// the model out of the production library intentionally leaves the other slices unused per binary.
#[allow(dead_code, unreachable_pub)]
#[path = "protocol_model.rs"]
mod model;

pub(crate) use model::*;
