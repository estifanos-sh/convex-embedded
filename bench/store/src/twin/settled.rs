//! `bench-store twin settled`: a held field of a row this device inserts keeps the name its minted
//! id gives it when the insert settles (docs/spec/storage/ids.md, First, Settled, Reached), hand
//! built where the drawn histories cannot reach it: their rows are the deployment's. The device
//! inserts a row, writes its held object `card` before the insert's answer and again after, by the
//! hosted id the answer named, as an id carried from another device names it. Both queued records
//! must name one held field, the one filed under the minted id, and the store must hold that field
//! once: a record filed under the hosted name would be a second field of one row.

use std::path::Path;
use std::sync::Arc;

use storage::{
    EmbeddedStore, MergeFieldDef, MergeFieldKind, RemoteIdMap, RemoteSettlementOutcome,
    RemoteSettlementWrite, RunEffects, RunFinish, RunPush, RunRoom, RunStart, RunWrite,
    SettledRows, StoreSchema, TableDef, TablePlacement,
};
use value::{Object, Value};

use super::Out;
use super::deployment::held;

const NOTES: &str = "notes";
const CARD: &str = "card";

fn schema() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![Arc::new(TableDef {
            name: NOTES.to_owned(),
            placement: TablePlacement::Replicated,
            columns: Vec::new(),
            merge_fields: vec![MergeFieldDef {
                field: CARD.to_owned(),
                kind: MergeFieldKind::Object,
                optional: true,
                validator: None,
                shape: None,
                member: None,
            }],
            document: None,
            indexes: Vec::new(),
            search_indexes: Vec::new(),
        })],
    }
}

fn card(stamp: f64) -> Value {
    Value::Object(Object::from([(
        CARD.to_owned(),
        Value::Object(Object::from([("stamp".to_owned(), Value::Float64(stamp))])),
    )]))
}

/// One call `mutation` writing `write` with `row`: its commit sequence.
fn call(store: &EmbeddedStore, mutation: &str, write: &RunWrite, row: &Value) -> Out<i64> {
    store
        .run()
        .start(RunStart {
            device: false,
            args: Some(Value::Object(Object::new())),
            call: None,
            push: Some(RunPush {
                mutation_id: mutation.to_owned(),
                function: "notes:put".to_owned(),
                id_paths: Vec::new(),
                schema_hash: "0".repeat(64),
                module_graph_hash: "0".repeat(64),
                handed: None,
                declared: Vec::new(),
            }),
        })
        .map_err(held)?;
    store
        .run()
        .write(
            write,
            RunRoom {
                read: usize::MAX,
                written: usize::MAX,
            },
            &row.encode(),
        )
        .map_err(held)?;
    Ok(store
        .run()
        .finish(RunFinish::Returned {
            result: None,
            commit_ts: false,
            effects: RunEffects::default(),
            changes: false,
        })
        .map_err(held)?
        .commit_seq)
}

fn patch(id: &str) -> RunWrite {
    RunWrite::Patch {
        table: NOTES.to_owned(),
        id: id.to_owned(),
        unset: Vec::new(),
        time: None,
        root: true,
    }
}

/// What one run counted: the held field each queued record names, the minted reference, and the
/// held fields the store holds of the row.
type Named = (Vec<String>, String, usize);

fn named(dir: &Path) -> Out<Named> {
    let db = dir.join("settled.db").to_string_lossy().into_owned();
    let now = value::Time::decode(1.0, 1.7e12).unwrap_or(value::Time::ZERO);
    let store =
        EmbeddedStore::open(&db, "", "identity", [0; 32], bench_trace::KEY, now).map_err(held)?;
    store.migration().prepare(&schema()).map_err(held)?;
    let minted = bench_trace::fixture::minted(NOTES, 0);
    let hosted = bench_trace::fixture::convex_id(0);
    let insert = RunWrite::Insert {
        table: NOTES.to_owned(),
        id: minted.clone(),
        root: true,
    };
    let seq = call(&store, "insert", &insert, &card(0.0))?;
    call(&store, "before", &patch(&minted), &card(1.0))?;
    store
        .remote()
        .settlement()
        .write(&RemoteSettlementWrite {
            mutation_id: "insert",
            expected_commit_seq: seq,
            now_ms: 1,
            outcome: RemoteSettlementOutcome::Applied {
                ids: vec![RemoteIdMap {
                    table: NOTES.to_owned(),
                    server_document_id: hosted.clone(),
                    local_document_id: minted.clone(),
                }],
                dropped: Vec::new(),
                schedules: Vec::new(),
                projections: Vec::new(),
                revisions: Arc::from(Vec::new()),
                committed_at: None,
            },
            rows: Some(SettledRows::Stamped {
                stamp: 1,
                refused: Vec::new(),
                archives: false,
            }),
            observed: None,
        })
        .map_err(held)?;
    // docs/spec/storage/ids.md, Reached: a call handed the hosted id reaches the row as the
    // kernel's `target` resolves it.
    let reached = value::RowId::decode(&hosted)
        .map(|id| store.id().resolve(NOTES, id).map(storage::Locus::into_id))
        .transpose()
        .map_err(held)?
        .unwrap_or_else(|| hosted.clone());
    call(&store, "after", &patch(&reached), &card(2.0))?;
    let queue = store.remote().envelope();
    let mut names = Vec::new();
    let mut at = None;
    while let Some(queued) = queue
        .after(
            at.as_ref()
                .map(|(seq, id): &(i64, String)| (*seq, id.as_str())),
        )
        .map_err(held)?
    {
        names.extend(queued.push.held.iter().map(|row| row.field.clone()));
        at = Some((queued.push.commit_seq, queued.push.mutation_id));
    }
    let (fields, _) = store
        .fields()
        .held(&[], |holds| {
            Ok(holds
                .places
                .values()
                .filter(|place| place.table == NOTES && place.name == CARD)
                .count())
        })
        .map_err(held)?;
    Ok((names, storage::reference(NOTES, &minted, CARD), fields))
}

pub(super) fn settled() -> bool {
    let dir = std::env::temp_dir()
        .join("device-harness")
        .join(format!("twin-settled-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    if let Err(error) = std::fs::create_dir_all(&dir) {
        println!("settled: threw {error}");
        return false;
    }
    let ran = named(&dir);
    std::fs::remove_dir_all(&dir).ok();
    let (names, minted, fields) = match ran {
        Ok(ran) => ran,
        Err(error) => {
            println!("settled: threw {error}");
            return false;
        }
    };
    let under = names.iter().filter(|name| **name == minted).count();
    let exact = names.len() == 2 && under == 2 && fields == 1;
    println!(
        "settled: {}: {} queued held records, {under} under the minted name; the store holds {fields} held field(s) of the row (expected 2, 2 and 1)",
        if exact { "ok" } else { "RED" },
        names.len()
    );
    exact
}
