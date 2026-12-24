//! `unmade <pack> <socket> [dir]`: an insert the deployment's run did not make, over the bench
//! application's deployment in process as `paired.rs` plays it. Bob, offline, claims rows of a run
//! another client then takes first, so his device's run inserts what the deployment's leaves out,
//! and each such row leaves his device in the transaction that settles his push
//! (docs/spec/sync/remote.yaml, Settled). He claims one taken row; or one he edits again before the
//! push goes, an edit the deployment refuses for want of its row; or two in one call, the first
//! taken; or one his second device holds by their link before the push goes, and which that device
//! holds no more once the deployment answers it; or one his next queued record edits, both held by
//! that device, whose run on the deployment finds no row and returns. Then what he writes next
//! lands, he, his app opened again too, holds the rows the deployment does, and no device's frames
//! hold a unit of another row.
//!
//! Two last rows claim a file in each of two vaults, one's taken by Bob: Alice's device takes back
//! the one row, in its room, and the other room hears nothing (docs/spec/sync/peers.yaml, Unmade).
//! Where the first's is taken, the deployment's one insert, the second vault's, takes the id of her
//! first, and Bob, who reads the first vault first, must not list there the row her frame placed.

use std::path::Path;
use std::process::ExitCode;

use binding::CallKind;
use value::Value;

use super::audiences::{joined, vaults};
use super::parked::{booted, drive, pay, text};
use super::reseated::approved;
use super::{World, object};
use crate::scale::scratch;

const RUN: &str = "unmade";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Claimed {
    One,
    Edited,
    Two,
    Linked,
    Mended,
}

