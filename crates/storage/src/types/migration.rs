use crate::error::StorageError;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt::Write;

/// Permanent numeric identities for originated semantic records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i64)]
pub enum OriginKind {
    Identity = 1,
    DeviceDocument = 2,
    LocalField = 3,
    Mutation = 4,
    PushEnvelope = 5,
    Schedule = 7,
    Upload = 8,
    Blob = 9,
    Revision = 10,
    MergeEffect = 11,
    IdMapping = 12,
    /// Temporary, candidate-only queue-policy indexes. These are deleted before materialization
    /// and never become part of an active generation.
    CandidatePolicy = 13,
    /// Exact clean server projection metadata and row content. This is independent from the
    /// optimistic document/revision state and is restored before ownership edges and cursors.
    RemoteProjection = 14,
    /// One durable subscription-to-row ownership edge.
    RemoteMembership = 15,
    /// One retained authored-result cache entry.
    RemoteResult = 16,
    /// Pull progress for one subscription. Materialization validates that all referenced state was
    /// restored before publishing this cursor.
    RemoteCursor = 17,
}

impl TryFrom<i64> for OriginKind {
    type Error = i64;

    fn try_from(value: i64) -> Result<Self, Self::Error> {
        match value {
            1 => Ok(Self::Identity),
            2 => Ok(Self::DeviceDocument),
            3 => Ok(Self::LocalField),
            4 => Ok(Self::Mutation),
            5 => Ok(Self::PushEnvelope),
            7 => Ok(Self::Schedule),
            8 => Ok(Self::Upload),
            9 => Ok(Self::Blob),
            10 => Ok(Self::Revision),
            11 => Ok(Self::MergeEffect),
            12 => Ok(Self::IdMapping),
            13 => Ok(Self::CandidatePolicy),
            14 => Ok(Self::RemoteProjection),
            15 => Ok(Self::RemoteMembership),
            16 => Ok(Self::RemoteResult),
            17 => Ok(Self::RemoteCursor),
            _ => Err(value),
        }
    }
}

