//! `refs`: what a row's id costs the device (docs/spec/storage/ids.md), each run at `n`
//! and `10n` on a table whose validator types `parent` as an id of the table itself, indexed.
//!
//! - `pulled row`: a page of `n` rows lands, each naming the row before it and the first naming a
//!   row the page does not carry: the bytes the store holds a row once it lands (each keyspace's
//!   share printed), and a row's share of the allocations, engine operations and file bytes the
//!   landing spends, and the key buffers the store keeps for its next operations once the page
//!   has landed, which more rows do not grow.
//! - `rekey`: one row inserted offline and `k` rows a later offline mutation inserted naming it,
//!   then the insert's settlement answering the row's hosted id: its allocations and engine
//!   operations, at `k` and `10k` references (linear), and at `k` with `n` and `10n` unrelated
//!   rows held (flat); and of a row inserted offline whose collaborative text `k` and `10k` later
//!   offline mutations wrote, whose field state the settlement files under the hosted id with the
//!   row (linear).
//! - `rekey a file`: a file stored offline and `k` and `10k` rows an offline mutation inserted
//!   naming it, then its upload's completion answering its hosted id: its allocations and engine
//!   operations (linear), the file and the rows naming it filed and named by the hosted id.

use std::path::Path;

use storage::{
    AuthoritativeRow, Bound, Budget, ColValue, ColumnDef, EmbeddedStore, FileStoreInput, IndexDef,
    Membership, MergeFieldDef, MergeFieldKind, Order, Plan, RemoteIdMapping, RemoteMember,
    RemotePageWrite, RemoteSettlementOutcome, RemoteSettlementWrite, RunEffects, RunFinish,
    RunPush, RunRoom, RunStart, RunWrite, StorageError, StoreSchema, TableDef, TablePlacement,
    UploadLeaseWrite, Value,
};
use value::Object;

use super::store::{convex_id, files};
use crate::HEAP;
use crate::fixture::fresh;

pub(super) const REFS: &str = "refs";
const TEXTS: &str = "texts";
const ATTACHMENTS: &str = "attachments";

const ROOM: RunRoom = RunRoom {
    read: usize::MAX,
    written: usize::MAX,
};

fn field(validator: Value, optional: bool) -> Value {
    Value::Object(Object::from([
        ("fieldType".to_owned(), validator),
        ("optional".to_owned(), Value::Boolean(optional)),
    ]))
}

fn typed(kind: &str) -> Value {
    Value::Object(Object::from([(
        "type".to_owned(),
        Value::String(kind.to_owned()),
    )]))
}

pub(super) fn schema() -> StoreSchema {
    let id = Value::Object(Object::from([
        ("type".to_owned(), Value::String("id".to_owned())),
        ("tableName".to_owned(), Value::String(REFS.to_owned())),
    ]));
    let document = Value::Object(Object::from([
        ("type".to_owned(), Value::String("object".to_owned())),
        (
            "value".to_owned(),
            Value::Object(Object::from([
                ("parent".to_owned(), field(id, true)),
                ("n".to_owned(), field(typed("number"), false)),
            ])),
        ),
    ]));
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![
            std::sync::Arc::new(TableDef {
                name: REFS.to_owned(),
                placement: TablePlacement::Replicated,
                columns: vec![ColumnDef {
                    name: "parent".to_owned(),
                    field: None,
                }],
                merge_fields: Vec::new(),
                document: Some(storage::json::text(&document)),
                indexes: vec![IndexDef {
                    name: "by_parent".to_owned(),
                    fields: vec!["parent".to_owned()],
                    columns: None,
                }],
                search_indexes: Vec::new(),
            }),
            std::sync::Arc::new(TableDef {
                name: TEXTS.to_owned(),
                placement: TablePlacement::Replicated,
                columns: Vec::new(),
                merge_fields: vec![MergeFieldDef {
                    field: "body".to_owned(),
                    kind: MergeFieldKind::Text,
                    optional: false,
                    validator: None,
                    shape: None,
                    member: None,
                }],
                document: Some(storage::json::text(&Value::Object(Object::from([
                    ("type".to_owned(), Value::String("object".to_owned())),
                    (
                        "value".to_owned(),
                        Value::Object(Object::from([(
                            "body".to_owned(),
                            field(typed("string"), false),
                        )])),
                    ),
                ])))),
                indexes: Vec::new(),
                search_indexes: Vec::new(),
            }),
            std::sync::Arc::new(TableDef {
                name: ATTACHMENTS.to_owned(),
                placement: TablePlacement::Replicated,
                columns: Vec::new(),
                merge_fields: Vec::new(),
                document: Some(storage::json::text(&Value::Object(Object::from([
                    ("type".to_owned(), Value::String("object".to_owned())),
                    (
                        "value".to_owned(),
                        Value::Object(Object::from([(
                            "file".to_owned(),
                            field(
                                Value::Object(Object::from([
                                    ("type".to_owned(), Value::String("id".to_owned())),
                                    ("tableName".to_owned(), Value::String("_storage".to_owned())),
                                ])),
                                false,
                            ),
                        )])),
                    ),
                ])))),
                indexes: Vec::new(),
                search_indexes: Vec::new(),
            }),
        ],
    }
}

