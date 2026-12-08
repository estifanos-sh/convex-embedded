use crate::error::StorageError;
use crate::guarded::Guarded;
use crate::keyspace::record::{Record, Values};

/// Permanent numeric identities for originated records: what the device alone holds that no
/// generation's tables keep, so a migration carries it from the origin log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i64)]
pub(crate) enum OriginKind {
    /// A queued push's envelope, which the push queue names and only this record holds.
    PushEnvelope = 5,
    /// Temporary, candidate-only queue-policy indexes. These are deleted before materialization
    /// and never become part of an active generation.
    CandidatePolicy = 13,
    /// The row the deployment last accepted for a synced row a pending local write stands on,
    /// with its head: the documents hold the write, so only this record holds what a refusal
    /// restores. A row no pending write stands on has none.
    RemoteProjection = 14,
    /// A row's queued base: its image in the first push the store held for it since the queue was
    /// last empty, which every image a held push names the row with is kept against but one of a
    /// row its push inserts. A partition holding no push has none.
    QueuedBase = 15,
    /// The runtimes the pushes a partition holds ran under, each held once; a partition holding
    /// no push has none.
    QueuedRuntimes = 17,
    /// The worker whose page made a queued push, when its call crossed to the leader from a
    /// follower's (docs/spec/sync/hosted.yaml, Logs).
    PushAuthor = 18,
    /// The rows of tables holding held fields a queued push's run read, which its record is
    /// handed by need (docs/spec/fields/log.yaml, Reads).
    PushReads = 19,
    /// The room frames a queued push carries, each its keyring root, signed header and signature,
    /// built in the commit of its write (docs/spec/sync/peers.yaml, Ranked).
    PushFrames = 20,
    /// What a queued push's run wrote, by row, which its room frames frame and its settlement
    /// advances the row's accepted copy by (docs/spec/sync/peers.yaml, Effects).
    PushWritten = 21,
    /// The sealed fields a queued push's run sealed again to a moved row's new audience
    /// (docs/spec/sync/peers.yaml, Departed).
    PushSwaps = 22,
}

impl OriginKind {
    pub(crate) const ALL: [Self; 10] = [
        Self::PushEnvelope,
        Self::CandidatePolicy,
        Self::RemoteProjection,
        Self::QueuedBase,
        Self::QueuedRuntimes,
        Self::PushAuthor,
        Self::PushReads,
        Self::PushFrames,
        Self::PushWritten,
        Self::PushSwaps,
    ];

    pub(crate) fn decode(value: i64) -> Result<Self, StorageError> {
        match value {
            5 => Ok(Self::PushEnvelope),
            13 => Ok(Self::CandidatePolicy),
            14 => Ok(Self::RemoteProjection),
            15 => Ok(Self::QueuedBase),
            17 => Ok(Self::QueuedRuntimes),
            18 => Ok(Self::PushAuthor),
            19 => Ok(Self::PushReads),
            20 => Ok(Self::PushFrames),
            21 => Ok(Self::PushWritten),
            22 => Ok(Self::PushSwaps),
            _ => Err(StorageError::IncompatibleStore(format!(
                "unknown originated record kind {value}"
            ))),
        }
    }
}

