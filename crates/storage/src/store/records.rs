//! Records of every kind the store keeps, each written from fixed values by the code the product
//! writes it with: every table through its keyspace writer, every originated payload, a document
//! with its index and search entries, and the bootstrap and meta records, one for each enum
//! variant and optional branch a codec writes differently. `tool generate` writes their bytes
//! ([`Samples::encode`], through `examples/records.rs`) to `keyspace/records.txt`, and the store's
//! layout identity digests that file at compile time, so a codec that writes other bytes opens a
//! store an earlier one wrote as incompatible.

use super::views::id::HOSTED_TABLE_META;
use std::iter::successors;

use merge::checkpoint::CausalScope;
use value::Hex;

use super::lineage::{InsertProvenance, LineageRecord};
use super::migration::copy::CandidateMergeCursor;
use super::migration::materialize::DeviceCursor;
use super::writer_state::MergeWriterState;
use crate::driver::Driver;
use crate::error::StorageError;
use crate::keyspace::bootstrap::{
    self, CopyState, DeleteState, FinalizeState, MaterializeState, PolicyState,
    ACTIVE_GENERATION_KEY, CANDIDATE_COPY_CURSOR_KEY, CANDIDATE_COPY_STATE_KEY,
    CANDIDATE_DELETE_STATE_KEY, CANDIDATE_FINALIZE_STATE_KEY, CANDIDATE_GENERATION_KEY,
    CANDIDATE_MATERIALIZE_CURSOR_KEY, CANDIDATE_MATERIALIZE_STATE_KEY,
    CANDIDATE_QUEUE_POLICY_STATE_KEY, CANDIDATE_SOURCE_KEY, COMMIT_TS_FLOOR_KEY,
    DELETED_GENERATIONS_KEY, LEADER_FENCE_KEY, NEXT_GENERATION_KEY,
};
use crate::keyspace::counts::Count;
use crate::keyspace::documents::{Doc, Layout};
use crate::keyspace::ledger::MutationRow;
use crate::keyspace::marks::Mark;
use crate::keyspace::memberships::Range;
use crate::keyspace::merge::{CheckpointHead, Place};
use crate::keyspace::remote::Watermark;
use crate::keyspace::revisions::Base;
use crate::keyspace::table::{Entry, Table};
use crate::keyspace::Keys;
use crate::types::{
    ArchivedRev, ColumnDef, FileMetadata, HostedFile, IdMapping, IdMappingContent, IndexDef, Lease,
    MergeCheckpointRef, MergeEffectRecord, MergeEffectStatus, MergeFieldDef, MergeFieldKind,
    MergeFieldManifest, MutationStatus, Origin, OriginCursor, OriginDisposition, OriginKind,
    OriginRecord, PendingDownload, PendingUpload, RemoteHeldPage, RemoteMember, RemotePageAttempt,
    ResultEntry, ResultRow, RevKey, RevLifecycle, RevState, RowChangeOp, RowHead, RowKey,
    ScheduledFunctionKind, ScheduledJob, ScheduledState, StoreContract, StoreSchema, TableDef,
    TablePlacement, ORIGIN_FLAG_DISCARDED, ORIGIN_FLAG_QUARANTINED,
};

const IDENTITY: &str = "identity";
const TABLE: &str = "issues";
const ROW: &str = "issues|row";
const FIELD: &str = "body";
const OWNER: [u8; 16] = [7; 16];
/// Each sample with every optional field present, and again with every one absent.
const BRANCHES: [bool; 2] = [true, false];

