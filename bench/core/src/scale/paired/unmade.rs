//! `unmade <pack> <socket> [dir]`: an insert the deployment's run did not make, over the bench
//! application's deployment in process as `paired.rs` plays it. Bob, offline, claims rows of a run
//! another client then takes first, so his device's run inserts what the deployment's leaves out,
//! and each such row leaves his device in the transaction that settles his push
//! (docs/spec/sync/remote.yaml, Settled). He claims one taken row; or one he edits again before the
//! push goes, an edit the deployment refuses for want of its row; or two in one call, the first
//! taken; or one his second device holds by their link before the push goes, and which that device
//! holds no more once the deployment answers it. Then what he writes next lands, and he, his app
//! opened again too, holds the rows the deployment does.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::CallKind;
use value::Value;

use super::parked::{booted, drive, text};
use super::reseated::approved;
use super::{World, object};

const RUN: &str = "unmade";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Claimed {
    One,
    Edited,
    Two,
    Linked,
}

impl Claimed {
    const fn name(self) -> &'static str {
        match self {
            Self::One => "one row, taken",
            Self::Edited => "one row, taken, he edits again first",
            Self::Two => "two rows, the first taken",
            Self::Linked => "one row, taken, his second device shows it by their link",
        }
    }

    /// The rows the run ends with: each one's `n` and body.
    fn rows(self) -> Vec<(u32, String)> {
        let (theirs, mine) = ((0, "theirs".to_owned()), (1, "mine".to_owned()));
        let next = (2, "next".to_owned());
        match self {
            Self::One | Self::Edited | Self::Linked => vec![theirs, next],
            Self::Two => vec![theirs, mine, next],
        }
    }
}

fn pair(n: Option<f64>, body: Option<&str>) -> (u32, String) {
    let n = (0..8)
        .find(|at| n == Some(f64::from(*at)))
        .unwrap_or(u32::MAX);
    (n, body.unwrap_or("no body").to_owned())
}

/// The run's rows as Bob's device `at` reads them.
fn listed(world: &mut World, at: usize) -> Result<Vec<Value>, String> {
    let args = object(&[("run", text(RUN))]);
    match world.loaded(at, CallKind::Query, "reads:listed", &args)? {
        Some(Value::Array(rows)) => Ok(rows),
        answer => Err(format!("reads:listed answered {answer:?}")),
    }
}

/// Each row Bob's device `at` reads: its `n` and body.
fn shown(world: &mut World, at: usize) -> Result<Vec<(u32, String)>, String> {
    Ok(listed(world, at)?
        .iter()
        .map(|row| {
            let n = match row.get("n") {
                Some(Value::Float64(n)) => Some(*n),
                _ => None,
            };
            pair(n, row.get("body").and_then(Value::as_str))
        })
        .collect())
}

/// The run's rows as the deployment holds them.
fn stored(world: &mut World) -> Result<Vec<(u32, String)>, String> {
    let mut rows: Vec<_> = world
        .socket
        .rows("reads")?
        .iter()
        .filter(|row| row["run"] == RUN)
        .map(|row| pair(row["n"].as_f64(), row["body"].as_str()))
        .collect();
    rows.sort();
    Ok(rows)
}

/// What went wrong of a claim.
fn measured(
    pack: &str,
    program: &str,
    dir: &Path,
    claimed: Claimed,
) -> Result<Vec<String>, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| {
        if claimed == Claimed::Linked {
            approved(&mut world, pack, dir, "bob", 3, 1)?;
            world.network(2, false)?;
        }
        world.network(1, false)?;
        let claims = object(&[
            ("run", text(RUN)),
            ("from", Value::Float64(0.0)),
            (
                "count",
                Value::Float64(if claimed == Claimed::Two { 2.0 } else { 1.0 }),
            ),
            ("body", text("mine")),
        ]);
        drive(&mut world, CallKind::Mutation, "reads:claims", &claims)?;
        world.settle()?;
        if claimed == Claimed::Edited {
            let rows = listed(&mut world, 1)?;
            let id = (rows.first().and_then(|row| row.get("_id")))
                .cloned()
                .ok_or("bob lists no row he claimed")?;
            let edit = object(&[("id", id), ("body", text("again"))]);
            drive(&mut world, CallKind::Mutation, "reads:edit", &edit)?;
            world.settle()?;
        }
        if claimed == Claimed::Linked && shown(&mut world, 2)?.len() != 1 {
            return Err("his second device does not show the claim".to_owned());
        }
        world.socket.write(
            "reads:insert",
            &serde_json::json!({ "run": RUN, "n": 0, "body": "theirs" }),
        )?;
        world.network(1, true)?;
        let next = object(&[
            ("run", text(RUN)),
            ("n", Value::Float64(2.0)),
            ("body", text("next")),
        ]);
        drive(&mut world, CallKind::Mutation, "reads:insert", &next)?;
        world.settle()?;
        let expected = claimed.rows();
        let mut wrong = Vec::new();
        let mut judge = |who: &str, rows: Vec<(u32, String)>| {
            if rows != expected {
                wrong.push(format!("{who} holds {rows:?}, not {expected:?}"));
            }
        };
        judge("the deployment", stored(&mut world)?);
        judge("bob", shown(&mut world, 1)?);
        if claimed == Claimed::Linked {
            world.network(2, true)?;
            judge("his second device", shown(&mut world, 2)?);
        }
        world.restart_between(1, true, &|_| Ok(()))?;
        judge("bob, his app opened again", shown(&mut world, 1)?);
        Ok(wrong)
    })();
    world.socket.close();
    ran
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale unmade <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness").join(RUN),
        PathBuf::from,
    );
    let mut passed = true;
    for claimed in [Claimed::One, Claimed::Edited, Claimed::Two, Claimed::Linked] {
        let name = claimed.name();
        let wrong = measured(pack, program, &dir, claimed)
            .unwrap_or_else(|error| vec![format!("the row failed: {error}")]);
        std::fs::remove_dir_all(&dir).ok();
        for wrong in &wrong {
            eprintln!("unmade: {name}: {wrong}");
        }
        passed &= bench_trace::exact(
            "",
            &format!(
                "inserts the deployment's run did not make, of a claim of {name}: the device drops each, holds the deployment's rows, and its next write lands"
            ),
            "checks",
            wrong.len() as u64,
            0,
        );
    }
    if passed {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
