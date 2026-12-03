//! `child <pack> <socket> [dir]`: the live `settled` check's `child minted` stage
//! (`packages/embedded/bench/settled.ts`) over the real kernel and driver and the bench
//! application's deployment in process (`heavy.rs`, `packages/embedded/bench/oracle/socket.ts`).
//! Offline, the device creates a parent, approves it and notes it by the id it minted, lists the
//! notes before and after an offline reopen, then is raised: its one call's note names the parent's
//! insert in its arguments alone, past the approval, and the run binds it to the row the parent's
//! record inserted (docs/spec/mutations/replay.yaml, Runs; docs/spec/storage/ids.md, Behind). Once
//! the device is idle, the deployment holds the parent approved and one note under its hosted id,
//! and the device settled no write refused.

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreEffect, CoreInput, Outcome, TickEvent};
use value::{Object, Value};

use super::device::Driven;
use super::heavy::Socket;

const RUN: &str = "r:child";
const N: f64 = 8.0;
/// The wakes past the reopened driver's reconnect backoff (docs/spec/sync/replication.yaml,
/// Terminal) until the deployment has answered everything.
const RECONNECTS: u32 = 4;

#[derive(Default)]
struct Child {
    before: usize,
    after: usize,
    status: String,
    notes: usize,
    refused: Vec<String>,
    failures: Vec<String>,
}

impl Child {
    fn pass(&self) -> bool {
        self.before == 1
            && self.after == 1
            && self.status == "approved"
            && self.notes == 1
            && self.refused.is_empty()
            && self.failures.is_empty()
    }
}

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

fn run_n() -> Value {
    object(&[
        ("run", Value::String(RUN.to_owned())),
        ("n", Value::Float64(N)),
    ])
}

/// The notes the device lists on `parent`.
fn listed(driven: &mut Driven, parent: &Value) -> Result<usize, String> {
    match driven.call(
        CallKind::Query,
        "settled:notes",
        &object(&[("parent", parent.clone())]),
    )? {
        Some(Value::Array(notes)) => Ok(notes.len()),
        other => Err(format!("settled:notes answered {other:?}")),
    }
}

/// What query `path` answers `args` over a connection of the deployment's own.
fn hosted(
    socket: &mut Socket,
    path: &str,
    args: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let frame = serde_json::json!({
        "type": "ModifyQuerySet",
        "baseVersion": 0,
        "newVersion": 1,
        "modifications": [{ "type": "Add", "queryId": 0, "udfPath": path, "args": [args] }],
    });
    let answered = socket.read(&frame.to_string())?;
    let transition: serde_json::Value = answered
        .first()
        .and_then(|text| serde_json::from_str(text).ok())
        .ok_or("the deployment answered no transition")?;
    Ok(transition["modifications"][0]["value"].clone())
}

fn heard(driven: &mut Driven, child: &mut Child) {
    for effect in driven.heard.take().into_iter().flatten() {
        match effect {
            CoreEffect::Tick { tick } => {
                for event in tick.events {
                    if let TickEvent::Settlement { settlement } = event
                        && settlement.outcome != Outcome::Applied
                    {
                        child.refused.push(format!(
                            "{} {}: {}",
                            settlement.function_name,
                            settlement.code.unwrap_or_default(),
                            settlement
                                .cause
                                .map_or_else(|| "no text".to_owned(), |cause| cause.message),
                        ));
                    }
                }
            }
            CoreEffect::Status { status } => {
                child
                    .failures
                    .extend(status.failure.map(|failure| failure.message));
            }
            _ => {}
        }
    }
}

fn child(pack: &str, program: &str, dir: &Path) -> Result<Child, String> {
    let mut driven = Driven::opened(pack, &dir.join("minted"), true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Child, String> {
        socket.answer(&mut driven)?;
        driven.heard = Some(Vec::new());
        driven.drive(vec![CoreInput::Network { online: false }])?;
        let parent = driven
            .call(CallKind::Mutation, "settled:create", &run_n())?
            .ok_or("settled:create did not settle")?;
        driven.call(CallKind::Mutation, "settled:approve", &run_n())?;
        driven.call(
            CallKind::Mutation,
            "settled:note",
            &object(&[
                ("parent", parent.clone()),
                ("body", Value::String("minted".to_owned())),
            ]),
        )?;
        let mut child = Child {
            before: listed(&mut driven, &parent)?,
            ..Child::default()
        };
        heard(&mut driven, &mut child);
        socket.drop_queued();
        driven.reopen()?;
        driven.heard = Some(Vec::new());
        driven.drive(vec![CoreInput::Network { online: false }])?;
        child.after = listed(&mut driven, &parent)?;
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        for _ in 0..RECONNECTS {
            driven.step += 60_000;
            driven.drive(Vec::new())?;
            socket.answer(&mut driven)?;
        }
        heard(&mut driven, &mut child);
        let parents = hosted(
            &mut socket,
            "settled:parents",
            &serde_json::json!({ "run": RUN }),
        )?;
        let row = parents
            .as_array()
            .and_then(|rows| rows.iter().find(|row| row["n"].as_f64() == Some(N)))
            .ok_or_else(|| format!("the deployment holds no parent {N}: {parents}"))?;
        row["status"]
            .as_str()
            .unwrap_or("")
            .clone_into(&mut child.status);
        let id = row["_id"].as_str().unwrap_or("").to_owned();
        let notes = hosted(
            &mut socket,
            "settled:notes",
            &serde_json::json!({ "parent": id }),
        )?;
        child.notes = notes.as_array().map_or(0, Vec::len);
        Ok(child)
    })();
    socket.close();
    drop(driven);
    ran
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale child <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/child"),
        std::path::PathBuf::from,
    );
    let pass = match child(pack, program, &dir) {
        Ok(child) => {
            println!(
                "child {}",
                serde_json::json!({
                    "before": child.before,
                    "after": child.after,
                    "status": child.status,
                    "notes": child.notes,
                    "refused": child.refused,
                    "failures": child.failures,
                })
            );
            child.pass()
        }
        Err(error) => {
            eprintln!("child: {error}");
            false
        }
    };
    std::fs::remove_dir_all(&dir).ok();
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "a parent created and approved offline and noted by the id the device minted, reopened offline, then raised: the note binds to the parent's hosted id, nothing refused",
            "red": if pass { Vec::<&str>::new() } else { vec!["minted"] },
            "pass": pass,
        })
    );
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
