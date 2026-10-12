use std::fmt;

use value::Refusal;

/// What the engine refuses: bytes that are not a message, or a state that does not hold what an
/// op or a page names.
#[derive(Debug)]
pub enum Error {
    Decode(Refusal),
    /// An op's expected id, a page, or a root is not what this replica holds.
    Mismatch(&'static str),
    /// The page store failed to read or write.
    Store(String),
}

impl From<Refusal> for Error {
    fn from(error: Refusal) -> Self {
        Self::Decode(error)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Decode(refusal) => write!(f, "{refusal}"),
            Self::Mismatch(what) => write!(f, "sequence: {what}"),
            Self::Store(what) => write!(f, "sequence: the page store failed: {what}"),
        }
    }
}

impl std::error::Error for Error {}
