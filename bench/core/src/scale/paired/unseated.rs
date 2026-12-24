//! `unseated <bench pack> <socket> [dir]`: what a device shows of the writes of another device of
//! its account once the account removed that device (docs/spec/sync/peers.yaml, Room, Scope), over
//! the bench application's deployment in process as `paired.rs` plays it. Alice's phone and laptop
//! are linked, and `n` rows the phone wrote have landed. Both leave the deployment's reach, the
//! phone writes `n` rows of a table naming no audience, which the laptop shows, and its app is
//! suspended. The laptop comes back in reach and removes the phone, leaves reach again, and is then
//! closed and opened there.

use std::path::Path;
use std::process::ExitCode;

use bench_trace::gate;
use binding::CallKind;
use value::Value;

use super::reseated::approved;
use super::{World, object};
use crate::scale::scratch;

const ITEM: &str = "core removed device";
const LANDED: &str = "landed";
const UNLANDED: &str = "unlanded";
const N: u32 = 4;
const PHONE: usize = 0;
const LAPTOP: usize = 1;

fn text(text: &str) -> Value {
    Value::String(text.to_owned())
}

fn count(count: u32) -> Value {
    Value::Float64(f64::from(count))
}

/// The phone writes `n` rows of `run`.
fn written(world: &mut World, run: &str, n: u32) -> Result<(), String> {
    world.call(
        PHONE,
        CallKind::Mutation,
        "ceilings:fill",
        &object(&[
            ("run", text(run)),
            ("rows", count(n)),
            ("bytes", count(8)),
            ("last", count(8)),
            ("dry", Value::Boolean(false)),
        ]),
    )?;
    world.settle()
}

/// The rows of `run` the laptop shows.
fn shown(world: &mut World, run: &str, n: u32) -> Result<u64, String> {
    let rows = object(&[("run", text(run)), ("count", count(n))]);
    match world.call(LAPTOP, CallKind::Query, "ceilings:rows", &rows)? {
        Value::Array(rows) => Ok(rows.len() as u64),
        other => Err(format!("ceilings:rows answered {other:?}")),
    }
}

/// The rows no answer landed that the laptop shows once it read the removal, in reach or out of it,
/// and once it opened again, and the landed ones it lacks then.
fn unseated(pack: &str, program: &str, dir: &Path, n: u32) -> Result<(u64, u64, u64), String> {
    let mut world = super::ordered::booted(pack, program, dir, &[])?;
    approved(&mut world, pack, dir, "alice", 2, PHONE)?;
    let listed = world.call(
        LAPTOP,
        CallKind::Query,
        "_embedded/keys:devices",
        &object(&[]),
    )?;
    let phone = world.peer(PHONE)?.key.ok_or("the phone has no key")?;
    let device = listed
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|device| device.get("device"))
        .find(|device| device.as_str() == Some(&value::Hex::encode(&phone)))
        .cloned()
        .ok_or_else(|| format!("the laptop lists no phone among {listed:?}"))?;
    written(&mut world, LANDED, n)?;
    if shown(&mut world, LANDED, n)? != u64::from(n) {
        return Err("the laptop shows no landed row".to_owned());
    }
    shown(&mut world, UNLANDED, n)?;
    for at in [PHONE, LAPTOP] {
        world.refuse(at, true)?;
    }
    written(&mut world, UNLANDED, n)?;
    if shown(&mut world, UNLANDED, n)? != u64::from(n) {
        return Err("the laptop heard no row over its link".to_owned());
    }
    world.background(PHONE)?;
    world.refuse(LAPTOP, false)?;
    world.network(LAPTOP, true)?;
    world.call(
        LAPTOP,
        CallKind::Mutation,
        "_embedded/keys:remove",
        &object(&[("device", device)]),
    )?;
    world.settle()?;
    let landed = world.socket.rows("ceilings")?;
    if landed.iter().any(|row| row["run"] == UNLANDED) {
        return Err("a row of the removed phone landed".to_owned());
    }
    let reached = shown(&mut world, UNLANDED, n)?;
    world.refuse(LAPTOP, true)?;
    let read = reached.max(shown(&mut world, UNLANDED, n)?);
    world.restart_between(LAPTOP, false, &|_| Ok(()))?;
    let opened = shown(&mut world, UNLANDED, n)?;
    let lacked = u64::from(n) - shown(&mut world, LANDED, n)?;
    world.socket.close();
    Ok((read, opened, lacked))
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale unseated <bench pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = scratch(args.get(2), "unseated");
    let seen = |n: u32| unseated(pack, program, &dir.join(n.to_string()), n);
    let seen = seen(N).and_then(|small| Ok((small, seen(10 * N)?)));
    std::fs::remove_dir_all(&dir).ok();
    let (small, large) = match seen {
        Ok(seen) => seen,
        Err(error) => {
            eprintln!("unseated: {error}");
            return ExitCode::FAILURE;
        }
    };
    let mut held = true;
    for (check, small, large) in [
        (
            "a removed device's unlanded rows leave its account's other device as it reads the removal",
            small.0,
            large.0,
        ),
        (
            "a removed device's unlanded rows stay gone once that device opens again",
            small.1,
            large.1,
        ),
        (
            "a removed device's landed rows stand at its account's other device",
            small.2,
            large.2,
        ),
    ] {
        let pass = small == 0 && large == 0;
        held &= pass;
        println!(
            "{}",
            gate(
                ITEM,
                check,
                "rows",
                (u64::from(N), u64::from(10 * N)),
                (small, large),
                "= 0",
                pass
            )
        );
    }
    if held {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