fn open(dir: &Path, label: &str) -> Result<(EmbeddedStore, String), StorageError> {
    let path = fresh(dir, label);
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store = EmbeddedStore::open(
        &path,
        "selector",
        "identity",
        inputs.entropy,
        crate::KEY,
        inputs.now,
    )?;
    store.migration().prepare(&schema())?;
    Ok((store, path))
}

/// The bytes the store holds, by keyspace.
fn tally(store: &EmbeddedStore) -> Result<Vec<(String, u64)>, StorageError> {
    Ok(store
        .maintenance()
        .tally()?
        .into_iter()
        .map(|(label, _, keys, values)| (label, keys + values))
        .collect())
}

/// The `at`th row a page carries: named by its hosted id, naming the row before it, the first
/// naming a row no page carries.
pub(super) fn pulled(at: usize) -> AuthoritativeRow {
    let mut row = Object::new();
    row.insert("_id", Value::String(convex_id(at + 1)));
    row.insert("_creationTime", Value::Float64(1.0));
    row.insert("parent", Value::String(convex_id(at)));
    row.insert(
        "n",
        Value::Float64(f64::from(u32::try_from(at).unwrap_or(u32::MAX))),
    );
    AuthoritativeRow {
        table: REFS.to_owned(),
        local_document_id: None,
        server_document_id: convex_id(at + 1),
        plain_hash: format!("{at:064x}"),
        row: Some(Value::Object(row)),
        logical_clock: Some(1),
        received_time: 1,
    }
}

pub(super) fn page(rows: Vec<AuthoritativeRow>) -> RemotePageWrite {
    RemotePageWrite {
        withheld: Vec::new(),
        subscription: "s".to_owned(),
        members: Membership::Whole(
            rows.iter()
                .map(|row| RemoteMember {
                    table: REFS.to_owned(),
                    server_document_id: row.server_document_id.clone(),
                })
                .collect(),
        ),
        projections: rows,
        holdings: Vec::new(),
        files: Vec::new(),
        received_time: 1,
        results: Vec::new(),
        kept: false,
        stands: false,
        observed: None,
        read_at: None,
        tails: Vec::new(),
    }
}

/// What landing a page of `n` pulled rows spends and leaves, a row's share of each.
pub(crate) struct Landed {
    pub(crate) held: u64,
    pub(crate) by_keyspace: Vec<(String, u64)>,
    pub(crate) allocations: u64,
    pub(crate) operations: u64,
    pub(crate) written: u64,
    /// The key buffers the store keeps once the page has landed.
    pub(crate) spared: u64,
}

fn landed(dir: &Path, n: usize) -> Result<Landed, StorageError> {
    let (store, path) = open(dir, &format!("scale-refs-pulled-{n}"))?;
    let before = tally(&store)?;
    let rows = (0..n).map(pulled).collect::<Vec<_>>();
    let written = files(&path);
    let operations = store.maintenance().counters().operations;
    let (usage, landed) = HEAP.measure(|| store.remote().page().write(page(rows)));
    landed?;
    let operations = store.maintenance().counters().operations - operations;
    let written = files(&path).saturating_sub(written);
    let after = tally(&store)?;
    let rows = u64::try_from(n).unwrap_or(u64::MAX);
    let by_keyspace = after
        .into_iter()
        .map(|(label, bytes)| {
            let was = before
                .iter()
                .find(|(held, _)| *held == label)
                .map_or_default(|(_, bytes)| *bytes);
            (label, bytes.saturating_sub(was) / rows)
        })
        .filter(|(_, bytes)| *bytes > 0)
        .collect::<Vec<_>>();
    Ok(Landed {
        held: by_keyspace.iter().map(|(_, bytes)| bytes).sum(),
        by_keyspace,
        allocations: usage.blocks / rows,
        operations: operations / rows,
        written: written / rows,
        spared: store.maintenance().spared().0,
    })
}

