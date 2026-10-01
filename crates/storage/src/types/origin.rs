//! The payload of each originated record, in the store's record codec: one fixed column order per
//! kind. A migration reads them back to rebuild a generation, so a decoder refuses anything but the
//! exact bytes its encoder writes.
#![cfg_attr(
    not(feature = "testkit"),
    expect(
        unreachable_pub,
        reason = "reached from tests/ through the testkit feature"
    )
)]

use super::{
    FileMetadata, IdMapping, IdMappingContent, MutationCall, MutationStatus, OriginKind,
    PendingUpload, RemoteMember, ResultEntry, RowHead, ScheduledFunctionKind, ScheduledJob,
    ScheduledState, UploadLease,
};
use crate::error::StorageError;
use crate::keyspace::record::{Record, Values};

/// The identity a store partition is bound to: its key and the Convex identity JSON it was
/// authenticated with, held as the deployment sent it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentityState {
    pub identity_key: String,
    pub identity_json: Option<String>,
}

impl IdentityState {
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        Record::default()
            .text(&self.identity_key)
            .opt_text(self.identity_json.as_deref())
            .into_bytes()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        let state = Self {
            identity_key: values.text()?,
            identity_json: values.opt_text()?,
        };
        values.end()?;
        Ok(state)
    }
}

/// One originated record's payload, by kind.
#[derive(Debug, Clone, PartialEq)]
pub enum Origin {
    Identity(IdentityState),
    /// A device field, its value as Convex JSON, which the setup runner validates.
    LocalField {
        table: String,
        id: String,
        field: String,
        value: String,
    },
    Mutation {
        call: MutationCall,
        status: MutationStatus,
        result: Option<String>,
        error: Option<String>,
        commit_seq: Option<i64>,
    },
    /// A queued push, kept as the sync message the deployment is sent.
    PushEnvelope(String),
    Schedule(ScheduledJob),
    Upload(PendingUpload),
    /// A stored file, its bytes kept apart under their digest. A deleted file's record stays while
    /// its held upload still needs the bytes.
    Blob {
        metadata: FileMetadata,
        bytes_hash: Vec<u8>,
        deleted: bool,
    },
    MergeEffect {
        commit_seq: i64,
    },
    IdMapping(IdMapping),
    /// A candidate queue policy's lowest rejected commit for one identity.
    Threshold(i64),
    /// A candidate queue policy's mark on a record its rejected queue depends on.
    Marker,
    RemoteProjection(RowHead),
    RemoteMembership {
        subscription: String,
        member: RemoteMember,
    },
    RemoteResult(ResultEntry),
}

#[cold]
#[inline(never)]
fn invalid(what: &'static str) -> StorageError {
    StorageError::Decode {
        expected: what,
        index: 0,
        got: "an unknown state".to_owned(),
    }
}

