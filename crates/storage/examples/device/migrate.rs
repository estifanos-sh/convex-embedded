//! `migrate`: a schema change against a populated store, through every step the device's setup
//! takes (`packages/embedded/src/storage/setup.ts`): prepare, copy, the queued-mutation policy,
//! finalize, bind, materialize, unbind, cutover and the old generation's delete. The store holds
//! synced rows (a page's members, projections and retained result), device rows, a pending write
//! over synced rows, text typed offline into their collaborative bodies, scheduled jobs and a
//! stored file with its pending upload; after the change every one reads as it did before it.
//!
//! The store's files are a power cut's (`cut.rs`): after every step a cut is taken (only the
//! synced bytes, every write, and writes drawn at random in each epoch since the last sync) and
//! reopened, and the store must hold the old generation whole, which the change then runs on to
//! the end, or the new one whole. Then it reports the bytes 1,000 synced rows take.

use std::path::Path;
use std::sync::Arc;

use sequence::{Kind, Writer};
use storage::push::{Image, Push, Runtime};
use storage::{
    AuthoritativeRow, ColumnDef, CommitOptions, DocWrite, EmbeddedStore, Field, FieldAt,
    FileStoreInput, IndexDef, MergeFieldDef, MergeFieldKind, Order, QueuePolicy, ReadSpec,
    RemoteMember, RemotePageWrite, ResultEntry, ResultRow, ScheduledFunctionKind, ScheduledJob,
    ScheduledState, StorageError, StoreSchema, TableDef, TablePlacement, Walk, WriteBatch,
};
use value::{Object, Value};

use super::cut::Cut;
use super::ties::hosted;
use super::{fresh, Random};

const NOTES: &str = "notes";
const DRAFTS: &str = "drafts";
pub(crate) const NUMBER: u32 = 10_045;
const BODY: &str = "body";
static TEXT: Kind = Kind::Text;

/// The collaborative body of synced row `id`.
fn body(id: &str) -> (FieldAt<'_>, Vec<u8>) {
    (
        FieldAt::new(NOTES, id, BODY),
        format!("{id}-{BODY}").into_bytes(),
    )
}

/// Text typed offline into the bodies of the first three synced rows: records the replica holds
/// unsent.
fn typed(store: &EmbeddedStore) -> Result<(), StorageError> {
    let writer = Writer::replica(&value::Hex::encode(&store.replica().id()?));
    store.fields().bind(writer)?;
    for id in locals(store, NOTES)?.iter().take(3) {
        let (at, name) = body(id);
        let field = Field::new(at, &name, &TEXT);
        store.fields().hold(&field, 0, Some([1; 16]))?;
        let counter = store.fields().replica()?.next;
        store.fields().author(
            counter,
            "notes:type",
            &[(field, Value::String(format!("typed offline into {id}")))],
        )?;
    }
    Ok(())
}

pub(crate) fn schema(indexed: bool) -> StoreSchema {
    let by_n = if indexed {
        vec![IndexDef {
            name: "by_n".to_owned(),
            fields: vec!["n".to_owned()],
            columns: None,
        }]
    } else {
        Vec::new()
    };
    StoreSchema {
        hash: if indexed { "1" } else { "0" }.repeat(64),
        tables: vec![
            TableDef {
                name: NOTES.to_owned(),
                placement: TablePlacement::Replicated,
                columns: vec![ColumnDef {
                    name: "n".to_owned(),
                    field: Some("n".to_owned()),
                }],
                merge_fields: vec![MergeFieldDef {
                    field: BODY.to_owned(),
                    kind: MergeFieldKind::Text,
                    optional: true,
                    projection: None,
                    shape: None,
                    member: None,
                }],
                document: None,
                indexes: by_n,
                search_indexes: Vec::new(),
            },
            TableDef {
                name: DRAFTS.to_owned(),
                placement: TablePlacement::Device,
                columns: Vec::new(),
                merge_fields: Vec::new(),
                document: None,
                indexes: Vec::new(),
                search_indexes: Vec::new(),
            },
        ],
    }
}

