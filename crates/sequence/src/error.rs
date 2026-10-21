use std::fmt;

use value::Refusal;

use crate::id::Id;
use crate::tree::Slot;

/// What the engine refuses, each as the lexicon names it: bytes that are not a message, a write
/// the API does not accept (`EMBEDDED_INVALID_ARGUMENT`), a write past a declared bound
/// (`EMBEDDED_INADMISSIBLE` `limitExceeded`), and a state that does not hold what an op, a page
/// or a root names, which a snapshot repairs.
#[derive(Debug)]
pub enum Error {
    Decode(Refusal),
    Invalid(String),
    Limit(String),
    Mismatch(String),
    /// The page store failed to read or write.
    Store(String),
    /// A walk reached what its tree has not read yet: its owner reads it and walks again
    /// (`Text::reach`), so it never leaves the engine.
    Unreached(Miss),
}

/// What a walk of a partly read tree needs read: a stub it stepped into, or an item it looked up
/// that no read part holds.
#[derive(Clone, Copy, Debug)]
pub enum Miss {
    Slot(Slot),
    Id(Id),
}

impl Error {
    #[cold]
    #[inline(never)]
    pub fn invalid(what: impl Into<String>) -> Self {
        Self::Invalid(what.into())
    }

    #[cold]
    #[inline(never)]
    pub fn limit(what: impl Into<String>) -> Self {
        Self::Limit(what.into())
    }

    #[cold]
    #[inline(never)]
    #[must_use]
    pub const fn unreached(miss: Miss) -> Self {
        Self::Unreached(miss)
    }

    #[cold]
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
            Self::Mismatch(what) => write!(f, "sequence: {what}"),
            Self::Store(what) => write!(f, "sequence: the page store failed: {what}"),
            Self::Unreached(Miss::Slot(_)) => f.write_str("sequence: a page not read"),
            Self::Unreached(Miss::Id(_)) => f.write_str("sequence: an item on a page not read"),
        }
    }
}

impl std::error::Error for Error {}
