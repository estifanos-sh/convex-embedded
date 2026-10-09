use storage::json::Json as JsonValue;

pub use ::value::Value;

use crate::{RemoteError, RemoteResult};

/// The Convex JSON `value` travels the sync protocol as.
#[must_use]
pub fn json(value: &Value) -> JsonValue {
    storage::json::encode(value)
}

/// The value the Convex JSON `json` spells.
pub fn decode(json: JsonValue) -> RemoteResult<Value> {
    storage::json::decode(json).map_err(|error| RemoteError::protocol(&error.to_string()))
}

/// A function's application error: a message and the data the function threw.
#[derive(Clone, PartialEq)]
pub struct ConvexError {
    pub message: String,
    pub data: Value,
}

impl std::fmt::Debug for ConvexError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:#?}", self.message)
    }
}
