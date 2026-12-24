//! `pushed <pack> <socket> [dir]`: what one keystroke's push costs the deployment, at the queue
//! depths a device returns with (1, 19 and 1,000), over the bench application's deployment in
//! process (`heavy.rs`, `packages/embedded/bench/oracle/socket.ts`). Two devices each hold a note
//! of their own on a hosted watch, go offline, type one keystroke into its plain text or its
//! collaborative text (`notes:edit`) and come back, their replica's first push measured apart, then
//! go offline again, type `depth` keystrokes and come back, their frames answered in turn as two
//! sockets' arrive. For each
//! `embedded:push` the socket counts the nested function calls it made, each a function
//! execution of its own on Convex, the documents it read and wrote, and the reads Convex's OCC
//! check would find written by the other device's pushes or the jobs committed beside it
//! (docs/spec/sync/status.yaml, Hosted).
//!
//! The owner's bar for a keystroke's confirmation is plain Convex's: about 20 ms on the
//! deployment, which in counts is one component call a push, documents read and written a push
//! at most the [`FLOOR`] each table's rule sets, a plain Convex patch of the note's (`raw:patch`)
//! reported beside it, and no conflict between two devices' pushes into disjoint rows or a push and a job.
//!
//! The push's own shape (owner rulings 12-10 and 12-11, LDG-2512; 1210-pushspeed §3.1): the
//! endpoint's own code makes one nested call, its one crossing into the component, `fields:push`,
//! which runs each record in a step of its own, a call of the application's run counted apart a
//! record with the bytes it carries and the documents it reads and writes
//! (docs/spec/fields/log.yaml, Hold). A component function's other nested calls are not the
//! push's. The component
//! causes no conflict plain Convex would not (owner ruling 12-11): none on its tables and none
//! from its reads of the application's; the push's own write of its row is exempt, for two
//! plain patches of one row conflict alike (principles.Convex). Each call's user and system time is the
//! deployment's alone (`convex logs`), not measured in process.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreEffect, CoreInput};
use value::{Object, Value};

use super::answered::{held, watched};
use super::device::Driven;
use super::heavy::Socket;

/// The queue depths a device returns with: one keystroke, the 19 of a short offline burst, and a
/// long offline session's 1,000.
const DEPTHS: [u64; 3] = [1, 19, 1_000];
/// The fields a keystroke types into: the note's plain text and its collaborative text.
const SHAPES: [(&str, bool); 2] = [("plain", true), ("text", false)];
/// What a table's floor counts: the push, or each record the push answers.
#[derive(Clone, Copy)]
enum Scale {
    Push,
    Record,
}
/// The most documents a warm push reads and writes of each table; none of any other.
const FLOOR: [(&str, u64, u64, Scale); 5] = [
    // docs/spec/principles.yaml, Convex; docs/spec/fields/log.yaml, Snapshot: a record's row read
    // once and handed to its step, then patched, a patch reading its row again as the handler's
    // own `get` then `patch` does on plain Convex (convex-backend `database/src/transaction.rs`,
    // `patch_inner` calls `get_inner`; `reads.rs`, `record_read_document` counts every read)
    ("notes", 2, 1, Scale::Record),
    // docs/spec/mutations/admission.yaml, Counter, Clock; docs/spec/fields/log.yaml, Snapshot: read
    // in the push's transaction, then patched, which reads it again as the note's does
    ("admissions", 2, 1, Scale::Push),
    // docs/spec/mutations/admission.yaml, Resend
    ("receipts", 0, 1, Scale::Push),
    // docs/spec/fields/log.yaml, Snapshot, Control; docs/spec/fields/merge.yaml, Versioned, Floor: read,
    // then patched, as the admission is
    ("chunkHeads", 2, 1, Scale::Push),
    // docs/spec/sync/reset.md, Pushed
    ("contracts", 1, 0, Scale::Push),
];
/// docs/spec/mutations/nested.yaml, Seated: a call that ends before its last record stepped that
/// record as one before the last, which stored its own seats, so the endpoint's patch of its
/// row's fold reads and writes the row once more.
const CUT: (u64, u64) = (1, 1);
/// docs/spec/sync/push.yaml, Durable: a push behind another waits on a fence asked while that one
/// is out, so where the host's sync thread returns each fence before the core's next settlement, a push names its
/// writer's answers through at most two records before its own.
const NAMED: i64 = 2;
/// The one component function a push calls.
const CROSSING: &str = "fields:push";
/// The push's own nested calls: its one crossing.
const OWN: u64 = 1;
/// docs/spec/fields/log.yaml, Hold, Snapshot
const CALLS: u64 = 5;
/// docs/spec/mutations/replay.yaml, Held
const ADMITTED_COLD: (u64, u64) = (0, 1);
/// docs/spec/runtime/limits/transactions.yaml, Replay
const ONCE: f64 = 1.0;
/// docs/spec/sync/peers.yaml, Indexed: the names a fold that takes a text's head from another
/// device reads, its own and the displaced one's a patch reads, and writes, the displaced one's.
const TAKEN: (u64, u64) = (2, 1);
/// docs/spec/sync/peers.yaml, Indexed: the name a hosted edit past its author's first reads.
const NAMED_HOST: (u64, u64) = (1, 0);
/// The turns two devices take in one text; each device's first gives it its index.
const TURNS: usize = 8;
/// A character the deployment's run of a `shout` writes as another (`notes:edit`).
const SHOUTED: &str = "\u{f0000}";
/// The hosted edits, and the corrected records, measured one after another; the first gives their
/// author its index.
const REPEATS: usize = 4;
/// The exchanges the two devices and the socket may trade before the gate calls the run unquiet.
const ROUNDS: usize = 100_000;

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

