//! Records of every kind the store keeps, each written from fixed values by the code the product
//! writes it with: every table through its keyspace writer, every originated payload, a document
//! with its index and search entries, and the bootstrap and meta records, one for each enum
//! variant and optional branch a codec writes differently. `node tools/generate.ts` writes their
//! bytes ([`Samples::encode`], through `derive records`) to `keyspace/records.txt`, and the
//! store's layout identity digests that file at compile time, so a codec that writes other bytes
//! opens a store an earlier one wrote as incompatible.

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
    DELETED_GENERATIONS_KEY, DEPLOYMENT_KEY, DeleteState, EPOCH_KEY, FRAMED_KEY, FinalizeState,
    LEADER_FENCE_KEY, MaterializeState, NEXT_GENERATION_KEY, PolicyState,
};
use crate::keyspace::counts::Count;
use crate::keyspace::documents::Layout;
use crate::keyspace::ledger::MutationRow;
use crate::keyspace::marks::Mark;
use crate::keyspace::revisions::Base;
use crate::keyspace::session::{Cell, Clock, Did, Prior, Rank, Wait};
use crate::keyspace::table::{Entry, Table};
use crate::types::{
    ColValue, ColumnDef, FileMetadata, HostedFile, IdMap, IdMappingContent, IndexDef, Lease,
    MergeFieldDef, MergeFieldKind, MutationStatus, ORIGIN_FLAG_DISCARDED, ORIGIN_FLAG_QUARANTINED,
    Origin, OriginCursor, OriginDisposition, OriginKind, OriginRecord, PendingDownload,
    PendingUpload, RemoteHeldPage, RemoteMember, RemotePageAttempt, RemotePrint, ResultEntry,
    ResultRow, RevKey, RevLifecycle, RevState, RowChangeOp, RowHead, RowKey, ScheduledFunctionKind,
    ScheduledJob, ScheduledState, StoreContract, StoreSchema, TableDef, TablePlacement,
    UploadReceipt,
};

const IDENTITY: &str = "identity";
const TABLE: &str = "issues";
const ROW: &str = "issues|row";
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

// Each enum's samples below are a chain through a match over its variants, one link per variant
// and per optional branch inside one: a variant the match does not name fails to compile, so a
// new one cannot go unsampled.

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
        receipt: full.then(|| UploadReceipt {
            storage_id: "hosted".to_owned(),
            replica: [6; 16],
        }),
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
        held: full,
        server_base: text(full, "base"),
        logical_clock: 3,
        updated_time: 2,
    }
}

