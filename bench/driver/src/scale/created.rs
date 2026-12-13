//! `created`: docs/spec/sync/push.yaml, Answered, and docs/spec/sync/pages.yaml, Applied: a
//! record inserting `k` rows offline settles, each row keeping the creation time its device gave
//! it, then a page answers the rows as the deployment holds them, at the commit's own time and at
//! a later one, before the record's answer (docs/spec/sync/pages.yaml, Echo), and once the
//! settlement released them with no page listing them (docs/spec/sync/remote.yaml, Released).
//! Counted: the rows whose creation time is still the device's once both landed, and the rows
//! they applied.

use std::path::Path;
use std::sync::Arc;

use remote::{Command, Input};
use storage::{
    Bound, ColValue, ColumnDef, EmbeddedStore, IndexDef, Order as ReadOrder, ReadSpec, RunFinish,
    RunPush, RunRoom, RunStart, RunWrite, StoreSchema,
};
use value::{Object, RowId, Value};

use super::driver::{Deployment, entered, prepare, report, store};

fn field(validator: Value) -> Value {
    Value::Object(Object::from([
        ("fieldType".to_owned(), validator),
        ("optional".to_owned(), Value::Boolean(true)),
    ]))
}

/// The device's table with `body` a plain field, as the `refs` product check's rows hold only
/// plain fields: the plain hash a page and a settlement name the row by is then one. `parent`
/// is an id of the table, indexed, as the notes demo's `meta` names its page and is read by it
/// (`by_page`): a row names one the same record inserted, by the id its device minted.
fn schema() -> StoreSchema {
    let mut schema = crate::fixture::device::schema();
    let text = Value::Object(Object::from([(
        "type".to_owned(),
        Value::String("string".to_owned()),
    )]));
    let id = Value::Object(Object::from([
        ("type".to_owned(), Value::String("id".to_owned())),
        ("tableName".to_owned(), Value::String("notes".to_owned())),
    ]));
    let document = Value::Object(Object::from([
        ("type".to_owned(), Value::String("object".to_owned())),
        (
            "value".to_owned(),
            Value::Object(Object::from([
                ("body".to_owned(), field(text)),
                ("parent".to_owned(), field(id)),
            ])),
        ),
    ]));
    for table in &mut schema.tables {
        let mut def = (**table).clone();
        def.merge_fields.clear();
        def.document = Some(storage::json::text(&document));
        def.columns = vec![ColumnDef {
            name: "parent".to_owned(),
            field: None,
        }];
        def.indexes = vec![IndexDef {
            name: "by_parent".to_owned(),
            fields: vec!["parent".to_owned()],
            columns: None,
        }];
        *table = Arc::new(def);
    }
    schema
}

/// The id the store files row `at` under, reached from its hosted id as a handler's `get` reaches
/// it (docs/spec/storage/ids.md, First, Reached).
fn filed(store: &EmbeddedStore, at: usize) -> Result<String, String> {
    let hosted = hosted(at);
    let row = RowId::decode(&hosted).ok_or("a hosted id that is no row id")?;
    Ok(store
        .id()
        .resolve("notes", row)
        .map_err(|error| error.to_string())?
        .id()
        .to_owned())
}

/// How many of the rows naming a parent a read of `by_parent` at that parent's id finds, as a
/// handler's `withIndex` reads them at the `_id` its reads hold.
fn indexed(store: &EmbeddedStore, rows: usize) -> Result<i64, String> {
    let mut found = 0;
    for at in 1..rows {
        let (parent, child) = (filed(store, at - 1)?, filed(store, at)?);
        let (page, _) = store
            .doc()
            .page()
            .read(&ReadSpec {
                table: "notes".to_owned(),
                index: Some("by_parent".to_owned()),
                bounds: Some(vec![Bound::Eq {
                    value: ColValue::Text(parent),
                }]),
                order: ReadOrder::Asc,
                page_size: Some(2),
                resume_after_key: None,
            })
            .map_err(|error| error.to_string())?;
        for document in page.iter() {
            if document.id().map_err(|error| error.to_string())? == child {
                found += 1;
            }
        }
    }
    Ok(found)
}

