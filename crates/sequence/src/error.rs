use std::fmt;

use value::Refusal;

#[derive(Debug)]
pub enum Error {
    Decode(Refusal),
    Invalid(String),
    Limit(String),
    Mismatch(String),
    Absent(String),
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
        Self::Absent(what.into())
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
            Self::Mismatch(what) | Self::Absent(what) => write!(f, "sequence: {what}"),
        }
    }
}

impl std::error::Error for Error {}
