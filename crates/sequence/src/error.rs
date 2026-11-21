use std::fmt;

use value::Refusal;

/// What the engine refuses, each as the lexicon names it: bytes that are not a message, a write
/// the API does not accept (`EMBEDDED_INVALID_ARGUMENT`), a write past a declared bound
/// (`EMBEDDED_INADMISSIBLE` `limitExceeded`), a state that does not hold what an op, a page
/// or a root names, which a snapshot repairs, and a log that does not hold a row a fold names.
#[derive(Debug)]
pub enum Error {
    Decode(Refusal),
    Invalid(String),
    Limit(String),
    Mismatch(String),
    /// The log holds no row a fold's frontier names.
    Missing(String),
}

impl Error {
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub fn invalid(what: impl Into<String>) -> Self {
        Self::Invalid(what.into())
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub fn limit(what: impl Into<String>) -> Self {
        Self::Limit(what.into())
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub fn missing(what: impl Into<String>) -> Self {
        Self::Missing(what.into())
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub fn mismatch(what: impl Into<String>) -> Self {
        Self::Mismatch(what.into())
    }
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
            Self::Invalid(what) | Self::Limit(what) => f.write_str(what),
            Self::Mismatch(what) | Self::Missing(what) => write!(f, "sequence: {what}"),
        }
    }
}

impl std::error::Error for Error {}
