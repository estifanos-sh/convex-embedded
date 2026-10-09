use crate::error::StorageError;
use crate::guarded::Guarded;
use crate::keyspace::record::{Record, Values};
use sha2::{Digest, Sha256};

/// Permanent numeric identities for originated semantic records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i64)]
pub(crate) enum OriginKind {
    Identity = 1,
    Mutation = 4,
    PushEnvelope = 5,
    Schedule = 7,
    Upload = 8,
    Blob = 9,
    MergeEffect = 11,
    IdMapping = 12,
    /// Temporary, candidate-only queue-policy indexes. These are deleted before materialization
    /// and never become part of an active generation.
    CandidatePolicy = 13,
    /// Exact clean server projection metadata and row content. This is independent from the
    /// optimistic document/revision state and is restored before ownership edges.
    RemoteProjection = 14,
    /// One durable subscription-to-row ownership edge.
    RemoteMembership = 15,
    /// One retained authored-result cache entry.
    RemoteResult = 16,
}

impl OriginKind {
    pub(crate) fn decode(value: i64) -> Result<Self, StorageError> {
        match value {
            1 => Ok(Self::Identity),
            4 => Ok(Self::Mutation),
            5 => Ok(Self::PushEnvelope),
            7 => Ok(Self::Schedule),
            8 => Ok(Self::Upload),
            9 => Ok(Self::Blob),
            11 => Ok(Self::MergeEffect),
            12 => Ok(Self::IdMapping),
            13 => Ok(Self::CandidatePolicy),
            14 => Ok(Self::RemoteProjection),
            15 => Ok(Self::RemoteMembership),
            16 => Ok(Self::RemoteResult),
            _ => Err(StorageError::IncompatibleStore(format!(
                "unknown originated record kind {value}"
            ))),
        }
    }
}

pub(crate) const ORIGIN_FLAG_QUARANTINED: i64 = 1;
pub(crate) const ORIGIN_FLAG_DISCARDED: i64 = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OriginRecord {
    pub identity_key: String,
    pub kind: i64,
    pub record_key: Vec<u8>,
    pub flags: i64,
    pub payload: Vec<u8>,
    pub payload_hash: Vec<u8>,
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

/// One step of the candidate's queue policy: the thresholds a page of origin records found, the
/// cursor past that page, and whether collection has read the last page.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct QueuePolicy {
    pub collect_complete: bool,
    pub cursor: Option<OriginCursor>,
    /// Each identity's first queued commit the target cannot accept.
    pub thresholds: Vec<(String, i64)>,
}

/// Where the candidate's queue policy stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuePolicyState {
    pub done: bool,
    pub state: String,
    pub cursor: Option<OriginCursor>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OriginPage {
    pub records: Vec<OriginRecord>,
    pub cursor: Option<OriginCursor>,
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
    pub source_schema: super::StoreSchema,
    pub candidate_generation: i64,
    /// A stale unpublished generation must be deleted before preparation can be retried.
    pub cleanup_generation: Option<i64>,
    pub deleted_generations: Vec<i64>,
    pub required: bool,
    pub resumed: bool,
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
        OriginKind::Identity => "identity-record",
        OriginKind::Mutation => "mutation-record",
        OriginKind::PushEnvelope => "push-envelope-record",
        OriginKind::Schedule => "schedule-record",
        OriginKind::Upload => "upload-record",
        OriginKind::Blob => "blob-record+payload-sha256",
        OriginKind::MergeEffect => "merge-effect-record",
        OriginKind::IdMapping => "id-mapping-record",
        OriginKind::CandidatePolicy => "candidate-policy-record",
        OriginKind::RemoteProjection => "remote-projection-record",
        OriginKind::RemoteMembership => "remote-membership-record",
        OriginKind::RemoteResult => "remote-result-record",
    }
}

fn origin_writer_manifest() -> Vec<String> {
    [
        OriginKind::Identity,
        OriginKind::Mutation,
        OriginKind::PushEnvelope,
        OriginKind::Schedule,
        OriginKind::Upload,
        OriginKind::Blob,
        OriginKind::MergeEffect,
        OriginKind::IdMapping,
        OriginKind::CandidatePolicy,
        OriginKind::RemoteProjection,
        OriginKind::RemoteMembership,
        OriginKind::RemoteResult,
    ]
    .into_iter()
    .map(|kind| format!("{}={}", kind as i64, origin_structural_encoding(kind)))
    .collect()
}

/// The digest of a layout manifest's entries, written in the record codec.
fn manifest_hash(entries: &[String]) -> String {
    #[cfg(feature = "testkit")]
    LAYOUT_DIGESTS.with(|digests| digests.set(digests.get() + 1));
    let mut record = Record::default().int(i64::try_from(entries.len()).unwrap_or(i64::MAX));
    for entry in entries {
        record = record.text(entry);
    }
    merge::bytes::hex(&Sha256::digest(record.into_bytes()))
}

#[cfg(feature = "testkit")]
thread_local! {
    /// Layout manifests digested, so a gate counts them rather than timing an open.
    pub static LAYOUT_DIGESTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Stored schema manifests parsed.
    pub static MANIFEST_PARSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests {
    use super::{manifest_hash, origin_writer_manifest};

    /// The writer manifest names every kind a store decodes, once, each under its own encoding.
    #[test]
    fn the_writer_manifest_names_every_decodable_kind_under_a_distinct_encoding() {
        let manifest = origin_writer_manifest();
        let decodable = (0..64)
            .filter(|kind| super::OriginKind::decode(*kind).is_ok())
            .collect::<Vec<_>>();
        assert_eq!(
            manifest
                .iter()
                .map(|entry| entry.split_once('=').unwrap().0.parse::<i64>().unwrap())
                .collect::<Vec<_>>(),
            decodable
        );
        let encodings = manifest
            .iter()
            .map(|entry| entry.split_once('=').unwrap().1)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(encodings.len(), manifest.len());
        assert!(
            encodings
                .iter()
                .all(|encoding| encoding.ends_with("-record")
                    || encoding.ends_with("+payload-sha256"))
        );
    }

    #[test]
    fn origin_contract_hash_binds_each_kind_structural_encoding() {
        let manifest = origin_writer_manifest();
        let current = manifest_hash(&manifest);
        let mut changed = manifest;
        changed[0] = "1=identity-other".to_owned();
        assert_ne!(current, manifest_hash(&changed));
    }
}
