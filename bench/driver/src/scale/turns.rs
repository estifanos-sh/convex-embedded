//! The held fields' share of a driver turn, each count at `n` and `10n`: an idle turn while `n`
//! fields are held and their reads open (docs/spec/sync/pages.yaml, Held), the turn that opens
//! the reads of `n` one-field rows, the push answer and the transition that answer one of them,
//! the answer of one row's follow of `n` fields (docs/spec/sync/driver.yaml, Follow), and the
//! push that carries `n` records of one field (docs/spec/sync/push.yaml, Untyped), and a page
//! past a held field's chunk answer (`behind.rs`). The held bookkeeping's visits
//! (`remote::HELD_VISITED`) grow with what moved, never with what is held.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use remote::{Effect, Input};
use storage::held::Field;
use storage::{
    EmbeddedStore, MergeFieldDef, MergeFieldKind, RunEffects, RunFinish, RunPush, RunRoom,
    RunStart, RunWrite, Value,
};
use value::Object;

use super::driver::{
    identity_read, linked, prepare, report, requested, response, store, timestamp,
};
use crate::HEAP;
use crate::fixture::device::schema;

fn count(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn visited() -> u64 {
    remote::HELD_VISITED.load(Ordering::Relaxed)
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
        // docs/spec/fields/feeds.yaml, Reasked: each row's capability, as a page answering it
        // hands it, so its held field's read is asked rather than waiting ungranted.
        let grants: Vec<_> = (0..notes)
            .map(|note| {
                (
                    "notes".to_owned(),
                    crate::fixture::minted("notes", note),
                    "body".to_owned(),
                    "cap".to_owned(),
                    0,
                )
            })
            .collect();
        store.fields().grant_all(&grants)?;
        Ok::<_, storage::StorageError>(())
    })()
    .map_err(|error| error.to_string())
}

/// What an idle turn allocates, reads and visits, once the reads of `n` held fields are open and
/// a turn has passed since.
fn idle(dir: &Path, n: usize) -> Result<(u64, u64, u64), String> {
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
    let visits = visited();
    let (usage, ()) = HEAP.measure(|| ping(&mut driver));
    let visits = visited() - visits;
    let operations = store.maintenance().counters().operations - before;
    driver.effects();
    Ok((usage.blocks, operations, visits))
}

/// What the held bookkeeping visits in the turns that open the reads of `n` one-field rows.
fn opened(dir: &Path, n: usize) -> Result<u64, String> {
    let (store, mut entropy) = store(dir, &format!("opened-{n}"))?;
    written(&store, n, 1)?;
    let visits = visited();
    let (driver, _, _) = linked(store, value::Entropy::new(entropy.read()))?;
    let visits = visited() - visits;
    if driver.reads() != n + 1 {
        return Err(format!(
            "{n} held fields hold {} reads open",
            driver.reads()
        ));
    }
    Ok(visits)
}

/// Answers the push among `flight` `none`, each record's inserts filed under a hosted id
/// (docs/spec/sync/push.yaml, Answered): every effect since `flight` began.
fn pushed_none(
    driver: &mut remote::RemoteDriver,
    socket: u32,
    mut sent: Vec<Effect>,
) -> Result<Vec<Effect>, String> {
    let request = requested(&sent).ok_or("the driver sent no push")?;
    let mut answers = Vec::new();
    let mut hosted = 900_000;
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
    Ok(sent)
}

/// What a turn allocates when one of `n` held fields, each with its records answered and not
/// yet folded, has its chunks answered. Each answer files its record's insert under a hosted id
/// and leaves its row as sent (docs/spec/sync/push.yaml, Answered), so every row stands and no
/// fallen field is counted again in the turn (docs/spec/fields/sequencer.yaml, Lag); the chunks
/// read answered is the last one added, the field's read under the hosted id its settle refiled
/// it to.
fn answering(dir: &Path, n: usize) -> Result<(u64, u64, u64), String> {
    let (store, mut entropy) = store(dir, &format!("answering-{n}"))?;
    written(&store, n, 1)?;
    let (mut driver, socket, flight) = linked(store, value::Entropy::new(entropy.read()))?;
    let (_, identity) = identity_read(&flight).ok_or("the session read no identity")?;
    let mut chunks = None;
    let mut markers = None;
    let mut version = 0;
    let pushed = visited();
    let sent = pushed_none(&mut driver, socket, flight)?;
    let pushed = visited() - pushed;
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
    let visits = visited();
    let (usage, ()) = HEAP.measure(|| {
        driver.input(
            value::Time::ZERO,
            Input::Frame {
                socket,
                text: &text,
            },
        );
    });
    let visits = visited() - visits;
    driver.effects();
    if driver.transitions() != before + 1 {
        return Err(format!("{n} held fields: the answer moved no transition"));
    }
    Ok((usage.blocks, pushed, visits))
}