pub(crate) const ORIGIN_FLAG_QUARANTINED: i64 = 1;
pub(crate) const ORIGIN_FLAG_DISCARDED: i64 = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OriginRecord {
    pub identity_key: String,
    pub kind: i64,
    pub record_key: Vec<u8>,
    pub flags: i64,
    pub payload: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OriginCursor {
    pub identity_key: String,
    pub kind: i64,
    pub record_key: Vec<u8>,
}

impl OriginCursor {
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        Record::default()
            .text(&self.identity_key)
            .int(self.kind)
            .bytes(&self.record_key)
            .into_bytes()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        let cursor = Self::read(&mut values)?;
        values.end()?;
        Ok(cursor)
    }

    pub(crate) fn read(values: &mut Values<'_>) -> Result<Self, StorageError> {
        Ok(Self {
            identity_key: values.text()?,
            kind: values.int()?,
            record_key: values.bytes()?.to_vec(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreContract {
    pub app_schema_hash: String,
    pub bootstrap_layout_hash: String,
    pub generation_layout_hash: String,
    pub origin_writer_hash: String,
}

impl StoreContract {
    pub(crate) fn encode(&self) -> Vec<u8> {
        Record::default()
            .text(&self.app_schema_hash)
            .text(&self.bootstrap_layout_hash)
            .text(&self.generation_layout_hash)
            .text(&self.origin_writer_hash)
            .into_bytes()
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        Ok(Self {
            app_schema_hash: values.text()?,
            bootstrap_layout_hash: values.text()?,
            generation_layout_hash: values.text()?,
            origin_writer_hash: values.text()?,
        })
    }
}

/// The physical layout this build writes: a digest of each of its static manifests. Nothing a
/// store holds changes them, so each process digests them once.
struct Layout {
    bootstrap: String,
    generation: String,
    origin_writer: String,
}

impl Layout {
    // A `Guarded` rather than a `OnceLock`: the WASM build links the mutex already, and `Once`
    // would add its own std machinery to the shipped artifact.
    fn current() -> &'static Self {
        static CURRENT: Guarded<Option<&'static Layout>> = Guarded::new(None);
        let mut current = CURRENT.lock();
        if let Some(layout) = *current {
            return layout;
        }
        let layout: &'static Self = Box::leak(Box::new(Self {
            bootstrap: manifest_hash(&crate::keyspace::bootstrap::manifest()),
            generation: manifest_hash(&crate::keyspace::table::Table::generation_manifest()),
            origin_writer: manifest_hash(&origin_writer_manifest()),
        }));
        *current = Some(layout);
        layout
    }
}

impl StoreContract {
    #[must_use]
    pub(crate) fn for_schema(schema: &super::StoreSchema) -> Self {
        let layout = Layout::current();
        Self {
            app_schema_hash: schema.hash.clone(),
            bootstrap_layout_hash: layout.bootstrap.clone(),
            generation_layout_hash: layout.generation.clone(),
            origin_writer_hash: layout.origin_writer.clone(),
        }
    }

    #[must_use]
    pub(crate) fn has_exact_current_layout(&self) -> bool {
        let layout = Layout::current();
        self.bootstrap_layout_hash == layout.bootstrap
            && self.generation_layout_hash == layout.generation
            && self.origin_writer_hash == layout.origin_writer
    }

    /// Reader coverage is a runtime capability, not a reason to rewrite a store. Everything else
    /// is persisted candidate identity.
    #[must_use]
    pub(crate) fn has_same_candidate_identity(&self, other: &Self) -> bool {
        self.app_schema_hash == other.app_schema_hash
            && self.bootstrap_layout_hash == other.bootstrap_layout_hash
            && self.generation_layout_hash == other.generation_layout_hash
            && self.origin_writer_hash == other.origin_writer_hash
    }
}

#[derive(Debug, Clone)]
pub struct MigrationCandidate {
    pub active_generation: i64,
    pub candidate_generation: i64,
    /// A stale unpublished generation must be deleted before preparation can be retried.
    pub cleanup_generation: Option<i64>,
    pub deleted_generations: Vec<i64>,
    pub required: bool,
}

/// Result of one crash-durable, bounded candidate lifecycle transaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MigrationStep {
    /// True only after the phase's durable completion marker has committed.
    pub done: bool,
    /// Semantic records processed by this transaction. Zero is valid for phase transitions.
    pub records: usize,
}

fn origin_structural_encoding(kind: OriginKind) -> &'static str {
    match kind {
        OriginKind::PushEnvelope => "push-envelope-record",
        OriginKind::CandidatePolicy => "candidate-policy-record",
        OriginKind::RemoteProjection => "remote-projection-standing-record",
        OriginKind::QueuedBase => "queued-base-record",
        OriginKind::QueuedRuntimes => "queued-runtimes-record",
        OriginKind::PushAuthor => "push-author-record",
        OriginKind::PushReads => "push-reads-record",
        OriginKind::PushFrames => "push-frames-record",
        OriginKind::PushWritten => "push-written-record",
        OriginKind::PushSwaps => "push-swaps-record",
    }
}

fn origin_writer_manifest() -> Vec<String> {
    OriginKind::ALL
        .into_iter()
        .map(|kind| format!("{}={}", kind as i64, origin_structural_encoding(kind)))
        .collect()
}

/// The digest of a layout manifest's entries, written in the record codec.
fn manifest_hash(entries: &[String]) -> String {
    let mut record = Record::default().int(i64::try_from(entries.len()).unwrap_or(i64::MAX));
    for entry in entries {
        record = record.text(entry);
    }
    value::Hex::encode(&value::Domain::LAYOUT.hash(&record.into_bytes()))
}
