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
    pub lease: super::Lease,
    pub receipt: Option<UploadReceipt>,
    pub created_time: i64,
    pub updated_time: i64,
}

/// The file an upload's POST stored, kept from the POST's answer until the deployment binds it:
/// the storage id the upload URL answered and the replica whose reservation issued that URL. A
/// retry binds this file instead of posting the bytes again, which would leave it stored and
/// bound to nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadReceipt {
    pub storage_id: String,
    pub replica: [u8; 16],
}

impl UploadReceipt {
    /// The receipt as the store keeps it: the replica's bytes, then the storage id.
    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(self.replica.len() + self.storage_id.len());
        bytes.extend_from_slice(&self.replica);
        bytes.extend_from_slice(self.storage_id.as_bytes());
        bytes
    }

    pub(crate) fn decode(bytes: &[u8]) -> Option<Self> {
        let (replica, storage_id) = bytes.split_at_checked(16)?;
        Some(Self {
            storage_id: std::str::from_utf8(storage_id).ok()?.to_owned(),
            replica: <[u8; 16]>::try_from(replica).ok()?,
        })
    }
}

/// The claim one stay took on one upload in one partition, captured as its POST is issued: all
/// that POST's answer may touch, wherever the store stands when it arrives. Only the store mints
/// one, from an upload the stay holds claimed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadClaim {
    pub(crate) identity: String,
    pub(crate) local_storage_id: String,
    pub(crate) owner: [u8; 16],
}

impl UploadClaim {
    #[must_use]
    pub fn local_storage_id(&self) -> &str {
        &self.local_storage_id
    }

    /// Whether `upload`, in the partition `identity`, is the one this claim holds.
    pub(crate) fn holds(&self, identity: &str, upload: &PendingUpload) -> bool {
        self.identity == identity
            && self.local_storage_id == upload.local_storage_id
            && upload.lease.held(self.owner)
    }
}

impl PendingUpload {
    /// Where the upload stands in claim order.
    #[must_use]
    pub fn place(&self) -> UploadPlace {
        UploadPlace {
            unposted: self.receipt.is_none(),
            created_time: self.created_time,
            local_storage_id: self.local_storage_id.clone(),
        }
    }
}

/// An upload's place in claim order (one holding a receipt first, then by creation time and id),
/// which a walk of the queue claims past.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadPlace {
    pub(crate) unposted: bool,
    pub(crate) created_time: i64,
    pub(crate) local_storage_id: String,
}

/// Exact target states for an upload-lease lifecycle write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UploadLeaseWrite {
    /// Claims the next pending upload past `after`, or one an ended stay claimed, passing every
    /// upload a claim in `posting` holds: its POST is still unanswered.
    Claimed {
        now_ms: i64,
        after: Option<UploadPlace>,
        posting: std::sync::Arc<[UploadClaim]>,
    },
    Pending {
        local_storage_id: String,
        now_ms: i64,
    },
}

/// A file a row a page carries names, as the deployment answered it while it ran the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteFile {
    /// The deployment's id of the file.
    pub storage_id: String,
    pub file: RemoteFileState,
}

/// What the deployment answered of a file a page names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteFileState {
    /// What the deployment holds of it.
    Hosted(HostedFile),
    /// The deployment holds no such file.
    Gone,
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
    /// Its URL answered bytes that are not the file's size and sha256, which reading again
    /// repeats: it is read no more until a page answers the file otherwise
    /// (docs/spec/files/hosted.yaml, Refused).
    pub refused: bool,
}
