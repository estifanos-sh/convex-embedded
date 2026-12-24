//! `written`: a record inserting more rows than Convex's 8,192 items an array
//! (docs/spec/sync/push.yaml, Sent), at `n` rows and at Convex's 16,000 documents a transaction
//! writes: the inserts its call names, the most items any array of the call holds, which Convex
//! fails the call untyped past, and the bytes of its record.

use std::path::Path;

use remote::{Command, Input};
use serde_json::Value as Json;
use storage::{EmbeddedStore, RunFinish, RunPush, RunRoom, RunStart, RunWrite};
use value::{Limits, Object, Value};

use super::driver::{entered, prepare, report, store};
use crate::fixture::device::schema;

/// What one call counted.
struct Sent {
    inserts: usize,
    most: usize,
    bytes: usize,
}

/// One record inserting `rows` rows of `notes`.
fn queued(store: &EmbeddedStore, rows: usize) -> Result<(), storage::StorageError> {
    let run = store.run();
    run.start(RunStart {
        device: false,
        args: Some(Value::Object(Object::new())),
        call: None,
        push: Some(RunPush {
            mutation_id: "written".to_owned(),
            function: "notes:add".to_owned(),
            id_paths: Vec::new(),
            schema_hash: "0".repeat(64),
            module_graph_hash: "0".repeat(64),
            handed: storage::Handed::Unnamed,
            declared: Vec::new(),
            parked: false,
        }),
    })?;
    for at in 0..rows {
        let mut row = Object::new();
        row.insert("body", Value::String("x".to_owned()));
        run.write(
            &RunWrite::Insert {
                table: "notes".to_owned(),
                id: crate::fixture::minted("notes", at),
                root: true,
            },
            RunRoom {
                read: usize::MAX,
                written: usize::MAX,
                audience: None,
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

/// The most items an array of `json` holds, at any depth.
fn most(json: &Json) -> usize {
    match json {
        Json::Array(items) => items.iter().map(most).fold(items.len(), usize::max),
        Json::Object(fields) => fields.values().map(most).max().unwrap_or(0),
        _ => 0,
    }
}

fn sent(dir: &Path, rows: usize) -> Result<Sent, String> {
    let (store, entropy) = store(dir, &format!("written-{rows}"))?;
    prepare(&store, &schema()).map_err(|error| error.to_string())?;
    let mut deployment = entered(store, entropy, 1)?;
    deployment.drain()?;
    queued(&deployment.store, rows).map_err(|error| error.to_string())?;
    deployment.input(Input::Call {
        call: 3,
        command: Command::Pull {
            local_progress: true,
        },
    });
    deployment.drain()?;
    let request = deployment
        .requests
        .last()
        .ok_or("the record's push went out in no call")?;
    let record = &request["records"][0];
    Ok(Sent {
        inserts: record["i"].as_str().map_or(0, |ids| ids.split(',').count()),
        most: most(request),
        bytes: record.to_string().len(),
    })
}

pub fn run(dir: &Path) -> Result<bool, String> {
    let n = Limits::ARRAY_ITEMS + 1;
    let large = Limits::DOCUMENTS_WRITTEN;
    let (small, big) = (sent(dir, n)?, sent(dir, large)?);
    let count = |value: usize| i64::try_from(value).unwrap_or(i64::MAX);
    let what = "push: a record inserting more rows than an array holds";
    let mut held = report(
        what,
        "rows its call names inserted",
        n,
        count(small.inserts),
        count(big.inserts),
        "one a row",
        small.inserts == n && big.inserts == large,
    );
    held &= report(
        what,
        "most items of an array of its call",
        n,
        count(small.most),
        count(big.most),
        "Convex's 8,192 items an array",
        small.most <= Limits::ARRAY_ITEMS && big.most <= Limits::ARRAY_ITEMS,
    );
    held &= report(
        what,
        "bytes of its record",
        n,
        count(small.bytes),
        count(big.bytes),
        "linear",
        big.bytes * n <= 2 * small.bytes * large,
    );
    Ok(held)
}