fn keystroke(id: &str, plain: bool) -> Value {
    object(&[
        ("id", Value::String(id.to_owned())),
        ("pos", Value::Float64(0.0)),
        ("remove", Value::Float64(0.0)),
        ("text", Value::String("z".to_owned())),
        ("plain", Value::Boolean(plain)),
    ])
}

/// One depth's pushes: their count, the most nested calls one made, the documents all of them
/// read and wrote, those that met a conflict and its reads by `table.index`, and the failures the
/// devices stated.
struct Pushed {
    shape: &'static str,
    depth: u64,
    pushes: u64,
    calls: u64,
    /// The most nested calls the endpoint's own code made in one push, and the most of them
    /// that crossed into the component.
    own: u64,
    crossings: u64,
    /// The crossings of every push by the component function called.
    crossed: BTreeMap<String, u64>,
    /// Whether every push crossed once, into [`CROSSING`].
    once: bool,
    /// Every push's steps of the application's run: calls, bytes, documents read and written.
    stepped: [u64; 4],
    /// Whether every push stepped the run once a record it answered.
    stepping: bool,
    read: u64,
    written: u64,
    tabled: BTreeMap<String, BTreeMap<String, u64>>,
    most: BTreeMap<String, (u64, u64)>,
    /// Whether every push kept to each table's [`FLOOR`].
    floored: bool,
    /// The most records a warm push's `acked` trailed the record it carried by.
    lag: u64,
    /// The fences the devices' sync threads returned while they pushed (docs/spec/storage/durability.md, Asked).
    fences: u64,
    /// The pushes behind another in their burst that named its answer, which settled after their
    /// fence began (docs/spec/sync/push.yaml, Durable).
    overnamed: u64,
    /// While the sync threads hold every fence: the pushes sent, the answers no admission row's slot
    /// or page holds above its `acked`, and the receipts paged (docs/spec/storage/durability.md, Sent;
    /// docs/spec/mutations/admission.yaml, Slot).
    held: (u64, u64, u64),
    cold: Cold,
    /// The records the pushes carried and those they answered.
    sent: u64,
    answered: u64,
    conflicted: u64,
    tables: Vec<String>,
    failures: Vec<String>,
    /// The documents a plain Convex patch of a note reads and writes.
    plain: (u64, u64),
}

struct Cold {
    pushes: u64,
    read: u64,
    written: u64,
    tabled: BTreeMap<String, BTreeMap<String, u64>>,
    admitted: (u64, u64),
}