/// One row of `fields` held texts, each written by its insert and typed into once, the row's
/// capability handed.
fn wide(store: &EmbeddedStore, fields: usize) -> Result<(), String> {
    (|| {
        let mut schema = schema();
        if let Some(table) = schema.tables.first_mut() {
            let mut def = (**table).clone();
            def.merge_fields = (0..fields)
                .map(|at| MergeFieldDef {
                    field: format!("body{at}"),
                    kind: MergeFieldKind::Text,
                    optional: false,
                    validator: None,
                    shape: None,
                    member: None,
                })
                .collect();
            *table = Arc::new(def);
        }
        prepare(store, &schema)?;
        let id = crate::fixture::minted("notes", 0);
        for typed in 0..2 {
            store.run().start(RunStart {
                device: false,
                args: Some(Value::Object(Object::new())),
                call: None,
                push: Some(RunPush {
                    mutation_id: format!("wide-{typed}"),
                    function: "notes:put".to_owned(),
                    id_paths: Vec::new(),
                    schema_hash: "0".repeat(64),
                    module_graph_hash: "0".repeat(64),
                    handed: None,
                    declared: Vec::new(),
                }),
            })?;
            let mut row = Object::new();
            for at in 0..fields {
                row.insert(
                    format!("body{at}"),
                    Value::String(format!("text {at} {typed}")),
                );
            }
            let write = if typed == 0 {
                RunWrite::Insert {
                    table: "notes".to_owned(),
                    id: id.clone(),
                    root: true,
                }
            } else {
                RunWrite::Patch {
                    table: "notes".to_owned(),
                    id: id.clone(),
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
        let grants: Vec<_> = (0..fields)
            .map(|at| {
                (
                    "notes".to_owned(),
                    id.clone(),
                    format!("body{at}"),
                    "cap".to_owned(),
                    0,
                )
            })
            .collect();
        store.fields().grant_all(&grants)
    })()
    .map_err(|error| error.to_string())
}

/// What one answer of a row's follow of `fields` held texts allocates and visits, and the
/// queries the driver added to ask it (docs/spec/sync/driver.yaml, Follow).
fn followed(dir: &Path, fields: usize) -> Result<(u64, u64, u64), String> {
    let (store, mut entropy) = store(dir, &format!("followed-{fields}"))?;
    wide(&store, fields)?;
    let linked = linked(store, value::Entropy::new(entropy.read()));
    let (mut driver, socket, flight) = linked?;
    let (_, identity) = identity_read(&flight).ok_or("the session read no identity")?;
    let asked = flight.len();
    let (usage, flight) = HEAP.measure(|| pushed_none(&mut driver, socket, flight));
    let flight = flight?;
    let mut version = 0;
    let mut follows = Vec::new();
    let mut markers = None;
    for (at, effect) in flight.iter().enumerate() {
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
                Some("follow") if at >= asked => follows.extend(change["queryId"].as_u64()),
                Some("markers") if markers.is_none() => markers = change["queryId"].as_u64(),
                _ => {}
            }
        }
    }
    let query = *follows.last().ok_or_else(|| {
        format!(
            "no follow was opened: {} reads, {:?}",
            driver.reads(),
            flight
                .iter()
                .filter_map(|effect| match effect {
                    Effect::Send { frame, .. } => Some(frame.chars().take(300).collect::<String>()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        )
    })?;
    let answer = vec![r#"{"kind":"unstarted","row":{"digest":"0"}}"#; fields].join(",");
    let mut updates = vec![format!(
        r#"{{"type":"QueryUpdated","queryId":{query},"value":{{"follow":[{answer}]}},"logLines":[]}}"#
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
    let visits = visited();
    driver.input(
        value::Time::ZERO,
        Input::Frame {
            socket,
            text: &text,
        },
    );
    let visits = visited() - visits;
    driver.effects();
    if driver.transitions() != before + 1 {
        return Err(format!(
            "{fields} held fields: the follow answer moved no transition"
        ));
    }
    Ok((usage.allocated, visits, follows.len() as u64))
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

/// The held bookkeeping's rows: what opening, answering and following held fields visits and
/// allocates, at `n` and `10n` (a follow at 10 and 100 fields).
fn visits(dir: &Path, n: usize) -> Result<bool, String> {
    let mut held = true;
    let (small, large) = (opened(dir, n)?, opened(dir, 10 * n)?);
    held &= report(
        "held: opening one-field rows",
        "held visits",
        n,
        count(small),
        count(large),
        "<= 20x",
        large <= 20 * small.max(1),
    );
    let ((small, small_pushed, small_visits), (large, large_pushed, large_visits)) =
        (answering(dir, n)?, answering(dir, 10 * n)?);
    held &= report(
        "held: a turn that answers one field",
        "allocations",
        n,
        count(small),
        count(large),
        "<= 2x",
        large <= 2 * small.max(1),
    );
    held &= report(
        "held: a turn that answers one field",
        "held visits",
        n,
        count(small_visits),
        count(large_visits),
        "<= 2x",
        large_visits <= 2 * small_visits.max(1),
    );
    held &= report(
        "held: a push answer beside held fields",
        "held visits",
        n,
        count(small_pushed),
        count(large_pushed),
        "<= 2x",
        large_pushed <= 2 * small_pushed.max(1),
    );
    let f = 10;
    let ((small, small_visits, small_follows), (large, large_visits, large_follows)) =
        (followed(dir, f)?, followed(dir, 10 * f)?);
    held &= report(
        "held: opening one row's follow of its fields",
        "bytes allocated",
        f,
        count(small),
        count(large),
        "<= 20x",
        large <= 20 * small.max(1),
    );
    held &= report(
        "held: a follow answer of one row's fields",
        "held visits",
        f,
        count(small_visits),
        count(large_visits),
        "<= 20x",
        large_visits <= 20 * small_visits.max(1),
    );
    held &= report(
        "held: one row's follow of its fields",
        "follow queries",
        f,
        count(small_follows),
        count(large_follows),
        "1",
        small_follows == 1 && large_follows == 1,
    );
    Ok(held)
}

pub fn run(dir: &Path) -> Result<bool, String> {
    let mut held = true;
    let n = 100;
    let ((small, small_ops, small_visits), (large, large_ops, large_visits)) =
        (idle(dir, n)?, idle(dir, 10 * n)?);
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
    held &= report(
        "held: an idle turn",
        "held visits",
        n,
        count(small_visits),
        count(large_visits),
        "<= 2x",
        large_visits <= 2 * small_visits.max(1),
    );
    held &= visits(dir, n)?;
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