fn start(store: &EmbeddedStore, mutation: &str) -> Result<(), StorageError> {
    store.run().start(RunStart {
        device: false,
        args: Some(Value::Object(Object::new())),
        call: None,
        push: Some(RunPush {
            mutation_id: mutation.to_owned(),
            function: "refs:put".to_owned(),
            id_paths: Vec::new(),
            schema_hash: "0".repeat(64),
            module_graph_hash: "0".repeat(64),
            handed: None,
            declared: Vec::new(),
        }),
    })?;
    Ok(())
}

fn finish(store: &EmbeddedStore) -> Result<i64, StorageError> {
    Ok(store
        .run()
        .finish(RunFinish::Returned {
            result: None,
            commit_ts: false,
            effects: RunEffects::default(),
            changes: false,
        })?
        .commit_seq)
}

fn minted(at: usize) -> String {
    crate::fixture::minted(REFS, at)
}

fn insert(store: &EmbeddedStore, at: usize, parent: Option<&str>) -> Result<(), StorageError> {
    let mut row = Object::new();
    if let Some(parent) = parent {
        row.insert("parent", Value::String(parent.to_owned()));
    }
    row.insert(
        "n",
        Value::Float64(f64::from(u32::try_from(at).unwrap_or(u32::MAX))),
    );
    store.run().write(
        &RunWrite::Insert {
            table: REFS.to_owned(),
            id: minted(at),
            root: true,
        },
        ROOM,
        &Value::Object(row).encode(),
    )?;
    Ok(())
}

/// The settlement outcome answering `hosted` for the row `target` inserted offline, with the row
/// the deployment holds under it.
fn refiled(target: &str, hosted: &str) -> RemoteSettlementOutcome {
    let mut row = Object::new();
    row.insert("_id", Value::String(hosted.to_owned()));
    row.insert("_creationTime", Value::Float64(2.0));
    row.insert("n", Value::Float64(0.0));
    RemoteSettlementOutcome::Applied {
        ids: vec![RemoteIdMapping {
            table: REFS.to_owned(),
            server_document_id: hosted.to_owned(),
            local_document_id: target.to_owned(),
        }],
        dropped: Vec::new(),
        schedules: Vec::new(),
        projections: vec![AuthoritativeRow {
            table: REFS.to_owned(),
            local_document_id: None,
            server_document_id: hosted.to_owned(),
            plain_hash: "h".to_owned(),
            row: Some(Value::Object(row)),
            logical_clock: Some(2),
            received_time: 2,
        }],
        revisions: std::sync::Arc::from(Vec::new()),
        committed_at: Some(2),
    }
}

/// The rows of `by_parent` naming `parent`.
fn children(store: &EmbeddedStore, parent: &str) -> Result<usize, StorageError> {
    let plan = Plan {
        table: REFS.to_owned(),
        index: Some("by_parent".to_owned()),
        bounds: Some(vec![Bound::Eq {
            value: ColValue::Text(parent.to_owned()),
        }]),
        order: Order::Asc,
        after: None,
        filters: Vec::new(),
        declared: Vec::new(),
        run: None,
        take: usize::MAX,
        page: None,
        end: None,
        budget: Budget::default(),
        hosted: 0,
    };
    Ok(store.doc().plan().read(&plan)?.rows.len())
}

/// The rows of `k` an offline mutation inserted naming a row inserted offline that an index read
/// by that row's hosted id misses, once the settlement answered it (docs/spec/storage/ids.md,
/// Settled). A read by the minted id is the kernel's to file: it swaps every minted id a call is
/// handed for the hosted one (`ids::filed`), so the store is read by the id its rows name.
fn reached(dir: &Path, k: usize) -> Result<u64, StorageError> {
    let (store, _) = open(dir, &format!("scale-refs-reached-{k}"))?;
    let target = minted(0);
    start(&store, "insert")?;
    insert(&store, 0, None)?;
    let seq = finish(&store)?;
    start(&store, "children")?;
    for at in 1..=k {
        insert(&store, at, Some(&target))?;
    }
    finish(&store)?;
    let hosted = convex_id(1 << 40);
    store.remote().settlement().write(&RemoteSettlementWrite {
        rows: None,
        mutation_id: "insert".to_owned(),
        expected_commit_seq: seq,
        now_ms: 2,
        outcome: refiled(&target, &hosted),
        observed: None,
    })?;
    Ok(k.saturating_sub(children(&store, &hosted)?) as u64)
}