pub(crate) fn open(path: &str, cut: &Cut) -> Result<EmbeddedStore, StorageError> {
    let io: Arc<dyn lsm::Io> = Arc::new(cut.clone());
    let inputs = crate::inputs::Inputs::open()?;
    EmbeddedStore::open_on(
        path,
        "selector",
        "identity",
        Some(io),
        inputs.entropy,
        inputs.now,
    )
}

fn float(at: usize) -> f64 {
    f64::from(u32::try_from(at).unwrap_or(u32::MAX))
}

pub(crate) fn internal(at: usize) -> [u8; 16] {
    let mut out = [0u8; 16];
    out[..8].copy_from_slice(&(at as u64 + 1).to_be_bytes());
    out[8..].copy_from_slice(
        &(at as u64)
            .wrapping_mul(0x9E37_79B9_7F4A_7C15)
            .to_be_bytes(),
    );
    out
}

pub(crate) fn note(id: &str, at: usize) -> Value {
    Value::Object(Object::from([
        ("_id", Value::String(id.to_owned())),
        ("_creationTime", Value::Float64(1_000.0 + float(at))),
        (
            "title",
            Value::String(format!("note {at} of the synced page")),
        ),
        ("n", Value::Float64(float(at))),
    ]))
}

/// The retained result of the query the synced rows' pages answer, as the runtime keys one.
pub(crate) const RESULT: &str = "6f1e0c3b2a594d8e7f6a5b4c3d2e1f0a9b8c7d6e5f4a3b2c1d0e9f8a7b6c5d4e";

/// `rows` synced rows, in pages of 100 as a paginated query reads them: each page's members and
/// projections under its own subscription, and its part of the query's retained result, which
/// names every row the page holds.
pub(crate) fn synced(store: &EmbeddedStore, rows: usize) -> Result<(), StorageError> {
    let ids: Vec<String> = (0..rows).map(|at| hosted(NUMBER, internal(at))).collect();
    for (page, chunk) in ids.chunks(100).enumerate() {
        let members = chunk
            .iter()
            .map(|id| RemoteMember {
                table: NOTES.to_owned(),
                server_document_id: id.clone(),
            })
            .collect();
        let projections = chunk
            .iter()
            .enumerate()
            .map(|(at, id)| {
                let at = page * 100 + at;
                AuthoritativeRow {
                    table: NOTES.to_owned(),
                    local_document_id: None,
                    server_document_id: id.clone(),
                    plain_hash: format!("{at:064x}"),
                    row: Some(note(id, at)),
                    logical_clock: Some(1.0),
                    received_time: 2_000,
                }
            })
            .collect();
        let result = ResultEntry {
            key: RESULT.to_owned(),
            position: if page == 0 {
                String::new()
            } else {
                format!("{page:04}")
            },
            skeleton: Value::Array(vec![Value::Null; chunk.len()]),
            rows: chunk
                .iter()
                .enumerate()
                .map(|(at, id)| ResultRow {
                    path: format!("/{at}"),
                    table: NOTES.to_owned(),
                    row_id: id.clone(),
                })
                .collect(),
            fields: Vec::new(),
            members: Vec::new(),
            skeleton_hash: [u8::try_from(page).unwrap_or(0); 32],
        };
        store.remote().page().write(RemotePageWrite {
            subscription: format!("page:{:064x}", page + 1),
            members,
            projections,
            files: Vec::new(),
            received_time: 2_000,
            results: vec![result],
            kept: false,
            observed: None,
        })?;
    }
    Ok(())
}

/// The local ids of `table`'s synced rows, by local id.
fn locals(store: &EmbeddedStore, table: &str) -> Result<Vec<String>, StorageError> {
    let mut out = Vec::new();
    loop {
        let page = store
            .id()
            .page(table, out.last().map(String::as_str), 512)?;
        if page.is_empty() {
            return Ok(out);
        }
        out.extend(page.into_iter().map(|mapping| mapping.local_id));
    }
}

