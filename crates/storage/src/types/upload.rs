#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileMetadata {
    pub storage_id: String,
    pub sha256: String,
    pub size: i64,
    pub content_type: Option<String>,
    /// docs/spec/fields/sealed.yaml, Served
    pub url: Option<String>,
    pub created_time: i64,
    pub updated_time: i64,
    /// docs/spec/fields/sealed.yaml, Stated
    pub sealed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileStoreInput {
    pub storage_id: String,
    pub content_type: Option<String>,
    pub sha256: Option<String>,
    pub created_time: i64,
    pub updated_time: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingUpload {
    pub local_storage_id: String,
    pub sha256: String,
    pub size: i64,
    pub content_type: Option<String>,
    /// docs/spec/fields/sealed.yaml, Stated
    pub sealed: bool,
    pub lease: super::Lease,
    pub receipt: Option<UploadReceipt>,
    pub created_time: i64,
    pub updated_time: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadReceipt {
    pub storage_id: String,
    pub replica: [u8; 16],
}

impl UploadReceipt {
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

    pub(crate) fn holds(&self, identity: &str, upload: &PendingUpload) -> bool {
        self.identity == identity
            && self.local_storage_id == upload.local_storage_id
            && upload.lease.held(self.owner)
    }
}

impl PendingUpload {
    #[must_use]
    pub fn place(&self) -> UploadPlace {
        UploadPlace {
            unposted: self.receipt.is_none(),
            created_time: self.created_time,
            local_storage_id: self.local_storage_id.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadPlace {
    pub(crate) unposted: bool,
    pub(crate) created_time: i64,
    pub(crate) local_storage_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UploadLeaseWrite {
    Claimed {
        now_ms: i64,
        after: Option<UploadPlace>,
        posting: std::sync::Arc<[UploadClaim]>,
    },
    Unclaimed {
        local_storage_id: String,
        now_ms: i64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteFile {
    pub storage_id: String,
    pub file: RemoteFileState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteFileState {
    Hosted(HostedFile),
    Gone,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostedFile {
    pub sha256: String,
    pub size: i64,
    pub content_type: Option<String>,
    pub created_time: i64,
    pub url: String,
    /// docs/spec/fields/sealed.yaml, Stated
    pub sealed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingDownload {
    pub local_storage_id: String,
    pub storage_id: String,
    pub file: HostedFile,
}
