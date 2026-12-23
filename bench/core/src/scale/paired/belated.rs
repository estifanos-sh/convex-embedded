//! `belated <pack> <socket> [dir]`: a forward the network delivers late, over the bench
//! application's deployment in process as `paired.rs` plays it. Bob's device forwards
//! `reads:strayed`, a call only the deployment decides (docs/spec/mutations/online.yaml,
//! Deployment), which inserts a row each time it runs, and hears its answer. The frame it sent then
//! reaches the deployment again on a connection of his that died since, as a frame in flight when
//! its socket dies may, its device having resent it on the next: before anything else, once his
//! later pushes acknowledged the answer and its receipt retired, and each of the two across a reset
//! of the component. A mutation id runs once, before or after its receipt retires
//! (docs/spec/storage/outbox.md, Twice), and a reset keeps what the deployment ran
//! (docs/spec/sync/reset.md, Kept), so the row stands once. And a store that opens under a fresh
//! writer names the one before it sealed only once no call waits under its name
//! (docs/spec/sync/reclaim.yaml, Sealed).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::CallKind;
use value::Value;

use super::parked::{booted, drive, text};
use super::{World, object, token};

const RUN: &str = "belated";
const LATER: &str = "belated-later";
const STRAYED: &str = "reads:strayed";
const CLAIM: &str = "reads:claim";
const SEALS: &str =
    "calls that seal a writer sent before a forwarded call that waits under its name";
const WAITED: &str = "runs of a forwarded call whose writer was sealed while it waited";

/// What the deployment did between the forward's answer and its late frame.
struct Case {
    name: &'static str,
    gate: &'static str,
    /// Bob's later pushes acknowledged the answer, so its receipt retired.
    retired: bool,
    reset: bool,
}

const CASES: [Case; 4] = [
    Case {
        name: "kept",
        gate: "runs of a forwarded call whose frame arrives again",
        retired: false,
        reset: false,
    },
    Case {
        name: "retired",
        gate: "runs of a forwarded call whose frame arrives again once its receipt retired",
        retired: true,
        reset: false,
    },
    Case {
        name: "kept-reset",
        gate: "runs of a forwarded call whose frame arrives again after a component reset",
        retired: false,
        reset: true,
    },
    Case {
        name: "retired-reset",
        gate: "runs of a forwarded call whose frame arrives again once its receipt retired, after a component reset",
        retired: true,
        reset: true,
    },
];

/// The rows of `table` whose `field` is `value`.
fn holding(world: &mut World, table: &str, field: &str, value: &str) -> Result<u64, String> {
    let rows = world.socket.rows(table)?;
    Ok(rows.iter().filter(|row| row[field] == value).count() as u64)
}

/// The epoch of the component's state (docs/spec/sync/reset.md, Epoch).
fn epoch(world: &mut World) -> Result<String, String> {
    let stamps = world.socket.rows("contracts")?;
    let status = stamps.first().map(|stamp| stamp["status"].clone());
    match status {
        Some(status) if status["kind"] == "begun" => Ok(status["epoch"].to_string()),
        status => Err(format!("the component is not current: {status:?}")),
    }
}

/// The forwards of `name` Bob's device sent, each its frame and its mutation id.
fn forwards(world: &mut World, name: &str) -> Vec<(String, String)> {
    let heard = world.socket.heard.take().unwrap_or_default();
    heard
        .into_iter()
        .filter_map(|frame| {
            let sent = serde_json::from_str::<serde_json::Value>(&frame).ok()?;
            let request = &sent["args"][0]["request"];
            (sent["type"] == "Mutation" && request["functionName"] == name)
                .then(|| request["mutationId"].as_str().map(str::to_owned))
                .flatten()
                .map(|id| (frame, id))
        })
        .collect()
}

/// The request of each frame heard since the last call, null where it carries none.
fn requests(world: &mut World) -> Vec<serde_json::Value> {
    let heard = world.socket.heard.replace(Vec::new());
    heard
        .iter()
        .flatten()
        .filter_map(|frame| serde_json::from_str::<serde_json::Value>(frame).ok())
        .map(|frame| frame["args"][0]["request"].clone())
        .collect()
}

