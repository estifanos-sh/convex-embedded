//! docs/spec/storage/layout.md, Samples, Pinned

use super::views::id::HOSTED_TABLE_META;
use std::iter::successors;

use sequence::chunk::items::Index;
use sequence::chunk::router::Router;
use value::Hex;

use super::migration::copy::ReplicaCursor;
use super::migration::materialize::DocumentCursor;
use super::migration::target::Check;
use crate::driver::Driver;
use crate::error::StorageError;
use crate::keyspace::Keys;
use crate::keyspace::bootstrap::{
    self, ACTIVE_GENERATION_KEY, CANDIDATE_CHECK_CURSOR_KEY, CANDIDATE_COPY_CURSOR_KEY,
    CANDIDATE_COPY_STATE_KEY, CANDIDATE_DELETE_STATE_KEY, CANDIDATE_FINALIZE_STATE_KEY,
    CANDIDATE_GENERATION_KEY, CANDIDATE_MATERIALIZE_CURSOR_KEY, CANDIDATE_MATERIALIZE_STATE_KEY,
    CANDIDATE_QUEUE_POLICY_STATE_KEY, CANDIDATE_SOURCE_KEY, COMMIT_TS_FLOOR_KEY, CopyState,
    DELETED_GENERATIONS_KEY, DEPLOYMENT_KEY, DeleteState, EPOCH_KEY, FinalizeState,
    LEADER_FENCE_KEY, MaterializeState, NEXT_GENERATION_KEY, PolicyState, SENT_KEY,
};
use crate::keyspace::counts::Count;
use crate::keyspace::documents::Layout;
use crate::keyspace::ledger::MutationRow;
use crate::keyspace::marks::Mark;
use crate::keyspace::revisions::Base;
use crate::keyspace::table::{Entry, Table};
use crate::types::{
    ColValue, ColumnDef, FileMetadata, HostedFile, IdMap, IdMappingContent, IndexDef, Lease,
    MergeFieldDef, MergeFieldKind, MutationStatus, ORIGIN_FLAG_DISCARDED, ORIGIN_FLAG_QUARANTINED,
    Origin, OriginCursor, OriginDisposition, OriginKind, OriginRecord, PendingDownload,
    PendingUpload, RemoteHeldPage, RemoteMember, RemotePageAttempt, RemotePrint, ResultEntry,
    ResultRow, RevKey, RevLifecycle, RevState, RowChangeOp, RowHead, RowKey, ScheduledFunctionKind,
    ScheduledJob, ScheduledState, StoreContract, StoreSchema, TableDef, TablePlacement, Unreturned,
    UploadReceipt,
};

pub(super) const IDENTITY: &str = "identity";
pub(super) const TABLE: &str = "issues";
pub(super) const ROW: &str = "issues|row";
const OWNER: [u8; 16] = [7; 16];
const BRANCHES: [bool; 2] = [true, false];

fn value() -> value::Value {
    use value::Value;
    Value::Object(::value::Object::from([
        ("null".to_owned(), Value::Null),
        ("int".to_owned(), Value::Int64(-3)),
        ("float".to_owned(), Value::Float64(1.5)),
        ("flag".to_owned(), Value::Boolean(true)),
        ("text".to_owned(), Value::String("é".to_owned())),
        (
            "id".to_owned(),
            Value::String(
                value::Minted {
                    table: TABLE,
                    bits: [0x0a; 16],
                }
                .text(),
            ),
        ),
        ("bytes".to_owned(), Value::Bytes(vec![0, 255])),
        (
            "list".to_owned(),
            Value::Array(vec![Value::Int64(1), Value::CommitTs]),
        ),
    ]))
}

fn text(full: bool, text: &str) -> Option<String> {
    full.then(|| text.to_owned())
}

// docs/spec/storage/layout.md, Samples