/// A value holding every kind the value codec writes.
fn value() -> value::Value {
    use value::Value;
    Value::Object(::value::Object::from([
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

/// A projection page as its store files it: its digest and its bytes.
type SamplePage = ([u8; 32], Vec<u8>);

/// A text's projection as the product's own build writes it: its root and its pages, the
/// second scalar marked, so a change to how a page or root is encoded moves the layout.
fn projection() -> Result<(String, Vec<SamplePage>), StorageError> {
    let operation = merge::OperationId::of(
        merge::GroupId::of([7; 16], 1)
            .ok_or_else(|| StorageError::Invariant("a sample group id is refused".to_owned()))?,
        0,
    );
    let scalars = |start: usize, count: usize| {
        (start..start + count)
            .map(|at| merge::engine::MaterializedTextScalar {
                scalar_id: merge::ScalarId {
                    operation_id: operation,
                    scalar_offset: u16::try_from(at).unwrap_or(u16::MAX),
                },
                value: 'a',
                marks: (at == 1)
                    .then(|| merge::engine::MaterializedTextMark {
                        key: "bold".to_owned(),
                        operation_id: operation,
                        value: merge::protocol::CanonicalValue::Boolean { value: true },
                    })
                    .into_iter()
                    .collect(),
            })
            .collect()
    };
    let mut pages = merge::hash::HashMap::default();
    let root = crate::field::TextRoot::build(
        &[(1, 3)],
        scalars,
        &mut pages,
        &mut crate::field::Located::default(),
    )?;
    let mut pages: Vec<_> = pages.into_iter().collect();
    pages.sort_unstable();
    Ok((root.encode(), pages))
}

fn text(full: bool, text: &str) -> Option<String> {
    full.then(|| text.to_owned())
}

fn cursor(full: bool, cursor: i64) -> Option<i64> {
    full.then_some(cursor)
}

// Each enum's samples below are a chain through a match over its variants, one link per variant
// and per optional branch inside one: a variant the match does not name fails to compile, so a
// new one cannot go unsampled.

fn states() -> impl Iterator<Item = ScheduledState> {
    successors(Some(ScheduledState::Pending), |state| match state {
        ScheduledState::Pending => Some(ScheduledState::Running {
            lease: Lease::Held { owner: OWNER },
        }),
        ScheduledState::Running {
            lease: Lease::Held { .. },
        } => Some(ScheduledState::Running { lease: Lease::Free }),
        ScheduledState::Running { lease: Lease::Free } => Some(ScheduledState::Complete),
        ScheduledState::Complete => Some(ScheduledState::Canceled),
        ScheduledState::Canceled => Some(ScheduledState::Failed),
        ScheduledState::Failed => None,
    })
}

fn functions() -> impl Iterator<Item = ScheduledFunctionKind> {
    successors(Some(ScheduledFunctionKind::Mutation), |kind| match kind {
        ScheduledFunctionKind::Mutation => Some(ScheduledFunctionKind::Action),
        ScheduledFunctionKind::Action => None,
    })
}

fn statuses() -> impl Iterator<Item = MutationStatus> {
    successors(Some(MutationStatus::Accepted), |status| match status {
        MutationStatus::Accepted => Some(MutationStatus::Committed),
        MutationStatus::Committed => Some(MutationStatus::Failed),
        MutationStatus::Failed => Some(MutationStatus::Rejected),
        MutationStatus::Rejected => None,
    })
}

fn effect_statuses() -> impl Iterator<Item = MergeEffectStatus> {
    successors(Some(MergeEffectStatus::Pending), |status| match status {
        MergeEffectStatus::Pending => Some(MergeEffectStatus::Accepted),
        MergeEffectStatus::Accepted => Some(MergeEffectStatus::Applied),
        MergeEffectStatus::Applied => Some(MergeEffectStatus::Rejected),
        MergeEffectStatus::Rejected => None,
    })
}

fn field_kinds() -> impl Iterator<Item = MergeFieldKind> {
    successors(Some(MergeFieldKind::Count), |kind| match kind {
        MergeFieldKind::Count => Some(MergeFieldKind::Set),
        MergeFieldKind::Set => Some(MergeFieldKind::Doc),
        MergeFieldKind::Doc => Some(MergeFieldKind::Text),
        MergeFieldKind::Text => None,
    })
}

fn leases() -> impl Iterator<Item = Lease> {
    successors(Some(Lease::Free), |lease| match lease {
        Lease::Free => Some(Lease::Held { owner: OWNER }),
        Lease::Held { .. } => None,
    })
}

fn mappings() -> impl Iterator<Item = IdMappingContent> {
    successors(Some(IdMappingContent::Local), |mapping| match mapping {
        IdMappingContent::Local => Some(IdMappingContent::Mapped {
            convex_id: "hosted".to_owned(),
        }),
        IdMappingContent::Mapped { .. } => Some(IdMappingContent::Deleted {
            convex_id: Some("deleted".to_owned()),
        }),
        IdMappingContent::Deleted { convex_id: Some(_) } => {
            Some(IdMappingContent::Deleted { convex_id: None })
        }
        IdMappingContent::Deleted { convex_id: None } => None,
    })
}

fn lifecycles() -> impl Iterator<Item = RevLifecycle> {
    successors(Some(RevLifecycle::Current), |lifecycle| match lifecycle {
        RevLifecycle::Current => Some(RevLifecycle::Archived(ArchivedRev {
            parent: "parent".to_owned(),
            base_root_id: Some("root".to_owned()),
            base_node_id: Some("node".to_owned()),
        })),
        RevLifecycle::Archived(ArchivedRev {
            base_root_id: Some(_),
            ..
        }) => Some(RevLifecycle::Archived(ArchivedRev {
            parent: "parent".to_owned(),
            base_root_id: None,
            base_node_id: None,
        })),
        RevLifecycle::Archived(ArchivedRev {
            base_root_id: None, ..
        }) => None,
    })
}

fn ops() -> impl Iterator<Item = RowChangeOp> {
    successors(Some(RowChangeOp::Write), |op| match op {
        RowChangeOp::Write => Some(RowChangeOp::Delete),
        RowChangeOp::Delete => None,
    })
}

fn placements() -> impl Iterator<Item = TablePlacement> {
    successors(
        Some(TablePlacement::Replicated),
        |placement| match placement {
            TablePlacement::Replicated => Some(TablePlacement::Device),
            TablePlacement::Device => None,
        },
    )
}

fn counts() -> impl Iterator<Item = Count> {
    successors(Some(Count::Envelopes), |count| match count {
        Count::Envelopes => Some(Count::Uploads),
        Count::Uploads => None,
    })
}

fn marks() -> impl Iterator<Item = Mark> {
    successors(Some(Mark::CommitSeq), |mark| match mark {
        Mark::CommitSeq => Some(Mark::CreationTimeFloor),
        Mark::CreationTimeFloor => None,
    })
}

const fn place(field: &str) -> Place<'_> {
    Place {
        identity: IDENTITY,
        table: TABLE,
        row: ROW,
        field,
    }
}

fn member(id: &str) -> RemoteMember {
    RemoteMember {
        table: TABLE.to_owned(),
        server_document_id: id.to_owned(),
    }
}

fn job(id: String, name: &str, kind: ScheduledFunctionKind, state: ScheduledState) -> ScheduledJob {
    ScheduledJob {
        job_id: id,
        kind,
        name: name.to_owned(),
        args: value(),
        due_time: 5,
        state,
        created_time: 1,
        updated_time: 2,
        error: (state == ScheduledState::Failed).then(|| "Uncaught Error: sample".to_owned()),
    }
}

/// Every job state, of a deployment function and a device-only one, and every function kind.
fn jobs() -> Vec<ScheduledJob> {
    let mut jobs = Vec::new();
    for (n, state) in states().enumerate() {
        for name in ["issues:archive", "local/issues:archive"] {
            let id = format!("job:{n}:{name}");
            jobs.push(job(id, name, ScheduledFunctionKind::Mutation, state));
        }
    }
    for (n, kind) in functions().enumerate() {
        let id = format!("job:kind:{n}");
        jobs.push(job(id, "issues:archive", kind, ScheduledState::Pending));
    }
    jobs
}

fn effect(
    effect_id: crate::types::EffectId,
    kind: MergeFieldKind,
    status: MergeEffectStatus,
    full: bool,
) -> MergeEffectRecord {
    MergeEffectRecord {
        effect_id,
        table: TABLE.to_owned(),
        row_id: ROW.to_owned(),
        field: FIELD.to_owned(),
        kind,
        payload: vec![1, 2, 3],
        hash: [7; 32],
        intent: full.then(value),
        status,
        append_cursor: cursor(full, 5),
        created_time: 4,
    }
}

fn sample_id(n: usize) -> crate::types::EffectId {
    [u8::try_from(n).unwrap_or(u8::MAX); 32]
}

/// Every effect status with every optional field, and every field kind with none.
fn effects() -> Vec<MergeEffectRecord> {
    let by_status = effect_statuses()
        .enumerate()
        .map(|(n, status)| effect(sample_id(n), MergeFieldKind::Text, status, true));
    let by_kind = field_kinds()
        .enumerate()
        .map(|(n, kind)| effect(sample_id(n + 0x80), kind, MergeEffectStatus::Pending, false));
    by_status.chain(by_kind).collect()
}

fn file(full: bool) -> FileMetadata {
    FileMetadata {
        storage_id: format!("_storage|file:{full}"),
        sha256: "digest".to_owned(),
        size: 3,
        content_type: text(full, "text/plain"),
        source: text(full, "hosted"),
        created_time: 1,
        updated_time: 2,
    }
}

fn upload(id: String, lease: Lease, full: bool) -> PendingUpload {
    PendingUpload {
        local_storage_id: id,
        sha256: "digest".to_owned(),
        size: 3,
        content_type: text(full, "text/plain"),
        lease,
        created_time: 1,
        updated_time: 2,
    }
}

/// Every lease with every optional field, and one upload with none.
fn uploads() -> Vec<PendingUpload> {
    leases()
        .enumerate()
        .map(|(n, lease)| upload(format!("_storage|upload:{n}"), lease, true))
        .chain([upload(
            "_storage|upload:empty".to_owned(),
            Lease::Free,
            false,
        )])
        .collect()
}

fn head(full: bool) -> RowHead {
    RowHead {
        table: TABLE.to_owned(),
        local_document_id: format!("{ROW}:{full}"),
        current_rev_id: "rev".to_owned(),
        server_document_id: format!("hosted:{full}"),
        projection_hash: [5; 32],
        current_root_id: text(full, "root"),
        current_node_id: text(full, "node"),
        server_base: text(full, "base"),
        logical_clock: 1.5,
        updated_time: 2,
    }
}

fn result() -> ResultEntry {
    ResultEntry {
        key: "result".to_owned(),
        position: "0001".to_owned(),
        skeleton: value(),
        rows: vec![ResultRow {
            path: "0".to_owned(),
            table: TABLE.to_owned(),
            row_id: ROW.to_owned(),
        }],
        members: vec![member("hosted")],
        skeleton_hash: [9; 32],
    }
}

fn mapping(n: usize, mapping: IdMappingContent) -> IdMapping {
    IdMapping {
        table: TABLE.to_owned(),
        local_id: format!("{ROW}:{n}"),
        mapping,
        created_time: 1,
        updated_time: 2,
    }
}

/// The payloads an originated record of `kind` holds: each variant, with every optional field
/// present and absent.
fn origin(kind: OriginKind) -> Vec<Origin> {
    match kind {
        OriginKind::Identity => BRANCHES
            .map(|full| {
                Origin::Identity(crate::types::IdentityState {
                    identity_key: IDENTITY.to_owned(),
                    identity: full.then(value),
                })
            })
            .to_vec(),
        OriginKind::PushEnvelope => vec![Origin::PushEnvelope(vec![1, 2, 3])],
        OriginKind::Schedule => jobs().into_iter().map(Origin::Schedule).collect(),
        OriginKind::Upload => uploads().into_iter().map(Origin::Upload).collect(),
        OriginKind::Blob => BRANCHES
            .map(|full| Origin::Blob {
                metadata: file(full),
                deleted: full,
            })
            .to_vec(),
        OriginKind::MergeEffect => vec![Origin::MergeEffect { commit_seq: 7 }],
        OriginKind::IdMapping => mappings()
            .enumerate()
            .map(|(n, content)| Origin::IdMapping(mapping(n, content)))
            .collect(),
        OriginKind::CandidatePolicy => vec![Origin::Threshold(7), Origin::Marker],
        OriginKind::RemoteProjection => BRANCHES
            .map(|full| Origin::RemoteProjection {
                head: head(full),
                row: full.then(value),
            })
            .to_vec(),
        OriginKind::RemoteMembership => vec![Origin::RemoteMembership {
            subscription: "subscription".to_owned(),
            member: member("hosted"),
        }],
        OriginKind::RemoteResult => vec![Origin::RemoteResult(result())],
    }
}

/// An originated record a migration set aside: quarantined with its payload, or discarded
/// keeping only its digest.
fn dispositions() -> [(i64, Vec<u8>); 2] {
    [ORIGIN_FLAG_QUARANTINED, ORIGIN_FLAG_DISCARDED].map(|flags| {
        let disposition = OriginDisposition {
            migration_id: "migration".to_owned(),
            reason: "reason".to_owned(),
            prior_payload: (flags == ORIGIN_FLAG_QUARANTINED).then(|| vec![1, 2, 3]),
            prior_payload_hash: vec![8; 32],
        };
        (flags, disposition.encode())
    })
}

/// A candidate migration's bootstrap records: every state each of its state keys holds, its
/// numbers and reals as text, the generations it deleted, and its cursors.
fn migration() -> Vec<(String, Vec<u8>)> {
    let mut records = Vec::new();
    let states = [
        (
            CANDIDATE_COPY_STATE_KEY,
            CopyState::ALL
                .iter()
                .map(|state| state.text())
                .collect::<Vec<_>>(),
        ),
        (
            CANDIDATE_MATERIALIZE_STATE_KEY,
            MaterializeState::ALL
                .iter()
                .map(|state| state.text())
                .collect(),
        ),
        (
            CANDIDATE_FINALIZE_STATE_KEY,
            FinalizeState::ALL
                .iter()
                .map(|state| state.text())
                .collect(),
        ),
        (
            CANDIDATE_QUEUE_POLICY_STATE_KEY,
            PolicyState::ALL.iter().map(|state| state.text()).collect(),
        ),
        (
            CANDIDATE_DELETE_STATE_KEY,
            DeleteState::ALL.iter().map(|state| state.text()).collect(),
        ),
    ];
    for (key, texts) in states {
        for text in texts {
            records.push((format!("{key}:{text}"), text.as_bytes().to_vec()));
        }
    }
    for key in [
        ACTIVE_GENERATION_KEY,
        NEXT_GENERATION_KEY,
        CANDIDATE_GENERATION_KEY,
        CANDIDATE_SOURCE_KEY,
        COMMIT_TS_FLOOR_KEY,
        LEADER_FENCE_KEY,
    ] {
        records.push((key.to_owned(), bootstrap::number(1_700_000_000_000_000_000)));
    }
    records.push((
        DELETED_GENERATIONS_KEY.to_owned(),
        bootstrap::generations(&[1, 2]),
    ));
    records.push((
        crate::keyspace::content::NEXT_CONTENT_KEY.to_owned(),
        7u64.to_be_bytes().to_vec(),
    ));
    let merge = CandidateMergeCursor {
        identity_key: IDENTITY.to_owned(),
        table: TABLE.to_owned(),
        row_id: ROW.to_owned(),
        field: FIELD.to_owned(),
        effect_id: vec![5; 32],
        chunks: 3,
    };
    records.push((CANDIDATE_COPY_CURSOR_KEY.to_owned(), merge.encode()));
    for full in BRANCHES {
        let device = DeviceCursor {
            table: TABLE.to_owned(),
            identity: IDENTITY.to_owned(),
            after: full.then(|| b"after".to_vec()),
        };
        records.push((
            format!("{CANDIDATE_MATERIALIZE_CURSOR_KEY}:{full}"),
            device.encode(),
        ));
    }
    records
}

/// The bootstrap's records with an encoding of their own, by key.
fn bootstrap() -> Vec<(String, Vec<u8>)> {
    let contract = StoreContract {
        app_schema_hash: "schema".to_owned(),
        bootstrap_layout_hash: "bootstrap".to_owned(),
        generation_layout_hash: "generation".to_owned(),
        origin_writer_hash: "origin".to_owned(),
    };
    let cursor = OriginCursor {
        identity_key: IDENTITY.to_owned(),
        kind: OriginKind::PushEnvelope as i64,
        record_key: b"mutation".to_vec(),
    };
    let provenance = InsertProvenance {
        identity_key: [5; 32],
        mutation_id: "mutation".to_owned(),
        insert_ordinal: 2,
    };
    let lineage = LineageRecord {
        scope: CausalScope {
            lineage_key: [6; 32],
        },
        cleared: true,
    };
    let mut records = vec![
        ("contract".to_owned(), contract.encode()),
        ("cursor".to_owned(), cursor.encode()),
        ("provenance".to_owned(), provenance.encode()),
        ("lineage".to_owned(), lineage.encode().to_vec()),
    ];
    records.extend(migration());
    for full in BRANCHES {
        let policy = super::migration::policy::QueuePolicyCursor {
            origin: cursor.clone(),
            association_offset: full.then_some(4),
        };
        let writer = MergeWriterState {
            actor: OWNER,
            next_counter: full.then_some(3),
        };
        records.push((format!("policy:{full}"), policy.encode()));
        records.push((format!("writer:{full}"), writer.encode().to_vec()));
    }
    records
}

fn string() -> value::Value {
    value::Value::Object(::value::Object::from([
        (
            "fieldType".to_owned(),
            value::Value::Object(::value::Object::from([(
                "type".to_owned(),
                value::Value::String("string".to_owned()),
            )])),
        ),
        ("optional".to_owned(), value::Value::Boolean(false)),
    ]))
}

/// The document validator of [`table`], as the application's `ValidatorJSON` declares it.
fn document() -> value::Value {
    value::Value::Object(::value::Object::from([
        ("type".to_owned(), value::Value::String("object".to_owned())),
        (
            "value".to_owned(),
            value::Value::Object(::value::Object::from([
                ("status".to_owned(), string()),
                ("title".to_owned(), string()),
            ])),
        ),
    ]))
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
        document: Some(document()),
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

/// A table of each placement: [`table`], and one declaring every optional part of a table and a
/// merge field of every kind, with its optional parts and without.
fn tables_declared() -> Vec<TableDef> {
    placements()
        .map(|placement| match placement {
            TablePlacement::Replicated => table(),
            TablePlacement::Device => TableDef {
                name: "drafts".to_owned(),
                placement,
                columns: vec![ColumnDef {
                    name: "status".to_owned(),
                    field: Some("status".to_owned()),
                }],
                merge_fields: field_kinds()
                    .flat_map(|kind| {
                        BRANCHES.map(|full| MergeFieldDef {
                            field: format!("{kind:?}:{full}"),
                            kind,
                            optional: full,
                            projection: full.then(value),
                            shape: full.then(value),
                            member: full.then(value),
                        })
                    })
                    .collect(),
                document: None,
                indexes: vec![IndexDef {
                    name: "by_status".to_owned(),
                    fields: vec!["status".to_owned()],
                    columns: Some(vec!["status".to_owned()]),
                }],
                search_indexes: Vec::new(),
            },
        })
        .collect()
}

/// Writes one document of [`table`], its index, order and search entries with it.
fn document_write(keys: &mut Keys<'_>) -> Result<(), StorageError> {
    let def = table();
    let layout = Layout::new(&def);
    let fields = value::Object::from([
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
                keys.bootstrap_write(&key, &bytes);
            }
            let writer = MergeWriterState {
                actor: OWNER,
                next_counter: Some(3),
            };
            keys.writer_write(&[7; 32], &writer.encode());
        }
        Table::Origin => {
            let mut at = 0_u8;
            let mut origin_write = |kind: OriginKind, flags: i64, payload: Vec<u8>| {
                at = at.wrapping_add(1);
                keys.origin_write(
                    1,
                    &OriginRecord {
                        identity_key: IDENTITY.to_owned(),
                        kind: kind as i64,
                        record_key: vec![at],
                        flags,
                        payload,
                        payload_hash: vec![8; 32],
                    },
                )
            };
            for kind in OriginKind::ALL {
                for payload in origin(kind) {
                    origin_write(kind, 0, payload.encode())?;
                }
            }
            for (flags, payload) in dispositions() {
                origin_write(OriginKind::PushEnvelope, flags, payload)?;
            }
        }
        Table::FileContents => keys.content_write(
            &[8; 32],
            crate::keyspace::content::Content {
                id: 7,
                size: 3,
                holders: 1,
            },
        ),
        Table::FileChunks => keys.chunk_write(7, 0, &[1, 2, 3]),
        Table::FileStages => keys.stage_write(7),
        Table::FileHolds => keys.hold_write(2, IDENTITY, "storage", &[8; 32])?,
        Table::Meta => {
            let schema = StoreSchema {
                hash: "schema".to_owned(),
                tables: tables_declared(),
            };
            keys.meta_write(IDENTITY, "schema_manifest", &schema.encode())?;
            keys.meta_write(
                IDENTITY,
                &format!("{HOSTED_TABLE_META}{TABLE}"),
                &[
                    32_u32.to_le_bytes().as_slice(),
                    7.5_f64.to_le_bytes().as_slice(),
                ]
                .concat(),
            )?;
        }
        Table::Mutations => {
            let rows = statuses()
                .filter(|status| *status != MutationStatus::Accepted)
                .map(|status| (status, true))
                .chain([(MutationStatus::Committed, false)]);
            for (n, (status, full)) in rows.enumerate() {
                let result = value();
                keys.mutation_insert(
                    IDENTITY,
                    &format!("mutation:{n}"),
                    &MutationRow {
                        owner: "runner",
                        status,
                        result: full.then_some(&result),
                        error: full.then_some("error"),
                        data: full.then_some(&result),
                    },
                )?;
            }
        }
        Table::Revs => {
            for (n, lifecycle) in lifecycles().enumerate() {
                keys.rev_write(
                    IDENTITY,
                    &RevState {
                        key: RevKey {
                            row: RowKey {
                                table: TABLE.to_owned(),
                                document_id: ROW.to_owned(),
                            },
                            rev_id: format!("rev:{n}"),
                        },
                        frontier: b"sha256:frontier".to_vec(),
                        snapshot: vec![1, 2, 3],
                        lifecycle,
                        updated_time: 2,
                    },
                    3,
                )?;
            }
        }
        Table::DirtyHeads => {
            for (n, op) in ops().enumerate() {
                let full = n == 0;
                keys.dirty_write(
                    IDENTITY,
                    &RowKey {
                        table: TABLE.to_owned(),
                        document_id: format!("{ROW}:{n}"),
                    },
                    op,
                    7,
                    3,
                    1.5,
                    full.then(|| Base {
                        server_document_id: Some("hosted".to_owned()),
                        projection_hash: Some("projection".to_owned()),
                        root_id: Some("root".to_owned()),
                        node_id: Some("node".to_owned()),
                    }),
                )?;
            }
        }
        Table::MergeManifest => {
            for kind in field_kinds() {
                for full in BRANCHES {
                    let field = format!("{kind:?}:{full}");
                    keys.manifest_write(
                        IDENTITY,
                        &MergeFieldManifest {
                            table: TABLE.to_owned(),
                            row_id: ROW.to_owned(),
                            field,
                            kind,
                            version: 3,
                            accepted_cursor: cursor(full, 8),
                            checkpoint: full.then_some(MergeCheckpointRef {
                                hash: [6; 32],
                                through_cursor: Some(7),
                            }),
                            held: full,
                        },
                        2,
                    )?;
                }
            }
            keys.manifest_write(
                IDENTITY,
                &MergeFieldManifest {
                    table: TABLE.to_owned(),
                    row_id: ROW.to_owned(),
                    field: FIELD.to_owned(),
                    kind: MergeFieldKind::Text,
                    version: 3,
                    accepted_cursor: None,
                    checkpoint: Some(MergeCheckpointRef {
                        hash: [6; 32],
                        through_cursor: None,
                    }),
                    held: true,
                },
                2,
            )?;
        }
        Table::MergeEffects => {
            for effect in effects() {
                keys.effect_insert(IDENTITY, &effect)?;
            }
        }
        Table::MergeCheckpoint => {
            for kind in field_kinds() {
                for full in BRANCHES {
                    let field = format!("{kind:?}:{full}");
                    keys.checkpoint_head_write(
                        place(&field),
                        &[7; 16],
                        &CheckpointHead {
                            kind,
                            hash: [6; 32],
                            through_cursor: cursor(full, 7),
                            size: 3,
                            created_time: 2,
                            image: [8; 16],
                        },
                    )?;
                }
            }
        }
        Table::MergeImageChunks => keys.image_chunk_write(IDENTITY, &[8; 16], 0, &[1, 2, 3])?,
        Table::MergeImageStaging => keys.staging_mark(IDENTITY, &[7; 16], &[8; 16])?,
        Table::MergeLearned => keys.learned_write(place(FIELD), Some(&[1, 2, 3]))?,
        Table::MergeRendered => keys.rendered_write(place(FIELD), 3, &value())?,
        Table::ProjectionRoots => {
            let (root, _) = projection()?;
            keys.projection_root_write(place(FIELD), "text", (3, "layout", &root))?;
        }
        Table::ProjectionPages => {
            for (digest, page) in projection()?.1 {
                keys.projection_page_write(place(FIELD), &digest, page)?;
            }
        }
        Table::Projections => {
            for full in BRANCHES {
                keys.projection_write(IDENTITY, &head(full))?;
            }
        }
        Table::Memberships => {
            for full in BRANCHES {
                keys.membership_write(
                    IDENTITY,
                    "subscription",
                    &member(&format!("hosted:{full}")),
                    Range {
                        lower: full.then_some("lower"),
                        upper: full.then_some("upper"),
                        order: full.then_some("order"),
                    },
                )?;
            }
        }
        Table::Results => {
            let entry = result();
            keys.result_write(
                IDENTITY,
                &entry,
                entry
                    .record(crate::keyspace::record::Record::default())
                    .into_bytes(),
                &[5; 32],
            )?;
        }
        Table::ResultsLeft => keys.result_left_write(IDENTITY, "result", "0001")?,
        Table::ResultsByMember => {
            keys.result_member_write(IDENTITY, &member("hosted"), "result", true)?;
        }
        Table::Replicas => keys.replica_write(
            IDENTITY,
            &crate::keyspace::replicas::ReplicaRecord {
                id: OWNER,
                root: [8; 16],
            },
        )?,
        Table::RemoteRetiredReplicas => keys.retired_write(IDENTITY, &OWNER)?,
        Table::Files => {
            for full in BRANCHES {
                keys.file_write(IDENTITY, &file(full))?;
            }
        }
        Table::IdMappings => {
            for (n, content) in mappings().enumerate() {
                keys.id_mapping_write(IDENTITY, &mapping(n, content))?;
            }
        }
        Table::Uploads => {
            for upload in uploads() {
                keys.upload_write(IDENTITY, &upload)?;
            }
        }
        Table::Remote => {
            for full in BRANCHES {
                keys.remote_write(
                    IDENTITY,
                    &format!("watermark:{full}"),
                    &Watermark {
                        commit_seq: 7,
                        envelope: full.then(|| vec![1, 2, 3]),
                        updated_time: 2,
                    },
                )?;
            }
        }
        Table::RemotePageReceipts => keys.page_receipt_write(IDENTITY, "subscription", "page")?,
        Table::RemotePageAttempts => {
            for full in BRANCHES {
                keys.page_attempt_write(
                    IDENTITY,
                    &RemotePageAttempt {
                        subscription: "subscription".to_owned(),
                        page_id: format!("page:{full}"),
                        previous_page_id: text(full, "previous"),
                        opened_by: OWNER,
                        ready_to_repull: full,
                    },
                )?;
            }
        }
        Table::RemoteHeldPages => {
            for full in BRANCHES {
                keys.held_page_write(
                    IDENTITY,
                    &RemoteHeldPage {
                        subscription: format!("subscription:{full}"),
                        scope: "scope".to_owned(),
                        function: "issues:list".to_owned(),
                        args: value(),
                        position: "position".to_owned(),
                        answered: full,
                        cursor: text(full, "cursor"),
                        last: text(full, "last"),
                        epoch: 3,
                        result_key: "result".to_owned(),
                    },
                )?;
            }
        }
        Table::RemoteSettled => keys.settled_write(IDENTITY, 3, TABLE, "hosted")?,
        Table::Schedules => {
            for job in jobs() {
                keys.schedule_write(IDENTITY, &job)?;
            }
        }
        Table::Counts => {
            for count in counts() {
                keys.count_add(IDENTITY, count, 2)?;
            }
        }
        Table::Downloads => {
            for full in BRANCHES {
                keys.download_write(
                    IDENTITY,
                    &PendingDownload {
                        local_storage_id: format!("_storage|download:{full}"),
                        storage_id: format!("hosted:{full}"),
                        file: HostedFile {
                            sha256: "digest".to_owned(),
                            size: 3,
                            content_type: text(full, "text/plain"),
                            created_time: 1,
                            url: "https://files/hosted".to_owned(),
                        },
                    },
                )?;
            }
        }
        Table::FileHolders => keys.file_holder_write(IDENTITY, "subscription", "hosted")?,
        Table::FieldMeta
        | Table::FieldPages
        | Table::FieldCopy
        | Table::FieldEvents
        | Table::FieldArchive
        | Table::FieldRecords
        | Table::FieldReplica
        | Table::FieldState
        | Table::FieldRows
        | Table::FieldBases
        | Table::FieldPending
        | Table::FieldAnchor => crate::fields::Samples::write(keys, table)?,
        Table::FileHoldersByFile
        | Table::ResultDigests
        | Table::MutationsByOwner
        | Table::DirtyHeadsBySeq
        | Table::MergeEffectsById
        | Table::MergeEffectsApplied
        | Table::MergeEffectsUnplaced
        | Table::ProjectionsByServer
        | Table::MembershipsByRow
        | Table::IdMappingsByConvex
        | Table::IdMappingsDeletedByConvex
        | Table::UploadsByCreated
        | Table::FilesByCreated
        | Table::SchedulesByCreated
        | Table::RemoteEnvelopes
        | Table::SchedulesByState
        | Table::SchedulesLocalByState => {}
    }
    Ok(())
}

/// The store's samples, as `tool generate` writes them to `keyspace/records.txt`.
pub struct Samples;

impl Samples {
    /// Every entry the store's writers leave for the samples, in key order, one a line as its
    /// table, its key and its value in hex. A table no sample reaches is refused, so none goes
    /// unpinned.
    pub fn encode() -> Result<String, StorageError> {
        let entries = Self::entries()?;
        let missing: Vec<String> = Table::FROZEN
            .into_iter()
            .chain(Table::GENERATION)
            .map(|table| format!("{table:?}"))
            .filter(|table| !entries.iter().any(|(label, _, _)| label == table))
            .collect();
        if !missing.is_empty() {
            return Err(StorageError::Unsatisfiable(format!(
                "no layout sample reaches {}",
                missing.join(", ")
            )));
        }
        let lines: Vec<String> = entries
            .iter()
            .map(|(label, key, value)| {
                format!("{label} {} {}", Hex::encode(key), Hex::encode(value))
            })
            .collect();
        Ok(lines.join("\n"))
    }

    fn entries() -> Result<Vec<Entry>, StorageError> {
        let driver = Driver::open(":memory:")?;
        driver.generation_write(1);
        driver.keys(&mut |keys| {
            for table in Table::FROZEN.into_iter().chain(Table::GENERATION) {
                write(keys, table)?;
            }
            document_write(keys)?;
            for mark in marks() {
                keys.mark_write(mark, IDENTITY, 300)?;
            }
            Ok(())
        })?;
        driver.keys(&mut |keys| keys.entries())
    }
}