/// A local write over the first three synced rows, queued to push.
fn pending(store: &EmbeddedStore) -> Result<(), StorageError> {
    let ids = locals(store, NOTES)?;
    let mut batch = WriteBatch::default();
    let mut images = Vec::new();
    for (at, id) in ids.iter().take(3).enumerate() {
        let value = Value::Object(Object::from([
            ("title", Value::String(format!("edited offline {at}"))),
            ("n", Value::Float64(float(at))),
        ]));
        batch.doc_writes.push(DocWrite {
            table: NOTES.to_owned(),
            id: id.clone(),
            data: value.encode().into(),
            creation_time: 1_000.0 + float(at),
            insert: false,
        });
        images.push(Image::Value {
            table: NOTES.to_owned(),
            row_id: id.clone(),
            value,
            collaborative: Vec::new(),
            creation_time: 1_000.0 + float(at),
        });
    }
    let push = Push {
        mutation_id: "m1".to_owned(),
        replay_id: "m1".to_owned(),
        logical_fingerprint: String::new(),
        commit_seq: 0,
        runtime: Runtime {
            schema_hash: "0".repeat(64),
            module_graph_hash: String::new(),
            contract_id: String::new(),
        },
        function_name: "notes:edit".to_owned(),
        args: Value::Object(Object::default()),
        id_paths: Vec::new(),
        mutation_time: 3_000.0,
        random_seed: String::new(),
        local_schedules: Vec::new(),
        inserts: Vec::new(),
        reads: Vec::new(),
        bases: Vec::new(),
        uploads: 0,
        after_images: images,
        revision_checkpoints: Vec::new(),
    };
    let mut out = value::Writer::new();
    push.encode(&mut out);
    let options = CommitOptions::decode(
        Some("local"),
        Some("m1".to_owned()),
        None,
        None,
        None,
        Some(out.finish()),
        Some(3_000),
        false,
    )
    .ok_or_else(|| StorageError::Invariant("the push's commit options".to_owned()))?;
    store.doc().commit(batch, options)?;
    Ok(())
}

fn device(store: &EmbeddedStore) -> Result<(), StorageError> {
    let mut batch = WriteBatch::default();
    for at in 0..20u32 {
        batch.doc_writes.push(DocWrite {
            table: DRAFTS.to_owned(),
            id: format!("{DRAFTS}|{at:032x}"),
            data: Value::Object(Object::from([(
                "body",
                Value::String(format!("draft {at}")),
            )]))
            .encode()
            .into(),
            creation_time: 500.0 + f64::from(at),
            insert: true,
        });
    }
    let options = CommitOptions::decode(Some("device"), None, None, None, None, None, None, false)
        .ok_or_else(|| StorageError::Invariant("a device commit's options".to_owned()))?;
    store.doc().commit(batch, options)?;
    for at in 0..3 {
        store.schedule().write(&ScheduledJob {
            job_id: format!("job{at}"),
            kind: ScheduledFunctionKind::Mutation,
            name: "local/tick".to_owned(),
            args: Value::Null,
            due_time: 9_000 + at,
            state: ScheduledState::Pending,
            created_time: at,
            updated_time: at,
            error: None,
        })?;
    }
    let stage = store.stage().open()?;
    store.stage().append(
        stage.stage,
        b"the bytes of a file the device stored offline",
    )?;
    store.file().write(
        stage.stage,
        FileStoreInput {
            storage_id: "_storage|0123456789abcdef0123456789abcdef".to_owned(),
            content_type: Some("text/plain".to_owned()),
            source: None,
            sha256: None,
            created_time: 4_000,
            updated_time: 4_000,
        },
    )?;
    Ok(())
}

