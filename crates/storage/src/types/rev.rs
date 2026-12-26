//! docs/spec/storage/layout.md, Revs

use super::doc::RowKey;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct RevKey {
    pub(crate) row: RowKey,
    pub(crate) rev_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RevState {
    pub(crate) key: RevKey,
    pub(crate) snapshot: Vec<u8>,
    pub(crate) lifecycle: RevLifecycle,
    pub(crate) updated_time: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RevLifecycle {
    Current,
    Archived { parent: String },
}

impl RevLifecycle {
    #[must_use]
    pub(crate) fn parent(&self) -> Option<&str> {
        match self {
            Self::Archived { parent } => Some(parent),
            Self::Current => None,
        }
    }
}

/// docs/spec/sync/retention.yaml, Revisions
pub const REVISIONS: &str = "__e_revisions";

/// docs/spec/sync/pages.yaml, Applied
pub(crate) const SETTLED: i64 = 0;