fn states() -> impl Iterator<Item = ScheduledState> {
    successors(Some(ScheduledState::Pending), |state| match state {
        ScheduledState::Pending => Some(ScheduledState::InProgress {
            lease: Lease::Held { owner: OWNER },
        }),
        ScheduledState::InProgress {
            lease: Lease::Held { .. },
        } => Some(ScheduledState::InProgress { lease: Lease::Free }),
        ScheduledState::InProgress { lease: Lease::Free } => Some(ScheduledState::Complete),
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
    successors(Some(MutationStatus::Committed), |status| match status {
        MutationStatus::Committed => Some(MutationStatus::Failed),
        MutationStatus::Failed => Some(MutationStatus::Sent),
        MutationStatus::Sent => None,
    })
}

fn field_kinds() -> impl Iterator<Item = MergeFieldKind> {
    successors(Some(MergeFieldKind::Count), |kind| match kind {
        MergeFieldKind::Count => Some(MergeFieldKind::Set),
        MergeFieldKind::Set => Some(MergeFieldKind::Object),
        MergeFieldKind::Object => Some(MergeFieldKind::Text),
        MergeFieldKind::Text => Some(MergeFieldKind::Rich),
        MergeFieldKind::Rich => Some(MergeFieldKind::List),
        MergeFieldKind::List => Some(MergeFieldKind::Tree),
        MergeFieldKind::Tree => None,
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
        IdMappingContent::Mapped { .. } => Some(IdMappingContent::Placed {
            convex_id: "placed".to_owned(),
        }),
        IdMappingContent::Placed { .. } => Some(IdMappingContent::Deleted {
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
        RevLifecycle::Current => Some(RevLifecycle::Archived {
            parent: "parent".to_owned(),
        }),
        RevLifecycle::Archived { .. } => None,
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
        Count::Uploads => Some(Count::Stood),
        Count::Stood => None,
    })
}

fn marks() -> impl Iterator<Item = Mark> {
    successors(Some(Mark::CommitSeq), |mark| match mark {
        Mark::CommitSeq => Some(Mark::CreationTimeFloor),
        Mark::CreationTimeFloor => None,
    })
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
        call: (state == ScheduledState::Pending).then(|| "call:sample".to_owned()),
    }
}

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

fn file(full: bool) -> FileMetadata {
    FileMetadata {
        storage_id: format!("_storage|file:{full}"),
        sha256: "digest".to_owned(),
        size: 3,
        content_type: text(full, "text/plain"),
        url: text(full, "https://deployment.invalid/files/1"),
        created_time: 1,
        updated_time: 2,
        sealed: full,
    }
}

fn upload(id: String, lease: Lease, full: bool) -> PendingUpload {
    PendingUpload {
        local_storage_id: id,
        sha256: "digest".to_owned(),
        size: 3,
        content_type: text(full, "text/plain"),
        sealed: full,
        lease,
        receipt: full.then(|| UploadReceipt {
            storage_id: "hosted".to_owned(),
            replica: [6; 16],
        }),
        created_time: 1,
        updated_time: 2,
    }
}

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
        held: full,
        born: full,
        server_base: text(full, "base"),
        logical_clock: 3,
        updated_time: 2,
    }
}

fn result(full: bool) -> ResultEntry {
    ResultEntry {
        withheld: if full {
            vec![Unreturned::Withheld, Unreturned::Asked([4; 32])]
        } else {
            Vec::new()
        },
        key: "result".to_owned(),
        position: if full { "0002" } else { "0001" }.to_owned(),
        skeleton: value(),
        rows: vec![ResultRow {
            path: "0".to_owned(),
            table: TABLE.to_owned(),
            row_id: ROW.to_owned(),
            keys: if full {
                vec!["key".to_owned()]
            } else {
                Vec::new()
            },
        }],
        page: Some("subscription".to_owned()),
        skeleton_hash: [9; 32],
    }
}

fn mapping(n: usize, mapping: IdMappingContent) -> IdMap {
    IdMap {
        table: TABLE.to_owned(),
        local_id: format!("{ROW}:{n}"),
        mapping,
        created_time: 1,
        updated_time: 2,
    }
}

fn pushed_frames() -> Vec<Origin> {
    vec![
        Origin::PushFrames(Vec::new()),
        Origin::PushFrames(vec![crate::room::Pushed {
            room: "spaces:1".to_owned(),
            header: vec![1, 2, 3],
            signature: [9; 64],
            claims: vec![crate::room::Claimed {
                writer: [5; 17],
                commit: [3; 32],
                counter: 4,
                header: vec![4, 5],
                signature: [6; 64],
                cells: vec![("notes".to_owned(), "n1".to_owned(), "title".to_owned())],
            }],
            arrivals: vec![("notes".to_owned(), "n2".to_owned())],
        }]),
    ]
}

fn seals() -> crate::outbox::Seals {
    crate::outbox::Seals {
        entries: vec![crate::outbox::SealEntry {
            root: [5; 32],
            bytes: vec![1, 2, 3],
        }],
        secrets: vec![crate::outbox::Secret {
            root: [5; 32],
            key: [6; 16],
            wrapped: vec![7; 48],
        }],
    }
}

fn origin(kind: OriginKind) -> Vec<Origin> {
    match kind {
        OriginKind::PushEnvelope => vec![Origin::PushEnvelope(vec![1, 2, 3])],
        OriginKind::CandidatePolicy => vec![Origin::Threshold(7), Origin::Marker],
        OriginKind::RemoteProjection => BRANCHES
            .map(|full| Origin::RemoteProjection {
                head: Some(head(full)),
                row: full.then(value),
                applied: full.then(value),
                standing: crate::types::Residue {
                    rowed: full.then_some(crate::types::Rowed::Withheld),
                    switched: full,
                },
                units: if full {
                    vec![(String::new(), vec![1, 2])]
                } else {
                    Vec::new()
                },
            })
            .into_iter()
            .chain([Origin::RemoteProjection {
                head: None,
                row: None,
                applied: None,
                standing: crate::types::Residue {
                    rowed: Some(crate::types::Rowed::Shown),
                    switched: false,
                },
                units: vec![("title".to_owned(), vec![3])],
            }])
            .collect(),
        OriginKind::QueuedBase => vec![Origin::QueuedBase(value())],
        OriginKind::RemovedBase => BRANCHES
            .map(|full| Origin::Removed {
                landed: full.then(value),
                deleted: full,
            })
            .to_vec(),
        OriginKind::PushAuthor => vec![Origin::PushAuthor("runner:worker".to_owned())],
        OriginKind::PushRooms => vec![
            Origin::PushRooms(Vec::new()),
            Origin::PushRooms(vec!["spaces:1".to_owned(), "spaces:2".to_owned()]),
        ],
        OriginKind::PushFrames => pushed_frames(),
        OriginKind::PushWritten => vec![
            Origin::PushWritten(crate::types::Writes::default()),
            Origin::PushWritten(crate::types::Writes {
                images: vec![
                    crate::push::Image::Value {
                        table: "notes".to_owned(),
                        row_id: "notes:1".to_owned(),
                        value: value(),
                        collaborative: vec!["body".to_owned()],
                        creation_time: 1.0,
                    },
                    crate::push::Image::Deleted {
                        table: "notes".to_owned(),
                        row_id: "notes:2".to_owned(),
                    },
                ],
                unset: vec![crate::push::Unset {
                    image: 0,
                    fields: vec!["tag".to_owned()],
                }],
            }),
        ],
        OriginKind::PushForwarded => vec![
            Origin::PushForwarded(crate::types::Forwarded { barrier: 7 }),
            Origin::PushForwarded(crate::types::Forwarded { barrier: 9 }),
        ],
        OriginKind::PushSeals => vec![
            Origin::PushSeals(crate::outbox::Seals::default()),
            Origin::PushSeals(seals()),
        ],
        OriginKind::PushAllocated => vec![
            Origin::PushAllocated(Vec::new()),
            Origin::PushAllocated(jobs()),
        ],
        OriginKind::PushSealed => vec![
            Origin::PushSealed(Vec::new()),
            Origin::PushSealed(vec![crate::types::SealedImage {
                table: "notes".to_owned(),
                row: "notes:1".to_owned(),
                field: "secret".to_owned(),
                reads: vec![[3; 32]],
                envelope: vec![1, 2, 3],
            }]),
        ],
        OriginKind::PushReads => vec![
            Origin::PushReads(Vec::new()),
            Origin::PushReads(vec![("notes".to_owned(), "notes:1".to_owned())]),
        ],
        OriginKind::QueuedRuntimes => vec![Origin::QueuedRuntimes(vec![crate::push::Runtime {
            schema_hash: "schema".to_owned(),
            module_graph_hash: "graph".to_owned(),
            contract_id: "contract".to_owned(),
        }])],
    }
}

fn dispositions() -> [(i64, Vec<u8>); 2] {
    [ORIGIN_FLAG_QUARANTINED, ORIGIN_FLAG_DISCARDED].map(|flags| {
        let disposition = OriginDisposition {
            migration_id: "migration".to_owned(),
            reason: "reason".to_owned(),
            prior_payload: (flags == ORIGIN_FLAG_QUARANTINED).then(|| vec![1, 2, 3]),
        };
        (flags, disposition.encode())
    })
}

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
        SENT_KEY,
    ] {
        records.push((
            key.to_owned(),
            bootstrap::number(1_700_000_000_000_000_000).to_vec(),
        ));
    }
    records.push((
        DEPLOYMENT_KEY.to_owned(),
        value::Value::Object(value::Object::from([
            ("class".to_owned(), value::Value::String("s16".to_owned())),
            (
                "name".to_owned(),
                value::Value::String("tall-tiger-123".to_owned()),
            ),
            ("region".to_owned(), value::Value::Null),
        ]))
        .encode(),
    ));
    records.push((
        EPOCH_KEY.to_owned(),
        crate::store::views::deployment::Epoch::Named(
            "kd7c4w9v1m2q8e3r5t6y7u8i9o0p1a2s".to_owned(),
        )
        .encode(),
    ));
    records.push((
        DELETED_GENERATIONS_KEY.to_owned(),
        bootstrap::generations(&[1, 2]),
    ));
    records.push((
        crate::keyspace::content::NEXT_CONTENT_KEY.to_owned(),
        7u64.to_be_bytes().to_vec(),
    ));
    records.push((
        crate::keyspace::content::ARENAS_KEY.to_owned(),
        crate::keyspace::content::Tally {
            active: 1,
            live: [3, 9],
        }
        .bytes(),
    ));
    records.extend(cursors());
    records
}

