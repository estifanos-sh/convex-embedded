//! `mismatched <pack> <socket> [dir]`: an application's error whose data spells the deployment's own
//! `EMBEDDED_PROTOCOL_MISMATCH`, thrown by a plain query and mutation and by a replicated query and
//! forwarded mutation, over the bench application's deployment in process as `paired.rs` plays it.
//! It is the application's (docs/spec/errors/codes.yaml, Forged): its caller hears it as thrown, and
//! Bob's device reads its identity no further time, sends no `reset`, keeps its writer and delivers
//! the write it held unsent and one made after, each once.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreInput};
use value::Value;

use super::belated::{epoch, holding, requests};
use super::object;
use super::parked::{booted, drive, text};

const RUN: &str = "mismatched";
/// A run only Alice wrote, so Bob's device holds no row of it and hears the deployment's answer.
const ELSEWHERE: &str = "mismatched-elsewhere";

/// The message of the application's error.
const OWN: &str = "the application's own";

/// How the application throws: the gate's words for it, its call and the function's name.
const THROWN: [(&str, CallKind, &str); 4] = [
    ("a plain query", CallKind::Query, "raw:queried"),
    ("a plain mutation", CallKind::Mutation, "raw:mutated"),
    ("a replicated query", CallKind::Query, "reads:thrown"),
    ("a forwarded mutation", CallKind::Mutation, "reads:strayed"),
];

/// The contracts the forged refusal expects: the device's own, and one no build speaks.
const EXPECTED: [(&str, &str); 2] = [
    ("this build's contract", storage::CURRENT_WIRE_CONTRACT_ID),
    ("another contract", "sha256:none"),
];

/// Row `n` of `run`.
fn row(run: &str, n: f64) -> Value {
    object(&[
        ("run", text(run)),
        ("n", Value::Float64(n)),
        ("body", text("written")),
    ])
}

/// The writer of the push that carried row `n`, of the requests `sent`.
fn writer(sent: &[serde_json::Value], n: f64) -> Option<String> {
    sent.iter()
        .find(|request| request["record"]["a"]["n"] == n)
        .and_then(|request| request["replicaId"].as_str())
        .map(str::to_owned)
}

/// The identity reads `frame` subscribes.
fn identities(frame: &str) -> usize {
    let Ok(frame) = serde_json::from_str::<serde_json::Value>(frame) else {
        return 0;
    };
    frame["modifications"].as_array().map_or(0, |modified| {
        modified
            .iter()
            .filter(|each| each["type"] == "Add")
            .filter(|each| each["args"][0]["request"]["kind"] == "identity")
            .count()
    })
}

/// What the device got wrong of one thrown error.
fn thrown(
    pack: &str,
    program: &str,
    dir: &Path,
    ((_, kind, name), expected): ((&str, CallKind, &str), &str),
) -> Result<Vec<String>, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| {
        let stray = serde_json::json!({ "run": RUN, "body": "stray" });
        world.socket.write("reads:stray", &stray)?;
        let strays = world.socket.rows("strays")?;
        let id = strays.first().and_then(|row| row["_id"].as_str());
        let id = id.ok_or("the deployment holds no stray row")?.to_owned();
        let alone = row(ELSEWHERE, 0.0);
        world.call(0, CallKind::Mutation, "reads:insert", &alone)?;
        world.socket.heard = Some(Vec::new());
        world.call(1, CallKind::Mutation, "reads:insert", &row(RUN, 0.0))?;
        let first = writer(&requests(&mut world), 0.0).ok_or("no push carried row 0")?;
        let before = epoch(&mut world)?;
        world.network(1, false)?;
        drive(
            &mut world,
            CallKind::Mutation,
            "reads:insert",
            &row(RUN, 1.0),
        )?;
        world.settle()?;
        if holding(&mut world, "reads", "run", RUN)? != 1 {
            return Err("the write made out of reach landed".to_owned());
        }
        let data = object(&[
            ("code", text("EMBEDDED_PROTOCOL_MISMATCH")),
            ("expected", Value::Array(vec![text(expected)])),
            ("message", text(OWN)),
        ]);
        let mut args = vec![("data", data.clone())];
        match name {
            "reads:thrown" => args.push(("run", text(ELSEWHERE))),
            "reads:strayed" => args.extend([
                ("run", text(RUN)),
                ("n", Value::Float64(9.0)),
                ("id", text(&id)),
            ]),
            _ => {}
        }
        requests(&mut world);
        let bob = world.peer_mut(1)?;
        bob.online = true;
        bob.driven
            .drive(vec![CoreInput::Network { online: true }])?;
        let call = drive(&mut world, kind, name, &object(&args))?;
        world.settle()?;
        let mut wrong = Vec::new();
        match world.peer_mut(1)?.driven.settled(call) {
            Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => {
                // docs/spec/errors/codes.yaml, Forged
                let ran = name == "reads:thrown" && failure.message.contains(OWN);
                if failure.data.as_ref() != Some(&data) && !(ran && failure.code.is_none()) {
                    wrong.push(format!("its caller heard {failure:?}"));
                }
            }
            Some(_) => wrong.push("its caller heard a value".to_owned()),
            None => wrong.push("its caller heard nothing".to_owned()),
        }
        drive(
            &mut world,
            CallKind::Mutation,
            "reads:insert",
            &row(RUN, 2.0),
        )?;
        world.settle()?;
        let heard = world.socket.heard.iter().flatten();
        let read = heard.map(|frame| identities(frame)).sum::<usize>();
        if read != 1 {
            wrong.push(format!(
                "the device read its identity {read} times, not once as it reconnected"
            ));
        }
        let sent = requests(&mut world);
        let resets = sent.iter().filter(|sent| sent["kind"] == "reset").count();
        if resets > 0 {
            wrong.push(format!("the device sent {resets} resets"));
        }
        for (n, what) in [(1.0, "held unsent"), (2.0, "made after")] {
            let landed = world
                .socket
                .rows("reads")?
                .iter()
                .filter(|row| row["run"] == RUN && row["n"] == n)
                .count();
            if landed != 1 {
                wrong.push(format!("the write {what} landed {landed} times"));
            }
            let by = writer(&sent, n);
            if by.is_some() && by.as_ref() != Some(&first) {
                wrong.push(format!("the write {what} went by another writer, {by:?}"));
            }
        }
        if epoch(&mut world)? != before {
            wrong.push("the deployment's state was reset".to_owned());
        }
        Ok(wrong)
    })();
    world.socket.close();
    ran
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale mismatched <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness").join(RUN),
        PathBuf::from,
    );
    let mut passed = true;
    for how in THROWN {
        for (names, expected) in EXPECTED {
            let wrong = thrown(pack, program, &dir, (how, expected))
                .unwrap_or_else(|error| vec![format!("the row failed: {error}")]);
            std::fs::remove_dir_all(&dir).ok();
            for wrong in &wrong {
                eprintln!("mismatched: {}, {names}: {wrong}", how.0);
            }
            passed &= bench_trace::exact(
                "",
                &format!(
                    "{} throwing EMBEDDED_PROTOCOL_MISMATCH naming {names} is heard as thrown, its device reading no identity for it, sending no reset and landing its unsent write and the next once",
                    how.0
                ),
                "checks",
                wrong.len() as u64,
                0,
            );
        }
    }
    if passed {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
