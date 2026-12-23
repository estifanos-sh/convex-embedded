//! `belated <pack> <socket> [dir]`: a forward the network delivers late, over the bench
//! application's deployment in process as `paired.rs` plays it. Bob's device forwards
//! `reads:strayed`, a call only the deployment decides (docs/spec/mutations/online.yaml,
//! Deployment), which inserts a row each time it runs, and hears its answer. The frame it sent then
//! reaches the deployment again on a connection of his that died since, as a frame in flight when
//! its socket dies may, its device having resent it on the next: before anything else, once his
//! later pushes acknowledged the answer and its receipt retired, and each of the two across a reset
//! of the component. A mutation id runs once, before or after its receipt retires
//! (docs/spec/storage/outbox.md, Twice), and a reset keeps what the deployment ran
//! (docs/spec/sync/reset.md, Kept), so the row stands once.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::CallKind;
use value::Value;

use super::parked::{booted, text};
use super::{World, object, token};

const RUN: &str = "belated";
const LATER: &str = "belated-later";
const STRAYED: &str = "reads:strayed";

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

/// The forwards of [`STRAYED`] Bob's device sent, each its frame and its mutation id.
fn forwards(world: &mut World) -> Vec<(String, String)> {
    let heard = world.socket.heard.take().unwrap_or_default();
    heard
        .into_iter()
        .filter_map(|frame| {
            let sent = serde_json::from_str::<serde_json::Value>(&frame).ok()?;
            let request = &sent["args"][0]["request"];
            (sent["type"] == "Mutation" && request["functionName"] == STRAYED)
                .then(|| request["mutationId"].as_str().map(str::to_owned))
                .flatten()
                .map(|id| (frame, id))
        })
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
        let sent = forwards(&mut world);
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
        let writers: Vec<serde_json::Value> = world
            .socket
            .rows("admissions")?
            .iter()
            .map(|row| {
                serde_json::json!([
                    row["writer"],
                    row["ended"],
                    row["readyThrough"],
                    row["acked"]
                ])
            })
            .collect();
        if !case.reset && kept != u64::from(!case.retired) {
            return Err(format!("the deployment keeps {kept} receipts of the call"));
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
                "receipts": kept, "runs": runs, "writers": writers,
                "success": answer["success"], "result": answer["result"],
            })
        );
        Ok(runs)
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
    if passed {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