impl Origin {
    pub(crate) const fn kind(&self) -> OriginKind {
        match self {
            Self::Identity(_) => OriginKind::Identity,
            Self::LocalField { .. } => OriginKind::LocalField,
            Self::Mutation { .. } => OriginKind::Mutation,
            Self::PushEnvelope(_) => OriginKind::PushEnvelope,
            Self::Schedule(_) => OriginKind::Schedule,
            Self::Upload(_) => OriginKind::Upload,
            Self::Blob { .. } => OriginKind::Blob,
            Self::MergeEffect { .. } => OriginKind::MergeEffect,
            Self::IdMapping(_) => OriginKind::IdMapping,
            Self::Threshold(_) | Self::Marker => OriginKind::CandidatePolicy,
            Self::RemoteProjection(_) => OriginKind::RemoteProjection,
            Self::RemoteMembership { .. } => OriginKind::RemoteMembership,
            Self::RemoteResult(_) => OriginKind::RemoteResult,
        }
    }

    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let record = Record::default();
        match self {
            Self::Identity(state) => return state.encode(),
            Self::PushEnvelope(envelope) => record.text(envelope),
            Self::LocalField {
                table,
                id,
                field,
                value,
            } => record.text(table).text(id).text(field).text(value),
            Self::Mutation {
                call,
                status,
                result,
                error,
                commit_seq,
            } => record
                .text(&call.mutation_id)
                .text(&call.name)
                .text(&call.args)
                .text(status.as_str())
                .opt_text(result.as_deref())
                .opt_text(error.as_deref())
                .opt_int(*commit_seq),
            Self::Schedule(job) => record
                .text(&job.job_id)
                .text(job.kind.as_str())
                .text(&job.name)
                .text(&job.args)
                .int(job.due_time)
                .text(job.state.as_str())
                .opt_int(job.state.lease_until())
                .int(job.created_time)
                .int(job.updated_time),
            Self::Upload(upload) => record
                .text(&upload.local_storage_id)
                .text(&upload.sha256)
                .int(upload.size)
                .opt_text(upload.content_type.as_deref())
                .text(upload.lease.as_str())
                .opt_text(upload.lease.owner())
                .opt_int(upload.lease.lease_until())
                .int(upload.created_time)
                .int(upload.updated_time),
            Self::Blob {
                metadata,
                bytes_hash,
                deleted,
            } => record
                .text(&metadata.storage_id)
                .text(&metadata.sha256)
                .int(metadata.size)
                .opt_text(metadata.content_type.as_deref())
                .opt_text(metadata.source.as_deref())
                .int(metadata.created_time)
                .int(metadata.updated_time)
                .bytes(bytes_hash)
                .flag(*deleted),
            Self::MergeEffect { commit_seq } => record.int(*commit_seq),
            Self::Threshold(commit_seq) => record.flag(true).int(*commit_seq),
            Self::Marker => record.flag(false),
            Self::IdMapping(mapping) => record
                .text(&mapping.table)
                .text(&mapping.local_id)
                .text(mapping.mapping.as_str())
                .opt_text(mapping.convex_id())
                .int(mapping.created_time)
                .int(mapping.updated_time),
            Self::RemoteProjection(head) => record
                .text(&head.table)
                .text(&head.local_document_id)
                .text(&head.current_rev_id)
                .text(&head.server_document_id)
                .text(&head.projection_hash)
                .opt_text(head.current_root_id.as_deref())
                .opt_text(head.current_node_id.as_deref())
                .opt_text(head.server_base.as_deref())
                .opt_text(head.server_row.as_deref())
                .real(head.logical_clock)
                .int(head.updated_time),
            Self::RemoteMembership {
                subscription,
                member,
            } => record
                .text(subscription)
                .text(&member.table)
                .text(&member.server_document_id),
            Self::RemoteResult(entry) => record
                .text(&entry.key)
                .text(&entry.function)
                .text(&entry.args)
                .text(&entry.schema_hash)
                .text(&entry.module_hash)
                .bytes(&entry.skeleton)
                .bytes(&entry.paths)
                .text(&entry.skeleton_hash)
                .real(entry.clock),
        }
        .into_bytes()
    }

    /// The payload a record of `kind` holds.
    pub fn decode(kind: i64, bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        let origin = match OriginKind::decode(kind)? {
            OriginKind::Identity => return IdentityState::decode(bytes).map(Self::Identity),
            OriginKind::PushEnvelope => Self::PushEnvelope(values.text()?),
            OriginKind::LocalField => Self::LocalField {
                table: values.text()?,
                id: values.text()?,
                field: values.text()?,
                value: values.text()?,
            },
            OriginKind::Mutation => Self::Mutation {
                call: MutationCall {
                    mutation_id: values.text()?,
                    name: values.text()?,
                    args: values.text()?,
                },
                status: MutationStatus::decode(values.text_ref()?)
                    .ok_or_else(|| invalid("mutation status"))?,
                result: values.opt_text()?,
                error: values.opt_text()?,
                commit_seq: values.opt_int()?,
            },
            OriginKind::Schedule => Self::Schedule(Self::schedule(&mut values)?),
            OriginKind::Upload => Self::Upload(Self::upload(&mut values)?),
            OriginKind::Blob => Self::Blob {
                metadata: FileMetadata {
                    storage_id: values.text()?,
                    sha256: values.text()?,
                    size: values.int()?,
                    content_type: values.opt_text()?,
                    source: values.opt_text()?,
                    created_time: values.int()?,
                    updated_time: values.int()?,
                },
                bytes_hash: values.bytes()?.to_vec(),
                deleted: values.flag()?,
            },
            OriginKind::MergeEffect => Self::MergeEffect {
                commit_seq: values.int()?,
            },
            OriginKind::IdMapping => Self::IdMapping(IdMapping {
                table: values.text()?,
                local_id: values.text()?,
                mapping: {
                    let state = values.text_ref()?;
                    IdMappingContent::decode(state, values.opt_text()?)
                        .ok_or_else(|| invalid("id mapping state"))?
                },
                created_time: values.int()?,
                updated_time: values.int()?,
            }),
            OriginKind::CandidatePolicy => {
                if values.flag()? {
                    Self::Threshold(values.int()?)
                } else {
                    Self::Marker
                }
            }
            OriginKind::RemoteProjection => Self::RemoteProjection(Self::projection(&mut values)?),
            OriginKind::RemoteMembership => Self::RemoteMembership {
                subscription: values.text()?,
                member: RemoteMember {
                    table: values.text()?,
                    server_document_id: values.text()?,
                },
            },
            OriginKind::RemoteResult => Self::RemoteResult(Self::result(&mut values)?),
        };
        values.end()?;
        Ok(origin)
    }

    fn schedule(values: &mut Values<'_>) -> Result<ScheduledJob, StorageError> {
        Ok(ScheduledJob {
            job_id: values.text()?,
            kind: ScheduledFunctionKind::decode(values.text_ref()?)
                .ok_or_else(|| invalid("scheduled function kind"))?,
            name: values.text()?,
            args: values.text()?,
            due_time: values.int()?,
            state: {
                let state = values.text_ref()?;
                ScheduledState::decode(state, values.opt_int()?)
                    .ok_or_else(|| invalid("scheduled state"))?
            },
            created_time: values.int()?,
            updated_time: values.int()?,
        })
    }

    fn upload(values: &mut Values<'_>) -> Result<PendingUpload, StorageError> {
        Ok(PendingUpload {
            local_storage_id: values.text()?,
            sha256: values.text()?,
            size: values.int()?,
            content_type: values.opt_text()?,
            lease: {
                let state = values.text_ref()?;
                let owner = values.opt_text()?;
                UploadLease::decode(state, owner, values.opt_int()?)
                    .ok_or_else(|| invalid("upload lease"))?
            },
            created_time: values.int()?,
            updated_time: values.int()?,
        })
    }

    fn projection(values: &mut Values<'_>) -> Result<RowHead, StorageError> {
        Ok(RowHead {
            table: values.text()?,
            local_document_id: values.text()?,
            current_rev_id: values.text()?,
            server_document_id: values.text()?,
            projection_hash: values.text()?,
            current_root_id: values.opt_text()?,
            current_node_id: values.opt_text()?,
            server_base: values.opt_text()?,
            server_row: values.opt_text()?,
            logical_clock: values.real()?,
            updated_time: values.int()?,
        })
    }

    fn result(values: &mut Values<'_>) -> Result<ResultEntry, StorageError> {
        Ok(ResultEntry {
            key: values.text()?,
            function: values.text()?,
            args: values.text()?,
            schema_hash: values.text()?,
            module_hash: values.text()?,
            skeleton: values.bytes()?.to_vec(),
            paths: values.bytes()?.to_vec(),
            skeleton_hash: values.text()?,
            clock: values.real()?,
        })
    }

    /// The payload digests this record keeps apart and must outlive it.
    #[must_use]
    pub fn references(&self) -> Option<&[u8]> {
        match self {
            Self::Blob { bytes_hash, .. } => Some(bytes_hash),
            _ => None,
        }
    }
}

/// Why a migration set one originated record aside. A quarantined record keeps the payload it
/// held, checked by its digest; a discarded one keeps only the digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OriginDisposition {
    pub migration_id: String,
    pub reason: String,
    pub prior_payload: Option<Vec<u8>>,
    pub prior_payload_hash: Vec<u8>,
}

impl OriginDisposition {
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        Record::default()
            .text(&self.migration_id)
            .text(&self.reason)
            .opt_bytes(self.prior_payload.as_deref())
            .bytes(&self.prior_payload_hash)
            .into_bytes()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        let disposition = Self {
            migration_id: values.text()?,
            reason: values.text()?,
            prior_payload: values.opt_bytes()?.map(<[u8]>::to_vec),
            prior_payload_hash: values.bytes()?.to_vec(),
        };
        values.end()?;
        Ok(disposition)
    }
}