/// The allocations and engine operations of the settlement that answers the hosted id of a row
/// inserted offline while `k` rows a later offline mutation inserted name it, and `held` unrelated
/// rows a page landed are held.
fn rekeyed(dir: &Path, k: usize, held: usize) -> Result<(u64, u64), StorageError> {
    let (store, _) = open(dir, &format!("scale-refs-rekey-{k}-{held}"))?;
    if held > 0 {
        store
            .remote()
            .page()
            .write(page((0..held).map(pulled).collect()))?;
    }
    let target = minted(0);
    start(&store, "insert")?;
    insert(&store, 0, None)?;
    let seq = finish(&store)?;
    start(&store, "children")?;
    for at in 1..=k {
        insert(&store, at, Some(&target))?;
    }
    finish(&store)?;
    let hosted = convex_id(1 << 40);
    let outcome = refiled(&target, &hosted);
    let operations = store.maintenance().counters().operations;
    let (usage, settled) = HEAP.measure(|| {
        store.remote().settlement().write(&RemoteSettlementWrite {
            rows: None,
            mutation_id: "insert".to_owned(),
            expected_commit_seq: seq,
            now_ms: 2,
            outcome,
            observed: None,
        })
    });
    settled?;
    Ok((
        usage.blocks,
        store.maintenance().counters().operations - operations,
    ))
}

/// [`rekeyed`]'s settlement of a row inserted offline holding a collaborative text that `edits`
/// later offline mutations each wrote, no row naming it: each an unresolved record the field keeps.
fn rekeyed_text(dir: &Path, edits: usize) -> Result<(u64, u64), StorageError> {
    let (store, _) = open(dir, &format!("scale-refs-rekey-text-{edits}"))?;
    let target = crate::fixture::minted(TEXTS, 0);
    let body =
        |text: String| Value::Object(Object::from([("body".to_owned(), Value::String(text))]));
    start(&store, "insert")?;
    store.run().write(
        &RunWrite::Insert {
            table: TEXTS.to_owned(),
            id: target.clone(),
            root: true,
        },
        ROOM,
        &body(String::new()).encode(),
    )?;
    let seq = finish(&store)?;
    for at in 1..=edits {
        start(&store, &format!("edit:{at}"))?;
        store.run().write(
            &RunWrite::Patch {
                table: TEXTS.to_owned(),
                id: target.clone(),
                unset: Vec::new(),
                time: None,
                root: true,
            },
            ROOM,
            &body("x".repeat(at)).encode(),
        )?;
        finish(&store)?;
    }
    let hosted = convex_id(1 << 40);
    let unsettled = store.doc().read(TEXTS, std::slice::from_ref(&target))?.page;
    let measured = settled(&store, TEXTS, &target, &hosted, seq)?;
    let page = store.doc().read(TEXTS, std::slice::from_ref(&hosted))?.page;
    let gone = store.doc().read(TEXTS, std::slice::from_ref(&target))?.page;
    if page.rows.len() + target.len() != unsettled.rows.len() + hosted.len()
        || gone.rows.len() + edits >= unsettled.rows.len()
    {
        return Err(StorageError::Invariant(
            "a rekeyed row's text does not render under its hosted id".to_owned(),
        ));
    }
    Ok(measured)
}