fn count(push: &serde_json::Value, key: &str) -> u64 {
    push[key].as_u64().unwrap_or(0)
}

/// The calls a by-name count holds in all.
fn summed(by: &serde_json::Value) -> u64 {
    by.as_object()
        .into_iter()
        .flatten()
        .filter_map(|(_, calls)| calls.as_u64())
        .sum()
}

/// The nested calls a push's own code made: every call, less those a component function made of
/// its own and its records' steps, the application's runs of each record through its transport.
fn own(push: &serde_json::Value) -> u64 {
    let inner = summed(&push["components"]).saturating_sub(summed(&push["crossed"]));
    count(push, "calls")
        .saturating_sub(inner)
        .saturating_sub(count(&push["stepped"], "calls"))
}

/// The most nested calls a push's own code made, the most crossings one made, and every push's
/// crossings by the component function called.
fn called(pushes: &[serde_json::Value]) -> (u64, u64, BTreeMap<String, u64>, bool) {
    let mut crossed = BTreeMap::new();
    for push in pushes {
        for (name, calls) in push["crossed"].as_object().into_iter().flatten() {
            *crossed.entry(name.clone()).or_default() += calls.as_u64().unwrap_or(0);
        }
    }
    (
        pushes.iter().map(own).max().unwrap_or(0),
        pushes
            .iter()
            .map(|push| summed(&push["crossed"]))
            .max()
            .unwrap_or(0),
        crossed,
        pushes.iter().all(|push| {
            push["crossed"].as_object().is_some_and(|by| {
                by.len() == 1 && by.get(CROSSING).and_then(serde_json::Value::as_u64) == Some(1)
            })
        }),
    )
}

fn most(pushes: &[serde_json::Value]) -> BTreeMap<String, (u64, u64)> {
    let mut most: BTreeMap<String, (u64, u64)> = BTreeMap::new();
    for push in pushes {
        for (at, kind) in ["read", "written"].into_iter().enumerate() {
            for (table, documents) in push["tabled"][kind].as_object().into_iter().flatten() {
                let documents = documents.as_u64().unwrap_or(0);
                let held = most.entry(table.clone()).or_default();
                if at == 0 {
                    held.0 = held.0.max(documents);
                } else {
                    held.1 = held.1.max(documents);
                }
            }
        }
    }
    most
}

/// Whether every push read and wrote at most each table's [`FLOOR`], a record-scaled table's
/// times the records it answered, [`CUT`] more where it ended before its last record, and of the
/// text's dictionary at most `names`.
fn floored(pushes: &[serde_json::Value], names: (u64, u64)) -> bool {
    pushes.iter().all(|push| {
        let answered = count(push, "answered");
        let cut = u64::from(count(push, "sent") > answered);
        ["read", "written"]
            .into_iter()
            .enumerate()
            .all(|(at, kind)| {
                push["tabled"][kind]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .all(|(table, documents)| {
                        let (read, written, scale) = FLOOR
                            .iter()
                            .find(|(floored, _, _, _)| floored == table)
                            .map_or(
                                if table == "chunkNames" {
                                    (names.0, names.1, Scale::Push)
                                } else {
                                    (0, 0, Scale::Push)
                                },
                                |(_, read, written, scale)| (*read, *written, *scale),
                            );
                        let (floor, more) = if at == 0 {
                            (read, CUT.0)
                        } else {
                            (written, CUT.1)
                        };
                        let most = match scale {
                            Scale::Push => floor,
                            Scale::Record => floor * answered + more * cut,
                        };
                        documents.as_u64().unwrap_or(0) <= most
                    })
            })
    })
}

/// The most a push's record's counter passes the counter its `acked` names, past each replica's
/// first [`NAMED`] records, which no earlier answer can name.
fn lag(pushes: &[serde_json::Value]) -> u64 {
    pushes
        .iter()
        .filter_map(|push| {
            let counter = push["counter"].as_i64()?;
            let named = push["named"].as_i64().unwrap_or(-1);
            (counter >= NAMED).then(|| u64::try_from(counter - named).unwrap_or(0))
        })
        .max()
        .unwrap_or(0)
}

