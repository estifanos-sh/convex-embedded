//! `read`: a record whose run read more rows of a table holding held fields than Convex's 8,192
//! items an array (docs/spec/fields/log.yaml, Reads; docs/spec/sync/push.yaml, Sent), at `n` and
//! `10n` rows: the rows its call names it read, the most items any array of the call holds, which
//! Convex fails the call untyped past, and the bytes of its `q` a row.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use remote::{Command, Input};
use serde_json::Value as Json;
use storage::{EmbeddedStore, RunEffects, RunFinish, RunPush, RunRoom, RunStart, RunWrite};
use value::{Limits, Object, Value};

use super::driver::{entered, prepare, report, store};
use crate::fixture::device::schema;

/// What one call counted.
struct Sent {
    named: usize,
    most: usize,
    bytes: usize,
}

/// One record inserting a row whose run read `rows` rows of `notes`.
fn queued(store: &EmbeddedStore, rows: usize) -> Result<(), storage::StorageError> {
    let run = store.run();
    run.start(RunStart {
        device: false,
        args: Some(Value::Object(Object::new())),
        call: None,
        push: Some(RunPush {
            mutation_id: "read".to_owned(),
            function: "notes:add".to_owned(),
            id_paths: Vec::new(),
            schema_hash: "0".repeat(64),
            module_graph_hash: "0".repeat(64),
            handed: storage::Handed::Unnamed,
            declared: Vec::new(),
            parked: false,
        }),
    })?;
    let mut row = Object::new();
    row.insert("body", Value::String("x".to_owned()));
    run.write(
        &RunWrite::Insert {
            table: "notes".to_owned(),
            id: crate::fixture::minted("notes", 0),
            root: true,
        },
        RunRoom {
            read: usize::MAX,
            written: usize::MAX,
            audience: None,
        },
        &Value::Object(row).encode(),
    )?;
    let ids: BTreeSet<Arc<str>> = (1..=rows)
        .map(|at| Arc::from(crate::fixture::minted("notes", at)))
        .collect();
    run.finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects {
            read: BTreeMap::from([("notes".to_owned(), ids)]),
            ..RunEffects::default()
        },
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

/// The rows `q` names: a packed string's ids, or an array of lists' items past each table.
fn named(q: &Json) -> usize {
    match q {
        Json::String(text) => text
            .split(';')
            .map(|run| run.split(',').count().saturating_sub(1))
            .sum(),
        Json::Array(tables) => tables
            .iter()
            .map(|table| {
                table
                    .as_array()
                    .map_or(0, |ids| ids.len().saturating_sub(1))
            })
            .sum(),
        _ => 0,
    }
}

fn sent(dir: &Path, rows: usize) -> Result<Sent, String> {
    let (store, entropy) = store(dir, &format!("read-{rows}"))?;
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
    let q = &request["records"][0]["q"];
    Ok(Sent {
        named: named(q),
        most: most(request),
        bytes: q.to_string().len(),
    })
}

pub fn run(dir: &Path) -> Result<bool, String> {
    let n = Limits::ARRAY_ITEMS + 1;
    let (small, large) = (sent(dir, n)?, sent(dir, 10 * n)?);
    let count = |value: usize| i64::try_from(value).unwrap_or(i64::MAX);
    let mut held = report(
        "push: a record reading more rows than an array holds",
        "rows its call names read",
        n,
        count(small.named),
        count(large.named),
        "one a row",
        small.named == n && large.named == 10 * n,
    );
    held &= report(
        "push: a record reading more rows than an array holds",
        "most items of an array of its call",
        n,
        count(small.most),
        count(large.most),
        "Convex's 8,192 items an array",
        small.most <= Limits::ARRAY_ITEMS && large.most <= Limits::ARRAY_ITEMS,
    );
    held &= report(
        "push: a record reading more rows than an array holds",
        "bytes of its reads",
        n,
        count(small.bytes),
        count(large.bytes),
        "linear",
        large.bytes <= 11 * small.bytes,
    );
    Ok(held)
}
