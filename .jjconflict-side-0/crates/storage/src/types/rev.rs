//! Rev types and the local rev id formats.
//!
//! `main` is the live local projection. `archive:<hash>` identifies a losing local CAS edit retained
//! for conflict recovery. Hosted savepoints and their public ids live in the Convex component.
use super::doc::RowKey;
use crate::row::Row;
use crate::StorageError;

/// Local revision identity for one row.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct RevKey {
    pub(crate) row: RowKey,
    pub(crate) rev_id: String,
}

/// Raw rev state. Each application document is a set of revs (histories) with exactly
/// one `status == Current` rev projecting to the visible row; the others are archived/detached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RevState {
    pub(crate) key: RevKey,
    /// Content address of `snapshot`, as `sha256:<hex>` bytes.
    pub(crate) frontier: Vec<u8>,
    /// The rev's complete projected row state (`merge::projection_to_state`). Self-contained: a rev
    /// is read from this alone.
    pub(crate) snapshot: Vec<u8>,
    pub(crate) lifecycle: RevLifecycle,
    pub(crate) updated_time: i64,
}

impl RevState {
    pub(crate) fn decode(row: Row<'_>) -> Result<Self, StorageError> {
        Ok(Self {
            key: RevKey {
                row: RowKey {
                    table: row.text(0)?,
                    document_id: row.text(1)?,
                },
                rev_id: row.text(2)?,
            },
            snapshot: row.blob(3)?.to_vec(),
            frontier: row.blob(4)?.to_vec(),
            lifecycle: row.rev_lifecycle(5)?,
            updated_time: row.int(12)?,
        })
    }
}

/// Lifecycle of a rev within a document's history set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RevLifecycle {
    /// The one rev that projects to the visible application row.
    Current,
    /// A retained history: a re-rooted conflict loser (carrying its stamped server identity),
    /// a savepoint fork, or an unpromoted import.
    Archived(ArchivedRev),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ArchivedRev {
    pub(crate) parent: String,
    pub(crate) server_rev_id: Option<String>,
    pub(crate) server_root_id: Option<String>,
    pub(crate) server_node_id: Option<String>,
    pub(crate) base_root_id: Option<String>,
    pub(crate) base_node_id: Option<String>,
}

impl RevLifecycle {
    #[must_use]
    pub(crate) fn as_str(&self) -> &'static str {
        match self {
            RevLifecycle::Current => "current",
            RevLifecycle::Archived(_) => "archived",
        }
    }

    #[must_use]
    pub(crate) fn decode(
        value: &str,
        parent: Option<String>,
        server_rev_id: Option<String>,
        server_root_id: Option<String>,
        server_node_id: Option<String>,
        base_root_id: Option<String>,
        base_node_id: Option<String>,
    ) -> Option<Self> {
        match (value, parent) {
            ("current", None)
                if server_rev_id.is_none()
                    && server_root_id.is_none()
                    && server_node_id.is_none()
                    && base_root_id.is_none()
                    && base_node_id.is_none() =>
            {
                Some(Self::Current)
            }
            ("archived", Some(parent)) => Some(Self::Archived(ArchivedRev {
                parent,
                server_rev_id,
                server_root_id,
                server_node_id,
                base_root_id,
                base_node_id,
            })),
            _ => None,
        }
    }

    #[must_use]
    pub(crate) fn archived(&self) -> Option<&ArchivedRev> {
        match self {
            Self::Archived(archived) => Some(archived),
            Self::Current => None,
        }
    }
}