fn cursors() -> Vec<(String, Vec<u8>)> {
    let mut records = Vec::new();
    let replica = ReplicaCursor {
        identity_key: IDENTITY.to_owned(),
    };
    records.push((CANDIDATE_COPY_CURSOR_KEY.to_owned(), replica.encode()));
    for full in BRANCHES {
        let check = Check {
            table: 3,
            after: full.then(|| {
                vec![
                    ColValue::Real(1_700_000_000_000.0),
                    ColValue::Text(IDENTITY.to_owned()),
                ]
            }),
        };
        records.push((
            format!("{CANDIDATE_CHECK_CURSOR_KEY}:{full}"),
            check.encode(),
        ));
    }
    for full in BRANCHES {
        let device = DocumentCursor {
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
    let mut records = vec![
        ("contract".to_owned(), contract.encode()),
        ("cursor".to_owned(), cursor.encode()),
    ];
    records.extend(migration());
    for full in BRANCHES {
        let policy = super::migration::policy::QueuePolicyCursor {
            origin: cursor.clone(),
            association_offset: full.then_some(4),
        };
        records.push((format!("policy:{full}"), policy.encode()));
    }
    records
}

fn any() -> value::Value {
    field(value::Value::Object(::value::Object::from([(
        "type".to_owned(),
        value::Value::String("any".to_owned()),
    )])))
}

fn string() -> value::Value {
    field(value::Value::Object(::value::Object::from([(
        "type".to_owned(),
        value::Value::String("string".to_owned()),
    )])))
}

fn id() -> value::Value {
    field(value::Value::Object(::value::Object::from([
        ("type".to_owned(), value::Value::String("id".to_owned())),
        (
            "tableName".to_owned(),
            value::Value::String(TABLE.to_owned()),
        ),
    ])))
}

fn field(validator: value::Value) -> value::Value {
    value::Value::Object(::value::Object::from([
        ("fieldType".to_owned(), validator),
        ("optional".to_owned(), value::Value::Boolean(false)),
    ]))
}

fn document() -> value::Value {
    value::Value::Object(::value::Object::from([
        ("type".to_owned(), value::Value::String("object".to_owned())),
        (
            "value".to_owned(),
            value::Value::Object(::value::Object::from([
                ("labels".to_owned(), any()),
                ("parent".to_owned(), id()),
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
        columns: vec![
            ColumnDef {
                name: "status".to_owned(),
                field: None,
            },
            ColumnDef {
                name: "parent".to_owned(),
                field: None,
            },
            ColumnDef {
                name: "labels".to_owned(),
                field: None,
            },
        ],
        merge_fields: Vec::new(),
        document: Some(crate::json::text(&document())),
        indexes: vec![
            IndexDef {
                name: "by_status".to_owned(),
                fields: vec!["status".to_owned()],
                columns: None,
            },
            IndexDef {
                name: "by_parent".to_owned(),
                fields: vec!["parent".to_owned()],
                columns: None,
            },
            IndexDef {
                name: "by_labels".to_owned(),
                fields: vec!["labels".to_owned()],
                columns: None,
            },
        ],
        search_indexes: vec![IndexDef {
            name: "search_title".to_owned(),
            fields: vec!["title".to_owned(), "status".to_owned(), "parent".to_owned()],
            columns: None,
        }],
        vector_indexes: Vec::new(),
        staged_vectors: Vec::new(),
        scope: None,
    }
}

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
                            validator: full.then(|| value::Encoded::from(&value())),
                            shape: full.then(|| value::Encoded::from(&value())),
                            member: full.then(|| value::Encoded::from(&value())),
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
                vector_indexes: Vec::new(),
                staged_vectors: Vec::new(),
                scope: Some("account".to_owned()),
            },
        })
        .collect()
}

fn compound() -> value::Value {
    value::Value::Array(vec![
        value::Value::Null,
        value::Value::Int64(-300),
        value::Value::Int64(0),
        value::Value::Int64(1 << 40),
        value::Value::Float64(-0.5),
        value::Value::Boolean(true),
        value::Value::String("a\0b".to_owned()),
        value::Value::Bytes(vec![0, 0xFF]),
        value::Value::Object(::value::Object::from([
            (String::new(), value::Value::Array(Vec::new())),
            ("kind".to_owned(), value::Value::Boolean(false)),
        ])),
    ])
}

fn document_write(keys: &mut Keys<'_>) -> Result<(), StorageError> {
    let def = table();
    let layout = Layout::new(&def, Some(&document()));
    let fields = value::Object::from([
        (
            "parent".to_owned(),
            value::Value::String(
                value::Minted {
                    table: TABLE,
                    bits: [0x0f; 16],
                }
                .text(),
            ),
        ),
        ("status".to_owned(), value::Value::String("open".to_owned())),
        ("labels".to_owned(), compound()),
        (
            "title".to_owned(),
            value::Value::String("Stored records".to_owned()),
        ),
    ]);
    let document = value::Value::Object(fields).encode();
    let doc = layout.data.keyed(&document, 1.5)?;
    super::documents::sample(keys, &layout, doc)
}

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
        }
        Table::Book => {
            keys.book_members(
                IDENTITY,
                &[
                    (
                        [9; 32],
                        crate::Member {
                            relay: Some("https://relay.example".to_owned()),
                            index: 1,
                        },
                    ),
                    (
                        [8; 32],
                        crate::Member {
                            relay: None,
                            index: 2,
                        },
                    ),
                ],
            )?;
            keys.book_homed(
                "spaces:1",
                &[([9; 32], Some("home".to_owned())), ([8; 32], None)],
            )?;
            keys.book_relayed(&["https://relay.example".to_owned()])?;
            keys.book_write(
                &[9; 32],
                &[
                    std::net::SocketAddr::from(([192, 168, 1, 20], 51_820)),
                    std::net::SocketAddr::from(([0xfd00, 0, 0, 0, 0, 0, 0, 0x20], 51_820)),
                ],
            )?;
        }
        Table::Keyrings => {
            keys.keyrings_entries(
                IDENTITY,
                &[7; 32],
                0,
                &[crate::KeyringEntry {
                    bytes: vec![1, 2, 3],
                    recipients: vec![crate::KeyringRecipient {
                        kind: 3,
                        member: [8; 32],
                        recipient: [9; 32],
                    }],
                }],
            );
            keys.keyrings_wrap(
                IDENTITY,
                &crate::KeyringWrap {
                    root: [7; 32],
                    key: [6; 16],
                    member: [8; 32],
                    recipient: [9; 32],
                    bytes: vec![4, 5],
                },
            );
            keys.keyrings_sender(
                IDENTITY,
                &crate::KeyringSender {
                    root: [7; 32],
                    key: [6; 16],
                    sender: "00".repeat(16),
                    bytes: vec![6],
                },
            );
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
                        record_key: if kind.roomed() {
                            crate::keyspace::origin::framed_key("spaces:1", &[at])
                        } else {
                            vec![at]
                        },
                        flags,
                        payload,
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
        Table::FileBodies => keys.body_write(
            7,
            &crate::keyspace::content::Body {
                arena: 1,
                size: 3,
                runs: crate::arena::Runs::new(vec![(9, 1)]),
            },
        ),
        Table::FileHolds => keys.hold_write(2, IDENTITY, "storage", &[8; 32])?,
        Table::Meta => {
            let schema = StoreSchema {
                hash: "schema".to_owned(),
                tables: tables_declared()
                    .into_iter()
                    .map(std::sync::Arc::new)
                    .collect(),
            };
            keys.meta_write(IDENTITY, "schema_manifest", &schema.encode())?;
            keys.meta_write(
                IDENTITY,
                crate::keyspace::results::CONFIRMED_META,
                &[[3_u8; 16].as_slice(), 7_i64.to_be_bytes().as_slice()].concat(),
            )?;
            keys.meta_write(
                IDENTITY,
                &format!("{HOSTED_TABLE_META}{TABLE}"),
                &[
                    32_u32.to_le_bytes().as_slice(),
                    7_i64.to_le_bytes().as_slice(),
                ]
                .concat(),
            )?;
        }
        Table::Mutations => {
            let rows = statuses()
                .map(|status| (status, true))
                .chain([(MutationStatus::Committed, false)]);
            for (n, (status, full)) in rows.enumerate() {
                let result = value();
                keys.mutation_write(
                    IDENTITY,
                    "client",
                    &format!("mutation:{n}"),
                    &MutationRow {
                        status,
                        result: full.then_some(&result),
                        error: full.then_some("error"),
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
                    (TABLE, &format!("{ROW}:{n}")),
                    op,
                    7,
                    3,
                    full.then_some(5),
                    full.then(|| Base {
                        server_document_id: Some("hosted".to_owned()),
                        projection_hash: Some("projection".to_owned()),
                    })
                    .as_ref(),
                )?;
            }
            keys.dirty_write(
                IDENTITY,
                (super::REVISIONS, &format!("{}|{ROW}", super::REVISIONS)),
                RowChangeOp::Write,
                7,
                3,
                None,
                None,
            )?;
        }
        Table::Memberships => {
            let page = keys.membership_enter(IDENTITY, "subscription")?;
            for full in BRANCHES {
                let id = if full { "hosted" } else { "other" };
                keys.membership_write(IDENTITY, page, &member(id), true)?;
            }
        }
        Table::Results => {
            for full in BRANCHES {
                let entry = result(full);
                keys.result_write(
                    IDENTITY,
                    &entry,
                    (
                        entry
                            .record(crate::keyspace::record::Record::default(), &[false])
                            .into_bytes(),
                        &[5; 32],
                    ),
                    (
                        crate::keyspace::results::Stamp::default(),
                        crate::keyspace::results::Stamp::new(Some(7), true),
                    ),
                )?;
            }
        }
        Table::ResultsLeft => keys.result_left_write(IDENTITY, "result", "0001", true)?,
        Table::ResultsKept => {
            keys.result_kept_write(IDENTITY, "result", "0001", &member("hosted"), true)?;
        }
        Table::ResultsByMember => {
            keys.result_member_write(IDENTITY, &member("hosted"), "result", true)?;
        }
        Table::Replicas => keys.replica_write(
            IDENTITY,
            &crate::keyspace::replicas::ReplicaRecord {
                id: OWNER,
                root: [8; 16],
                marker: true,
                key: Some([4; 32]),
                retired: vec![crate::keyspace::replicas::Retired {
                    id: [6; 16],
                    through: 5,
                    sealed: true,
                    draw: 0,
                    from: 0,
                    key: None,
                }],
            },
        )?,
        Table::Files => {
            for full in BRANCHES {
                keys.file_write(IDENTITY, &file(full))?;
            }
        }
        Table::IdMappings => {
            for (n, content) in mappings().enumerate() {
                keys.id_mapping_write(IDENTITY, &mapping(n, content))?;
            }
            for (own, mapping) in [
                (
                    "own",
                    IdMappingContent::Mapped {
                        convex_id: "own".to_owned(),
                    },
                ),
                (
                    "own-deleted",
                    IdMappingContent::Deleted {
                        convex_id: Some("own-deleted".to_owned()),
                    },
                ),
            ] {
                keys.id_mapping_write(
                    IDENTITY,
                    &IdMap {
                        local_id: own.to_owned(),
                        mapping,
                        created_time: 1,
                        updated_time: 2,
                        table: TABLE.to_owned(),
                    },
                )?;
            }
            for (n, full) in [(1, true), (2, false)] {
                keys.projection_write(
                    IDENTITY,
                    &RowHead {
                        local_document_id: format!("{ROW}:{n}"),
                        ..head(full)
                    },
                )?;
            }
        }
        Table::Refs => {
            let id = value::Minted {
                table: TABLE,
                bits: [1; 16],
            }
            .text();
            let holder = value::Minted {
                table: TABLE,
                bits: [2; 16],
            }
            .text();
            keys.ref_write(IDENTITY, TABLE, &id, TABLE, &holder, true)?;
        }
        Table::Lineages => keys.lineage_write(
            IDENTITY,
            TABLE,
            "hosted",
            &value::Minted {
                table: TABLE,
                bits: [0; 16],
            }
            .text(),
        )?,
        Table::Sourced => keys.sourced_write(IDENTITY, &[6; 32], (TABLE, ROW), true)?,
        Table::Restores => {
            keys.restore_owe(IDENTITY)?;
            keys.restore_skip(IDENTITY, (TABLE, ROW), true)?;
        }
        Table::Uploads => {
            for upload in uploads() {
                keys.upload_write(IDENTITY, &upload)?;
            }
        }
        Table::RemoteEnvelopes => keys.remote_write(IDENTITY, 7, "mutation", (2, 3))?,
        Table::RemoteHeldUnprinted => {
            let subscription = "subscription:unprinted".to_owned();
            let held = |prints: Vec<RemotePrint>| RemoteHeldPage {
                subscription: subscription.clone(),
                scope: "scope".to_owned(),
                function: "issues:list".to_owned(),
                args: value(),
                position: "position".to_owned(),
                answered: true,
                cursor: None,
                last: None,
                result_key: "result".to_owned(),
                prints: prints.into(),
                part: None,
                owed: false,
                seam: None,
            };
            let print = RemotePrint {
                print: [8; 8],
                table: "issues".into(),
                id: "unprinted".into(),
            };
            let page = "e".repeat(64);
            keys.held_page_land(IDENTITY, &held(vec![print]), &page, (None, false))?;
            keys.held_page_land(IDENTITY, &held(Vec::new()), &page, (None, true))?;
        }
        Table::RemoteHeldPages => {
            let page = |digit: char| digit.to_string().repeat(64);
            for full in BRANCHES {
                let subscription = format!("subscription:{full}");
                keys.page_attempt_write(
                    IDENTITY,
                    &RemotePageAttempt {
                        subscription: subscription.clone(),
                        page_id: page('a'),
                        previous_page_id: full.then(|| page('b')),
                        state: if full {
                            crate::types::Attempt::Repull
                        } else {
                            crate::types::Attempt::Staged { by: OWNER }
                        },
                    },
                )?;
                keys.held_page_land(
                    IDENTITY,
                    &RemoteHeldPage {
                        subscription: subscription.clone(),
                        scope: "scope".to_owned(),
                        function: "issues:list".to_owned(),
                        args: value(),
                        position: "position".to_owned(),
                        answered: full,
                        cursor: text(full, "cursor"),
                        last: text(full, "last"),
                        result_key: "result".to_owned(),
                        prints: if full {
                            vec![RemotePrint {
                                print: [7; 8],
                                table: "issues".into(),
                                id: "row".into(),
                            }]
                            .into()
                        } else {
                            Vec::new().into()
                        },
                        part: text(full, "part"),
                        owed: full,
                        seam: full.then(value),
                    },
                    &page('c'),
                    (None, false),
                )?;
                keys.page_attempt_write(
                    IDENTITY,
                    &RemotePageAttempt {
                        subscription: subscription.clone(),
                        page_id: page('d'),
                        previous_page_id: Some(page('c')),
                        state: if full {
                            crate::types::Attempt::Repull
                        } else {
                            crate::types::Attempt::Staged { by: OWNER }
                        },
                    },
                )?;
                if !full {
                    keys.held_page_delete(IDENTITY, &subscription)?;
                }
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
                            sealed: full,
                        },
                    },
                )?;
            }
        }
        Table::FileHolders => {
            keys.file_holder_write(IDENTITY, "subscription", &member("row"), "hosted")?;
        }
        Table::Fronts => {
            keys.settled_write(IDENTITY, 1, TABLE, "front")?;
            keys.settled_delete(IDENTITY, 1, TABLE, "front")?;
        }
        Table::FieldMeta
        | Table::FieldRows
        | Table::FieldReplica
        | Table::FieldUnanswered
        | Table::FieldCaps
        | Table::FieldDeferred
        | Table::FieldBases
        | Table::FieldKept
        | Table::FieldOwed
        | Table::FieldWindow => field_samples(keys)?,
        Table::FieldHeld | Table::FieldHeldDocs | Table::FieldHeldRecords => held_samples(keys)?,
        Table::FieldAsks => {
            let place = crate::keyspace::fields::Place {
                identity: IDENTITY,
                table: TABLE,
                row: ROW,
                field: "body",
            };
            keys.field_ask_write(place, &sequence::Writer([1; sequence::WRITER]), 9)?;
        }
        Table::RoomFrames => {
            for (turn, frame, verdict) in [
                (3, Some(vec![1, 2, 3]), None),
                (4, None, Some(crate::room::Verdict::Rejected([4; 64]))),
            ] {
                keys.room_frame_write(
                    IDENTITY,
                    ROW,
                    &crate::room::Kept {
                        author: (1 << 32) | 2,
                        turn,
                        owed: frame.is_some(),
                        frame,
                        verdict,
                    },
                )?;
            }
        }
        Table::RoomFacts => keys.room_fact_write(
            IDENTITY,
            ROW,
            &crate::room::Fact {
                kind: 1,
                key: vec![5; 8],
                entry: Some(vec![1, 2, 3]),
            },
        )?,
        Table::RoomSwitched => {
            keys.room_switch(IDENTITY, ROW, (TABLE, ROW))?;
        }
        Table::RoomRowed => keys.room_rowed(IDENTITY, ROW, (TABLE, ROW), true)?,
        Table::FileHoldersByFile
        | Table::DocumentCounts
        | Table::ResultDigests
        | Table::ResultsLive
        | Table::DirtyHeadsByCommit
        | Table::DirtyRevisionsBySeq
        | Table::MembershipsByRow
        | Table::RefsByHolder
        | Table::RemoteSettledRows
        | Table::RemoteSettledTables
        | Table::RemoteHeldPrints
        | Table::RemoteHeldPrintsByRow
        | Table::Subscriptions
        | Table::IdMappingsDeletedByConvex
        | Table::UploadsByCreated
        | Table::FilesByCreated
        | Table::SchedulesByCreated
        | Table::SchedulesByExpiry
        | Table::SchedulesByState
        | Table::SchedulesLocalByState => {}
    }
    Ok(())
}

