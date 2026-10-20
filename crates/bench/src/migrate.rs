//! `migrate`: the core's schema migration (`kernel::Setup`), driven unit by unit as a core turn
//! drives it, behind the maintenance its commits owe. A store set up for schema A holds `n`
//! replicated rows written offline, so each is a queued push, and one identity's queue holds a
//! push to a table schema B drops, between pushes B accepts; a device table holds a tenth as many
//! rows, half of them without a note. Then:
//!
//! - `refuse`: a schema that requires the device rows' note refuses the cutover with its typed
//!   refusal, and the store still stands on A with every row;
//! - `migrate`: schema B cuts that identity's queue at the push it refuses, keeps every row, and
//!   reports its time and the allocator's peak above what the store held before it;
//! - `crash <units>` / `resume`: a process that ends `units` units into the copy, and one that
//!   reopens the same store and finishes the migration from the candidate it left.

use std::path::Path;
use std::sync::Arc;

use kernel::{Setup, Unit};
use storage::{
    ColumnDef, EmbeddedStore, RunEffects, RunFinish, RunPush, RunRoom, RunStart, RunWrite,
    StorageError, StoreSchema, TableDef, TablePlacement, Value,
};
use value::Object;

use crate::HEAP;

const ITEMS: &str = "items";
const DRAFTS: &str = "drafts";
const LOCAL: &str = "local";
/// Rows a push inserts.
const BATCH: usize = 100;
const ROOM: RunRoom = RunRoom {
    read: usize::MAX,
    written: usize::MAX,
};

fn field(kind: &str, optional: bool) -> Value {
    let mut field_type = Object::new();
    field_type.insert("type", Value::String(kind.to_owned()));
    let mut field = Object::new();
    field.insert("fieldType", Value::Object(field_type));
    field.insert("optional", Value::Boolean(optional));
    Value::Object(field)
}

fn table(name: &str, placement: TablePlacement, fields: &[(&str, &str, bool)]) -> Arc<TableDef> {
    let mut value = Object::new();
    for (name, kind, optional) in fields {
        value.insert(*name, field(kind, *optional));
    }
    let mut document = Object::new();
    document.insert("type", Value::String("object".to_owned()));
    document.insert("value", Value::Object(value));
    Arc::new(TableDef {
        name: name.to_owned(),
        placement,
        columns: vec![ColumnDef {
            name: "n".to_owned(),
            field: Some("n".to_owned()),
        }],
        merge_fields: Vec::new(),
        document: value::Encoded::decode(&Value::Object(document).encode()).ok(),
        indexes: Vec::new(),
        search_indexes: Vec::new(),
    })
}

fn schema(hash: char, tables: Vec<Arc<TableDef>>) -> StoreSchema {
    StoreSchema {
        hash: hash.to_string().repeat(64),
        tables,
    }
}

fn items(note: bool) -> Arc<TableDef> {
    table(
        ITEMS,
        TablePlacement::Replicated,
        &[("n", "number", false), ("note", "string", note)],
    )
}

fn local(optional: bool) -> Arc<TableDef> {
    table(
        LOCAL,
        TablePlacement::Device,
        &[("n", "number", false), ("note", "string", optional)],
    )
}

/// Schema A: `items`, a note optional, `drafts` and `local`.
fn a() -> StoreSchema {
    schema(
        'a',
        vec![
            items(true),
            table(
                DRAFTS,
                TablePlacement::Replicated,
                &[("n", "number", false)],
            ),
            local(true),
        ],
    )
}

/// Schema B: `items`, with a field every row may lack, and `local`; `drafts` is dropped.
fn b() -> StoreSchema {
    schema(
        'b',
        vec![
            table(
                ITEMS,
                TablePlacement::Replicated,
                &[
                    ("n", "number", false),
                    ("note", "string", true),
                    ("rank", "number", true),
                ],
            ),
            local(true),
        ],
    )
}

/// Schema A with the note `local`'s rows lack half the time required.
fn strict() -> StoreSchema {
    schema(
        'c',
        vec![
            items(true),
            table(
                DRAFTS,
                TablePlacement::Replicated,
                &[("n", "number", false)],
            ),
            local(false),
        ],
    )
}

fn open(path: &str) -> Result<EmbeddedStore, StorageError> {
    let inputs = crate::fixture::inputs::Inputs::open()?;
    EmbeddedStore::open(path, "selector", "identity", inputs.entropy, inputs.now)
}

/// One run inserting `rows` into `table` from `from`: a queued push, or a device run's commit
/// for the device table.
fn push(
    store: &EmbeddedStore,
    at: usize,
    table: &str,
    from: usize,
    rows: usize,
) -> Result<(), StorageError> {
    let device = table == LOCAL;
    store.run().start(RunStart {
        device,
        args: Some(Value::Object(Object::new())),
        call: None,
        push: (!device).then(|| RunPush {
            mutation_id: format!("m{at:08}"),
            function: "items:add".to_owned(),
            seed: format!("s{at}"),
            id_paths: Vec::new(),
            schema_hash: "a".repeat(64),
            module_graph_hash: "0".repeat(64),
        }),
    })?;
    for row in from..from + rows {
        let mut fields = Object::new();
        fields.insert(
            "n",
            Value::Float64(f64::from(u32::try_from(row).unwrap_or(0))),
        );
        if table != DRAFTS && row % 2 == 0 {
            fields.insert("note", Value::String(format!("note {row}")));
        }
        let write = RunWrite::Insert {
            table: table.to_owned(),
            id: format!("{table}|{:016x}{row:016x}", 7),
            root: true,
        };
        store
            .run()
            .write(&write, ROOM, &Value::Object(fields).encode())?;
    }
    store.run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    Ok(())
}

