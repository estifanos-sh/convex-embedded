//! `unseated <bench pack> <socket> [dir]`: what a device shows of the writes of another device of
//! its account once the account removed that device (docs/spec/sync/peers.yaml, Room, Scope), over
//! the bench application's deployment in process as `paired.rs` plays it. Alice's phone and laptop
//! are linked, and `n` rows the phone wrote have landed. Both leave the deployment's reach, the
//! phone writes `n` rows of a table naming no audience, which the laptop shows, and its app is
//! suspended. The laptop comes back in reach and removes the phone. Then, in a world each:
//!
//! - `unseated`: the laptop leaves reach again, and is closed and opened there;
//! - `admitted`: the phone's `n` rows were admitted before it was suspended, and the laptop, which
//!   read none of them, leaves reach again and comes back;
//! - `returned`: the phone comes back and is linked again under its key by the laptop's link code,
//!   its app opened again or not, both leave reach, and the phone writes `n` more rows.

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
const AGAIN: &str = "again";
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

/// The rows of `run` the deployment holds.
fn admitted_rows(world: &mut World, run: &str) -> Result<usize, String> {
    let rows = world.socket.rows("ceilings")?;
    Ok(rows.iter().filter(|row| row["run"] == run).count())
}

/// Alice's phone and laptop out of the deployment's reach, `n` rows of the phone's landed and `n`
/// the laptop shows by its link alone, and the phone's key as the laptop lists it.
fn linked(pack: &str, program: &str, dir: &Path, n: u32) -> Result<(World, Value), String> {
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
    Ok((world, device))
}

/// Device `at` comes back in the deployment's reach.
fn reached(world: &mut World, at: usize) -> Result<(), String> {
    world.refuse(at, false)?;
    world.network(at, true)
}

/// The phone's app is suspended, and the laptop comes back in reach and removes it.
fn removed(world: &mut World, device: Value) -> Result<(), String> {
    world.background(PHONE)?;
    reached(world, LAPTOP)?;
    world.call(
        LAPTOP,
        CallKind::Mutation,
        "_embedded/keys:remove",
        &object(&[("device", device)]),
    )?;
    world.settle()
}

/// The rows no answer landed that the laptop shows once it read the removal, in reach or out of it,
/// and once it opened again, and the landed ones it lacks then.
fn unseated(pack: &str, program: &str, dir: &Path, n: u32) -> Result<(u64, u64, u64), String> {
    let (mut world, device) = linked(pack, program, dir, n)?;
    removed(&mut world, device)?;
    if admitted_rows(&mut world, UNLANDED)? > 0 {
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

/// The admitted rows the laptop shows out of reach, having read the removal and no page of theirs,
/// and those it lacks once it is back in reach.
fn admitted(pack: &str, program: &str, dir: &Path, n: u32) -> Result<(u64, u64), String> {
    let (mut world, device) = linked(pack, program, dir, n)?;
    reached(&mut world, PHONE)?;
    if admitted_rows(&mut world, UNLANDED)? != n as usize {
        return Err("the phone's rows did not land".to_owned());
    }
    removed(&mut world, device)?;
    world.refuse(LAPTOP, true)?;
    let unread = shown(&mut world, UNLANDED, n)?;
    reached(&mut world, LAPTOP)?;
    let lacked = u64::from(n) - shown(&mut world, UNLANDED, n)?;
    world.socket.close();
    Ok((unread, lacked))
}

/// The rows the phone wrote under its new place that the laptop lacks, and those of its old place
/// the laptop shows and the deployment does not hold, the phone's app opened again (`reopens`) once
/// it was linked.
fn returned(
    (pack, program): (&str, &str),
    dir: &Path,
    n: u32,
    reopens: bool,
) -> Result<(u64, u64), String> {
    let (mut world, device) = linked(pack, program, dir, n)?;
    removed(&mut world, device)?;
    world.foreground(PHONE)?;
    reached(&mut world, PHONE)?;
    let state = world.call(
        LAPTOP,
        CallKind::Query,
        "_embedded/keys:state",
        &object(&[]),
    )?;
    let link = state.get("link").cloned().ok_or("the laptop has no link")?;
    world.call(
        PHONE,
        CallKind::Mutation,
        "_embedded/keys:unlock",
        &object(&[("value", link)]),
    )?;
    world.settle()?;
    if reopens {
        world.restart_between(PHONE, true, &|_| Ok(()))?;
        world.settle()?;
    }
    shown(&mut world, AGAIN, n)?;
    for at in [PHONE, LAPTOP] {
        world.refuse(at, true)?;
    }
    written(&mut world, AGAIN, n)?;
    if admitted_rows(&mut world, AGAIN)? > 0 {
        return Err("a row the phone wrote out of reach landed".to_owned());
    }
    let lacked = u64::from(n) - shown(&mut world, AGAIN, n)?;
    let landed = admitted_rows(&mut world, UNLANDED)? as u64;
    let stood = shown(&mut world, UNLANDED, n)?.saturating_sub(landed);
    world.socket.close();
    Ok((lacked, stood))
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale unseated <bench pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = scratch(args.get(2), "unseated");
    let seen = |n: u32| {
        let dir = |case: &str| dir.join(format!("{case}-{n}"));
        Ok::<_, String>((
            unseated(pack, program, &dir("unseated"), n)?,
            admitted(pack, program, &dir("admitted"), n)?,
            returned((pack, program), &dir("returned"), n, true)?,
            returned((pack, program), &dir("running"), n, false)?,
        ))
    };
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
            small.0.0,
            large.0.0,
        ),
        (
            "a removed device's unlanded rows stay gone once that device opens again",
            small.0.1,
            large.0.1,
        ),
        (
            "a removed device's landed rows stand at its account's other device",
            small.0.2,
            large.0.2,
        ),
        (
            "a removed device's admitted rows its account's other device never read leave it as it reads the removal",
            small.1.0,
            large.1.0,
        ),
        (
            "a removed device's admitted rows come back to its account's other device as they land",
            small.1.1,
            large.1.1,
        ),
        (
            "a device removed, linked again and opened again shows its new rows at its account's other device",
            small.2.0,
            large.2.0,
        ),
        (
            "a device removed, linked again and opened again leaves its old place's unlanded rows gone",
            small.2.1,
            large.2.1,
        ),
        (
            "a device removed and linked again, its app not opened again, shows its new rows at its account's other device",
            small.3.0,
            large.3.0,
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