#[expect(
    clippy::too_many_lines,
    reason = "one sample of each followed-field table, side by side"
)]
fn field_samples(keys: &mut Keys<'_>) -> Result<(), StorageError> {
    let writer = sequence::Writer([1; sequence::WRITER]);
    let place = crate::keyspace::fields::Place {
        identity: IDENTITY,
        table: TABLE,
        row: ROW,
        field: "body",
    };
    keys.field_meta_write(place, &crate::fields::Meta::default())?;
    keys.field_meta_write(
        crate::keyspace::fields::Place {
            field: "landed",
            ..place
        },
        &crate::fields::Meta {
            ground: crate::fields::Ground::Landed,
            cursor: Some(crate::fields::Cursor { ts: 1, seq: 2 }),
            round: Some(crate::fields::Round {
                bound: None,
                reach: crate::fields::Reach::Reached,
            }),
            ..crate::fields::Meta::default()
        },
    )?;
    keys.field_meta_write(
        crate::keyspace::fields::Place {
            field: "title",
            ..place
        },
        &crate::fields::Meta {
            ground: crate::fields::Ground::Unlanded(crate::fields::Unlanded {
                base: "base".to_owned(),
                grant: crate::fields::Grant {
                    cap: "cap".to_owned(),
                    up_to: 1,
                },
                next: 1,
                opened: true,
            }),
            known: sequence::fold::Frontier::new(vec![(writer, 3)]),
            rendered: Some(sequence::fold::Frontier::new(vec![(writer, 1)])),
            round: Some(crate::fields::Round {
                bound: Some(4),
                reach: crate::fields::Reach::Short,
            }),
            read: Some(2),
            shown: 1,
            stood: vec![(writer, 1)],
            passed: Some((writer, 2)),
            spent: vec![(writer, 1, 0)],
            unlogged: vec![(writer, 2, 1)],
            retired: Some(crate::fields::Retired {
                through: 1,
                writers: vec![(writer, 1)],
            }),
            seed: Some("seed".to_owned()),
            window: Some(crate::fields::Window {
                pages: 1,
                known: sequence::fold::Frontier::new(vec![(writer, 3)]),
            }),
            ..crate::fields::Meta::default()
        },
    )?;
    keys.field_base_write(
        place,
        &writer,
        &sequence::fold::Base {
            counter: 2,
            stamp: 3,
            frontier: sequence::fold::Frontier::new(vec![(writer, 1)]),
        },
    )?;
    keys.field_row_write(place, 0, &crate::fields::Logged::Spent(writer, 1))?;
    keys.field_row_write(
        place,
        2,
        &crate::fields::Logged::Held(sequence::fold::Row {
            writer,
            counter: 4,
            stamp: 3,
            frontier: sequence::fold::Frontier::new(vec![(writer, 3)]),
            ops: Vec::new(),
        }),
    )?;
    keys.field_row_file(
        place,
        1,
        1,
        &crate::fields::Logged::Settled(
            sequence::fold::Row {
                writer,
                counter: 2,
                stamp: 1,
                frontier: sequence::fold::Frontier::default(),
                ops: Vec::new(),
            },
            sequence::fold::Frontier::new(vec![(writer, 1)]),
        ),
    )?;
    keys.field_own_write(place, &writer, 1, 0)?;
    keys.field_window_write(
        place,
        (0, 0),
        (
            &sequence::fold::Row {
                writer,
                counter: 3,
                stamp: 2,
                frontier: sequence::fold::Frontier::new(vec![(writer, 2)]),
                ops: Vec::new(),
            },
            true,
        ),
    )?;
    keys.field_grant_write(
        place,
        &crate::fields::Grant {
            cap: "cap".to_owned(),
            up_to: 1,
        },
    )?;
    keys.field_kept_write(
        crate::keyspace::fields::Place {
            field: "title",
            ..place
        },
        &crate::fields::Kept {
            base: "base".to_owned(),
            grant: crate::fields::Grant {
                cap: "kept".to_owned(),
                up_to: 2,
            },
        },
    )?;
    keys.field_deferred_write(
        place,
        &writer,
        1,
        &crate::fields::Deferred {
            mutation_id: "mutation".to_owned(),
            time: 1.0,
        },
    )?;
    keys.field_was_write(place, 1, (&writer, 2), None)?;
    keys.field_was_write(
        place,
        2,
        (&writer, 2),
        Some(&crate::fields::Logged::Spent(writer, 1)),
    )?;
    keys.field_typed_write(
        place,
        3,
        &crate::fields::Typed {
            mutation_id: "typed".to_owned(),
            offset: 1,
            digest: "digest".to_owned(),
        },
    )?;
    keys.field_owed_write(place, &writer, "replica", 1)?;
    keys.field_shown_write(place, &writer, 1, &value::Value::String("shown".to_owned()))?;
    for (identity, reclaimed) in [(IDENTITY, Some(1)), ("unreclaimed", None)] {
        keys.field_replica_write(
            identity,
            &crate::fields::Replica {
                writer: Some(writer),
                next: 1,
                clock: 1,
                reclaimed,
                moved: Some(crate::fields::Move {
                    writer,
                    from: 1,
                    succeeds: writer,
                }),
                base: 1,
                landed: 1,
                draw: 1,
                drawn: 1,
                rows: 1,
            },
        )?;
    }
    Ok(())
}

