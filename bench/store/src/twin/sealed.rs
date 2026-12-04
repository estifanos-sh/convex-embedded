//! `bench-store twin sealed`: a retired writer sealed while a field still holds its row
//! (docs/spec/sync/reclaim.yaml, Fresh, Sealed, Owners), hand built where the drawn histories
//! cannot reach it: they hold their fields in `storage::held`, and the row a writer's answered
//! record leaves deferred until its landing is a field log's.
//!
//! A device inserts a row whose rich field its record logs, arms and loses power with the record
//! queued, and opens under a fresh writer, the first one retired. The record's push is answered,
//! which drains the retired writer and leaves its row deferred, owed and unlanded. The fresh
//! writer's call names the retired one sealed and its answer lands; then the field's feed lands the
//! row. Counted at each step: the replica the field's follow names `own` by, whether the retired
//! writer is still named sealed, and whether the store keeps it. A seal that drops the writer while
//! its row is owed leaves the follow naming no replica, and the deployment no index of it.

use std::path::Path;
use std::sync::Arc;

use storage::{
    Cursor, EmbeddedStore, Fed, MergeFieldDef, MergeFieldKind, RemoteSettlementOutcome,
    RemoteSettlementWrite, RunEffects, RunFinish, RunPush, RunRoom, RunStart, RunWrite,
    SettledRows, StoreSchema, TableDef, TablePlacement, Tail, TailRow,
};
use value::{Hex, Object, Value};

use super::Out;
use super::deployment::held;

const NOTES: &str = "notes";
const BODY: &str = "body";
const MUTATION: &str = "sealed-insert";

