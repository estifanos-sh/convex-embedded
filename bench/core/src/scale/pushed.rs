//! `pushed <pack> <socket> [dir]`: what one keystroke's push costs the deployment, at the queue
//! depths a device returns with (1, 19 and 1,000), over the bench application's deployment in
//! process (`heavy.rs`, `packages/embedded/bench/oracle/socket.ts`). Two devices each hold a note
//! of their own on a hosted watch, go offline, type `depth` keystrokes into its plain text or its
//! collaborative text (`notes:edit`), and come back, their frames answered in turn as two sockets'
//! arrive. For each
//! `embedded:push` the socket counts the nested function calls it made, each a function
//! execution of its own on Convex, the documents it read and wrote, and the reads Convex's OCC
//! check would find written by the other device's pushes or the jobs committed beside it
//! (docs/spec/sync/status.yaml, Hosted).
//!
//! The owner's bar for a keystroke's confirmation is plain Convex's: about 20 ms on the
//! deployment, which in counts is one component call a push, documents read and written a
//! keystroke within 1.6 times a plain Convex patch of the note's (`raw:patch`) plus the [`DESIGN`]
//! documents a record's own log needs, and no conflict between two devices' pushes into disjoint rows or a push and a job.
//!
//! The push's own shape (owner rulings 12-10 and 12-11, LDG-2512; 1210-pushspeed §3.1): the
//! nested calls the endpoint's own code makes are at most three, a stale read of its rows, its
//! run in a nested mutation and one crossing into the component, `fields:push`, which is every
//! crossing it makes. A component function's own nested calls are not the push's. The component
//! causes no conflict plain Convex would not (owner ruling 12-11): none on its tables and none
//! from its reads of the application's; the push's own write of its row is exempt, for two
//! plain patches of one row conflict alike (principles.Convex). Each call's user and system time is the
//! deployment's alone (`convex logs`), not measured in process.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreEffect, CoreInput};
use value::{Object, Value};

use super::answered::held;
use super::device::Driven;
use super::heavy::Socket;

/// The queue depths a device returns with: one keystroke, the 19 of a short offline burst, and a
/// long offline session's 1,000.
const DEPTHS: [u64; 3] = [1, 19, 1_000];
/// The fields a keystroke types into: the note's plain text and its collaborative text.
const SHAPES: [(&str, bool); 2] = [("plain", true), ("text", false)];
/// The documents a record's own bookkeeping may add to a plain mutation's: its receipt and its
/// field's log entry.
const DESIGN: f64 = 2.0;
/// The one component function a push calls.
const CROSSING: &str = "fields:push";
/// The push's own nested calls: its stale read, its run and its one crossing.
const OWN: u64 = 3;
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
    read: u64,
    written: u64,
    /// The records the pushes carried and those they answered.
    sent: u64,
    answered: u64,
    conflicted: u64,
    tables: Vec<String>,
    failures: Vec<String>,
    /// The documents a plain Convex patch of a note reads and writes.
    plain: (u64, u64),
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
/// its own.
fn own(push: &serde_json::Value) -> u64 {
    let inner = summed(&push["components"]).saturating_sub(summed(&push["crossed"]));
    count(push, "calls").saturating_sub(inner)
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
        for (session, driven, id) in &mut devices {
            socket.seat(*session);
            for _ in 0..depth {
                driven.call(CallKind::Mutation, "notes:edit", &keystroke(id, plain))?;
            }
            driven.heard = Some(Vec::new());
        }
        let before = socket.pushes()?.len();
        for (session, driven, _) in &mut devices {
            socket.seat(*session);
            driven.drive(vec![CoreInput::Network { online: true }])?;
        }
        let mut quiet = false;
        for _ in 0..ROUNDS {
            let mut stepped = false;
            for (session, driven, _) in &mut devices {
                socket.seat(*session);
                stepped |= socket.step(driven)?;
            }
            if !stepped {
                quiet = true;
                break;
            }
        }
        if !quiet {
            return Err(format!("the devices never quieted in {ROUNDS} rounds"));
        }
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
        let pushes = socket.pushes()?;
        let pushes = pushes.get(before..).unwrap_or_default();
        let (conflicted, tables) = tally(pushes);
        let (own, crossings, crossed, once) = called(pushes);
        Ok(Pushed {
            shape,
            depth,
            pushes: u64::try_from(pushes.len()).unwrap_or(u64::MAX),
            calls: pushes
                .iter()
                .map(|push| count(push, "calls"))
                .max()
                .unwrap_or(0),
            own,
            crossings,
            crossed,
            once,
            read: pushes.iter().map(|push| count(push, "read")).sum(),
            written: pushes.iter().map(|push| count(push, "written")).sum(),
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

fn per(count: u64, of: u64) -> f64 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "counts of a bench run, far below 2^52"
    )]
    let ratio = count as f64 / of.max(1) as f64;
    ratio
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
    std::fs::remove_dir_all(&dir).ok();
    let mut calls = true;
    let mut nested = true;
    let mut documents = true;
    let mut conflicts = true;
    let mut settled = true;
    for pushed in &measured {
        let keystrokes = 2 * pushed.depth;
        let (plain_read, plain_written) = pushed.plain;
        let read = per(pushed.read, keystrokes);
        let written = per(pushed.written, keystrokes);
        #[expect(clippy::cast_precision_loss, reason = "one plain mutation's documents")]
        let (read_bar, written_bar) = (
            1.6 * plain_read as f64 + DESIGN,
            1.6 * plain_written as f64 + DESIGN,
        );
        calls &= pushed.once;
        nested &= pushed.own <= OWN;
        documents &= read <= read_bar && written <= written_bar;
        conflicts &= pushed.conflicted == 0;
        settled &= pushed.failures.is_empty();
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
                "crossings by name a push": pushed.crossed.iter().map(|(name, calls)| (name.clone(), (per(*calls, pushed.pushes) * 10.0).round() / 10.0)).collect::<BTreeMap<_, _>>(),
                "read a keystroke": (read * 10.0).round() / 10.0,
                "written a keystroke": (written * 10.0).round() / 10.0,
                "read a push": (per(pushed.read, pushed.pushes) * 10.0).round() / 10.0,
                "plain": { "read": plain_read, "written": plain_written },
                "bar": { "read": read_bar, "written": written_bar },
                "conflicted pushes": pushed.conflicted,
                "conflicts": pushed.tables,
                "failures": pushed.failures.iter().take(3).collect::<Vec<_>>(),
            })
        );
    }
    for (gate, pass) in [
        (
            "a keystroke push makes one component call, fields:push, at depths 1, 19 and 1000",
            calls,
        ),
        (
            "a keystroke push's own code makes at most three nested calls, a stale read, its run and fields:push, at depths 1, 19 and 1000",
            nested,
        ),
        (
            "a keystroke reads and writes within 1.6x a plain Convex patch's documents and its record's own at depths 1, 19 and 1000",
            documents,
        ),
        (
            "two devices' pushes into disjoint rows meet no write conflict with each other or a job at depths 1, 19 and 1000",
            conflicts,
        ),
        (
            "every keystroke of both devices settles at depths 1, 19 and 1000",
            settled,
        ),
    ] {
        println!("gate {}", serde_json::json!({ "gate": gate, "pass": pass }));
    }
    if calls && nested && documents && conflicts && settled {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
