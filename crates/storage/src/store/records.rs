//! One record of every kind the store keeps, each written from fixed values by the code the
//! product writes it with: every table through its keyspace writer, every originated payload, a
//! document with its index and search entries, and the bootstrap and meta records. Its bytes are
//! pinned (`tests/store/layout.rs`), and the store's layout identity digests the pin, so a codec
//! that writes other bytes opens a store an earlier one wrote as incompatible.

use std::collections::BTreeMap;

use super::lineage::InsertProvenance;
use super::writer_state::MergeWriterState;
use crate::driver::Driver;
use crate::error::StorageError;
use crate::keyspace::counts::Count;
use crate::keyspace::documents::{Doc, Layout};
use crate::keyspace::ledger::MutationRow;
use crate::keyspace::marks::Mark;
use crate::keyspace::memberships::Range;
use crate::keyspace::merge::Place;
use crate::keyspace::remote::Watermark;
use crate::keyspace::revisions::Base;
use crate::keyspace::table::{Entry, Table};
use crate::keyspace::Keys;
use crate::types::{
    ArchivedRev, ColumnDef, FileMetadata, HostedFile, IdMapping, IdMappingContent, IndexDef,
    MergeCheckpoint, MergeCheckpointRef, MergeEffectRecord, MergeEffectStatus, MergeFieldKind,
    MergeFieldManifest, MutationCall, MutationStatus, Origin, OriginCursor, OriginKind,
    OriginRecord, PendingDownload, PendingUpload, RemoteHeldPage, RemoteMember, RemotePageAttempt,
    ResultEntry, ResultRow, RevKey, RevLifecycle, RevState, RowChangeOp, RowHead, RowKey,
    ScheduledFunctionKind, ScheduledJob, ScheduledState, StoreContract, StoreSchema, TableDef,
    TablePlacement, UploadLease,
};

const IDENTITY: &str = "identity";
const TABLE: &str = "issues";
const ROW: &str = "issues|row";
const FIELD: &str = "body";
const OWNER: [u8; 16] = [7; 16];

/// A value holding every kind the value codec writes.
fn value() -> value::Value {
    use value::Value;
    Value::Object(BTreeMap::from([
        ("null".to_owned(), Value::Null),
        ("int".to_owned(), Value::Int64(-3)),
        ("float".to_owned(), Value::Float64(1.5)),
        ("flag".to_owned(), Value::Boolean(true)),
        ("text".to_owned(), Value::String("é".to_owned())),
        ("bytes".to_owned(), Value::Bytes(vec![0, 255])),
        (
            "list".to_owned(),
            Value::Array(vec![Value::Int64(1), Value::CommitTs]),
        ),
    ]))
}

const fn place() -> Place<'static> {
    Place {
        identity: IDENTITY,
        table: TABLE,
        row: ROW,
        field: FIELD,
    }
}

fn member() -> RemoteMember {
    RemoteMember {
        table: TABLE.to_owned(),
        server_document_id: "hosted".to_owned(),
    }
}

fn job(name: &str, state: ScheduledState) -> ScheduledJob {
    ScheduledJob {
        job_id: format!("job:{name}"),
        kind: ScheduledFunctionKind::Mutation,
        name: name.to_owned(),
        args: value(),
        due_time: 5,
        state,
        created_time: 1,
        updated_time: 2,
    }
}

fn effect(effect_id: &str, status: MergeEffectStatus, cursor: Option<&str>) -> MergeEffectRecord {
    MergeEffectRecord {
        effect_id: effect_id.to_owned(),
        actor_id: Some("actor".to_owned()),
        table: TABLE.to_owned(),
        row_id: ROW.to_owned(),
        field: FIELD.to_owned(),
        kind: MergeFieldKind::Text,
        payload: vec![1, 2, 3],
        hash: "hash".to_owned(),
        intent: Some(value()),
        status,
        append_cursor: cursor.map(str::to_owned),
        created_time: 4,
    }
}