fn held_samples(keys: &mut Keys<'_>) -> Result<(), StorageError> {
    use sequence::chunk::map::{Map, Moved};
    use std::rc::Rc;

    let mut field = crate::held::Chars::seed("abc")?;
    field.write_as(sequence::Writer([1; sequence::WRITER]))?;
    field.insert(0, "x")?;
    field.insert(3, "y")?;
    field.insert(1, "z")?;
    field.delete(0, 1)?;
    field.delete(1, 1)?;
    field.mint(1, None)?;
    field.show(Some(1))?;
    retiring(&mut field)?;
    branched(&mut field)?;
    let mut flush = field.flush()?;
    retired(&flush)?;
    let map = Map {
        inc: 1,
        at: 1,
        entries: vec![Moved {
            run: Rc::from([sequence::chunk::key::El::inc(1)].as_slice()),
            off: 0,
            len: 3,
            inc: 2,
            to: 0,
        }],
    };
    flush.docs.push((
        0,
        crate::held::Doc::Map,
        1,
        Some(crate::held::mapped(&map)?),
    ));
    let (router, index) = (Router::default(), Index::default());
    let shape = crate::held::shape(&router, &index)?;
    let laid = crate::held::laid(&sequence::chunk::keyed::Directory::empty(1));
    flush.docs.extend([
        (1, crate::held::Doc::Container, 0, Some(shape)),
        (1, crate::held::Doc::Directory, 0, Some(laid)),
    ]);
    let ids = sequence::chunk::items::Ids::new(
        1,
        vec![sequence::chunk::items::Placed {
            id: sequence::chunk::items::ItemId {
                author: sequence::chunk::key::Author::device(sequence::chunk::key::Who::Index(0)),
                counter: 1,
            },
            run: Rc::from([sequence::chunk::key::El::inc(1)].as_slice()),
            off: 0,
            node: None,
            floor: None,
        }],
    );
    for (doc, number, bytes) in crate::held::paged::Paged::default().ids(1, 1, Some(&ids))? {
        flush.docs.push((1, doc, number, bytes));
    }
    flush.docs.push((
        1,
        crate::held::Doc::Slots,
        1,
        Some(
            sequence::chunk::keyed::Slots::new(
                1,
                vec![sequence::chunk::keyed::Slot::plain(
                    std::sync::Arc::from(&b"key"[..]),
                    value(),
                )],
            )
            .encode(),
        ),
    ));
    flush
        .records
        .push((crate::held::Dot::own(9), Some(drafted()?)));
    flush
        .records
        .push((crate::held::Dot::member(1, 2), Some(placed_sample()?)));
    keys.held_write(
        crate::keyspace::fields::Place {
            identity: IDENTITY,
            table: TABLE,
            row: ROW,
            field: "body",
        },
        &flush,
    )
}