/// The pushes that name the record right before their own acknowledged, each replica's first in
/// the burst aside: a push behind another waits on a fence asked while that one is out.
fn overnamed(pushes: &[serde_json::Value]) -> u64 {
    let mut replicas = BTreeSet::new();
    pushes
        .iter()
        .filter(|push| !replicas.insert(push["replica"].as_str().unwrap_or_default()))
        .filter(|push| {
            let named = push["named"].as_i64().unwrap_or(-1);
            push["counter"]
                .as_i64()
                .is_some_and(|counter| named + 1 >= counter)
        })
        .count() as u64
}

/// docs/spec/mutations/admission.yaml, Slot: the answers above each writer's `acked`, through its
/// last ready, that neither its admission row's slot nor its pages hold, and the receipts paged.
fn replayable(socket: &mut Socket) -> Result<(u64, u64), String> {
    let pages = socket.rows("receipts")?;
    let (mut uncovered, mut spilled) = (0, 0);
    for row in socket.rows("admissions")? {
        let (Some(writer), Some(through)) = (row["writer"].as_str(), row["readyThrough"].as_i64())
        else {
            continue;
        };
        let acked = row["acked"].as_i64().unwrap_or(-1);
        let mut held: BTreeSet<i64> = row["slot"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|receipt| receipt["counter"].as_i64())
            .collect();
        for page in pages
            .iter()
            .filter(|page| page["writer"].as_str() == Some(writer))
        {
            for counter in page["entries"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|receipt| receipt["counter"].as_i64())
                .filter(|counter| *counter > acked)
            {
                spilled += 1;
                held.insert(counter);
            }
        }
        uncovered += u64::try_from(
            (acked + 1..=through)
                .filter(|counter| !held.contains(counter))
                .count(),
        )
        .unwrap_or(u64::MAX);
    }
    Ok((uncovered, spilled))
}

/// docs/spec/storage/durability.md, Sent: the devices type `depth` keystrokes more while their
/// sync threads hold every fence: the pushes sent, the answers unheld, and the receipts paged.
fn late(
    socket: &mut Socket,
    devices: &mut [(u32, Driven, String)],
    (depth, plain): (u64, bool),
) -> Result<(u64, u64, u64), String> {
    for (_, driven, _) in devices.iter() {
        driven.slow();
    }
    let (late, _) = typed(socket, devices, depth, &|id| keystroke(id, plain))?;
    let (uncovered, spilled) = replayable(socket)?;
    Ok((late.len() as u64, uncovered, spilled))
}

fn admitted(pushes: &[serde_json::Value]) -> (u64, u64) {
    let most = |kind: &str| {
        pushes
            .iter()
            .map(|push| push["tabled"][kind]["admissions"].as_u64().unwrap_or(0))
            .max()
            .unwrap_or(0)
    };
    (most("read"), most("written"))
}

fn tabled(pushes: &[serde_json::Value]) -> BTreeMap<String, BTreeMap<String, u64>> {
    let mut by: BTreeMap<String, BTreeMap<String, u64>> = BTreeMap::new();
    for push in pushes {
        for kind in ["read", "written"] {
            for (table, documents) in push["tabled"][kind].as_object().into_iter().flatten() {
                *by.entry(kind.to_owned())
                    .or_default()
                    .entry(table.clone())
                    .or_default() += documents.as_u64().unwrap_or(0);
            }
        }
    }
    by
}

/// The pushes that met a conflict, and every read they met one on, by kind and `table.index`.
fn tally(pushes: &[serde_json::Value]) -> (u64, Vec<String>) {
    let mut tables = std::collections::BTreeSet::new();
    let mut conflicted = 0;
    for push in pushes {
        let met: Vec<String> = ["push", "settle"]
            .iter()
            .flat_map(|kind| {
                push[*kind]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(move |read| read.as_str().map(|read| format!("{kind} {read}")))
            })
            .collect();
        conflicted += u64::from(!met.is_empty());
        tables.extend(met);
    }
    (conflicted, tables.into_iter().collect())
}