fn file() -> FileMetadata {
    FileMetadata {
        storage_id: "_storage|file".to_owned(),
        sha256: "digest".to_owned(),
        size: 3,
        content_type: Some("text/plain".to_owned()),
        source: Some("hosted".to_owned()),
        created_time: 1,
        updated_time: 2,
    }
}

fn upload() -> PendingUpload {
    PendingUpload {
        local_storage_id: "_storage|file".to_owned(),
        sha256: "digest".to_owned(),
        size: 3,
        content_type: Some("text/plain".to_owned()),
        lease: UploadLease::Claimed { owner: OWNER },
        created_time: 1,
        updated_time: 2,
    }
}

fn head() -> RowHead {
    RowHead {
        table: TABLE.to_owned(),
        local_document_id: ROW.to_owned(),
        current_rev_id: "rev".to_owned(),
        server_document_id: "hosted".to_owned(),
        projection_hash: "projection".to_owned(),
        current_root_id: Some("root".to_owned()),
        current_node_id: Some("node".to_owned()),
        server_base: Some("base".to_owned()),
        server_row: Some(value()),
        logical_clock: 1.5,
        updated_time: 2,
    }
}

fn result() -> ResultEntry {
    ResultEntry {
        key: "result".to_owned(),
        skeleton: value(),
        rows: vec![ResultRow {
            path: "0".to_owned(),
            table: TABLE.to_owned(),
            row_id: ROW.to_owned(),
        }],
        members: vec![member()],
        skeleton_hash: "skeleton".to_owned(),
    }
}

fn mapping(mapping: IdMappingContent) -> IdMapping {
    IdMapping {
        table: TABLE.to_owned(),
        local_id: format!("{ROW}:{}", mapping.as_str()),
        mapping,
        created_time: 1,
        updated_time: 2,
    }
}

/// The payload an originated record of `kind` holds.
fn origin(kind: OriginKind) -> Vec<Origin> {
    match kind {
        OriginKind::Identity => vec![Origin::Identity(crate::types::IdentityState {
            identity_key: IDENTITY.to_owned(),
            identity: Some(value()),
        })],
        OriginKind::Mutation => vec![Origin::Mutation {
            call: MutationCall {
                args: value(),
                mutation_id: "mutation".to_owned(),
                name: "issues:create".to_owned(),
            },
            status: MutationStatus::Committed,
            result: Some(value()),
            error: Some("error".to_owned()),
            commit_seq: Some(7),
        }],
        OriginKind::PushEnvelope => vec![Origin::PushEnvelope(vec![1, 2, 3])],
        OriginKind::Schedule => vec![Origin::Schedule(job(
            "issues:archive",
            ScheduledState::Running { owner: Some(OWNER) },
        ))],
        OriginKind::Upload => vec![Origin::Upload(upload())],
        OriginKind::Blob => vec![Origin::Blob {
            metadata: file(),
            bytes_hash: vec![9; 32],
            deleted: true,
        }],
        OriginKind::MergeEffect => vec![Origin::MergeEffect { commit_seq: 7 }],
        OriginKind::IdMapping => vec![Origin::IdMapping(mapping(IdMappingContent::Mapped {
            convex_id: "hosted".to_owned(),
        }))],
        OriginKind::CandidatePolicy => vec![Origin::Threshold(7), Origin::Marker],
        OriginKind::RemoteProjection => vec![Origin::RemoteProjection(head())],
        OriginKind::RemoteMembership => vec![Origin::RemoteMembership {
            subscription: "subscription".to_owned(),
            member: member(),
        }],
        OriginKind::RemoteResult => vec![Origin::RemoteResult(result())],
    }
}

