use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub struct QueuedPush {
    pub push: super::push::Push,
    /// docs/spec/fields/log.yaml, Reads
    pub reads: Vec<(String, String)>,
    /// docs/spec/sync/peers.yaml, Waited
    pub shown: Vec<(String, String)>,
    /// docs/spec/fields/log.yaml, Prepared
    pub unfolded: Vec<(String, String, String)>,
    /// docs/spec/sync/peers.yaml, Ranked
    pub frames: Vec<crate::room::Pushed>,
    /// docs/spec/fields/sealed.yaml, Image
    pub sealed: Vec<SealedImage>,
}

/// docs/spec/fields/sealed.yaml, Image
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealedImage {
    pub table: String,
    pub row: String,
    pub field: String,
    pub reads: Vec<[u8; 32]>,
    pub envelope: Vec<u8>,
}

/// docs/spec/sync/keys.yaml, Borne
#[derive(Debug, Clone, PartialEq)]
pub struct Borne {
    pub seq: i64,
    pub counter: u64,
    pub inserts: Vec<super::push::Insert>,
    pub deleted: Vec<(String, String)>,
}

/// docs/spec/mutations/online.yaml, Offline
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Forwarded {
    /// docs/spec/runtime/kernel.yaml, Barred
    pub barrier: i64,
}

/// docs/spec/sync/peers.yaml, Effects
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Writes {
    pub images: Vec<super::push::Image>,
    pub unset: Vec<super::push::Unset>,
}

impl Writes {
    #[must_use]
    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut out = value::Writer::new();
        out.list(&self.images, &mut |out, image| image.encode(out));
        out.list(&self.unset, &mut |out, unset| unset.encode(out));
        out.finish()
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, value::Refusal> {
        let mut input = value::Reader::new(bytes);
        let written = Self {
            images: input.list(&mut |input| super::push::Image::decode(input))?,
            unset: input.list(&mut |input| super::push::Unset::decode(input))?,
        };
        input.finish()?;
        Ok(written)
    }

    #[must_use]
    pub(crate) fn rows(&self) -> BTreeMap<(&str, &str), (&value::Object, &[String])> {
        let mut unset = self.unset.iter().peekable();
        self.images
            .iter()
            .enumerate()
            .filter_map(|(at, image)| {
                let fields = unset
                    .next_if(|unset| usize::try_from(unset.image) == Ok(at))
                    .map_or(&[][..], |unset| unset.fields.as_slice());
                match image {
                    super::push::Image::Value {
                        table,
                        row_id,
                        value: value::Value::Object(set),
                        ..
                    } => Some(((table.as_str(), row_id.as_str()), (set, fields))),
                    _ => None,
                }
            })
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CommitSource {
    Local,
    Remote,
    Device,
}

/// docs/spec/storage/outbox.md, Kept, Restored
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CommitKept {
    Carried,
    Restored,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CommitChanges {
    Rows,
    Omit,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CommitPush {
    pub(crate) mutation_id: String,
    pub(crate) record: super::push::Push,
    pub(crate) now_ms: i64,
    pub(crate) author: Option<String>,
    pub after_images_commit_ts: bool,
    /// docs/spec/fields/base.yaml, Device
    pub(crate) handed: super::run::Handed,
    pub(crate) declared: Vec<(String, String)>,
    /// docs/spec/fields/log.yaml, Reads
    pub(crate) reads: Vec<(String, String)>,
    /// docs/spec/sync/peers.yaml, Waited
    pub(crate) shown: Vec<(String, String)>,
    pub(crate) written: Writes,
    /// docs/spec/fields/sealed.yaml, Image
    pub(crate) sealed: Vec<SealedImage>,
    /// docs/spec/storage/outbox.md, Seals
    pub(crate) seals: crate::outbox::Seals,
    /// docs/spec/storage/outbox.md, Parked
    pub(crate) parked: bool,
    /// docs/spec/storage/outbox.md, Claim, Reconcile
    pub(crate) under: Under,
    /// docs/spec/sync/reclaim.yaml, Fresh
    pub(crate) replica: Option<crate::keyspace::replicas::ReplicaRecord>,
}

/// docs/spec/storage/outbox.md, Claim, Reconcile
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Under {
    Current,
    Claimed(crate::outbox::Claim),
}

impl Under {
    pub(crate) const fn claim(&self) -> Option<&crate::outbox::Claim> {
        match self {
            Self::Current => None,
            Self::Claimed(claim) => Some(claim),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum CommitMutation {
    None,
    Terminal {
        owner: String,
        mutation_id: String,
        result: value::Value,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct CommitOptions {
    pub(crate) source: CommitSource,
    pub(crate) mutation: CommitMutation,
    pub push: Option<CommitPush>,
    pub(crate) changes: CommitChanges,
    pub(crate) kept: CommitKept,
    pub commit_ts: bool,
    pub mutation_result_commit_ts: bool,
}

impl Default for CommitOptions {
    fn default() -> Self {
        Self {
            source: CommitSource::Local,
            mutation: CommitMutation::None,
            push: None,
            changes: CommitChanges::Rows,
            kept: CommitKept::Carried,
            commit_ts: false,
            mutation_result_commit_ts: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CommitResult {
    pub commit_seq: i64,
    pub commit_ts: Option<i64>,
    pub rows: Vec<super::doc::RowKey>,
    pub maintenance: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MutationRecord {
    pub error: Option<String>,
    pub mutation_id: String,
    pub result: Option<value::Value>,
    pub status: MutationStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MutationStatus {
    Committed,
    Failed,
    Sent,
}

impl MutationStatus {
    #[must_use]
    pub(crate) const fn ordinal(self) -> i64 {
        match self {
            Self::Committed => 0,
            Self::Failed => 1,
            Self::Sent => 2,
        }
    }

    #[must_use]
    pub(crate) const fn decode(ordinal: i64) -> Option<Self> {
        match ordinal {
            0 => Some(Self::Committed),
            1 => Some(Self::Failed),
            2 => Some(Self::Sent),
            _ => None,
        }
    }
}

pub type Digest = value::Digest;