fn result() -> ResultEntry {
    ResultEntry {
        withheld: false,
        key: "result".to_owned(),
        position: "0001".to_owned(),
        skeleton: value(),
        rows: vec![ResultRow {
            path: "0".to_owned(),
            table: TABLE.to_owned(),
            row_id: ROW.to_owned(),
            keys: Vec::new(),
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

/// The payloads an originated record of `kind` holds: each variant, with every optional field
/// present and absent.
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
            }])
            .collect(),
        OriginKind::QueuedBase => vec![Origin::QueuedBase(value())],
        OriginKind::PushAuthor => vec![Origin::PushAuthor("runner:worker".to_owned())],
        OriginKind::PushFrames => vec![
            Origin::PushFrames(Vec::new()),
            Origin::PushFrames(vec![crate::room::Pushed {
                room: "spaces:1".to_owned(),
                header: vec![1, 2, 3],
                signature: [9; 64],
                claims: vec![crate::room::Claimed {
                    writer: [5; 17],
                    counter: 4,
                    header: vec![4, 5],
                    signature: [6; 64],
                    cells: vec![("notes".to_owned(), "n1".to_owned(), "title".to_owned())],
                }],
                arrivals: vec![("notes".to_owned(), "n2".to_owned())],
            }]),
        ],
        OriginKind::PushWritten => vec![
            Origin::PushWritten(crate::types::Writes::default()),
            Origin::PushWritten(crate::types::Writes {
                images: vec![crate::push::Image::Value {
                    table: "notes".to_owned(),
                    row_id: "notes:1".to_owned(),
                    value: value(),
                    collaborative: Vec::new(),
                    creation_time: 1.0,
                }],
                unset: vec![crate::push::Unset {
                    image: 0,
                    fields: vec!["tag".to_owned()],
                }],
            }),
        ],
        OriginKind::PushSwaps => vec![
            Origin::PushSwaps(Vec::new()),
            Origin::PushSwaps(vec![crate::types::Swap {
                table: "notes".to_owned(),
                row: "notes:1".to_owned(),
                field: "secret".to_owned(),
                digest: [3; 32],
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

/// An originated record a migration set aside: quarantined with its payload, or discarded
/// keeping only its digest.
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
        FRAMED_KEY,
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

/// A candidate migration's cursors, each branch of their encodings.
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

/// A field whose values the schema types as ids of [`TABLE`], so an index keys them packed.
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

/// The document validator of [`table`], as the application's `ValidatorJSON` declares it.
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
            },
        })
        .collect()
}

/// An indexed value of every type a column keys by Convex's sort key, nested.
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

/// Writes one document of [`table`], its index, order and search entries with it.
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
    let doc = layout
        .data
        .doc(&value::Value::Object(fields).encode(), 1.5, &[])?;
    keys.documents(TABLE, IDENTITY, &layout)
        .write(ROW, doc, false)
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
        }
        Table::Book => {
            keys.book_members(
                IDENTITY,
                &[(
                    [9; 32],
                    crate::Member {
                        relay: Some("https://relay.example".to_owned()),
                        index: 1,
                    },
                )],
            )?;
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
                        record_key: vec![at],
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
                keys.membership_write(IDENTITY, page, &member(id))?;
            }
        }
        Table::Withheld => {
            let page = keys.membership_enter(IDENTITY, "subscription")?;
            keys.withheld_write(IDENTITY, page, &member("hosted"))?;
        }
        Table::Results => {
            let entry = result();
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
        Table::ResultsLeft => keys.result_left_write(IDENTITY, "result", "0001")?,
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
                retired: vec![crate::keyspace::replicas::Retired {
                    id: [6; 16],
                    through: 5,
                    sealed: true,
                    draw: 0,
                    from: 0,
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
            // A row filed under its hosted id, live and deleted, holds it as its key alone.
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
            // A mapped and a deleted row each with a head, one with every optional field present.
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
        Table::Uploads => {
            for upload in uploads() {
                keys.upload_write(IDENTITY, &upload)?;
            }
        }
        Table::RemoteEnvelopes => keys.remote_write(IDENTITY, 7, "mutation", (2, 3))?,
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
                        closing: full,
                    },
                    &page('c'),
                    None,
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
        Table::Session => {
            keys.session_clock_write(
                IDENTITY,
                Clock {
                    member: crate::keyspace::session::Member::Open {
                        me: 2,
                        unstamped: Some(crate::Turn::new(1, 4)),
                    },
                    stamp: 300,
                    registered: Some(1_700_000_000_000_000_000),
                },
            )?;
            keys.session_author_write(
                IDENTITY,
                &sequence::Writer([1; sequence::WRITER]),
                (3, 1, 0),
            )?;
        }
        Table::SessionFrames => {
            keys.session_frame_write(
                IDENTITY,
                &frame(),
                Some("call"),
                Some(Prior::First),
                &mut |_| Some([7; 64]),
            )?;
        }
        Table::SessionCells => {
            let order = Rank {
                stamp: 300,
                author: 3,
                turn: crate::Turn::new(1, 41),
            };
            keys.session_cell_write(
                IDENTITY,
                TABLE,
                ROW,
                "status",
                &Cell {
                    order,
                    did: Did::Wrote,
                    base: crate::keyspace::session::Base::Held(value::Value::String(
                        "open".to_owned(),
                    )),
                    created: 0.0,
                    deletes: Vec::new(),
                },
            )?;
            keys.session_cell_write(
                IDENTITY,
                TABLE,
                ROW,
                crate::keyspace::session::ROW,
                &Cell {
                    order,
                    did: Did::Deleted,
                    base: crate::keyspace::session::Base::Inserted,
                    created: 1.5,
                    deletes: vec![Rank {
                        stamp: 301,
                        author: 4,
                        turn: crate::Turn::new(0, 2),
                    }],
                },
            )?;
        }
        Table::SessionFields => {
            let place = crate::keyspace::fields::Place {
                identity: IDENTITY,
                table: TABLE,
                row: ROW,
                field: "body",
            };
            keys.session_wait_write(place, Wait::Unlanded, 3, crate::Turn::new(1, 41))?;
            keys.session_wait_write(
                place,
                Wait::Dot(sequence::Writer([1; sequence::WRITER]), 7),
                4,
                crate::Turn::new(0, 2),
            )?;
            keys.session_ask_write(place, &sequence::Writer([1; sequence::WRITER]), 9)?;
        }
        Table::SessionUnfiled => keys.session_unfiled_write(IDENTITY, TABLE, ROW)?,
        Table::RoomFrames => {
            for (turn, frame, verdict) in [(3, Some(vec![1, 2, 3]), None), (4, None, Some([4; 64]))]
            {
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
        Table::RoomUnits => keys.room_unit_write(
            IDENTITY,
            ROW,
            &crate::room::Landed {
                table: TABLE.to_owned(),
                row: ROW.to_owned(),
                unit: String::new(),
                entry: vec![1, 2, 3],
            },
        )?,
        Table::RoomFacts => keys.room_fact_write(
            IDENTITY,
            ROW,
            &crate::room::Fact {
                kind: 1,
                key: vec![5; 8],
                entry: Some(vec![1, 2, 3]),
            },
        )?,
        Table::SessionRows => {
            keys.session_row_wait_write(IDENTITY, 3, (TABLE, ROW), crate::Turn::new(1, 41))?;
        }
        Table::SessionLanded => {
            keys.session_landed_write(IDENTITY, &super::reference(TABLE, ROW, "body"))?;
        }
        Table::SessionUnasked => {
            let place = crate::keyspace::fields::Place {
                identity: IDENTITY,
                table: TABLE,
                row: ROW,
                field: "body",
            };
            keys.session_unasked_write(place, &sequence::Writer([1; sequence::WRITER]), 9)?;
        }
        Table::FileHoldersByFile
        | Table::DocumentCounts
        | Table::ResultDigests
        | Table::ResultsLive
        | Table::DirtyHeadsByCommit
        | Table::DirtyRevisionsBySeq
        | Table::MembershipsByRow
        | Table::WithheldByRow
        | Table::RefsByHolder
        | Table::RemoteSettledRows
        | Table::RemoteSettledTables
        | Table::RemoteHeldPrints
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

/// A frame of each part: a need, a field row, a held row, a value, a delete and an unset field.
fn frame() -> crate::push::Frame {
    crate::push::Frame {
        author: 3,
        draw: 1,
        counter: 41,
        push: 40,
        stamp: 300,
        needs: vec![crate::push::Need {
            author: 1,
            draw: 0,
            counter: 7,
        }],
        inserts: vec![crate::push::Insert {
            table: TABLE.to_owned(),
            local_id: ROW.to_owned(),
        }],
        fields: vec![crate::push::FieldRow {
            table: TABLE.to_owned(),
            row_id: ROW.to_owned(),
            field: "body".to_owned(),
            row: vec![1, 2, 3],
            digest: "d".to_owned(),
            argument: Some("body".to_owned()),
            expected: Some(value::Value::String("b".into())),
        }],
        held: vec![crate::push::HeldWrite {
            image: 0,
            name: "title".to_owned(),
            counter: 5,
            argument: None,
            rows: vec![1, 0],
        }],
        writer: Some(vec![7; 17]),
        succeeds: Some(vec![6; 17]),
        images: vec![
            crate::push::Image::Value {
                table: TABLE.to_owned(),
                row_id: ROW.to_owned(),
                value: value::Value::Object(::value::Object::from([(
                    "status".to_owned(),
                    value::Value::String("closed".to_owned()),
                )])),
                collaborative: vec!["title".to_owned()],
                creation_time: 1.5,
            },
            crate::push::Image::Deleted {
                table: TABLE.to_owned(),
                row_id: ROW.to_owned(),
            },
        ],
        unset: vec![crate::push::Unset {
            image: 0,
            fields: vec!["parent".to_owned()],
        }],
    }
}

/// A followed field's entries, one of each.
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
    keys.field_owed_write(place, &writer, "replica", 1)?;
    keys.field_shown_write(place, &writer, 1, &value::Value::String("shown".to_owned()))?;
    keys.field_replica_write(
        IDENTITY,
        &crate::fields::Replica {
            writer: Some(writer),
            next: 1,
            clock: 1,
            reclaimed: None,
            from: Some(1),
            base: 1,
            landed: 1,
            draw: 1,
            drawn: 1,
        },
    )
}

/// A held field's entries: its head, each kind of doc, a text record of each anchor, target and
/// phase, and a container record.
fn held_samples(keys: &mut Keys<'_>) -> Result<(), StorageError> {
    use sequence::chunk::map::{Map, Moved};
    use std::rc::Rc;

    let mut field = crate::held::Chars::seed("abc")?;
    field.insert(0, "x")?;
    field.insert(3, "y")?;
    field.insert(1, "z")?;
    field.delete(0, 1)?;
    field.delete(1, 1)?;
    field.mint(1, None)?;
    field.show(Some(1))?;
    let mut flush = field.flush()?;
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
    flush.records.push((
        crate::held::Dot::own(9),
        Some({
            let mut record = crate::held::Draft::new(
                9,
                crate::held::Mutation::default(),
                0,
                0,
                vec![sequence::chunk::fold::Edited {
                    address: vec!["body".to_owned()],
                    ops: Vec::new(),
                }],
            );
            record.phase = crate::held::Phase::Minted;
            record.encode()?
        }),
    ));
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

/// The store's samples, as `node tools/generate.ts` writes them to `keyspace/records.txt`.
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
        // The samples stand for a store its setup laid out: each table's own writer, the
        // bootstrap's among them.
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