/// The bootstrap's records with an encoding of their own, by key.
fn bootstrap() -> Vec<(&'static str, Vec<u8>)> {
    let contract = StoreContract {
        app_schema_hash: "schema".to_owned(),
        bootstrap_layout_hash: "bootstrap".to_owned(),
        generation_layout_hash: "generation".to_owned(),
        origin_writer_hash: "origin".to_owned(),
    };
    let cursor = OriginCursor {
        identity_key: IDENTITY.to_owned(),
        kind: OriginKind::Mutation as i64,
        record_key: b"mutation".to_vec(),
    };
    let writer = MergeWriterState {
        actor: OWNER,
        next_counter: Some(3),
    };
    let provenance = InsertProvenance {
        identity_key: [5; 32],
        mutation_id: "mutation".to_owned(),
        insert_ordinal: 2,
    };
    vec![
        ("contract", contract.encode()),
        ("cursor", cursor.encode()),
        (
            "policy",
            super::migration::policy::QueuePolicyCursor {
                origin: cursor,
                association_offset: Some(4),
            }
            .encode(),
        ),
        ("writer", writer.encode().to_vec()),
        ("provenance", provenance.encode()),
    ]
}

fn table() -> TableDef {
    TableDef {
        name: TABLE.to_owned(),
        placement: TablePlacement::Replicated,
        columns: vec![ColumnDef {
            name: "status".to_owned(),
            field: None,
        }],
        merge_fields: Vec::new(),
        document: Some(crate::store::testkit::validator(serde_json::json!({
            "type": "object",
            "value": {
                "status": {"fieldType": {"type": "string"}, "optional": false},
                "title": {"fieldType": {"type": "string"}, "optional": false},
            },
        }))),
        indexes: vec![IndexDef {
            name: "by_status".to_owned(),
            fields: vec!["status".to_owned()],
            columns: None,
        }],
        search_indexes: vec![IndexDef {
            name: "search_title".to_owned(),
            fields: vec!["title".to_owned(), "status".to_owned()],
            columns: None,
        }],
    }
}

/// Writes one document of [`table`], its index, order and search entries with it.
fn document(keys: &mut Keys<'_>) -> Result<(), StorageError> {
    let def = table();
    let layout = Layout::new(&def);
    let fields = BTreeMap::from([
        ("status".to_owned(), value::Value::String("open".to_owned())),
        (
            "title".to_owned(),
            value::Value::String("Stored records".to_owned()),
        ),
    ]);
    let doc = Doc {
        creation_time: 1.5,
        data: layout.data.encode(&fields),
        cols: crate::data::Data::cols(&def, &fields)
            .unwrap_or_default()
            .iter()
            .map(|(_, value)| value.encode_key())
            .collect(),
    };
    keys.documents(TABLE, IDENTITY, &layout).write(ROW, &doc)
}