/// docs/spec/sync/reclaim.yaml, Owners
fn retiring(field: &mut crate::held::Chars) -> Result<(), StorageError> {
    let writer = |at: u8| sequence::Writer([at; sequence::WRITER]);
    field.owners.frame();
    field.write_as(writer(2))?;
    field.owners.name(writer(1), 5);
    field.insert(0, "w")?;
    field.mint(2, None)?;
    field.write_as(writer(3))?;
    field.owners.spent.insert(3, 4);
    Ok(())
}

/// docs/spec/storage/layout.md, Samples
fn retired(flush: &crate::held::Flush) -> Result<(), StorageError> {
    let retired = flush
        .docs
        .iter()
        .filter(|doc| doc.1 == crate::held::Doc::Retired)
        .count();
    if retired == 2 {
        return Ok(());
    }
    Err(StorageError::Invariant(format!(
        "the held sample retires {retired} owners, not a named framed one and an unnamed unframed one"
    )))
}

/// docs/spec/storage/layout.md, Samples
fn branched(field: &mut crate::held::Chars) -> Result<(), StorageError> {
    field.raw_as(Some(Box::new(value())));
    (field.token, field.control) = (3, Some(VERSION));
    (field.own, field.origin) = (Some(2), Some(5));
    field.images.insert(1, "image".to_owned());
    let record = field
        .records
        .get_mut(&1)
        .ok_or_else(|| StorageError::Invariant("the held sample holds no record 1".to_owned()))?;
    record.emptied = crate::held::Emptied::Removed;
    record.stage.settle(crate::held::Answer::Retracted);
    let pushed = record.carried();
    pushed.mutation.push = Some(1);
    pushed.writer = Some(sequence::Writer([1; sequence::WRITER]));
    pushed.pair = PAIR;
    Ok(())
}