fn rows(store: &EmbeddedStore, table: &str) -> Result<Vec<String>, StorageError> {
    let mut out = Vec::new();
    let mut after = None;
    loop {
        let page = store.doc().page().read(&ReadSpec {
            table: table.to_owned(),
            index: None,
            bounds: None,
            order: Order::Asc,
            page_size: Some(512),
            resume_after_key: after,
            merge: Some(Vec::new()),
        })?;
        out.push(format!(
            "{:?} {:?}\n",
            store.doc().names(page.shape)?,
            page.rows
        ));
        match page.next {
            Some(next) => after = Some(next),
            None => return Ok(out),
        }
    }
}

/// Everything the change must carry over, as text: every row, every synced row's head and base,
/// the retained result, the queued push, the scheduled jobs, the file and its upload, and the id
/// mappings.
fn state(store: &EmbeddedStore) -> Result<String, StorageError> {
    let mut out = rows(store, NOTES)?;
    out.extend(rows(store, DRAFTS)?);
    for id in locals(store, NOTES)? {
        out.push(format!(
            "{:?} {:?} {:?}\n",
            store.id().read(NOTES, &id)?,
            store.remote().doc().read(NOTES, &id)?,
            store.remote().doc().base(NOTES, &id)?
        ));
    }
    for id in locals(store, NOTES)?.iter().take(3) {
        let (at, name) = body(id);
        out.push(format!(
            "{:?}\n",
            store.fields().read(&Field::new(at, &name, &TEXT))?
        ));
    }
    out.push(format!("{:?}\n", store.fields().records()?));
    out.push(format!("{:?}\n", store.result().read(RESULT)?));
    out.push(format!("{:?}\n", store.remote().envelope().list(64)?));
    out.push(format!(
        "{:?}\n",
        store.schedule().page(&Walk {
            created: true,
            order: Order::Asc,
            time: None,
            id: None,
            limit: 64,
        })?
    ));
    out.push(format!(
        "{:?}\n",
        store.file().page(&Walk {
            created: true,
            order: Order::Asc,
            time: None,
            id: None,
            limit: 64,
        })?
    ));
    out.push(format!("{:?}\n", store.upload().page(None, 64)?));
    out.push(format!("{:?}\n", locals(store, "_storage")?));
    Ok(out.concat())
}

/// The setup's steps from `prepare` on, as `Setup.open` takes them, `seen` told each step's name
/// once it returns.
fn setup(
    store: &EmbeddedStore,
    target: &StoreSchema,
    seen: &mut dyn FnMut(&str) -> Result<(), StorageError>,
) -> Result<(), StorageError> {
    let migration = store.migration();
    let mut deleted = Vec::new();
    let prepared = loop {
        let prepared = migration.prepare(target)?;
        seen("prepare")?;
        let Some(stale) = prepared.cleanup_generation else {
            deleted.extend(prepared.deleted_generations.iter().copied());
            break prepared;
        };
        while !migration.delete().step(stale)?.done {
            seen("stale delete")?;
        }
        seen("stale delete")?;
    };
    if prepared.required {
        let generation = prepared.candidate_generation;
        while !migration.copy().step(generation)?.done {
            seen("copy")?;
        }
        seen("copy")?;
        loop {
            let state = migration.policy().read(generation)?;
            if state.done {
                break;
            }
            let policy = if state.state == "collecting" {
                let page = store
                    .origin()
                    .page()
                    .read(generation, state.cursor.as_ref(), 256)?;
                QueuePolicy {
                    collect_complete: page.cursor.is_none(),
                    cursor: page.cursor,
                    thresholds: Vec::new(),
                }
            } else {
                QueuePolicy {
                    collect_complete: true,
                    cursor: None,
                    thresholds: Vec::new(),
                }
            };
            migration.policy().write(generation, &policy)?;
            seen("policy")?;
        }
        migration.finalize(target, generation)?;
        seen("finalize")?;
        migration.bind(target, generation)?;
        seen("bind")?;
        while !migration.materialize().step(generation)?.done {
            seen("materialize")?;
        }
        seen("materialize")?;
        migration.unbind()?;
        seen("unbind")?;
        migration.cutover(target, generation)?;
        seen("cutover")?;
        deleted.push(prepared.active_generation);
    }
    store.setup(target)?;
    seen("setup")?;
    for generation in deleted {
        while !migration.delete().step(generation)?.done {
            seen("delete")?;
        }
        seen("delete")?;
    }
    Ok(())
}

