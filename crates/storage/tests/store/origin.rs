//! origin — the laws of the record codec every originated record, its disposition and the
//! migration cursors are kept in, over drawn records of every kind:
//!
//! - Round trip: decoding what was encoded gives back the same record.
//! - Truncation: every strict prefix of an encoding is refused as a decode error.
//! - Garbling: bytes with one byte changed, or one appended, are refused as a decode error or read
//!   as the one record that encodes to exactly those bytes; nothing else decodes.
//!
//! Run with `--features testkit`.

use crate::support::codec::laws;
use hegel::generators as gs;
use hegel::{Hegel, TestCase};
use storage::testkit::{IdentityState, Origin, OriginCursor, OriginDisposition, QueuePolicyCursor};
use storage::{
    FileMetadata, IdMapping, IdMappingContent, MutationCall, MutationStatus, PendingUpload,
    RemoteMember, ResultEntry, RowHead, ScheduledFunctionKind, ScheduledJob, ScheduledState,
    UploadLease,
};

fn text(tc: &TestCase) -> String {
    tc.draw(gs::text().max_size(12))
}

fn opt_text(tc: &TestCase) -> Option<String> {
    tc.draw(gs::booleans()).then(|| text(tc))
}

fn int(tc: &TestCase) -> i64 {
    tc.draw(gs::integers::<i64>())
}

fn bytes(tc: &TestCase) -> Vec<u8> {
    tc.draw(gs::vecs(gs::integers::<u8>()).max_size(40))
}

/// Any binary64 but NaN, which no record equals after a round trip.
fn real(tc: &TestCase) -> f64 {
    let real = f64::from_bits(tc.draw(gs::integers::<u64>()));
    if real.is_nan() {
        0.5
    } else {
        real
    }
}

fn schedule(tc: &TestCase) -> ScheduledJob {
    ScheduledJob {
        job_id: text(tc),
        kind: if tc.draw(gs::booleans()) {
            ScheduledFunctionKind::Mutation
        } else {
            ScheduledFunctionKind::Action
        },
        name: text(tc),
        args: storage::Value::String(text(tc)),
        due_time: int(tc),
        state: match tc.draw(gs::integers::<u8>().max_value(4)) {
            0 => ScheduledState::Pending,
            1 => ScheduledState::Running {
                owner: tc
                    .draw(gs::booleans())
                    .then(|| tc.draw(gs::vecs(gs::integers::<u8>()).min_size(16).max_size(16)))
                    .map(|bytes| <[u8; 16]>::try_from(bytes).expect("16 bytes")),
            },
            2 => ScheduledState::Complete,
            3 => ScheduledState::Canceled,
            _ => ScheduledState::Failed,
        },
        created_time: int(tc),
        updated_time: int(tc),
    }
}

fn upload(tc: &TestCase) -> PendingUpload {
    PendingUpload {
        local_storage_id: text(tc),
        sha256: text(tc),
        size: int(tc),
        content_type: opt_text(tc),
        lease: if tc.draw(gs::booleans()) {
            UploadLease::Pending
        } else {
            UploadLease::Claimed {
                owner: <[u8; 16]>::try_from(
                    tc.draw(gs::vecs(gs::integers::<u8>()).min_size(16).max_size(16)),
                )
                .expect("16 bytes"),
            }
        },
        created_time: int(tc),
        updated_time: int(tc),
    }
}

fn mapping(tc: &TestCase) -> IdMapping {
    IdMapping {
        table: text(tc),
        local_id: text(tc),
        mapping: match tc.draw(gs::integers::<u8>().max_value(2)) {
            0 => IdMappingContent::Local,
            1 => IdMappingContent::Mapped {
                convex_id: text(tc),
            },
            _ => IdMappingContent::Deleted {
                convex_id: opt_text(tc),
            },
        },
        created_time: int(tc),
        updated_time: int(tc),
    }
}

fn head(tc: &TestCase) -> RowHead {
    RowHead {
        table: text(tc),
        local_document_id: text(tc),
        current_rev_id: text(tc),
        server_document_id: text(tc),
        projection_hash: text(tc),
        current_root_id: opt_text(tc),
        current_node_id: opt_text(tc),
        server_base: opt_text(tc),
        server_row: opt_text(tc).map(storage::Value::String),
        logical_clock: real(tc),
        updated_time: int(tc),
    }
}

fn result(tc: &TestCase) -> ResultEntry {
    ResultEntry {
        key: text(tc),
        skeleton: storage::Value::Bytes(bytes(tc)),
        rows: (0..tc.draw(gs::integers::<u8>().max_value(3)))
            .map(|_| storage::ResultRow {
                path: text(tc),
                table: text(tc),
                row_id: text(tc),
            })
            .collect(),
        members: (0..tc.draw(gs::integers::<u8>().max_value(3)))
            .map(|_| storage::RemoteMember {
                table: text(tc),
                server_document_id: text(tc),
            })
            .collect(),
        skeleton_hash: text(tc),
    }
}

