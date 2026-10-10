/// Metadata for a blob stored through the local file storage surface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileMetadata {
    pub storage_id: String,
    pub sha256: String,
    pub size: i64,
    pub content_type: Option<String>,
    pub source: Option<String>,
    pub created_time: i64,
    pub updated_time: i64,
}

/// What a write names of a file whose bytes it streamed into a stage; the store computes their
/// size and digest. `sha256` is the digest the caller expects, base64 as Convex's
/// `store(blob, { sha256 })` takes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileStoreInput {
    pub storage_id: String,
    pub content_type: Option<String>,
    pub source: Option<String>,
    pub sha256: Option<String>,
    pub created_time: i64,
    pub updated_time: i64,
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

/// Exact target states for an upload-lease lifecycle write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UploadLeaseWrite {
    /// Claims the next pending upload, or one an ended store instance claimed.
    Claimed { now_ms: i64 },
    Pending {
        local_storage_id: String,
        now_ms: i64,
    },
}

/// Pending upload lifecycle state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UploadLease {
    Pending,
    /// Claimed by the store instance `owner` names: no later claim takes it while that instance
    /// holds the store, and the next instance does, since the one that claimed it ended.
    Claimed {
        owner: [u8; 16],
    },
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

    /// The lease as the store keeps it: its state, and a claim's owner.
    pub(crate) fn decode(state: &str, owner: Option<&[u8]>) -> Option<Self> {
        match (state, owner) {
            (Self::PENDING, None) => Some(Self::Pending),
            (Self::CLAIMED, Some(owner)) => Some(Self::Claimed {
                owner: <[u8; 16]>::try_from(owner).ok()?,
            }),
            _ => None,
        }
    }

    /// The store instance that holds the upload claimed.
    #[must_use]
    pub fn owner(&self) -> Option<[u8; 16]> {
        match self {
            Self::Pending => None,
            Self::Claimed { owner } => Some(*owner),
        }
    }
}

/// A file the rows of a page name, as the deployment answered it while it ran the page: what it
/// holds, or `None` once it holds no such file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteFile {
    /// The deployment's id of the file.
    pub storage_id: String,
    pub file: Option<HostedFile>,
}

/// A file the deployment holds: its metadata, and the URL its bytes are read from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostedFile {
    /// Lowercase hex, as the device keeps every digest.
    pub sha256: String,
    pub size: i64,
    pub content_type: Option<String>,
    pub created_time: i64,
    pub url: String,
}

/// A hosted file a held page discloses whose bytes the device does not hold yet, under the
/// device's id for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingDownload {
    pub local_storage_id: String,
    pub storage_id: String,
    pub file: HostedFile,
}
