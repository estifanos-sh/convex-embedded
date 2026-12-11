//! `listed [dir]`: a paper's held body listing its blocks by `v.id`, as the bench application's
//! `papers` table holds it (`packages/embedded/bench/linear/convex/schema.ts`), written through the
//! store's run path after `n` and `10n` inserts settled: the commands each record holds
//! (docs/spec/fields/kinds.yaml, Commands) where the view names the blocks by the ids its rows
//! took (docs/spec/fields/lineage.yaml, Held). Two shapes, each block a row this device inserted
//! and whose insert settled, so the store holds each block's lineage pair:
//!
//! - `corrected`: the deployment's held list names each block by its hosted id, as its run's
//!   correction of each insert's record wrote it (`component/chunked/push.ts`), and the paper lands holding
//!   that list, no record pending;
//! - `own`: each insert appends its block to the paper's list as `papers:insert` does, by the
//!   minted id, its record still pending once the insert settled.
//!
//! In each, the application reads the list (every block by its hosted id) and writes it back
//! trimmed of its last block, as `papers:trim` does, then reads it again and writes it back as
//! read: the first holds one command, the second none, at both sizes.

use std::path::Path;
use std::sync::Arc;

use storage::{
    AuthoritativeRow, EmbeddedStore, Membership, MergeFieldDef, MergeFieldKind, RemoteIdMap,
    RemoteMember, RemotePageWrite, RemoteSettlementOutcome, RemoteSettlementWrite, RunEffects,
    RunFinish, RunPush, RunRoom, RunStart, RunWrite, StorageError, StoreSchema, TableDef,
    TablePlacement,
};
use value::{Object, Value};

use super::driver::{prepare, store};

const PAPERS: &str = "papers";
const PARAGRAPHS: &str = "paragraphs";
const BODY: &str = "body";
const ROOM: RunRoom = RunRoom {
    read: usize::MAX,
    written: usize::MAX,
};

fn object(entries: Vec<(&str, Value)>) -> Value {
    let mut object = Object::with_capacity(entries.len());
    for (key, value) in entries {
        object.insert(key, value);
    }
    Value::Object(object)
}

fn text(text: &str) -> Value {
    Value::String(text.to_owned())
}

fn field(validator: Value, optional: bool) -> Value {
    object(vec![
        ("fieldType", validator),
        ("optional", Value::Boolean(optional)),
    ])
}

fn document(fields: Vec<(&str, Value)>) -> String {
    storage::json::text(&object(vec![
        ("type", text("object")),
        ("value", object(fields)),
    ]))
}

/// `papers` and `paragraphs` as the bench application declares them, a paper's body an
/// `e.object` whose `blocks` is an `e.list(v.id("paragraphs"))`, which the held store holds.
fn schema() -> StoreSchema {
    let id = object(vec![("type", text("id")), ("tableName", text(PARAGRAPHS))]);
    let blocks = object(vec![("type", text("array")), ("value", id)]);
    let body = object(vec![
        ("type", text("object")),
        ("value", object(vec![("blocks", field(blocks, true))])),
    ]);
    let shape = object(vec![
        ("kind", text("map")),
        (
            "keys",
            object(vec![("blocks", object(vec![("kind", text("list"))]))]),
        ),
    ]);
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![
            Arc::new(TableDef {
                name: PAPERS.to_owned(),
                placement: TablePlacement::Replicated,
                columns: Vec::new(),
                merge_fields: vec![MergeFieldDef {
                    field: BODY.to_owned(),
                    kind: MergeFieldKind::Object,
                    optional: false,
                    validator: None,
                    shape: Some(value::Encoded::from(&shape)),
                    member: None,
                }],
                document: Some(document(vec![
                    ("run", field(object(vec![("type", text("string"))]), false)),
                    (BODY, field(body, false)),
                ])),
                indexes: Vec::new(),
                search_indexes: Vec::new(),
            }),
            Arc::new(TableDef {
                name: PARAGRAPHS.to_owned(),
                placement: TablePlacement::Replicated,
                columns: Vec::new(),
                merge_fields: Vec::new(),
                document: Some(document(vec![(
                    "text",
                    field(object(vec![("type", text("string"))]), false),
                )])),
                indexes: Vec::new(),
                search_indexes: Vec::new(),
            }),
        ],
    }
}

fn paper() -> String {
    bench_trace::fixture::numbered_id(10_001, 0)
}

fn minted(at: usize) -> String {
    crate::fixture::minted(PARAGRAPHS, at)
}

fn hosted(at: usize) -> String {
    bench_trace::fixture::numbered_id(10_002, at)
}