/// The deployment's creation time of row `at`: Convex's, never a whole millisecond.
fn deployed(at: usize) -> f64 {
    1_764_000_000_000.25 + f64::from(u32::try_from(at).unwrap_or(u32::MAX))
}

fn hosted(at: usize) -> String {
    super::store::convex_id(700_000 + at)
}

/// One pushed record inserting `rows` rows of `notes`.
fn queued(store: &EmbeddedStore, rows: usize) -> Result<(), storage::StorageError> {
    let run = store.run();
    run.start(RunStart {
        device: false,
        args: Some(Value::Object(Object::new())),
        call: None,
        push: Some(RunPush {
            mutation_id: "created".to_owned(),
            function: "notes:add".to_owned(),
            id_paths: Vec::new(),
            schema_hash: "0".repeat(64),
            module_graph_hash: "0".repeat(64),
            handed: None,
            declared: Vec::new(),
        }),
    })?;
    for at in 0..rows {
        let mut row = Object::new();
        row.insert("body", Value::String("x".to_owned()));
        if let Some(before) = at.checked_sub(1) {
            row.insert(
                "parent",
                Value::String(crate::fixture::minted("notes", before)),
            );
        }
        run.write(
            &RunWrite::Insert {
                table: "notes".to_owned(),
                id: crate::fixture::minted("notes", at),
                root: true,
            },
            RunRoom {
                read: usize::MAX,
                written: usize::MAX,
            },
            &Value::Object(row).encode(),
        )?;
    }
    run.finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: storage::RunEffects::default(),
        changes: false,
    })?;
    Ok(())
}

