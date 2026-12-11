pub use ::value::Value;

/// docs/spec/errors/redaction.yaml, Data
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
