//! `swung <pack> <socket> [dir]`: a row whose `pairs` change while its fields do not, over the
//! bench application's deployment in process as `paired.rs` plays it. Alice makes two rows and two
//! that name them by `v.id` fields: one by her ids, which pairs them, and one a plain
//! `ctx.db.insert` writes, which pairs nothing. Bob's device lists the two that name, never the two
//! they name. A replicated write then moves the plain row's `one` to its `two` and back in one
//! call: the row's fields are as they were, and the write paired the reference it set
//! (docs/spec/fields/lineage.yaml, Inline). Offline, Bob's device and Carol's, which first lists the
//! rows after that write, ask an index for the rows naming the paired row's `one`, which plain
//! Convex answers with both. Bob also asks before the write, as the control. A plain
//! `ctx.db.replace` of the plain row by its own fields then drops its pairs: Bob, who held it
//! paired, and Dave, who first lists it after, ask again, and each names its reference by the id
//! it holds (docs/spec/fields/lineage.yaml, Inline), so both answer alike.

use std::path::Path;
use std::process::ExitCode;

use binding::CallKind;
use value::Value;

use super::{Driven, Peer, World, object};
use crate::scale::scratch;

const RUN: &str = "swung";
const MADE: [&str; 2] = ["by its maker's device", "by a plain write"];

fn text(row: &Value, field: &str) -> Option<String> {
    row.get(field).and_then(Value::as_str).map(str::to_owned)
}

fn rows(world: &mut World, at: usize, name: &str, args: &Value) -> Result<Vec<Value>, String> {
    match world.call(at, CallKind::Query, name, args)? {
        Value::Array(rows) => Ok(rows),
        read => Err(format!("{name} answers device {at} {read:?}")),
    }
}

/// Device `at`'s spelling of a field of the row made `kind`, as its online list shows it.
fn field(world: &mut World, at: usize, kind: &str, name: &str) -> Result<String, String> {
    let listed = rows(world, at, "joined:kinds", &object(&[]))?;
    if listed.len() != MADE.len() {
        return Err(format!(
            "device {at} lists {} rows that name another",
            listed.len()
        ));
    }
    listed
        .iter()
        .find(|row| text(row, "kind").as_deref() == Some(kind))
        .and_then(|row| text(row, name))
        .ok_or_else(|| format!("device {at} lists no {kind} row with {name}"))
}

/// Of the two rows, those device `at`, offline, does not find naming the paired row's `one`.
fn missed(world: &mut World, at: usize) -> Result<Vec<&'static str>, String> {
    let one = field(world, at, MADE[0], "one")?;
    world.settle()?;
    world.network(at, false)?;
    let found = rows(
        world,
        at,
        "joined:naming",
        &object(&[("one", Value::String(one))]),
    )?;
    world.network(at, true)?;
    world.settle()?;
    let has = |kind: &str| {
        found
            .iter()
            .any(|row| text(row, "kind").as_deref() == Some(kind))
    };
    Ok(MADE.into_iter().filter(|kind| !has(kind)).collect())
}

fn measured(pack: &str, program: &str, dir: &Path) -> Result<[Vec<&'static str>; 5], String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    world.call(
        0,
        CallKind::Mutation,
        "nests:seed",
        &object(&[
            ("run", Value::String(RUN.to_owned())),
            ("from", Value::Float64(0.0)),
            ("count", Value::Float64(2.0)),
            ("body", Value::String("x".to_owned())),
        ]),
    )?;
    world.settle()?;
    let named = rows(
        &mut world,
        0,
        "nests:list",
        &object(&[("run", Value::String(RUN.to_owned()))]),
    )?;
    let [one, two] = named.as_slice() else {
        return Err(format!("alice lists {} rows", named.len()));
    };
    let (one, two) = text(one, "_id")
        .zip(text(two, "_id"))
        .ok_or("a row reads no id")?;
    let pair = [
        ("one", Value::String(one)),
        ("two", Value::String(two)),
        ("kind", Value::String(MADE[0].to_owned())),
    ];
    world.call(0, CallKind::Mutation, "joined:named", &object(&pair))?;
    world.settle()?;
    world
        .socket
        .write("raw:renamed", &serde_json::json!({ "kind": MADE[1] }))?;
    world.settle()?;
    let mut bob = Peer::new("bob", 2, Driven::apart(pack, &dir.join("bob"))?);
    bob.boot()?;
    world.peers.push(bob);
    world.settle()?;
    let before = missed(&mut world, 1)?;
    let plain = field(&mut world, 0, MADE[1], "_id")?;
    world.call(
        0,
        CallKind::Mutation,
        "joined:swung",
        &object(&[("id", Value::String(plain))]),
    )?;
    world.settle()?;
    let after = missed(&mut world, 1)?;
    let mut carol = Peer::new("carol", 3, Driven::apart(pack, &dir.join("carol"))?);
    carol.boot()?;
    world.peers.push(carol);
    world.settle()?;
    let fresh = missed(&mut world, 2)?;
    world
        .socket
        .write("raw:replaced", &serde_json::json!({ "kind": MADE[1] }))?;
    world.settle()?;
    let dropped = missed(&mut world, 1)?;
    let mut dave = Peer::new("dave", 4, Driven::apart(pack, &dir.join("dave"))?);
    dave.boot()?;
    world.peers.push(dave);
    world.settle()?;
    let unpaired = missed(&mut world, 3)?;
    world.socket.close();
    Ok([before, after, fresh, dropped, unpaired])
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale swung <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = scratch(args.get(2), RUN);
    let measured = std::fs::create_dir_all(&dir)
        .map_err(|error| format!("{}: {error}", dir.display()))
        .and_then(|()| {
            let measured = measured(pack, program, &dir);
            std::fs::remove_dir_all(&dir).ok();
            measured
        });
    let [before, after, fresh, dropped, unpaired] = match measured {
        Ok(missed) => missed,
        Err(error) => {
            eprintln!("{RUN}: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "{RUN} {}",
        serde_json::json!({
            "before": before, "after": after, "fresh": fresh, "dropped": dropped, "unpaired": unpaired,
        })
    );
    let held = bench_trace::exact(
        "",
        "rows a device held before a write paired the plain one's reference, that it misses offline after it",
        "rows",
        after.len() as u64,
        fresh.len() as u64,
    );
    let first = bench_trace::exact(
        "",
        "rows a device first listed after that write, that it misses offline",
        "rows",
        fresh.len() as u64,
        0,
    );
    let replaced = bench_trace::exact(
        "",
        "rows a device held paired before a plain write dropped their pairs, that it answers offline otherwise than one first listing them after",
        "rows",
        MADE.iter()
            .filter(|kind| dropped.contains(kind) != unpaired.contains(kind))
            .count() as u64,
        0,
    );
    if held && first && replaced {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