const VERSION: crate::held::Version = crate::held::Version {
    counter: 2,
    nonce: 3,
};

const PAIR: crate::held::Pair = crate::held::Pair {
    control: Some(VERSION),
    row: Some(VERSION),
    seed: Some(6),
};

/// docs/spec/storage/layout.md, Samples
fn drafted() -> Result<Vec<u8>, StorageError> {
    let mut record = crate::held::Draft::new(
        9,
        crate::held::Mutation {
            push: Some(2),
            ..crate::held::Mutation::default()
        },
        0,
        0,
        vec![sequence::chunk::fold::Edited {
            address: vec!["body".to_owned()],
            ops: Vec::new(),
        }],
    );
    record.stage.mint();
    record.stage.settle(crate::held::Answer::Retracted);
    record.emptied = crate::held::Emptied::Written;
    record.writer = Some(sequence::Writer([4; sequence::WRITER]));
    record.pair = PAIR;
    record.room = Some((
        [5; sequence::chunk::rank::PRINCIPAL],
        sequence::room::Rank {
            era: sequence::room::Era {
                successions: 1,
                removals: 2,
            },
            depth: 3,
            author: sequence::room::Author {
                account: 4,
                device: 5,
            },
            turn: 6,
            op: 0,
        },
    ));
    record.encode()
}

/// docs/spec/sync/peers.yaml, Ranked
fn placed_sample() -> Result<Vec<u8>, StorageError> {
    let mut record = crate::held::Draft::new(2, crate::held::Mutation::default(), 0, 0, Vec::new());
    record.author = Some(1);
    record.slot = 1;
    record.writer = Some(sequence::Writer([1; sequence::WRITER]));
    record.stage.settle(crate::held::Answer::Answered);
    record.encode()
}

/// docs/spec/storage/layout.md, Pinned
pub struct Samples;

impl Samples {
    /// docs/spec/storage/layout.md, Pinned
    pub fn encode() -> Result<String, StorageError> {
        let entries = Self::entries()?;
        let missing: Vec<String> = Table::FROZEN
            .into_iter()
            .chain(Table::GENERATION)
            .map(|table| format!("{table:?}"))
            .filter(|table| !entries.iter().any(|(label, _, _)| label == table))
            .collect();
        if !missing.is_empty() {
            return Err(StorageError::Invariant(format!(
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
        let driver = Driver::open(":memory:", &lsm::bench_key())?;
        driver.generation_write(1);
        driver.laid();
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