fn schema() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![Arc::new(TableDef {
            name: NOTES.to_owned(),
            placement: TablePlacement::Replicated,
            columns: Vec::new(),
            merge_fields: vec![MergeFieldDef {
                field: BODY.to_owned(),
                kind: MergeFieldKind::Rich,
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

fn opened(db: &str, opens: u8) -> Out<EmbeddedStore> {
    let now = value::Time::decode(1.0, 1.7e12).unwrap_or(value::Time::ZERO);
    let store = EmbeddedStore::open(db, "", "identity", [opens; 32], bench_trace::KEY, now)
        .map_err(held)?;
    store.migration().prepare(&schema()).map_err(held)?;
    Ok(store)
}

/// The row's insert, its rich field written, as a queued push: its commit sequence.
fn inserted(store: &EmbeddedStore, id: &str) -> Out<i64> {
    store
        .run()
        .start(RunStart {
            device: false,
            args: Some(Value::Object(Object::new())),
            call: None,
            push: Some(RunPush {
                mutation_id: MUTATION.to_owned(),
                function: "notes:put".to_owned(),
                id_paths: Vec::new(),
                schema_hash: "0".repeat(64),
                module_graph_hash: "0".repeat(64),
                handed: None,
                declared: Vec::new(),
            }),
        })
        .map_err(held)?;
    let mut row = Object::new();
    row.insert(
        BODY,
        Value::Object(Object::from([
            ("text".to_owned(), Value::String("sealed".to_owned())),
            ("marks".to_owned(), Value::Array(Vec::new())),
        ])),
    );
    store
        .run()
        .write(
            &RunWrite::Insert {
                table: NOTES.to_owned(),
                id: id.to_owned(),
                root: true,
            },
            RunRoom {
                read: usize::MAX,
                written: usize::MAX,
            },
            &Value::Object(row).encode(),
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

/// What one run counted.
struct Counted {
    own: [Option<String>; 3],
    named: [usize; 2],
    fed: Fed,
    left: bool,
}

/// The row inserted and its record queued, the store armed and its power lost: the writer it
/// retires, the record's commit sequence, and the field row as the deployment's feed names it.
fn cut(db: &str, id: &str) -> Out<([u8; 16], i64, Vec<u8>)> {
    let store = opened(db, 0)?;
    let retired = store.replica().id().map_err(held)?;
    let seq = inserted(&store, id)?;
    let row = store
        .remote()
        .envelope()
        .after(None)
        .map_err(held)?
        .and_then(|queued| queued.push.fields.into_iter().next())
        .ok_or("the insert queued no field row")?
        .row;
    let row = sequence::fold::Row::decode(&row)
        .map_err(|_| "the queued field row decodes as no row".to_owned())?;
    let row = sequence::fold::Bases::default().spell(&row);
    store.replica().arm().map_err(held)?;
    drop(store);
    Ok((retired, seq, row))
}

fn run(dir: &Path) -> Out<(String, Counted)> {
    let db = dir.join("sealed.db").to_string_lossy().into_owned();
    let place = (
        NOTES.to_owned(),
        bench_trace::fixture::minted(NOTES, 0),
        BODY.to_owned(),
    );
    let (retired, seq, row) = cut(&db, &place.1)?;
    let store = opened(&db, 1)?;
    if store.replica().id().map_err(held)? == retired {
        return Err("the open after the cut drew no fresh writer".to_owned());
    }
    store
        .remote()
        .settlement()
        .write(&RemoteSettlementWrite {
            mutation_id: MUTATION.to_owned(),
            expected_commit_seq: seq,
            now_ms: 1,
            outcome: RemoteSettlementOutcome::Applied {
                ids: Vec::new(),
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
    if store
        .remote()
        .envelope()
        .after(None)
        .map_err(held)?
        .is_some()
    {
        return Err("the retired writer's record is still queued".to_owned());
    }
    let named = |store: &EmbeddedStore| -> Out<usize> {
        Ok(store
            .replica()
            .retired()
            .map_err(held)?
            .iter()
            .filter(|(id, _)| *id == retired)
            .count())
    };
    let before = named(&store)?;
    let owed = store.fields().own(&place).map_err(held)?;
    store.replica().sealed(&[retired]).map_err(held)?;
    let sealed = store.fields().own(&place).map_err(held)?;
    let after = named(&store)?;
    let (fed, _, _) = store
        .fields()
        .feed(
            &place,
            &Tail {
                rows: vec![TailRow {
                    row,
                    refused: false,
                }],
                prefix: 1,
                cursor: Some(Cursor { ts: 1, seq: 1 }),
                more: false,
            },
            None,
        )
        .map_err(held)?;
    let landed = store.fields().own(&place).map_err(held)?;
    store.close().map_err(held)?;
    let store = opened(&db, 2)?;
    store.replica().id().map_err(held)?;
    let left = store.fields().pending(&place).map_err(held)?;
    store.close().map_err(held)?;
    Ok((
        Hex::encode(&retired),
        Counted {
            own: [owed, sealed, landed],
            named: [before, after],
            fed,
            left,
        },
    ))
}

/// `twin sealed`: the follow names the retired writer's replica while its row is owed, before and
/// after the seal; the seal names it no more; the landing ends what is owed.
pub(super) fn sealed() -> bool {
    let dir = std::env::temp_dir()
        .join("device-harness")
        .join(format!("twin-sealed-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    if let Err(error) = std::fs::create_dir_all(&dir) {
        println!("sealed: threw {error}");
        return false;
    }
    let ran = run(&dir);
    std::fs::remove_dir_all(&dir).ok();
    let (retired, counted) = match ran {
        Ok(ran) => ran,
        Err(error) => {
            println!("sealed: threw {error}");
            return false;
        }
    };
    let shown = |own: &Option<String>| match own {
        Some(own) if *own == retired => "the retired writer's".to_owned(),
        Some(own) => format!("another ({own})"),
        None => "none".to_owned(),
    };
    let [owed, sealed, landed] = &counted.own;
    let [before, after] = counted.named;
    let lost = usize::from(owed.is_some() && sealed.is_none());
    let exact = owed.as_deref() == Some(retired.as_str())
        && sealed.as_deref() == Some(retired.as_str())
        && landed.is_none()
        && before == 1
        && after == 0
        && matches!(counted.fed, Fed::Applied { .. })
        && !counted.left;
    println!(
        "sealed: own owed {}, after the seal {}, after the landing {}; named sealed {before} before, {after} after; feed {}; pending after reopen {}; owed rows that lost their own {lost}: {}",
        shown(owed),
        shown(sealed),
        shown(landed),
        match counted.fed {
            Fed::Applied { .. } => "applied",
            Fed::Wait(_) => "waiting",
            Fed::Unseeded => "unseeded",
        },
        counted.left,
        if exact {
            "exact"
        } else {
            "MISNAMED: a sealed writer's owed row lost the replica its follow names"
        },
    );
    exact
}