fn origin(tc: &TestCase) -> Origin {
    match tc.draw(gs::integers::<u8>().max_value(12)) {
        0 => Origin::Identity(IdentityState {
            identity_key: text(tc),
            identity: opt_text(tc).map(storage::Value::String),
        }),
        1 => Origin::Mutation {
            call: MutationCall {
                args: storage::Value::String(text(tc)),
                mutation_id: text(tc),
                name: text(tc),
            },
            status: match tc.draw(gs::integers::<u8>().max_value(3)) {
                0 => MutationStatus::Accepted,
                1 => MutationStatus::Committed,
                2 => MutationStatus::Failed,
                _ => MutationStatus::Rejected,
            },
            result: opt_text(tc).map(storage::Value::String),
            error: opt_text(tc),
            commit_seq: tc.draw(gs::booleans()).then(|| int(tc)),
        },
        2 => Origin::PushEnvelope(text(tc).into_bytes()),
        3 => Origin::Schedule(schedule(tc)),
        4 => Origin::Upload(upload(tc)),
        5 => Origin::Blob {
            metadata: FileMetadata {
                storage_id: text(tc),
                sha256: text(tc),
                size: int(tc),
                content_type: opt_text(tc),
                source: opt_text(tc),
                created_time: int(tc),
                updated_time: int(tc),
            },
            bytes_hash: bytes(tc),
            deleted: tc.draw(gs::booleans()),
        },
        6 => Origin::MergeEffect {
            commit_seq: int(tc),
        },
        7 => Origin::IdMapping(mapping(tc)),
        8 => Origin::Threshold(int(tc)),
        9 => Origin::Marker,
        10 => Origin::RemoteProjection(head(tc)),
        11 => Origin::RemoteMembership {
            subscription: text(tc),
            member: RemoteMember {
                table: text(tc),
                server_document_id: text(tc),
            },
        },
        _ => Origin::RemoteResult(result(tc)),
    }
}

/// The kind number each record is filed under in the origin log.
fn kind(origin: &Origin) -> i64 {
    match origin {
        Origin::Identity(_) => 1,
        Origin::Mutation { .. } => 4,
        Origin::PushEnvelope(_) => 5,
        Origin::Schedule(_) => 7,
        Origin::Upload(_) => 8,
        Origin::Blob { .. } => 9,
        Origin::MergeEffect { .. } => 11,
        Origin::IdMapping(_) => 12,
        Origin::Threshold(_) | Origin::Marker => 13,
        Origin::RemoteProjection(_) => 14,
        Origin::RemoteMembership { .. } => 15,
        Origin::RemoteResult(_) => 16,
    }
}

/// Law: every originated record round-trips, and truncated or garbled bytes are refused or read
/// only as the record they exactly encode.
#[test]
fn every_originated_record_round_trips_and_refuses_damaged_bytes() {
    Hegel::new(|tc: TestCase| {
        let origin = origin(&tc);
        let kind = kind(&origin);
        laws(
            &tc,
            &origin,
            &origin.encode(),
            &|bytes| Origin::decode(kind, bytes),
            &Origin::encode,
        );
    })
    .settings(crate::support::settings(100))
    .run();
}

/// Law: a disposition, and the cursors a migration resumes from, round-trip and refuse damaged
/// bytes alike.
#[test]
fn a_disposition_and_the_migration_cursors_round_trip_and_refuse_damaged_bytes() {
    Hegel::new(|tc: TestCase| {
        let disposition = OriginDisposition {
            migration_id: text(&tc),
            reason: text(&tc),
            prior_payload: tc.draw(gs::booleans()).then(|| bytes(&tc)),
            prior_payload_hash: bytes(&tc),
        };
        laws(
            &tc,
            &disposition,
            &disposition.encode(),
            &OriginDisposition::decode,
            &OriginDisposition::encode,
        );
        let cursor = OriginCursor {
            identity_key: text(&tc),
            kind: int(&tc),
            record_key: bytes(&tc),
        };
        laws(
            &tc,
            &cursor,
            &cursor.encode(),
            &OriginCursor::decode,
            &OriginCursor::encode,
        );
        let policy = QueuePolicyCursor {
            origin: cursor,
            association_offset: tc
                .draw(gs::booleans())
                .then(|| tc.draw(gs::integers::<usize>().max_value(1 << 40))),
        };
        laws(
            &tc,
            &policy,
            &policy.encode(),
            &QueuePolicyCursor::decode,
            &QueuePolicyCursor::encode,
        );
    })
    .settings(crate::support::settings(100))
    .run();
}

/// A record names exactly the payload digests it keeps apart: a file's bytes, and nothing for a
/// record that holds its value inline.
#[test]
fn only_a_file_record_names_a_kept_payload() {
    Hegel::new(|tc: TestCase| {
        let origin = origin(&tc);
        let expected = match &origin {
            Origin::Blob { bytes_hash, .. } => Some(bytes_hash.as_slice()),
            _ => None,
        };
        assert_eq!(origin.references(), expected);
    })
    .settings(crate::support::settings(100))
    .run();
}