pub const ORIGIN_FLAG_QUARANTINED: i64 = 1;
pub const ORIGIN_FLAG_DISCARDED: i64 = 2;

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OriginPage {
    pub records: Vec<OriginRecord>,
    pub cursor: Option<OriginCursor>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
#[serde(rename_all = "camelCase")]
pub struct StoreContract {
    pub app_schema_hash: String,
    pub bootstrap_layout_hash: String,
    pub generation_layout_hash: String,
    pub origin_writer_hash: String,
    /// Setup identity is stored independently in the bootstrap setup-plan record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup_hash: Option<String>,
}

impl StoreContract {
    #[must_use]
    pub fn for_schema(schema: &super::StoreSchema) -> Self {
        Self {
            app_schema_hash: schema.hash.clone(),
            bootstrap_layout_hash: manifest_hash(
                &crate::sql::bootstrap::bootstrap_layout_manifest(),
            ),
            generation_layout_hash: manifest_hash(
                &crate::sql::bootstrap::generation_contract_manifest(),
            ),
            origin_writer_hash: manifest_hash(&origin_writer_manifest()),
            setup_hash: None,
        }
    }

    pub fn hash(&self) -> Result<String, serde_json::Error> {
        serde_json::to_vec(self).map(|bytes| sha256_hex(&bytes))
    }

    #[must_use]
    pub(crate) fn has_exact_current_layout(&self) -> bool {
        self.bootstrap_layout_hash
            == manifest_hash(&crate::sql::bootstrap::bootstrap_layout_manifest())
            && self.generation_layout_hash
                == manifest_hash(&crate::sql::bootstrap::generation_contract_manifest())
            && self.origin_writer_hash == manifest_hash(&origin_writer_manifest())
            && self.setup_hash.is_none()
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
    pub setup_complete: bool,
    pub source_contract_hash: String,
    pub target_contract_hash: String,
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

fn json_decode(payload: &[u8]) -> Result<serde_json::Value, StorageError> {
    serde_json::from_slice(payload).map_err(|error| StorageError::Decode {
        expected: "originated record JSON",
        index: 0,
        got: error.to_string(),
    })
}

fn json_encode(value: &serde_json::Value) -> Result<Vec<u8>, StorageError> {
    serde_json::to_vec(value).map_err(|error| StorageError::Unsatisfiable(error.to_string()))
}

pub(crate) fn origin_decode(
    kind: i64,
    payload: &[u8],
) -> Result<(OriginKind, serde_json::Value), StorageError> {
    let kind = OriginKind::try_from(kind).map_err(|unknown| {
        StorageError::IncompatibleStore(format!("unknown originated record kind {unknown}"))
    })?;
    let value = match kind {
        OriginKind::Identity
        | OriginKind::DeviceDocument
        | OriginKind::LocalField
        | OriginKind::Mutation
        | OriginKind::PushEnvelope
        | OriginKind::Schedule
        | OriginKind::Upload
        | OriginKind::Blob
        | OriginKind::Revision
        | OriginKind::MergeEffect
        | OriginKind::IdMapping
        | OriginKind::CandidatePolicy
        | OriginKind::RemoteProjection
        | OriginKind::RemoteMembership
        | OriginKind::RemoteResult
        | OriginKind::RemoteCursor => json_decode(payload)?,
    };
    Ok((kind, value))
}

pub(crate) fn origin_encode(
    kind: OriginKind,
    value: &serde_json::Value,
) -> Result<Vec<u8>, StorageError> {
    match kind {
        OriginKind::Identity
        | OriginKind::DeviceDocument
        | OriginKind::LocalField
        | OriginKind::Mutation
        | OriginKind::PushEnvelope
        | OriginKind::Schedule
        | OriginKind::Upload
        | OriginKind::Blob
        | OriginKind::Revision
        | OriginKind::MergeEffect
        | OriginKind::IdMapping
        | OriginKind::CandidatePolicy
        | OriginKind::RemoteProjection
        | OriginKind::RemoteMembership
        | OriginKind::RemoteResult
        | OriginKind::RemoteCursor => json_encode(value),
    }
}

fn origin_structural_encoding(kind: OriginKind) -> &'static str {
    match kind {
        OriginKind::Identity => "identity-json",
        OriginKind::DeviceDocument => "device-document-json",
        OriginKind::LocalField => "local-field-json",
        OriginKind::Mutation => "mutation-json",
        OriginKind::PushEnvelope => "push-envelope-json",
        OriginKind::Schedule => "schedule-json",
        OriginKind::Upload => "upload-json",
        OriginKind::Blob => "blob-json+payload-sha256",
        OriginKind::Revision => "revision-json+payload-sha256",
        OriginKind::MergeEffect => "merge-effect-json",
        OriginKind::IdMapping => "id-mapping-json",
        OriginKind::CandidatePolicy => "candidate-policy-json",
        OriginKind::RemoteProjection => "remote-projection-json",
        OriginKind::RemoteMembership => "remote-membership-json",
        OriginKind::RemoteResult => "remote-result-json",
        OriginKind::RemoteCursor => "remote-cursor-json",
    }
}

fn origin_writer_manifest() -> Vec<(i64, &'static str)> {
    [
        OriginKind::Identity,
        OriginKind::DeviceDocument,
        OriginKind::LocalField,
        OriginKind::Mutation,
        OriginKind::PushEnvelope,
        OriginKind::Schedule,
        OriginKind::Upload,
        OriginKind::Blob,
        OriginKind::Revision,
        OriginKind::MergeEffect,
        OriginKind::IdMapping,
        OriginKind::CandidatePolicy,
        OriginKind::RemoteProjection,
        OriginKind::RemoteMembership,
        OriginKind::RemoteResult,
        OriginKind::RemoteCursor,
    ]
    .into_iter()
    .map(|kind| (kind as i64, origin_structural_encoding(kind)))
    .collect()
}

fn manifest_hash<T: Serialize>(value: &T) -> String {
    let bytes = serde_json::to_vec(value).expect("static manifest is serializable");
    sha256_hex(&bytes)
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .fold(String::with_capacity(64), |mut output, byte| {
            write!(output, "{byte:02x}").expect("writing to a string cannot fail");
            output
        })
}

#[cfg(test)]
mod tests {
    use super::{manifest_hash, origin_writer_manifest};

    #[test]
    fn origin_contract_hash_binds_each_kind_structural_encoding() {
        let manifest = origin_writer_manifest();
        let current = manifest_hash(&manifest);
        let mut changed = manifest;
        changed[0].1 = "identity-other";
        assert_ne!(current, manifest_hash(&changed));
    }
}