/// A store at `schema(false)` holding every kind of state the change carries.
fn populated(path: &str, rows: usize) -> Result<Cut, StorageError> {
    let cut = Cut::default();
    let store = open(path, &cut)?;
    store.setup(&schema(false))?;
    synced(&store, rows)?;
    pending(&store)?;
    typed(&store)?;
    device(&store)?;
    store.close()?;
    Ok(cut)
}

/// The image opened: it holds the old generation whole, which the change then carries to the end,
/// or the new one whole. Answers what it found, or what broke.
fn check(path: &str, image: &Cut, before: &str) -> Result<&'static str, String> {
    let store = open(path, image).map_err(|error| format!("open: {error}"))?;
    let found = if store.setup(&schema(false)).is_ok() {
        let held = state(&store).map_err(|error| format!("old read: {error}"))?;
        if held != before {
            return Err("the old generation does not read as it did".to_owned());
        }
        setup(&store, &schema(true), &mut |_| Ok(())).map_err(|error| format!("rerun: {error}"))?;
        "old"
    } else {
        setup(&store, &schema(true), &mut |_| Ok(()))
            .map_err(|error| format!("new setup: {error}"))?;
        "new"
    };
    let held = state(&store).map_err(|error| format!("new read: {error}"))?;
    store.close().map_err(|error| format!("close: {error}"))?;
    if held == before {
        Ok(found)
    } else {
        Err(format!(
            "the {found} generation, migrated, does not read as before"
        ))
    }
}

pub(crate) fn run(dir: &Path) -> Result<(), StorageError> {
    let path = fresh(dir, "migrate");
    let cut = populated(&path, 1_000)?;
    let store = open(&path, &cut)?;
    store.setup(&schema(false))?;
    let before = state(&store)?;
    let mut random = Random(0x6d16);
    let (mut steps, mut images, mut olds, mut failures) = (0u64, 0u64, 0u64, Vec::new());
    let image_path = fresh(dir, "migrate-image");
    setup(&store, &schema(true), &mut |step| {
        steps += 1;
        let (first, last) = cut.epochs();
        let mut cuts = vec![None, Some(u64::MAX)];
        for _ in 0..2 {
            let span = usize::try_from(last - first + 1).unwrap_or(usize::MAX);
            cuts.push(Some(first + random.below(span) as u64));
        }
        for at in cuts {
            let image = cut.image(at, &mut random);
            images += 1;
            match check(&image_path, &image, &before) {
                Ok("old") => olds += 1,
                Ok(_) => {}
                Err(error) => failures.push(format!("after {step} (cut {at:?}): {error}")),
            }
        }
        Ok(())
    })?;
    let after = state(&store)?;
    store.close()?;
    let migrated = after == before;
    let synced = Cut::default();
    {
        let store = open(&fresh(dir, "migrate-bytes"), &synced)?;
        store.setup(&schema(false))?;
        self::synced(&store, 1_000)?;
        store.close()?;
    }
    println!(
        "migrate: steps={steps} images={images} (old {olds}, new {}) failures={} migrated={migrated}; \
         1,000 synced rows hold {} bytes{}",
        images - olds,
        failures.len(),
        synced.bytes(),
        failures
            .first()
            .map_or_else(String::new, |first| format!(" first: {first}")),
    );
    if failures.is_empty() && migrated {
        Ok(())
    } else {
        Err(StorageError::Invariant(
            "the schema change did not hold".to_owned(),
        ))
    }
}