fn body(blocks: Vec<Value>) -> Value {
    object(vec![("blocks", Value::Array(blocks))])
}

/// The paper as a page lands it, its body listing `blocks`.
fn landed(store: &EmbeddedStore, blocks: Vec<Value>) -> Result<(), StorageError> {
    let row = object(vec![
        ("_creationTime", Value::Float64(1.0)),
        ("run", text("listed")),
        (BODY, body(blocks)),
    ]);
    store.remote().page().write(RemotePageWrite {
        withheld: Vec::new(),
        subscription: "papers".to_owned(),
        members: Membership::Whole(vec![RemoteMember {
            table: PAPERS.to_owned(),
            server_document_id: paper(),
        }]),
        projections: vec![AuthoritativeRow {
            table: PAPERS.to_owned(),
            local_document_id: None,
            server_document_id: paper(),
            plain_hash: "0".repeat(64),
            row: Some(value::Shared::from(&row)),
            logical_clock: Some(1),
            received_time: 1,
        }],
        holdings: Vec::new(),
        files: Vec::new(),
        received_time: 1,
        results: Vec::new(),
        kept: false,
        stands: false,
        observed: None,
        read_at: None,
        tails: Vec::new(),
        landed: Vec::new(),
    })?;
    Ok(())
}

/// The paper's list as the application reads it.
fn read(store: &EmbeddedStore) -> Result<Vec<Value>, StorageError> {
    let Some((bytes, _)) = store.doc().row(PAPERS, &paper())? else {
        return Ok(Vec::new());
    };
    let row = Value::decode(&bytes).map_err(|error| StorageError::Invariant(error.to_string()))?;
    Ok(match row.get(BODY).and_then(|body| body.get("blocks")) {
        Some(Value::Array(blocks)) => blocks.clone(),
        _ => Vec::new(),
    })
}