/// A store on schema A holding `n` rows of `items` in queued pushes, the one after the first
/// tenth a push to `drafts`, and `n / 10` rows of `local`.
fn seed(path: &str, n: usize) -> Result<EmbeddedStore, StorageError> {
    let store = open(path)?;
    store.migration().prepare(&a())?;
    let pushes = n.div_ceil(BATCH);
    for at in 0..pushes {
        push(&store, at, ITEMS, at * BATCH, BATCH.min(n - at * BATCH))?;
        if at == pushes / 10 {
            push(&store, pushes + at, DRAFTS, 0, 1)?;
        }
    }
    let local = n / 10;
    for at in 0..local.div_ceil(BATCH) {
        push(&store, 0, LOCAL, at * BATCH, BATCH.min(local - at * BATCH))?;
    }
    Ok(store)
}

fn count(store: &EmbeddedStore, table: &str) -> Result<i64, StorageError> {
    store.doc().count().read(table)
}

/// The pushes the store holds queued for the deployment.
fn queued(store: &EmbeddedStore) -> Result<usize, StorageError> {
    Ok(store.remote().pending().read()?.mutations)
}

/// Runs the setup for `schema` as a core does, unit by unit behind owed maintenance, until the
/// store stands on it or `stop` says to end; answers the units it ran.
fn drive(
    store: &EmbeddedStore,
    schema: StoreSchema,
    stop: &mut dyn FnMut(&'static str, usize) -> bool,
) -> Result<usize, StorageError> {
    let mut setup = Setup::new(0, String::new(), schema)?;
    let mut units = 0;
    let mut last = "prepare";
    loop {
        let due = store.maintenance().due();
        if due > 0 {
            store.maintenance().step(due)?;
            continue;
        }
        units += 1;
        let unit = setup.step(store).inspect_err(|error| {
            eprintln!("migrate: unit {units} after {last}: {}", error.message());
        })?;
        match unit {
            Unit::Ran { phase, .. } => {
                last = phase;
                if stop(phase, units) {
                    return Ok(units);
                }
            }
            Unit::Ready => setup.delete(),
            Unit::Done => return Ok(units),
        }
    }
}

fn path(dir: &Path, label: &str) -> String {
    crate::fixture::fresh(dir, label)
}

fn refuse(dir: &Path, n: usize) -> Result<(), StorageError> {
    let store = seed(&path(dir, &format!("migrate-refuse-{n}")), n)?;
    let refused = drive(&store, strict(), &mut |_, _| false);
    let message = match refused {
        Err(error) => format!("{}: {}", error.code(), error.message()),
        Ok(_) => "none".to_owned(),
    };
    let standing = store.migration().prepare(&a())?;
    println!(
        "refuse n={n} refusal=\"{message}\" active_on_a={} items={} local={}",
        !standing.required,
        count(&store, ITEMS)?,
        count(&store, LOCAL)?
    );
    Ok(())
}

fn migrate(dir: &Path, n: usize) -> Result<(), StorageError> {
    let store = seed(&path(dir, &format!("migrate-{n}")), n)?;
    let before = queued(&store)?;
    let items = count(&store, ITEMS)?;
    let began = std::time::Instant::now();
    let (usage, units) = HEAP.measure(|| drive(&store, b(), &mut |_, _| false));
    let elapsed = began.elapsed();
    let units = units?;
    let after = store.migration().prepare(&b())?;
    println!(
        "migrate n={n} units={units} ms={} peak_bytes={} allocations={} items_before={items} items={} local={} queued_before={before} queued_after={} on_b={}",
        elapsed.as_millis(),
        usage.peak,
        usage.blocks,
        count(&store, ITEMS)?,
        count(&store, LOCAL)?,
        queued(&store)?,
        !after.required,
    );
    Ok(())
}

fn crash(dir: &Path, n: usize, after: usize) -> Result<(), StorageError> {
    let store = seed(&path(dir, &format!("migrate-crash-{n}")), n)?;
    drive(&store, b(), &mut |phase, units| {
        phase == "copy" && units >= after
    })?;
    println!("crash n={n} after_copy_units={after}");
    // The process ends here, as a killed one does: the store is never closed.
    std::process::abort();
}

fn resume(dir: &Path, n: usize) -> Result<(), StorageError> {
    let store = open(
        &dir.join(format!("migrate-crash-{n}"))
            .join("store")
            .to_string_lossy(),
    )?;
    let prepared = store.migration().prepare(&b())?;
    let units = drive(&store, b(), &mut |_, _| false)?;
    let after = store.migration().prepare(&b())?;
    println!(
        "resume n={n} resumed={} units={units} items={} local={} queued_after={} on_b={}",
        prepared.resumed,
        count(&store, ITEMS)?,
        count(&store, LOCAL)?,
        queued(&store)?,
        !after.required,
    );
    Ok(())
}

pub(crate) fn run(args: &[String]) -> std::process::ExitCode {
    let mode = args.first().map_or("migrate", String::as_str);
    let n = args.get(1).and_then(|n| n.parse().ok()).unwrap_or(10_000);
    let dir = std::env::temp_dir().join("migrate-probe");
    let ran = match mode {
        "refuse" => refuse(&dir, n),
        "crash" => crash(
            &dir,
            n,
            args.get(2)
                .and_then(|units| units.parse().ok())
                .unwrap_or(3),
        ),
        "resume" => resume(&dir, n),
        _ => migrate(&dir, n),
    };
    match ran {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("migrate: {}: {}", error.code(), error.message());
            std::process::ExitCode::FAILURE
        }
    }
}
