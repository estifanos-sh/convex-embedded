use std::fmt;

use value::Refusal;

use crate::id::Id;
use crate::tree::Slot;
use crate::v2::view::Unread;

/// What the engine refuses, each as the lexicon names it: bytes that are not a message, a write
/// the API does not accept (`EMBEDDED_INVALID_ARGUMENT`), a write past a declared bound
/// (`EMBEDDED_INADMISSIBLE` `limitExceeded`), a state that does not hold what an op, a page
/// or a root names, which a snapshot repairs, and a page store that fails or does not hold a page
/// a tree names.
#[derive(Debug)]
pub enum Error {
    Decode(Refusal),
    Invalid(String),
    Limit(String),
    Mismatch(String),
    /// The page store failed to read or write.
    Store(Box<dyn std::error::Error + Send + Sync>),
    /// The page store holds no page at a key a tree names.
    Missing(String),
    /// A walk reached what the order or view tree of page container `.0` has not read yet: its
    /// owner reads it and walks again (`Text::reach`, `Field::reach`), so it never leaves the
    /// engine.
    Unreached(u32, Miss),
}

/// What a walk of a partly read tree needs read: a stub it stepped into, an item it looked up
/// that no read part holds, a view's row (`View::lazy`), read in place for every clone, the
/// containers of a list item its field has not restored from its directory (`Field::lazy`), or,
/// of a tree its field opened at its tops, the run filing which sibling list holds a placement
/// and a sibling list by its parent node, each read from the directory.
#[derive(Clone, Debug)]
pub enum Miss {
    Slot(Slot),
    Id(Id),
    Page(Unread),
    Entry(Id),
    Placement(Id),
    List(Option<Id>),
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
    #[must_use]
    pub const fn unreached(container: u32, miss: Miss) -> Self {
        Self::Unreached(container, miss)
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
            Self::Store(what) => write!(f, "sequence: the page store failed: {what}"),
            Self::Unreached(_, Miss::Slot(_) | Miss::Page(_)) => {
                f.write_str("sequence: a page not read")
            }
            Self::Unreached(_, Miss::Id(_)) => f.write_str("sequence: an item on a page not read"),
            Self::Unreached(_, Miss::Entry(_)) => {
                f.write_str("sequence: an item's containers not restored")
            }
            Self::Unreached(_, Miss::Placement(_) | Miss::List(_)) => {
                f.write_str("sequence: a tree's sibling list not restored")
            }
        }
    }
}

impl std::error::Error for Error {}
