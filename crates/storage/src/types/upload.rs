#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileMetadata {
    pub storage_id: String,
    pub sha256: String,
    pub size: i64,
    pub content_type: Option<String>,
    /// docs/spec/files/hosted.yaml, Dated
    pub created_time: Option<i64>,
    pub updated_time: i64,
    pub state: FileState,
}

impl FileMetadata {
    /// docs/spec/fields/sealed.yaml, Stated
    #[must_use]
    pub fn sealed(&self) -> bool {
        self.state
            .seal()
            .is_some_and(|seal| *seal != FileSeal::Plain)
    }

    /// docs/spec/files/hosted.yaml, Install
    #[must_use]
    pub const fn held(&self) -> bool {
        matches!(
            self.state,
            FileState::Held { .. } | FileState::Own { .. } | FileState::Local
        )
    }

    /// docs/spec/files/hosted.yaml, Install
    pub(crate) const fn awaited(&self) -> bool {
        matches!(self.state, FileState::Awaited { .. })
    }
}

/// docs/spec/files/hosted.yaml, Leaves
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileState {
    Described,
    Awaited {
        url: String,
        seal: FileSeal,
    },
    /// docs/spec/fields/sealed.yaml, Served
    Held {
        seal: FileSeal,
        stored: bool,
    },
    Own {
        seal: FileSeal,
    },
    /// docs/spec/files/storage.yaml, Local
    Local,
}

impl FileState {
    #[must_use]
    pub const fn seal(&self) -> Option<&FileSeal> {
        match self {
            Self::Described | Self::Local => None,
            Self::Awaited { seal, .. } | Self::Held { seal, .. } | Self::Own { seal } => Some(seal),
        }
    }
}

/// docs/spec/fields/sealed.yaml, Stated
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileSeal {
    Plain,
    Sealed,
    Under { table: String, row: String },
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
}

/// docs/spec/sync/remote.yaml, Tabled
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UploadClaims {
    by_upload: std::collections::BTreeMap<String, Vec<(String, [u8; 16])>>,
}

impl UploadClaims {
    pub fn insert(&mut self, claim: &UploadClaim) {
        self.by_upload
            .entry(claim.local_storage_id.clone())
            .or_default()
            .push((claim.identity.clone(), claim.owner));
    }

    pub fn remove(&mut self, claim: &UploadClaim) {
        let Some(held) = self.by_upload.get_mut(&claim.local_storage_id) else {
            return;
        };
        if let Some(at) = held
            .iter()
            .position(|(identity, owner)| *identity == claim.identity && *owner == claim.owner)
        {
            held.swap_remove(at);
        }
        if held.is_empty() {
            self.by_upload.remove(&claim.local_storage_id);
        }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.by_upload.values().map(Vec::len).sum()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.by_upload.is_empty()
    }

    pub(crate) fn holds(&self, identity: &str, upload: &PendingUpload) -> bool {
        self.by_upload
            .get(upload.local_storage_id.as_str())
            .is_some_and(|held| {
                held.iter()
                    .any(|(by, owner)| by == identity && upload.lease.held(*owner))
            })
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
        posting: std::sync::Arc<UploadClaims>,
    },
    Unclaimed {
        local_storage_id: String,
        now_ms: i64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteFile {
    pub storage_id: String,
    pub file: HostedFile,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostedFile {
    pub sha256: String,
    pub size: i64,
    pub content_type: Option<String>,
    /// docs/spec/files/hosted.yaml, Dated
    pub created_time: Option<i64>,
    pub served: Option<ServedFile>,
}

/// docs/spec/files/hosted.yaml, Rows
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServedFile {
    pub url: String,
    pub seal: FileSeal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingDownload {
    pub local_storage_id: String,
    pub sha256: String,
    pub size: i64,
    pub url: String,
}
