use crate::row::Row;
use crate::StorageError;
/// Metadata for a blob stored through the local file storage surface.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileMetadata {
    pub storage_id: String,
    pub sha256: String,
    pub size: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub created_time: i64,
    pub updated_time: i64,
}

impl FileMetadata {
    pub(crate) fn decode(row: Row<'_>) -> Result<Self, StorageError> {
        Ok(Self {
            storage_id: row.text(0)?,
            sha256: row.text(1)?,
            size: row.int(2)?,
            content_type: row.optional_text(3)?,
            source: row.optional_text(4)?,
            created_time: row.int(5)?,
            updated_time: row.int(6)?,
        })
    }
}

/// Atomic local file store input: blob bytes plus every durable row that makes the file visible.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct FileStore {
    pub bytes: Vec<u8>,
    pub metadata: FileMetadata,
}

/// A pending local file upload row.
///
/// Remote replication claims these rows, uploads bytes to the server, records the hosted id mapping,
/// and removes the row only after remote acceptance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingUpload {
    pub local_storage_id: String,
    pub sha256: String,
    pub size: i64,
    pub content_type: Option<String>,
    pub lease: UploadLease,
    pub created_time: i64,
    pub updated_time: i64,
}

impl PendingUpload {
    pub(crate) fn decode(row: Row<'_>) -> Result<Self, StorageError> {
        let state_text = row.text(4)?;
        let owner = row.optional_text(5)?;
        let lease_until = row.optional_int(6)?;
        let lease =
            UploadLease::decode(&state_text, owner, lease_until).ok_or(StorageError::Decode {
                expected: "upload state",
                index: 4,
                got: state_text,
            })?;
        Ok(Self {
            local_storage_id: row.text(0)?,
            sha256: row.text(1)?,
            size: row.int(2)?,
            content_type: row.optional_text(3)?,
            lease,
            created_time: row.int(7)?,
            updated_time: row.int(8)?,
        })
    }
}

/// Exact target states for an upload-lease lifecycle write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UploadLeaseWrite {
    Claimed {
        /// `None` selects the next pending or expired upload; `Some` rewrites that owned lease.
        local_storage_id: Option<String>,
        owner: String,
        now_ms: i64,
        lease_until: i64,
    },
    Pending {
        local_storage_id: String,
        owner: String,
        now_ms: i64,
    },
}

/// Pending upload lifecycle state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UploadLease {
    Pending,
    Claimed { owner: String, lease_until: i64 },
}

impl UploadLease {
    pub(crate) const CLAIMED: &'static str = "claimed";
    pub(crate) const PENDING: &'static str = "pending";

    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => Self::PENDING,
            Self::Claimed { .. } => Self::CLAIMED,
        }
    }

    #[must_use]
    pub fn decode(state: &str, owner: Option<String>, lease_until: Option<i64>) -> Option<Self> {
        match (state, owner, lease_until) {
            ("pending", None, None) => Some(Self::Pending),
            ("claimed", Some(owner), Some(lease_until)) => {
                Some(Self::Claimed { owner, lease_until })
            }
            _ => None,
        }
    }

    #[must_use]
    pub fn owner(&self) -> Option<&str> {
        match self {
            Self::Pending => None,
            Self::Claimed { owner, .. } => Some(owner),
        }
    }

    #[must_use]
    pub fn lease_until(&self) -> Option<i64> {
        match self {
            Self::Pending => None,
            Self::Claimed { lease_until, .. } => Some(*lease_until),
        }
    }
}