/// The allocations and engine operations of the upload completion that answers the hosted id of
/// a file stored offline while `k` rows an offline mutation inserted name it.
fn rekeyed_file(dir: &Path, k: usize) -> Result<(u64, u64), StorageError> {
    let (store, _) = open(dir, &format!("scale-refs-rekey-file-{k}"))?;
    let file = crate::fixture::minted("_storage", 0);
    let stage = store.stage().open()?;
    store.stage().append(stage.stage, b"file")?;
    store.file().write(
        stage.stage,
        FileStoreInput {
            storage_id: file.clone(),
            content_type: None,
            source: None,
            sha256: None,
            created_time: 1,
            updated_time: 1,
        },
    )?;
    store.upload().lease().write(UploadLeaseWrite::Claimed {
        now_ms: 1,
        after: None,
        posting: std::sync::Arc::from([]),
    })?;
    start(&store, "attach")?;
    let rows: Vec<String> = (0..k)
        .map(|at| crate::fixture::minted(ATTACHMENTS, at))
        .collect();
    for row in &rows {
        store.run().write(
            &RunWrite::Insert {
                table: ATTACHMENTS.to_owned(),
                id: row.clone(),
                root: true,
            },
            ROOM,
            &Value::Object(Object::from([(
                "file".to_owned(),
                Value::String(file.clone()),
            )]))
            .encode(),
        )?;
    }
    finish(&store)?;
    let hosted = convex_id(1 << 41);
    let operations = store.maintenance().counters().operations;
    let (usage, completed) = HEAP.measure(|| store.upload().complete(&file, &hosted, 2));
    let measured = (
        usage.blocks,
        store.maintenance().counters().operations - operations,
    );
    let page = store.doc().read(ATTACHMENTS, &rows)?.page;
    let bytes: Vec<u8> = page.rows.pieces().concat();
    let names = |id: &str| {
        bytes
            .windows(id.len())
            .filter(|at| *at == id.as_bytes())
            .count()
    };
    if completed?.is_none()
        || store.file().read(&hosted)?.is_none()
        || store.file().read(&file)?.is_some()
        || names(&hosted) != k
        || names(&file) != 0
    {
        return Err(StorageError::Invariant(
            "a settled file is not filed and named by its hosted id".to_owned(),
        ));
    }
    Ok(measured)
}

/// The allocations and engine operations of the settlement of mutation `insert`, committed at
/// `seq`, answering the hosted id of `table`'s row `target`.
fn settled(
    store: &EmbeddedStore,
    table: &str,
    target: &str,
    hosted: &str,
    seq: i64,
) -> Result<(u64, u64), StorageError> {
    let outcome = RemoteSettlementOutcome::Applied {
        ids: vec![RemoteIdMapping {
            table: table.to_owned(),
            server_document_id: hosted.to_owned(),
            local_document_id: target.to_owned(),
        }],
        dropped: Vec::new(),
        schedules: Vec::new(),
        projections: Vec::new(),
        revisions: std::sync::Arc::from(Vec::new()),
        committed_at: Some(2),
    };
    let operations = store.maintenance().counters().operations;
    let (usage, written) = HEAP.measure(|| {
        store.remote().settlement().write(&RemoteSettlementWrite {
            rows: None,
            mutation_id: "insert".to_owned(),
            expected_commit_seq: seq,
            now_ms: 2,
            outcome,
            observed: None,
        })
    });
    written?;
    Ok((
        usage.blocks,
        store.maintenance().counters().operations - operations,
    ))
}

/// docs/spec/storage/ids.md, Unnamed
fn entries(store: &EmbeddedStore) -> Result<u64, StorageError> {
    Ok(store
        .maintenance()
        .tally()?
        .into_iter()
        .filter(|(label, ..)| label == "Refs" || label == "RefsByHolder")
        .map(|(_, held, ..)| held)
        .sum())
}

fn reclaimed(dir: &Path, k: usize) -> Result<(u64, u64), StorageError> {
    let (store, _) = open(dir, &format!("scale-refs-reclaim-{k}"))?;
    named(&store, k)?;
    let held = entries(&store)?;
    start(&store, "reclaim")?;
    for at in 1..=k {
        let delete = RunWrite::Delete {
            table: REFS.to_owned(),
            id: minted(at),
            root: true,
        };
        store.run().write(&delete, ROOM, &[])?;
    }
    finish(&store)?;
    Ok((held, entries(&store)?))
}