fn typed(
    socket: &mut Socket,
    devices: &mut [(u32, Driven, String)],
    keystrokes: u64,
    keystroke: &dyn Fn(&str) -> Value,
) -> Result<(Vec<serde_json::Value>, u64), String> {
    let fenced = |devices: &[(u32, Driven, String)]| -> u64 {
        devices.iter().map(|(_, driven, _)| driven.ran().1).sum()
    };
    let synced = fenced(devices);
    for (session, driven, id) in devices.iter_mut() {
        socket.seat(*session);
        for _ in 0..keystrokes {
            driven.call(CallKind::Mutation, "notes:edit", &keystroke(id))?;
        }
    }
    let before = socket.pushes()?.len();
    for (session, driven, _) in devices.iter_mut() {
        socket.seat(*session);
        driven.drive(vec![CoreInput::Network { online: true }])?;
    }
    for _ in 0..ROUNDS {
        let mut stepped = false;
        for (session, driven, _) in devices.iter_mut() {
            socket.seat(*session);
            stepped |= socket.step(driven)?;
        }
        if !stepped {
            return Ok((socket.pushes()?.split_off(before), fenced(devices) - synced));
        }
    }
    Err(format!("the devices never quieted in {ROUNDS} rounds"))
}

fn pushed(
    pack: &str,
    program: &str,
    dir: &Path,
    (shape, plain): (&'static str, bool),
    depth: u64,
) -> Result<Pushed, String> {
    let mut socket = Socket::open(program)?;
    let dir = dir.join(format!("{shape}-{depth}"));
    let patched = (|| -> Result<(u64, u64), String> {
        socket.seat(0);
        let created = socket.write("notes:create", &serde_json::json!({}))?;
        let id = created
            .as_str()
            .ok_or_else(|| format!("notes:create answered {created}"))?;
        socket.write("raw:patch", &serde_json::json!({ "id": id, "run": "z" }))?;
        socket
            .spent
            .ok_or_else(|| "the plain edit counted nothing".to_owned())
    })();
    let ran = (|| -> Result<Pushed, String> {
        let baseline = patched?;
        let mut devices = Vec::new();
        for session in 0..2u32 {
            socket.seat(session);
            let mut driven = Driven::apart(pack, &dir.join(session.to_string()))?;
            let id = held(&mut driven, &mut socket)?;
            driven.drive(vec![CoreInput::Network { online: false }])?;
            socket.answer(&mut driven)?;
            devices.push((session, driven, id));
        }
        let (cold, _) = typed(&mut socket, &mut devices, 1, &|id| keystroke(id, plain))?;
        for (session, driven, _) in &mut devices {
            socket.seat(*session);
            driven.drive(vec![CoreInput::Network { online: false }])?;
            socket.answer(driven)?;
            driven.heard = Some(Vec::new());
        }
        let (warm, fences) = typed(&mut socket, &mut devices, depth, &|id| keystroke(id, plain))?;
        let mut failures = Vec::new();
        for (session, driven, _) in &mut devices {
            socket.seat(*session);
            socket.answer(driven)?;
            let mut queued = None;
            for effect in driven.heard.take().into_iter().flatten() {
                if let CoreEffect::Status { status } = effect {
                    queued = Some(status.queued);
                    failures.extend(status.failure.map(|failure| failure.message));
                }
            }
            if queued != Some(false) {
                failures.push(format!("device {session} left pushes queued"));
            }
        }
        let pushes = warm.as_slice();
        let held = late(&mut socket, &mut devices, (depth, plain))?;
        let (conflicted, tables) = tally(pushes);
        let (own, crossings, crossed, once) = called(pushes);
        Ok(Pushed {
            shape,
            depth,
            pushes: u64::try_from(pushes.len()).unwrap_or(u64::MAX),
            calls: pushes
                .iter()
                .map(|push| count(push, "calls").saturating_sub(count(&push["stepped"], "calls")))
                .max()
                .unwrap_or(0),
            stepped: ["calls", "bytes", "read", "written"]
                .map(|key| pushes.iter().map(|push| count(&push["stepped"], key)).sum()),
            stepping: pushes
                .iter()
                .all(|push| count(&push["stepped"], "calls") == count(push, "answered")),
            own,
            crossings,
            crossed,
            once,
            read: pushes.iter().map(|push| count(push, "read")).sum(),
            written: pushes.iter().map(|push| count(push, "written")).sum(),
            tabled: tabled(pushes),
            most: most(pushes),
            floored: floored(pushes, (0, 0)),
            lag: lag(pushes),
            fences,
            overnamed: overnamed(pushes),
            held,
            cold: Cold {
                pushes: u64::try_from(cold.len()).unwrap_or(u64::MAX),
                read: cold.iter().map(|push| count(push, "read")).sum(),
                written: cold.iter().map(|push| count(push, "written")).sum(),
                tabled: tabled(&cold),
                admitted: admitted(&cold),
            },
            sent: pushes.iter().map(|push| count(push, "sent")).sum(),
            answered: pushes.iter().map(|push| count(push, "answered")).sum(),
            conflicted,
            tables,
            failures,
            plain: baseline,
        })
    })();
    socket.close();
    std::fs::remove_dir_all(&dir).ok();
    ran
}

const NAMES: [&str; 4] = [
    "two devices taking turns in one text read two dictionary names a push and write one, and every other table within its floor",
    "a hosted edit past its author's first reads one dictionary name and writes none",
    "a device's keystroke after a hosted edit reads and writes no dictionary name",
    "a record the deployment's run corrects reads at most one dictionary name and writes none past the first",
];

/// docs/spec/sync/peers.yaml, Indexed: two devices hold one note's text and take turns in it, then
/// another client edits it, one device types again, and the deployment's run writes other text than
/// the device's (`notes:edit`, `shout`).
fn named(pack: &str, program: &str, dir: &Path) -> Result<[bool; NAMES.len()], String> {
    let mut socket = Socket::open(program)?;
    let dir = dir.join("named");
    let ran = (|| -> Result<[bool; NAMES.len()], String> {
        let mut devices = Vec::new();
        for session in 0..2u32 {
            socket.seat(session);
            let mut driven = Driven::apart(pack, &dir.join(session.to_string()))?;
            let id = match devices.first() {
                None => held(&mut driven, &mut socket)?,
                Some((_, _, id)) => {
                    let id: &String = id;
                    socket.answer(&mut driven)?;
                    watched(&mut driven, &mut socket, id)?;
                    id.clone()
                }
            };
            devices.push((session, driven, id));
        }
        let stroke = |id: &str| keystroke(id, false);
        let mut turns = Vec::new();
        for turn in 0..TURNS {
            let taker = &mut devices[turn % 2..=turn % 2];
            turns.push(typed(&mut socket, taker, 1, &stroke)?.0);
        }
        let turns = turns.split_off(2).concat();
        let id = devices[0].2.clone();
        let mut hosted = Vec::new();
        for _ in 0..REPEATS {
            let edit = serde_json::json!({ "id": id, "pos": 0, "remove": 0, "text": "h" });
            let answered = socket.respond("notes:edit", &edit)?;
            if answered["success"] != true {
                return Err(format!("a hosted edit answered {answered}"));
            }
            hosted.push(serde_json::json!({ "tabled": answered["spent"]["tabled"] }));
        }
        let hosted = hosted.split_off(1);
        let last = &mut devices[(TURNS - 1) % 2..=(TURNS - 1) % 2];
        let after = typed(&mut socket, last, 1, &stroke)?.0;
        let run = serde_json::json!({ "id": id, "run": "named" });
        socket.write("notes:move", &run)?;
        socket.write("notes:flag", &serde_json::json!({ "run": "named" }))?;
        let mut corrected = Vec::new();
        for _ in 0..REPEATS {
            let shout = |id: &str| {
                let mut call = keystroke(id, false);
                if let Value::Object(call) = &mut call {
                    call.insert("mode", Value::String("shout".to_owned()));
                    call.insert("text", Value::String(SHOUTED.to_owned()));
                }
                call
            };
            corrected.push(typed(&mut socket, last, 1, &shout)?.0);
        }
        let corrected = corrected.split_off(1).concat();
        println!(
            "named {}",
            serde_json::json!({
                "turns": { "pushes": turns.len(), "all": tabled(&turns) },
                "hosted": { "runs": hosted.len(), "all": tabled(&hosted) },
                "after": { "pushes": after.len(), "all": tabled(&after) },
                "corrected": { "pushes": corrected.len(), "all": tabled(&corrected), "outcomes": corrected.iter().map(|push| push["outcomes"].clone()).collect::<Vec<_>>() },
            })
        );
        let within = |pushes: &[serde_json::Value], bound: (u64, u64)| {
            let (read, written) = most(pushes).get("chunkNames").copied().unwrap_or_default();
            !pushes.is_empty() && read <= bound.0 && written <= bound.1
        };
        Ok([
            turns.len() == TURNS - 2 && floored(&turns, TAKEN),
            within(&hosted, NAMED_HOST),
            within(&after, (0, 0)),
            within(&corrected, NAMED_HOST)
                && corrected
                    .iter()
                    .all(|push| push["outcomes"].get("rejected").is_none()),
        ])
    })();
    socket.close();
    std::fs::remove_dir_all(&dir).ok();
    ran
}

fn per(count: u64, of: u64) -> f64 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "counts of a bench run, far below 2^52"
    )]
    let ratio = count as f64 / of.max(1) as f64;
    ratio
}