/// One pushed mutation: `insert`'s block inserted, and the paper's list written as `blocks`;
/// the commit sequence it queued at.
fn mutate(
    store: &EmbeddedStore,
    mutation: &str,
    insert: Option<usize>,
    blocks: Option<Vec<Value>>,
) -> Result<i64, StorageError> {
    store.run().start(RunStart {
        device: false,
        args: Some(Value::Object(Object::new())),
        call: None,
        push: Some(RunPush {
            mutation_id: mutation.to_owned(),
            function: "papers:insert".to_owned(),
            id_paths: Vec::new(),
            schema_hash: "0".repeat(64),
            module_graph_hash: "0".repeat(64),
            handed: None,
            declared: Vec::new(),
        }),
    })?;
    if let Some(at) = insert {
        store.run().write(
            &RunWrite::Insert {
                table: PARAGRAPHS.to_owned(),
                id: minted(at),
                root: true,
            },
            ROOM,
            &object(vec![("text", text(&at.to_string()))]).encode(),
        )?;
    }
    if let Some(blocks) = blocks {
        store.run().write(
            &RunWrite::Patch {
                table: PAPERS.to_owned(),
                id: paper(),
                unset: Vec::new(),
                time: None,
                root: true,
            },
            ROOM,
            &object(vec![(BODY, body(blocks))]).encode(),
        )?;
    }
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

/// The insert of block `at` settles, its row filed under its hosted id.
fn settled(store: &EmbeddedStore, mutation: &str, seq: i64, at: usize) -> Result<(), StorageError> {
    store.remote().settlement().write(&RemoteSettlementWrite {
        rows: None,
        mutation_id: mutation,
        expected_commit_seq: seq,
        now_ms: 1,
        outcome: RemoteSettlementOutcome::Applied {
            ids: vec![RemoteIdMap {
                table: PARAGRAPHS.to_owned(),
                server_document_id: hosted(at),
                local_document_id: minted(at),
            }],
            dropped: Vec::new(),
            schedules: Vec::new(),
            projections: Vec::new(),
            revisions: Arc::from(Vec::new()),
            committed_at: None,
        },
        observed: None,
    })?;
    Ok(())
}

/// The commands of the newest record the paper's body holds, none when its last write made none
/// past `before`.
fn commands(store: &EmbeddedStore, before: Option<i64>) -> Result<usize, StorageError> {
    let (held, _) = store.fields().held(&[], |holds| {
        Ok(holds.fields.values().find_map(|field| {
            let newest = field.recorded().last()?.counter;
            (Some(newest) != before).then(|| field.commands(newest))
        }))
    })?;
    Ok(held.unwrap_or(0))
}

fn newest(store: &EmbeddedStore) -> Result<Option<i64>, StorageError> {
    let (newest, _) = store.fields().held(&[], |holds| {
        Ok(holds
            .fields
            .values()
            .find_map(|field| Some(field.recorded().last()?.counter)))
    })?;
    Ok(newest)
}

/// What a write of the paper's list holds: its record's commands, or the refusal of a record
/// past the bound.
enum Wrote {
    Commands(usize),
    Refused(String),
}

impl Wrote {
    fn count(&self) -> u64 {
        match self {
            Self::Commands(commands) => *commands as u64,
            Self::Refused(_) => u64::MAX,
        }
    }

    fn told(&self) -> String {
        match self {
            Self::Commands(commands) => commands.to_string(),
            Self::Refused(refusal) => format!("refused ({refusal})"),
        }
    }
}

fn wrote(store: &EmbeddedStore, mutation: &str, blocks: Vec<Value>) -> Result<Wrote, StorageError> {
    let before = newest(store)?;
    match mutate(store, mutation, None, Some(blocks)) {
        Ok(_) => Ok(Wrote::Commands(commands(store, before)?)),
        Err(refused) => Ok(Wrote::Refused(refused.to_string())),
    }
}

struct Counted {
    inserts: usize,
    read: Wrote,
    trim: Wrote,
}

fn shape(dir: &Path, corrected: bool, n: usize) -> Result<Counted, String> {
    let label = format!("listed-{}-{n}", if corrected { "corrected" } else { "own" });
    let (store, _) = store(dir, &label)?;
    let failed = |error: StorageError| format!("{label}: {error}");
    prepare(&store, &schema()).map_err(failed)?;
    if !corrected {
        landed(&store, Vec::new()).map_err(failed)?;
    }
    let mut inserts = 0;
    for at in 0..n {
        let mutation = format!("insert-{at}");
        let seq = if corrected {
            mutate(&store, &mutation, Some(at), None).map_err(failed)?
        } else {
            let before = newest(&store).map_err(failed)?;
            let mut blocks = read(&store).map_err(failed)?;
            blocks.push(Value::String(minted(at)));
            let seq = mutate(&store, &mutation, Some(at), Some(blocks)).map_err(failed)?;
            inserts = inserts.max(commands(&store, before).map_err(failed)?);
            seq
        };
        settled(&store, &mutation, seq, at).map_err(failed)?;
    }
    if corrected {
        landed(&store, (0..n).map(|at| Value::String(hosted(at))).collect()).map_err(failed)?;
    }
    let blocks = read(&store).map_err(failed)?;
    let named = blocks
        .iter()
        .zip(0..n)
        .all(|(block, at)| *block == Value::String(hosted(at)));
    if blocks.len() != n || !named {
        return Err(format!(
            "{label}: the paper reads {} blocks, not the {n} hosted ids its inserts took",
            blocks.len()
        ));
    }
    let mut trimmed = blocks;
    trimmed.pop();
    let trim = wrote(&store, "trim", trimmed).map_err(failed)?;
    let blocks = read(&store).map_err(failed)?;
    let read = wrote(&store, "read", blocks).map_err(failed)?;
    Ok(Counted {
        inserts,
        read,
        trim,
    })
}

pub fn run(dir: &Path) -> Result<bool, String> {
    let n = 100;
    let mut held = true;
    for corrected in [true, false] {
        let name = if corrected { "corrected" } else { "own" };
        let (small, large) = (shape(dir, corrected, n)?, shape(dir, corrected, 10 * n)?);
        println!(
            "listed {name}: commands a record at {n} and {} inserts: an insert's at most {} and {}, the list written back as read {} and {}, trimmed of one block {} and {}",
            10 * n,
            small.inserts,
            large.inserts,
            small.read.told(),
            large.read.told(),
            small.trim.told(),
            large.trim.told(),
        );
        let sizes = (n as u64, 10 * n as u64);
        let read = small.read.count() == 0 && large.read.count() == 0;
        let trim = small.trim.count() <= 1 && large.trim.count() <= 1;
        for (what, counts, bound, pass) in [
            (
                "the list written back as read",
                (small.read.count(), large.read.count()),
                "0",
                read,
            ),
            (
                "the list trimmed of one block",
                (small.trim.count(), large.trim.count()),
                "<= 1",
                trim,
            ),
        ] {
            println!(
                "{}",
                super::gate(
                    "listed",
                    &format!("{name}: {what}"),
                    "commands a record",
                    sizes,
                    counts,
                    bound,
                    pass,
                )
            );
        }
        held &= read && trim;
    }
    Ok(held)
}