fn rewritten(dir: &Path, k: usize) -> Result<usize, StorageError> {
    let (store, _) = open(dir, &format!("scale-refs-rewritten-{k}"))?;
    let seq = named(&store, k)?;
    start(&store, "rewrite")?;
    for at in 1..=k {
        let patch = RunWrite::Patch {
            table: REFS.to_owned(),
            id: minted(at),
            unset: vec!["parent".to_owned()],
            time: None,
            root: true,
        };
        store
            .run()
            .write(&patch, ROOM, &Value::Object(Object::new()).encode())?;
    }
    finish(&store)?;
    let hosted = convex_id(1 << 40);
    let outcome = RemoteSettlementOutcome::Applied {
        ids: vec![RemoteIdMapping {
            table: REFS.to_owned(),
            server_document_id: hosted.clone(),
            local_document_id: minted(0),
        }],
        dropped: Vec::new(),
        schedules: Vec::new(),
        projections: Vec::new(),
        revisions: std::sync::Arc::from(Vec::new()),
        committed_at: Some(2),
    };
    let result = store.remote().settlement().write(&RemoteSettlementWrite {
        rows: None,
        mutation_id: "insert".to_owned(),
        expected_commit_seq: seq,
        now_ms: 2,
        outcome,
        observed: None,
    })?;
    Ok(result
        .projection
        .committed
        .iter()
        .flat_map(|commit| &commit.rows)
        .filter(|row| row.document_id != minted(0) && row.document_id != hosted)
        .count())
}

fn named(store: &EmbeddedStore, k: usize) -> Result<i64, StorageError> {
    start(store, "insert")?;
    insert(store, 0, None)?;
    let seq = finish(store)?;
    start(store, "children")?;
    for at in 1..=k {
        insert(store, at, Some(&minted(0)))?;
    }
    finish(store)?;
    Ok(seq)
}

fn reclaims(dir: &Path) -> Result<bool, StorageError> {
    let (held, left) = reclaimed(dir, 160)?;
    let moved = rewritten(dir, 160)?;
    println!("refs: 160 rows deleted: {held} entries held, {left} left");
    println!("refs: 160 rows rewritten, then the pair: {moved} rows written");
    let ok = held != 0 && left == 0 && moved == 0;
    if !ok {
        println!("ids: reclaim is not held");
    }
    Ok(ok)
}

pub(crate) fn run(dir: &Path) -> Result<bool, StorageError> {
    let mut held = true;
    let (small, large) = (landed(dir, 1_000)?, landed(dir, 10_000)?);
    for (label, bytes) in &large.by_keyspace {
        println!("refs: pulled row at 10000: {label} {bytes} bytes a row");
    }
    for (name, unit, at, at_m) in [
        ("pulled row", "bytes held a row", small.held, large.held),
        (
            "pulled page",
            "allocations a row",
            small.allocations,
            large.allocations,
        ),
        (
            "pulled page",
            "engine operations a row",
            small.operations,
            large.operations,
        ),
        (
            "pulled page",
            "file bytes a row",
            small.written,
            large.written,
        ),
    ] {
        held &= super::flat("ids", name, unit, 1_000, at, at_m);
    }
    println!(
        "refs: key buffers kept after a pulled page of 1000 and 10000 rows: {} and {}",
        small.spared, large.spared
    );
    held &= super::flat(
        "ids",
        "pulled page",
        "key buffers kept",
        1_000,
        small.spared,
        large.spared,
    );
    let (few, many) = (rekeyed(dir, 16, 0)?, rekeyed(dir, 160, 0)?);
    held &= super::linear(
        "ids",
        "rekey by references",
        "allocations",
        16,
        few.0,
        many.0,
    );
    held &= super::linear(
        "ids",
        "rekey by references",
        "engine operations",
        16,
        few.1,
        many.1,
    );
    let (small, large) = (rekeyed(dir, 16, 1_000)?, rekeyed(dir, 16, 10_000)?);
    held &= super::flat(
        "ids",
        "rekey by rows held",
        "allocations",
        1_000,
        small.0,
        large.0,
    );
    held &= super::flat(
        "ids",
        "rekey by rows held",
        "engine operations",
        1_000,
        small.1,
        large.1,
    );
    let (few, many) = (rekeyed_text(dir, 16)?, rekeyed_text(dir, 160)?);
    for (unit, at, at_m) in [
        ("allocations", few.0, many.0),
        ("engine operations", few.1, many.1),
    ] {
        held &= super::linear("ids", "rekey by field records", unit, 16, at, at_m);
    }
    let (few, many) = (rekeyed_file(dir, 16)?, rekeyed_file(dir, 160)?);
    for (unit, at, at_m) in [
        ("allocations", few.0, many.0),
        ("engine operations", few.1, many.1),
    ] {
        held &= super::linear("ids", "rekey a file", unit, 16, at, at_m);
    }
    held &= reclaims(dir)?;
    held &= super::none(
        "ids",
        "reach by hosted id",
        "rows an index read by it misses",
        16,
        reached(dir, 16)?,
        reached(dir, 160)?,
    );
    Ok(held)
}