const GATES: [&str; 13] = [
    "a keystroke push makes one component call, fields:push, at depths 1, 19 and 1000",
    "a keystroke push's own code makes one nested call, fields:push, at depths 1, 19 and 1000",
    "a warm push reads and writes at most each table's floor at depths 1, 19 and 1000: notes 2 and 1 a record answered, and 1 and 1 more where the call ends before its last record, admissions 2 and 1, receipts 0 and 1, chunkHeads 2 and 1, contracts 1 and 0, any other table none",
    "a held warm push makes at most five nested calls besides its records' steps, its one view among them, at depths 1, 19 and 1000",
    "two devices' pushes into disjoint rows meet no write conflict with each other or a job at depths 1, 19 and 1000",
    "every keystroke of both devices settles at depths 1, 19 and 1000",
    "a replica's first push writes its admission row once, an insert, and reads none of it",
    "a replica's first push reads at most a warm push's documents and writes at most theirs and its ancestry row",
    "a push steps the application's run once a record it answers, at depths 1, 19 and 1000",
    "a warm push names its writer's answers acknowledged through at most two records before its own where the sync thread returns each fence before the next settlement, at depths 1, 19 and 1000",
    "a push behind another in its burst names acknowledged no answer settled after its fence began, at depths 1, 19 and 1000",
    "no push leaves while the sync thread holds every fence, at depths 1, 19 and 1000",
    "every answer its writer has not acknowledged stays in its admission row's slot, none paged, at depths 1, 19 and 1000",
];

