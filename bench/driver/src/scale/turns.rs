//! The held fields' share of a driver turn, each count at `n` and `10n`: an idle turn while `n`
//! fields are held and their reads open (docs/spec/sync/pages.yaml, Held), and the push that
//! carries `n` records of one field (docs/spec/sync/push.yaml, Untyped), and a page past a held
//! field's chunk answer (`behind.rs`).

use std::path::Path;
use std::sync::Arc;

use remote::{Effect, Input};
use storage::held::Field;
use storage::{EmbeddedStore, RunEffects, RunFinish, RunPush, RunRoom, RunStart, RunWrite, Value};
use value::Object;

use super::driver::{
    identity_read, linked, prepare, report, requested, response, store, timestamp,
};
use crate::HEAP;
use crate::fixture::device::schema;

fn count(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// `notes` rows each inserted and then typed into `typed` times, every write its own mutation:
/// one held field a row, each with `typed` records.
fn written(store: &EmbeddedStore, notes: usize, typed: usize) -> Result<(), String> {
    (|| {
        prepare(store, &schema())?;
        for note in 0..notes {
            for at in 0..=typed {
                store.run().start(RunStart {
                    device: false,
                    args: Some(Value::Object(Object::new())),
                    call: None,
                    push: Some(RunPush {
                        mutation_id: format!("m{note}-{at}"),
                        function: "notes:put".to_owned(),
                        id_paths: Vec::new(),
                        schema_hash: "0".repeat(64),
                        module_graph_hash: "0".repeat(64),
                        handed: None,
                        declared: Vec::new(),
                    }),
                })?;
                let mut row = Object::new();
                row.insert("body", Value::String(format!("typed {at}")));
                let id = crate::fixture::minted("notes", note);
                let write = if at == 0 {
                    RunWrite::Insert {
                        table: "notes".to_owned(),
                        id,
                        root: true,
                    }
                } else {
                    RunWrite::Patch {
                        table: "notes".to_owned(),
                        id,
                        unset: Vec::new(),
                        time: None,
                        root: true,
                    }
                };
                store.run().write(
                    &write,
                    RunRoom {
                        read: usize::MAX,
                        written: usize::MAX,
                    },
                    &Value::Object(row).encode(),
                )?;
                store.run().finish(RunFinish::Returned {
                    result: None,
                    commit_ts: false,
                    effects: RunEffects::default(),
                    changes: false,
                })?;
            }
        }
        Ok::<_, storage::StorageError>(())
    })()
    .map_err(|error| error.to_string())
}

/// What an idle turn allocates and reads, once the reads of `n` held fields are open and a turn
/// has passed since.
fn idle(dir: &Path, n: usize) -> Result<(u64, u64), String> {
    let (store, mut entropy) = store(dir, &format!("idle-{n}"))?;
    written(&store, n, 1)?;
    let (mut driver, socket, _) = linked(Arc::clone(&store), value::Entropy::new(entropy.read()))?;
    let ping = |driver: &mut remote::RemoteDriver| {
        driver.input(
            value::Time::ZERO,
            Input::Frame {
                socket,
                text: r#"{"type":"Ping"}"#,
            },
        );
    };
    ping(&mut driver);
    driver.effects();
    if driver.reads() != n + 1 {
        return Err(format!(
            "{n} held fields hold {} reads open",
            driver.reads()
        ));
    }
    let before = store.maintenance().counters().operations;
    let (usage, ()) = HEAP.measure(|| ping(&mut driver));
    let operations = store.maintenance().counters().operations - before;
    driver.effects();
    Ok((usage.blocks, operations))
}

/// What a turn allocates when one of `n` held fields, each with its records answered and not
/// yet folded, has its chunks answered. Each answer files its record's insert under a hosted id
/// and leaves its row as sent (docs/spec/sync/push.yaml, Answered), so every row stands and no
/// fallen field is counted again in the turn (docs/spec/fields/sequencer.yaml, Lag); the chunks
/// read answered is the last one added, the field's read under the hosted id its settle refiled
/// it to.
fn answering(dir: &Path, n: usize) -> Result<u64, String> {
    let (store, mut entropy) = store(dir, &format!("answering-{n}"))?;
    written(&store, n, 1)?;
    let (mut driver, socket, flight) = linked(store, value::Entropy::new(entropy.read()))?;
    let request = requested(&flight).ok_or("the driver sent no push")?;
    let (_, identity) = identity_read(&flight).ok_or("the session read no identity")?;
    let mut answers = Vec::new();
    let mut chunks = None;
    let mut markers = None;
    let mut version = 0;
    let mut hosted = 900_000;
    let mut sent = flight;
    for effect in &sent {
        let Effect::Send { frame, .. } = effect else {
            continue;
        };
        let frame: serde_json::Value =
            serde_json::from_str(frame).map_err(|error| error.to_string())?;
        for record in frame["args"][0]["request"]["records"]
            .as_array()
            .into_iter()
            .flatten()
        {
            let counter = record["c"].as_i64().unwrap_or(0);
            let inserts = record["i"]
                .as_str()
                .into_iter()
                .flat_map(|ids| ids.split(','))
                .map(|_| {
                    hosted += 1;
                    format!(r#""{}""#, super::store::convex_id(hosted))
                })
                .collect::<Vec<_>>()
                .join(",");
            answers.push(format!(
                r#"{{"outcome":"none","readyThrough":{counter},"same":[[0,1]],"effects":{{"inserts":[[{inserts}]],"schedules":[],"uploads":[],"revisions":[]}}}}"#
            ));
        }
    }
    driver.input(
        value::Time::ZERO,
        Input::Frame {
            socket,
            text: &response(request, &answers.join(",")),
        },
    );
    sent.extend(driver.effects());
    for effect in &sent {
        let Effect::Send { frame, .. } = effect else {
            continue;
        };
        let frame: serde_json::Value =
            serde_json::from_str(frame).map_err(|error| error.to_string())?;
        if frame["type"] != "ModifyQuerySet" {
            continue;
        }
        version = version.max(frame["newVersion"].as_u64().unwrap_or(0));
        for change in frame["modifications"].as_array().into_iter().flatten() {
            if change["type"] != "Add" {
                continue;
            }
            match change["args"][0]["request"]["kind"].as_str() {
                Some("follow") => chunks = change["queryId"].as_u64(),
                Some("markers") if markers.is_none() => markers = change["queryId"].as_u64(),
                _ => {}
            }
        }
    }
    let query = chunks.ok_or("no chunks read was opened")?;
    // docs/spec/sync/reclaim.yaml, Ahead: the chunk answer is judged by the writer's markers read
    // as it stands at the transition carrying it, and Convex answers every query the set added at
    // that one transition, so the markers read is answered beside it.
    let mut updates = vec![format!(
        r#"{{"type":"QueryUpdated","queryId":{query},"value":{{"follow":[{{"kind":"unstarted","row":{{"digest":"0"}}}}]}},"logLines":[]}}"#
    )];
    updates.extend(markers.map(|query| {
        format!(
            r#"{{"type":"QueryUpdated","queryId":{query},"value":{{"markers":[]}},"logLines":[]}}"#
        )
    }));
    let text = format!(
        r#"{{"type":"Transition","startVersion":{{"querySet":{identity},"identity":0,"ts":"{}"}},"endVersion":{{"querySet":{version},"identity":0,"ts":"{}"}},"modifications":[{}]}}"#,
        timestamp(1),
        timestamp(2),
        updates.join(","),
    );
    let before = driver.transitions();
    let (usage, ()) = HEAP.measure(|| {
        driver.input(
            value::Time::ZERO,
            Input::Frame {
                socket,
                text: &text,
            },
        );
    });
    driver.effects();
    if driver.transitions() != before + 1 {
        return Err(format!("{n} held fields: the answer moved no transition"));
    }
    Ok(usage.blocks)
}

/// `n` typed records of one field, and the connecting turn's push, which carries its first record
/// and one for each context the push's room holds past it (docs/spec/sync/push.yaml, Carried).
fn burst(dir: &Path, n: usize) -> Result<u64, String> {
    let (store, mut entropy) = store(dir, &format!("burst-{n}"))?;
    written(&store, 1, n)?;
    let (driver, _, flight) = linked(store, value::Entropy::new(entropy.read()))?;
    let carried: usize = flight
        .iter()
        .filter_map(|effect| {
            let Effect::Send { frame, .. } = effect else {
                return None;
            };
            let frame: serde_json::Value = serde_json::from_str(frame).ok()?;
            Some(frame["args"][0]["request"]["records"].as_array()?.len())
        })
        .sum();
    let bound = 1 + value::Limits::PUSH_CONTEXTS - value::Limits::SETTLE_CONTEXTS;
    if carried != (n + 1).min(bound) {
        return Err(format!("a push carried {carried} of {} records", n + 1));
    }
    Ok(driver.walked())
}

/// A landing on `name`: a record of another writer with no op, so the landing keeps its place.
fn landed(store: &EmbeddedStore, name: &str) -> Result<(), String> {
    let name = name.to_owned();
    store
        .fields()
        .held(std::slice::from_ref(&name), |holds| {
            if let Some(Field::Text(chars)) = holds.fields.get_mut(&name) {
                let router = chars.view.router.clone();
                chars.apply(&[(1, None, &[])], Vec::new(), router, None)?;
            }
            Ok(())
        })
        .map(drop)
        .map_err(|error| error.to_string())
}

/// What one of two held fields keeps for a client behind the floor once the floor passed its
/// landings, while `turns` turns each land the other field and move the floor.
fn trailing(dir: &Path, turns: usize) -> Result<usize, String> {
    let (store, _) = store(dir, &format!("trailing-{turns}"))?;
    written(&store, 2, 1)?;
    let fail = |error: storage::StorageError| error.to_string();
    let (names, _) = store
        .fields()
        .held(&[], |holds| {
            Ok(holds.fields.keys().cloned().collect::<Vec<_>>())
        })
        .map_err(fail)?;
    let [quiet, busy] = names.as_slice() else {
        return Err(format!("{} held fields, not 2", names.len()));
    };
    let kept = |store: &EmbeddedStore| -> Result<usize, String> {
        let (kept, _) = store
            .fields()
            .held(&[], |holds| {
                Ok(holds.fields.get(quiet).map_or_default(Field::trailing))
            })
            .map_err(fail)?;
        Ok(kept)
    };
    let start = store.fields().landed().map_err(fail)?;
    store.fields().floor(Some(start)).map_err(fail)?;
    for _ in 0..5 {
        landed(&store, quiet)?;
    }
    let behind = kept(&store)?;
    if behind == 0 {
        return Err("a client behind the floor kept no landing of 5".to_owned());
    }
    for _ in 0..turns {
        landed(&store, busy)?;
        let at = store.fields().landed().map_err(fail)?;
        store.fields().floor(Some(at)).map_err(fail)?;
    }
    kept(&store)
}

/// The spans a landing hands `Chars::apply` to delete `n` consecutive cells of one run.
fn cuts(n: usize) -> u64 {
    let run: sequence::chunk::key::Run = std::rc::Rc::from(Vec::new());
    let cells = (0..n).map(|at| {
        (
            std::rc::Rc::clone(&run),
            i64::try_from(at).unwrap_or(i64::MAX),
        )
    });
    remote::held::cut(cells).len() as u64
}

pub fn run(dir: &Path) -> Result<bool, String> {
    let mut held = true;
    let n = 100;
    let ((small, small_ops), (large, large_ops)) = (idle(dir, n)?, idle(dir, 10 * n)?);
    held &= report(
        "held: an idle turn",
        "allocations",
        n,
        count(small),
        count(large),
        "<= 2x",
        large <= 2 * small.max(1),
    );
    held &= report(
        "held: an idle turn",
        "engine operations",
        n,
        count(small_ops),
        count(large_ops),
        "<= 2x",
        large_ops <= 2 * small_ops.max(1),
    );
    let (small, large) = (answering(dir, n)?, answering(dir, 10 * n)?);
    held &= report(
        "held: a turn that answers one field",
        "allocations",
        n,
        count(small),
        count(large),
        "<= 2x",
        large <= 2 * small.max(1),
    );
    let (small, large) = (burst(dir, n)?, burst(dir, 10 * n)?);
    held &= report(
        "held: a burst of one field's records",
        "records read",
        n,
        count(small),
        count(large),
        "<= 20x",
        large <= 20 * small.max(1),
    );
    let (small, large) = (trailing(dir, 1_000)?, trailing(dir, 10_000)?);
    held &= report(
        "held: a field the floor passed, untouched",
        "landings kept",
        1_000,
        count(small as u64),
        count(large as u64),
        "0",
        small == 0 && large == 0,
    );
    let (small, large) = (cuts(1_000), cuts(10_000));
    held &= report(
        "held: a landed range delete",
        "spans",
        1_000,
        count(small),
        count(large),
        "<= 2x",
        large <= 2 * small.max(1),
    );
    held &= super::behind::run(dir)?;
    Ok(held)
}