impl Claimed {
    const fn name(self) -> &'static str {
        match self {
            Self::One => "one row, taken",
            Self::Edited => "one row, taken, he edits again first",
            Self::Two => "two rows, the first taken",
            Self::Linked => "one row, taken, his second device shows it by their link",
            Self::Mended => "one row, taken, his next record edits it only where it stands",
        }
    }

    const fn linked(self) -> bool {
        matches!(self, Self::Linked | Self::Mended)
    }

    /// The rows the run ends with: each one's `n` and body.
    fn rows(self) -> Vec<(u32, String)> {
        let (theirs, mine) = ((0, "theirs".to_owned()), (1, "mine".to_owned()));
        let next = (2, "next".to_owned());
        match self {
            Self::One | Self::Edited | Self::Linked | Self::Mended => vec![theirs, next],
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
        if claimed.linked() {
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
        if matches!(claimed, Claimed::Edited | Claimed::Mended) {
            let rows = listed(&mut world, 1)?;
            let id = (rows.first().and_then(|row| row.get("_id")))
                .cloned()
                .ok_or("bob lists no row he claimed")?;
            let edit = object(&[("id", id), ("body", text("again"))]);
            let how = if claimed == Claimed::Edited {
                "reads:edit"
            } else {
                "reads:mend"
            };
            drive(&mut world, CallKind::Mutation, how, &edit)?;
            world.settle()?;
        }
        if claimed.linked() && shown(&mut world, 2)?.len() != 1 {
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
        if claimed.linked() {
            world.network(2, true)?;
            judge("his second device", shown(&mut world, 2)?);
        }
        world.settle()?;
        let made: Vec<_> = (listed(&mut world, 1)?.iter())
            .filter_map(|row| row.get("_id").and_then(Value::as_str).map(str::to_owned))
            .collect();
        let mut kept = Vec::new();
        for at in 1..world.peers.len() {
            let core = &world.peers.get(at).ok_or("no such device")?.driven.core;
            let mut undecided = core.room_undecided().map_err(|error| error.to_string())?;
            undecided.retain(|row| !made.contains(row));
            if !undecided.is_empty() {
                kept.push(format!(
                    "device {at} keeps units of rows no run made: {undecided:?}"
                ));
            }
        }
        world.restart_between(1, true, &|_| Ok(()))?;
        judge("bob, his app opened again", shown(&mut world, 1)?);
        wrong.extend(kept);
        Ok(wrong)
    })();
    world.socket.close();
    ran
}

/// The files each of `vaults` holds as device `at` lists them.
fn filed(world: &mut World, at: usize, vaults: &[String]) -> Result<Vec<usize>, String> {
    let mut held = Vec::new();
    for vault in vaults {
        let args = object(&[("vault", text(vault))]);
        match world.loaded(at, CallKind::Query, "vaults:attached", &args)? {
            Some(Value::Array(rows)) => held.push(rows.len()),
            answer => return Err(format!("vaults:attached answered {answer:?}")),
        }
    }
    Ok(held)
}

/// What went wrong of a claim in two rooms, the row of the one at `taken` taken.
fn roomed(pack: &str, program: &str, dir: &Path, taken: usize) -> Result<Vec<String>, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| {
        let vaults = vaults(&mut world, &pay(), (2, 1), RUN)?;
        for (watch, vault) in (1..).zip(&vaults) {
            joined(&mut world, 1, (vault, watch))?;
        }
        let taken = vaults.get(taken).ok_or("no vault")?;
        world.network(0, false)?;
        let claims = object(&[
            (
                "vaults",
                Value::Array(vaults.iter().map(|vault| text(vault)).collect()),
            ),
            ("n", Value::Float64(0.0)),
        ]);
        world.loaded(0, CallKind::Mutation, "vaults:filed", &claims)?;
        world.settle()?;
        let theirs = object(&[("vault", text(taken)), ("n", Value::Float64(0.0))]);
        world.call(1, CallKind::Mutation, "vaults:fileless", &theirs)?;
        world.settle()?;
        world.network(0, true)?;
        world.settle()?;
        let mut wrong = Vec::new();
        let rows = world.socket.rows("sealedFiles")?.len();
        if rows != 2 {
            wrong.push(format!("the deployment holds {rows} files, not 2"));
        }
        let alice = &world.peers.first().ok_or("no alice")?.driven.core;
        let mut withdrawn = alice.room_withdrawn().map_err(|error| error.to_string())?;
        withdrawn.retain(|units| *units > 0);
        if withdrawn != [1] {
            wrong.push(format!(
                "alice's verdicts list {withdrawn:?} units a room, not one in one"
            ));
        }
        let mut judge = |who: &str, held: Vec<usize>| {
            if held != [1, 1] {
                wrong.push(format!("{who} lists {held:?} files, not one a vault"));
            }
        };
        judge("alice", filed(&mut world, 0, &vaults)?);
        judge("bob", filed(&mut world, 1, &vaults)?);
        world.restart_between(0, true, &|_| Ok(()))?;
        judge(
            "alice, her app opened again",
            filed(&mut world, 0, &vaults)?,
        );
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
    let dir = scratch(args.get(2), RUN);
    let mut passed = true;
    for claimed in [
        Claimed::One,
        Claimed::Edited,
        Claimed::Two,
        Claimed::Linked,
        Claimed::Mended,
    ] {
        let name = claimed.name();
        let wrong = measured(pack, program, &dir, claimed)
            .unwrap_or_else(|error| vec![format!("the row failed: {error}")]);
        std::fs::remove_dir_all(&*dir).ok();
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
    for (taken, which) in ["first", "second"].into_iter().enumerate() {
        let wrong = roomed(pack, program, &dir, taken)
            .unwrap_or_else(|error| vec![format!("the row failed: {error}")]);
        std::fs::remove_dir_all(&*dir).ok();
        for wrong in &wrong {
            eprintln!("unmade: two rooms, the {which}'s taken: {wrong}");
        }
        passed &= bench_trace::exact(
            "",
            &format!(
                "a claim of a row in each of two rooms, the {which}'s taken: the device takes back one row in one room, and each member lists the deployment's rows"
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