/// The rows the call stands as once its frame arrives late.
fn measured(pack: &str, program: &str, dir: &Path, case: &Case) -> Result<u64, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<u64, String> {
        let stray = serde_json::json!({ "run": RUN, "body": "stray" });
        world.socket.write("reads:stray", &stray)?;
        let strays = world.socket.rows("strays")?;
        let id = strays.first().and_then(|row| row["_id"].as_str());
        let id = id.ok_or("the deployment holds no stray row")?.to_owned();
        let insert = |world: &mut World| {
            let args = object(&[
                ("run", text(LATER)),
                ("n", Value::Float64(0.0)),
                ("body", text("later")),
            ]);
            world.call(1, CallKind::Mutation, "reads:insert", &args)
        };
        insert(&mut world)?;
        world.socket.heard = Some(Vec::new());
        let args = object(&[
            ("run", text(RUN)),
            ("n", Value::Float64(0.0)),
            ("id", text(&id)),
        ]);
        world.call(1, CallKind::Mutation, STRAYED, &args)?;
        let sent = forwards(&mut world, STRAYED);
        let [(frame, mutation)] = sent.as_slice() else {
            return Err(format!("not one forward went: {sent:?}"));
        };
        if holding(&mut world, "reads", "run", RUN)? != 1 {
            return Err("the forward did not run once at first".to_owned());
        }
        if case.retired {
            for _ in 0..3 {
                insert(&mut world)?;
            }
        }
        if case.reset {
            let before = epoch(&mut world)?;
            world.socket.rotate()?;
            world.restart(1, true, &mut |driven| driven.relaunch_crashed(true))?;
            world.settle()?;
            if epoch(&mut world)? == before {
                return Err("the component never reset".to_owned());
            }
        }
        let kept = holding(&mut world, "receipts", "forwarded", mutation)?;
        if kept != u64::from(!case.retired && !case.reset) {
            return Err(format!("the deployment keeps {kept} receipts of the call"));
        }
        let ended = world
            .socket
            .rows("admissions")?
            .iter()
            .any(|row| row["readyThrough"].is_number() && row["ended"] == "sealed");
        if ended != case.reset {
            return Err(format!("the forward's writer ended: {ended}"));
        }
        let before = holding(&mut world, "reads", "run", RUN)?;
        if before != 1 {
            return Err(format!("{before} runs before the late frame"));
        }
        let answered = world.socket.read_as(Some(&token("bob")), frame)?;
        let answer = answered
            .iter()
            .filter_map(|text| serde_json::from_str::<serde_json::Value>(text).ok())
            .find(|frame| frame["type"] == "MutationResponse")
            .ok_or("the late frame was never answered")?;
        world.settle()?;
        let runs = holding(&mut world, "reads", "run", RUN)?;
        println!(
            "belated {} {}",
            case.name,
            serde_json::json!({
                "receipts": kept, "runs": runs,
                "success": answer["success"], "result": answer["result"],
            })
        );
        Ok(runs)
    })();
    world.socket.close();
    ran
}

/// Bob writes and then forwards [`CLAIM`] behind that write, whose push is answered while the
/// forward waits on the upload of the file it names. His app dies, his store opens again under a
/// fresh writer and the upload lands: the frames it sent since, each `seal` where it names the forward's writer retired and `forward`
/// where it is the forward, in order, and the rows the call stands as.
fn sealed(pack: &str, program: &str, dir: &Path) -> Result<(Vec<&'static str>, u64), String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<(Vec<&'static str>, u64), String> {
        let claim = |body: Value, refuse: bool| {
            object(&[
                ("run", text(RUN)),
                ("n", Value::Float64(0.0)),
                ("body", body),
                ("refuse", Value::Boolean(refuse)),
            ])
        };
        world.call(1, CallKind::Mutation, CLAIM, &claim(text("first"), false))?;
        let row = serde_json::json!({ "run": RUN, "n": 0.0 });
        world.socket.write("reads:remove", &row)?;
        world.hold_uploads(1, true)?;
        let bytes = object(&[("bytes", Value::Float64(64.0))]);
        let file = world.call(1, CallKind::Action, "local/files:fileStore", &bytes)?;
        world.socket.heard = Some(Vec::new());
        let later = object(&[
            ("run", text(LATER)),
            ("n", Value::Float64(0.0)),
            ("body", text("later")),
        ]);
        drive(&mut world, CallKind::Mutation, "reads:insert", &later)?;
        drive(&mut world, CallKind::Mutation, CLAIM, &claim(file, true))?;
        world.settle()?;
        let written = requests(&mut world);
        let forward = |request: &&serde_json::Value| request["functionName"] == CLAIM;
        if written.iter().any(|request| forward(&request)) {
            return Err("the forward left before its file's upload landed".to_owned());
        }
        if holding(&mut world, "reads", "run", LATER)? != 1 {
            return Err("the write before the forward never landed".to_owned());
        }
        let writer = written
            .iter()
            .find(|request| request["record"]["a"]["run"] == LATER)
            .map(|request| request["replicaId"].clone())
            .ok_or("no frame carried the write before the forward")?;
        world.peer_mut(1)?.posting = Some(Vec::new());
        world.restart(1, true, &mut |driven| driven.relaunch_crashed(true))?;
        world.hold_uploads(1, false)?;
        let sent = requests(&mut world);
        let named = sent
            .iter()
            .find(forward)
            .map(|request| request["replicaId"].clone())
            .ok_or("the forward never went")?;
        if named != writer {
            return Err(format!("the forward names {named}, its write {writer}"));
        }
        let order = sent
            .iter()
            .flat_map(|request| {
                let retired = request["retired"].as_array();
                let seals = retired.is_some_and(|retired| retired.contains(&writer));
                let seal = seals.then_some("seal");
                seal.into_iter()
                    .chain(forward(&request).then_some("forward"))
            })
            .collect();
        Ok((order, holding(&mut world, "reads", "run", RUN)?))
    })();
    world.socket.close();
    ran
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale belated <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness").join(RUN),
        PathBuf::from,
    );
    let mut passed = true;
    for case in &CASES {
        let at = dir.join(case.name);
        let measured = measured(pack, program, &at, case);
        std::fs::remove_dir_all(&at).ok();
        match measured {
            Ok(runs) => passed &= bench_trace::exact("", case.gate, "runs", runs, 1),
            Err(error) => {
                eprintln!("belated: {}: {error}", case.name);
                passed = false;
            }
        }
    }
    let at = dir.join("sealed");
    let measured = sealed(pack, program, &at);
    std::fs::remove_dir_all(&at).ok();
    match measured {
        Ok((order, runs)) => {
            println!(
                "belated sealed {}",
                serde_json::json!({ "order": order, "runs": runs })
            );
            let early = order.iter().take_while(|sent| **sent == "seal").count() as u64;
            passed &= bench_trace::exact("", SEALS, "seals", early, 0);
            passed &= bench_trace::exact("", WAITED, "runs", runs, 1);
        }
        Err(error) => {
            eprintln!("belated: sealed: {error}");
            passed = false;
        }
    }
    if passed {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