/// The record's answer: every row the device's own, as one `same` run, its inserts by place
/// (docs/spec/sync/push.yaml, Answered).
fn answer(rows: usize) -> String {
    let inserts = (0..rows)
        .map(|at| format!(r#""{}""#, hosted(at)))
        .collect::<Vec<_>>()
        .join(",");
    format!(r#"{{"outcome":"none","same":[[0,{rows}]],"effects":{{"inserts":[[{inserts}]]}}}}"#)
}

/// The page's changes: every row whole, as the deployment holds it.
fn page(rows: usize) -> String {
    let changes = (0..rows)
        .map(|at| {
            let parent = at
                .checked_sub(1)
                .map_or_default(|before| format!(r#","parent":"{}""#, hosted(before)));
            format!(
                r#"{{"table":"notes","rowId":"{}","fields":{{"_creationTime":{},"body":"x"{parent}}}}}"#,
                hosted(at),
                deployed(at)
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!(r#"{{"pageId":"pg0","removed":[],"changes":[[{changes}]],"files":[]}}"#)
}

/// How many of the `rows` rows the device holds, reached by their hosted ids, and how many of them
/// keep a creation time other than the deployment's.
fn stamped(store: &EmbeddedStore, rows: usize) -> Result<[i64; 2], String> {
    let mut held = 0;
    let mut device = 0;
    for at in 0..rows {
        let Some(Value::Object(row)) = store
            .doc()
            .image("notes", &filed(store, at)?)
            .map_err(|error| error.to_string())?
        else {
            continue;
        };
        held += 1;
        if row.get("_creationTime") != Some(&Value::Float64(deployed(at))) {
            device += 1;
        }
    }
    Ok([held, device])
}

/// When the page answers the rows: at the commit's time once the record settled, past it, at it
/// before the record's answer arrives (docs/spec/sync/pages.yaml, Echo), or past it once the
/// settlement released them, no page listing them (docs/spec/sync/remote.yaml, Released).
#[derive(Clone, Copy)]
enum Order {
    Equal,
    Later,
    Echo,
    Released,
}

/// What one phase (the record's answer landing, or the page's) cost the device: the commits its
/// ticks counted applied, the store's commits, the versions and log bytes the engine's logs
/// gained, and the bytes and blocks allocated.
#[derive(Clone, Copy, Default)]
struct Cost {
    applied: i64,
    commits: i64,
    versions: i64,
    logged: i64,
    allocated: i64,
    blocks: i64,
}

impl Cost {
    fn of(
        deployment: &mut Deployment,
        store: &EmbeddedStore,
        land: &mut dyn FnMut(&mut Deployment) -> Result<(), String>,
    ) -> Result<Self, String> {
        let count = |value: u64| i64::try_from(value).unwrap_or(i64::MAX);
        let census = || {
            store
                .maintenance()
                .census()
                .map_err(|error| error.to_string())
        };
        let commits = || {
            store
                .maintenance()
                .commits()
                .map_err(|error| error.to_string())
        };
        let (applied, before, committed) = (deployment.applied, census()?, commits()?);
        let (usage, landed) = crate::HEAP.measure(|| land(deployment));
        landed?;
        let (after, now) = (census()?, commits()?);
        Ok(Self {
            applied: i64::try_from(deployment.applied - applied).unwrap_or(i64::MAX),
            commits: count(now - committed),
            versions: count(after[1].saturating_sub(before[1])),
            logged: count(after[2].saturating_sub(before[2])),
            allocated: count(usage.allocated),
            blocks: count(usage.blocks),
        })
    }
}

/// What one case left: `[rows held, rows on the device's creation time]` once the first of the
/// record's answer and the page landed and once both did, and each phase's cost, the record's
/// answer's first.
struct Counted {
    first: [i64; 2],
    landed: [i64; 2],
    /// The rows a read of `by_parent` finds once both landed.
    found: i64,
    settled: Cost,
    paged: Cost,
}

fn created(dir: &Path, rows: usize, order: Order) -> Result<Counted, String> {
    let label = match order {
        Order::Equal => "equal",
        Order::Later => "later",
        Order::Echo => "echo",
        Order::Released => "released",
    };
    let (store, mut entropy) = store(dir, &format!("created-{rows}-{label}"))?;
    prepare(&store, &schema()).map_err(|error| error.to_string())?;
    let mut deployment: Deployment =
        entered(Arc::clone(&store), value::Entropy::new(entropy.read()), 1)?;
    deployment.drain()?;
    deployment.moved()?;
    queued(&store, rows).map_err(|error| error.to_string())?;
    deployment.input(Input::Call {
        call: 3,
        command: Command::Pull {
            local_progress: true,
        },
    });
    deployment.drain()?;
    if deployment.pushes.is_empty() {
        return Err("the driver sent no push".to_owned());
    }
    for at in 0..rows {
        deployment
            .mints
            .insert(crate::fixture::minted("notes", at), hosted(at));
    }
    let commit = deployment.version.1 + 1;
    let end = if matches!(order, Order::Later | Order::Released) {
        commit + 1
    } else {
        commit
    };
    let query = deployment.watch("pg0").ok_or("no watch of the page")?;
    let mut settle = |deployment: &mut Deployment| {
        deployment.commit_at(&answer(rows), commit);
        deployment.drain()
    };
    let mut paging = |deployment: &mut Deployment| {
        deployment.transition_to(deployment.version.0, &[(query, page(rows))], end);
        deployment.drain()
    };
    let (first, settled, paged) = if matches!(order, Order::Echo) {
        let paged = Cost::of(&mut deployment, &store, &mut paging)?;
        let first = stamped(&store, rows)?;
        (
            first,
            Cost::of(&mut deployment, &store, &mut settle)?,
            paged,
        )
    } else {
        let settled = Cost::of(&mut deployment, &store, &mut settle)?;
        if matches!(order, Order::Released) {
            let unchanged = r#"{"pageId":"pg0","removed":[],"changes":[],"files":[]}"#;
            deployment.transition_to(
                deployment.version.0,
                &[(query, unchanged.to_owned())],
                commit,
            );
            deployment.drain()?;
        }
        let first = stamped(&store, rows)?;
        (
            first,
            settled,
            Cost::of(&mut deployment, &store, &mut paging)?,
        )
    };
    Ok(Counted {
        first,
        landed: stamped(&store, rows)?,
        found: indexed(&store, rows)?,
        settled,
        paged,
    })
}

pub fn run(dir: &Path) -> Result<bool, String> {
    let n = 10;
    let mut held = true;
    println!(
        "created: the record's answer, bytes a row: {} at {n}, {} at {}",
        answer(n).len() / n,
        answer(10 * n).len() / (10 * n),
        10 * n
    );
    let mut later: Option<[Cost; 2]> = None;
    for (order, label) in [
        (Order::Equal, "page at the commit's time"),
        (Order::Later, "page past the commit"),
        (Order::Echo, "page before the record's answer"),
        (Order::Released, "page past the release"),
    ] {
        let at = created(dir, n, order)?;
        let at_m = created(dir, 10 * n, order)?;
        let rows = [n, 10 * n].map(|rows| i64::try_from(rows).unwrap_or(i64::MAX));
        if matches!(order, Order::Later) {
            later = Some([at.paged, at_m.paged]);
        }
        for (step, small, large, bound, holds) in [
            if matches!(order, Order::Released) {
                // docs/spec/sync/pages.yaml, Release: a row this device inserted stays until it is
                // deleted, a held query that listed it removes it or the partition resets, so the
                // release no page listing them runs keeps all k.
                (
                    "released: rows held",
                    at.first[0],
                    at_m.first[0],
                    "= k",
                    at.first[0] == rows[0] && at_m.first[0] == rows[1],
                )
            } else {
                (
                    "the first landed: rows held",
                    at.first[0],
                    at_m.first[0],
                    "<= k",
                    at.first[0] <= rows[0] && at_m.first[0] <= rows[1],
                )
            },
            (
                "the first landed: rows on the device's creation time",
                at.first[1],
                at_m.first[1],
                "<= k",
                at.first[1] <= rows[0] && at_m.first[1] <= rows[1],
            ),
            (
                "both landed: rows held",
                at.landed[0],
                at_m.landed[0],
                "= k",
                at.landed[0] == rows[0] && at_m.landed[0] == rows[1],
            ),
            (
                "both landed: rows a read of their parent's index finds",
                at.found,
                at_m.found,
                "= k - 1",
                at.found == rows[0] - 1 && at_m.found == rows[1] - 1,
            ),
            (
                "both landed: rows on the device's creation time",
                at.landed[1],
                at_m.landed[1],
                "= 0",
                at.landed[1] == 0 && at_m.landed[1] == 0,
            ),
        ] {
            held &= report(
                &format!("created: {label}: {step}"),
                "rows",
                n,
                small,
                large,
                bound,
                holds,
            );
        }
        let kept = matches!(order, Order::Released).then_some(later).flatten();
        held &= costs(
            label,
            n,
            [at.settled, at_m.settled],
            [at.paged, at_m.paged],
            kept,
        );
    }
    Ok(held)
}

/// Each phase's cost a row, judged to grow at most 2x a row from `n` to `10 * n` rows; past the
/// release, the page's versions against `kept`, the page past the commit's at each size.
fn costs(
    label: &str,
    n: usize,
    [settled, settled_m]: [Cost; 2],
    [paged, paged_m]: [Cost; 2],
    kept: Option<[Cost; 2]>,
) -> bool {
    let mut held = true;
    for (phase, cost, cost_m) in [
        ("the record's answer", settled, settled_m),
        ("the page", paged, paged_m),
    ] {
        for (what, small, large) in [
            ("commits its ticks applied", cost.applied, cost_m.applied),
            ("store commits", cost.commits, cost_m.commits),
            ("log versions written", cost.versions, cost_m.versions),
            ("log bytes written", cost.logged, cost_m.logged),
            ("bytes allocated", cost.allocated, cost_m.allocated),
            ("allocations", cost.blocks, cost_m.blocks),
        ] {
            // docs/spec/sync/pages.yaml, Release, Applied: the release kept every row, so the
            // page past it lands on the k rows held as the page past the commit does and writes
            // no version more. The census counts the versions in memory, which a flush in the
            // window lowers, so over a few rows it is no per-row unit to grow.
            let (bound, holds) = match kept {
                Some([later, later_m]) if phase == "the page" && what == "log versions written" => {
                    (
                        "<= the page past the commit's",
                        small <= later.versions && large <= later_m.versions,
                    )
                }
                _ => ("<= 2x a row", large <= 20 * small.max(1)),
            };
            held &= report(
                &format!("created: {label}: {phase}: {what}"),
                what,
                n,
                small,
                large,
                bound,
                holds,
            );
        }
    }
    held
}