fn judged(pushed: &Pushed, warm: &Pushed) -> [bool; GATES.len()] {
    let cold_read = per(pushed.cold.read, pushed.cold.pushes);
    let cold_written = per(pushed.cold.written, pushed.cold.pushes);
    let (warm_read, warm_written) = (per(warm.read, warm.pushes), per(warm.written, warm.pushes));
    let inserted =
        pushed.cold.admitted.0 <= ADMITTED_COLD.0 && pushed.cold.admitted.1 <= ADMITTED_COLD.1;
    let once = cold_read <= warm_read && cold_written <= warm_written + ONCE;
    let keystrokes = 2 * pushed.depth;
    let (plain_read, plain_written) = pushed.plain;
    let read = per(pushed.read, keystrokes);
    let written = per(pushed.written, keystrokes);
    let calls = pushed.once;
    let nested = pushed.own <= OWN;
    let viewed = pushed.calls <= CALLS;
    let documents = pushed.floored;
    let conflicts = pushed.conflicted == 0;
    let settled = pushed.failures.is_empty();
    println!(
        "pushed {}",
        serde_json::json!({
            "shape": pushed.shape,
            "depth": pushed.depth,
            "keystrokes": keystrokes,
            "pushes": pushed.pushes,
            "records sent a push": (per(pushed.sent, pushed.pushes) * 10.0).round() / 10.0,
            "records answered a push": (per(pushed.answered, pushed.pushes) * 10.0).round() / 10.0,
            "most calls a push": pushed.calls,
            "most own calls a push": pushed.own,
            "most crossings a push": pushed.crossings,
            "steps a record": {
                "calls": (per(pushed.stepped[0], pushed.answered) * 10.0).round() / 10.0,
                "bytes": (per(pushed.stepped[1], pushed.answered) * 10.0).round() / 10.0,
                "read": (per(pushed.stepped[2], pushed.answered) * 10.0).round() / 10.0,
                "written": (per(pushed.stepped[3], pushed.answered) * 10.0).round() / 10.0,
            },
            "crossings by name a push": pushed.crossed.iter().map(|(name, calls)| (name.clone(), (per(*calls, pushed.pushes) * 10.0).round() / 10.0)).collect::<BTreeMap<_, _>>(),
            "read a keystroke": (read * 10.0).round() / 10.0,
            "written a keystroke": (written * 10.0).round() / 10.0,
            "read a push": (per(pushed.read, pushed.pushes) * 10.0).round() / 10.0,
            "by table all pushes": &pushed.tabled,
            "most a push by table": pushed.most.iter().map(|(table, (read, written))| (table.clone(), serde_json::json!({ "read": read, "written": written }))).collect::<BTreeMap<_, _>>(),
            "cold": {
                "pushes": pushed.cold.pushes,
                "read a push": (cold_read * 10.0).round() / 10.0,
                "written a push": (cold_written * 10.0).round() / 10.0,
                "admission row a push at most": { "read": pushed.cold.admitted.0, "written": pushed.cold.admitted.1 },
                "by table all pushes": &pushed.cold.tabled,
            },
            "plain": { "read": plain_read, "written": plain_written },
            "most records acked trailed": pushed.lag,
            "fences a push": (per(pushed.fences, pushed.pushes) * 100.0).round() / 100.0,
            "pushes naming past their fence": pushed.overnamed,
            "held fences": { "pushes": pushed.held.0, "answers unheld": pushed.held.1, "receipts paged": pushed.held.2 },
            "conflicted pushes": pushed.conflicted,
            "conflicts": pushed.tables,
            "failures": pushed.failures.iter().take(3).collect::<Vec<_>>(),
        })
    );
    [
        calls,
        nested,
        documents,
        viewed,
        conflicts,
        settled,
        inserted,
        once,
        pushed.stepping,
        pushed.lag <= u64::try_from(NAMED).unwrap_or(0),
        pushed.overnamed == 0,
        pushed.held.0 == 0,
        pushed.held.1 == 0 && pushed.held.2 == 0,
    ]
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale pushed <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/pushed"),
        std::path::PathBuf::from,
    );
    let mut measured = Vec::new();
    for shape in SHAPES {
        for depth in DEPTHS {
            match pushed(pack, program, &dir, shape, depth) {
                Ok(pushed) => measured.push(pushed),
                Err(error) => {
                    eprintln!("pushed {} {depth}: {error}", shape.0);
                    return ExitCode::FAILURE;
                }
            }
        }
    }
    let names = match named(pack, program, &dir) {
        Ok(names) => names,
        Err(error) => {
            eprintln!("pushed names: {error}");
            return ExitCode::FAILURE;
        }
    };
    std::fs::remove_dir_all(&dir).ok();
    let mut passed = [true; GATES.len()];
    for pushed in &measured {
        let warm = measured
            .iter()
            .find(|each| each.shape == pushed.shape && each.depth == 1)
            .unwrap_or(pushed);
        for (pass, judged) in passed.iter_mut().zip(judged(pushed, warm)) {
            *pass &= judged;
        }
    }
    for (gate, pass) in GATES.iter().zip(passed).chain(NAMES.iter().zip(names)) {
        println!("gate {}", serde_json::json!({ "gate": gate, "pass": pass }));
    }
    if passed.iter().chain(&names).all(|pass| *pass) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