/// Writes one record of `table` through its keyspace writer. A table its writer fills beside
/// another's writes nothing of its own here.
#[expect(
    clippy::too_many_lines,
    reason = "one arm per table, so a new table cannot go unpinned"
)]
fn write(keys: &mut Keys<'_>, table: Table) -> Result<(), StorageError> {
    match table {
        Table::Bootstrap => {
            for (key, bytes) in bootstrap() {
                keys.bootstrap_write(key, &bytes);
            }
        }
        Table::Origin => {
            for kind in OriginKind::ALL {
                for (at, payload) in origin(kind).iter().enumerate() {
                    keys.origin_write(
                        1,
                        &OriginRecord {
                            identity_key: IDENTITY.to_owned(),
                            kind: kind as i64,
                            record_key: vec![u8::try_from(at).unwrap_or(u8::MAX)],
                            flags: 0,
                            payload: payload.encode(),
                            payload_hash: vec![8; 32],
                        },
                    );
                }
            }
        }
        Table::OriginPayload => keys.origin_payload_write(&[8; 32], &[1, 2, 3]),
        Table::OriginReachable => keys.origin_reachable_write(&[8; 32]),
        Table::Meta => {
            let schema = StoreSchema {
                hash: "schema".to_owned(),
                tables: vec![self::table()],
            };
            keys.meta_write(IDENTITY, "schema_manifest", &schema.encode());
        }
        Table::Commits => keys.commit_write(IDENTITY, 7, "local", Some("mutation"), TABLE)?,
        Table::Mutations => keys.mutation_insert(
            IDENTITY,
            "mutation",
            &MutationRow {
                name: "issues:create",
                args: &value(),
                status: MutationStatus::Committed,
                result: Some(&value()),
                error: Some("error"),
                commit_seq: Some(7),
            },
        )?,
        Table::Blobs => keys.blob_write(IDENTITY, "blob", vec![1, 2, 3]),
        Table::Revs => keys.rev_write(
            IDENTITY,
            &RevState {
                key: RevKey {
                    row: RowKey {
                        table: TABLE.to_owned(),
                        document_id: ROW.to_owned(),
                    },
                    rev_id: "rev".to_owned(),
                },
                frontier: b"sha256:frontier".to_vec(),
                snapshot: vec![1, 2, 3],
                lifecycle: RevLifecycle::Archived(ArchivedRev {
                    parent: "parent".to_owned(),
                    base_root_id: Some("root".to_owned()),
                    base_node_id: Some("node".to_owned()),
                }),
                updated_time: 2,
            },
            3,
        ),
        Table::DirtyHeads => keys.dirty_write(
            IDENTITY,
            &RowKey {
                table: TABLE.to_owned(),
                document_id: ROW.to_owned(),
            },
            RowChangeOp::Write,
            7,
            3,
            1.5,
            Some(Base {
                server_document_id: Some("hosted".to_owned()),
                projection_hash: Some("projection".to_owned()),
                root_id: Some("root".to_owned()),
                node_id: Some("node".to_owned()),
            }),
        )?,
        Table::MergeManifest => keys.manifest_write(
            IDENTITY,
            &MergeFieldManifest {
                table: TABLE.to_owned(),
                row_id: ROW.to_owned(),
                field: FIELD.to_owned(),
                kind: MergeFieldKind::Text,
                version: 3,
                accepted_cursor: Some("accepted".to_owned()),
                checkpoint: Some(MergeCheckpointRef {
                    hash: "checkpoint".to_owned(),
                    through_cursor: Some("through".to_owned()),
                }),
                held: true,
            },
            2,
        ),
        Table::MergeEffects => {
            keys.effect_insert(
                IDENTITY,
                &effect("pending", MergeEffectStatus::Pending, None),
            )?;
        }
        Table::MergeEffectsApplied => keys.effect_insert(
            IDENTITY,
            &effect("applied", MergeEffectStatus::Applied, Some("cursor")),
        )?,
        Table::MergeCheckpoint => keys.checkpoint_write(
            IDENTITY,
            &MergeCheckpoint {
                table: TABLE.to_owned(),
                row_id: ROW.to_owned(),
                field: FIELD.to_owned(),
                kind: MergeFieldKind::Text,
                hash: "checkpoint".to_owned(),
                through_cursor: Some("through".to_owned()),
                bytes: vec![1, 2, 3],
                created_time: 2,
            },
        ),
        Table::MergeLearned => keys.learned_write(place(), Some(&[1, 2, 3])),
        Table::MergeRendered => keys.rendered_write(place(), 3, &value()),
        Table::ProjectionRoots => {
            keys.projection_root_write(place(), "text", (3, "layout", "root"));
        }
        Table::ProjectionPages => keys.projection_page_write(place(), &[6; 32], vec![1, 2, 3]),
        Table::Projections => keys.projection_write(IDENTITY, &head())?,
        Table::Memberships => keys.membership_write(
            IDENTITY,
            "subscription",
            &member(),
            Range {
                lower: Some("lower"),
                upper: Some("upper"),
                order: Some("order"),
            },
        ),
        Table::Results => keys.result_write(IDENTITY, &result()),
        Table::ResultsByMember => keys.result_member_write(IDENTITY, &member(), "result", true),
        Table::Replicas => keys.replica_write(IDENTITY, &OWNER),
        Table::RemoteRetiredReplicas => keys.retired_write(IDENTITY, &OWNER),
        Table::Files => keys.file_write(IDENTITY, &file()),
        Table::IdMappings => keys.id_mapping_write(
            IDENTITY,
            &mapping(IdMappingContent::Mapped {
                convex_id: "hosted".to_owned(),
            }),
        )?,
        Table::IdMappingsDeletedByConvex => keys.id_mapping_write(
            IDENTITY,
            &mapping(IdMappingContent::Deleted {
                convex_id: Some("deleted".to_owned()),
            }),
        )?,
        Table::Uploads => keys.upload_write(IDENTITY, &upload())?,
        Table::Remote => keys.remote_write(
            IDENTITY,
            "watermark",
            &Watermark {
                commit_seq: 7,
                envelope: Some(vec![1, 2, 3]),
                updated_time: 2,
            },
        )?,
        Table::RemotePageReceipts => keys.page_receipt_write(IDENTITY, "subscription", "page"),
        Table::RemotePageAttempts => keys.page_attempt_write(
            IDENTITY,
            &RemotePageAttempt {
                subscription: "subscription".to_owned(),
                page_id: "page".to_owned(),
                previous_page_id: Some("previous".to_owned()),
                opened_by: OWNER,
                ready_to_repull: true,
            },
        ),
        Table::RemoteHeldPages => keys.held_page_write(
            IDENTITY,
            &RemoteHeldPage {
                subscription: "subscription".to_owned(),
                scope: "scope".to_owned(),
                function: "issues:list".to_owned(),
                args: value(),
                position: "position".to_owned(),
                result: Some(value()),
                epoch: 3,
                result_key: "result".to_owned(),
            },
        ),
        Table::RemoteSettled => keys.settled_write(IDENTITY, 3, TABLE, "hosted"),
        Table::Schedules => {
            keys.schedule_write(IDENTITY, &job("issues:archive", ScheduledState::Pending))?;
        }
        Table::SchedulesLocalByState => keys.schedule_write(
            IDENTITY,
            &job("local/issues:archive", ScheduledState::Pending),
        )?,
        Table::Counts => keys.count_add(IDENTITY, Count::Uploads, 2)?,
        Table::Downloads => keys.download_write(
            IDENTITY,
            &PendingDownload {
                local_storage_id: "_storage|file".to_owned(),
                storage_id: "hosted".to_owned(),
                file: HostedFile {
                    sha256: "digest".to_owned(),
                    size: 3,
                    content_type: Some("text/plain".to_owned()),
                    created_time: 1,
                    url: "https://files/hosted".to_owned(),
                },
            },
        ),
        Table::FileHolders => keys.file_holder_write(IDENTITY, "subscription", "hosted"),
        Table::CommitsByMutation
        | Table::FileHoldersByFile
        | Table::MutationsBySeq
        | Table::DirtyHeadsBySeq
        | Table::MergeEffectsById
        | Table::MergeEffectsUnplaced
        | Table::ProjectionsByServer
        | Table::MembershipsByRow
        | Table::IdMappingsByConvex
        | Table::UploadsByCreated
        | Table::RemoteEnvelopes
        | Table::SchedulesByState => {}
    }
    Ok(())
}

/// Every table's name, as [`records`] labels its entries.
#[must_use]
pub fn tables() -> Vec<String> {
    Table::FROZEN
        .into_iter()
        .chain(Table::GENERATION)
        .map(|table| format!("{table:?}"))
        .collect()
}

/// Every entry the store's writers leave for one record of each kind, in key order.
pub fn records() -> Result<Vec<Entry>, StorageError> {
    let driver = Driver::open(":memory:")?;
    driver.generation_write(1);
    driver.keys(&mut |keys| {
        for table in Table::FROZEN.into_iter().chain(Table::GENERATION) {
            write(keys, table)?;
        }
        document(keys)?;
        keys.mark_write(Mark::CommitSeq, IDENTITY, 300);
        Ok(())
    })?;
    driver.keys(&mut |keys| keys.entries())
}
