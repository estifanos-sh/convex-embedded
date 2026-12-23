//! `late <pack> <socket> [dir]`: rows a device lands before the row they name, over the bench
//! application's deployment in process as `paired.rs` plays it. Alice makes two rows and three that
//! name them by `v.id` fields: one by her ids, one by a handler that copies the first's, and one a
//! plain `ctx.db.insert` writes. Bob's device lists the three, then the two they name, goes offline,
//! and asks an index for the rows naming the first, which plain Convex answers with all three,
//! whichever came first (docs/spec/storage/ids.md, Unnamed). His device reads it there for the first
//! time, so its own store answers. Alice's device held the first before any row that names it landed:
//! it asks the same, as the control.

use std::path::Path;
use std::process::ExitCode;

use binding::CallKind;
use value::Value;

use super::{Driven, Peer, World, object};
use crate::scale::scratch;

const RUN: &str = "late";
/// The rows that name the first, in the order they are made.
const MADE: [&str; 3] = [
    "by its maker's device",
    "by a handler that copied the id from a row it read",
    "by a plain write",
];

fn text(row: &Value, field: &str) -> Option<String> {
    row.get(field).and_then(Value::as_str).map(str::to_owned)
}

fn rows(world: &mut World, at: usize, name: &str, args: &Value) -> Result<Vec<Value>, String> {
    match world.call(at, CallKind::Query, name, args)? {
        Value::Array(rows) => Ok(rows),
        read => Err(format!("{name} answers device {at} {read:?}")),
    }
}

/// Of the rows naming the first, those device `at`, offline, does not find by its `_id`.
fn missed(world: &mut World, at: usize, first: &str) -> Result<Vec<&'static str>, String> {
    world.network(at, false)?;
    let args = object(&[("one", Value::String(first.to_owned()))]);
    let found = rows(world, at, "joined:naming", &args)?;
    let made = |kind: &str| {
        found
            .iter()
            .any(|row| text(row, "kind").as_deref() == Some(kind))
    };
    Ok((MADE.into_iter()).filter(|kind| !made(kind)).collect())
}

fn measured(pack: &str, program: &str, dir: &Path) -> Result<[Vec<&'static str>; 2], String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    let run = object(&[("run", Value::String(RUN.to_owned()))]);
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
    let named = rows(&mut world, 0, "nests:list", &run)?;
    let [one, two] = named.as_slice() else {
        return Err(format!("alice lists {} rows", named.len()));
    };
    let (one, two) = (text(one, "_id"), text(two, "_id"));
    let (one, two) = one.zip(two).ok_or("a row reads no id")?;
    let pair = [
        ("one", Value::String(one.clone())),
        ("two", Value::String(two)),
        ("kind", Value::String(MADE[0].to_owned())),
    ];
    let pair = world.call(0, CallKind::Mutation, "joined:named", &object(&pair))?;
    world.settle()?;
    let copy = [("from", pair), ("kind", Value::String(MADE[1].to_owned()))];
    world.call(0, CallKind::Mutation, "joined:copied", &object(&copy))?;
    world.settle()?;
    world
        .socket
        .write("raw:renamed", &serde_json::json!({ "kind": MADE[2] }))?;
    world.settle()?;
    let mut bob = Peer::new("bob", 2, Driven::apart(pack, &dir.join("bob"))?);
    bob.boot()?;
    world.peers.push(bob);
    world.settle()?;
    let listed = rows(&mut world, 1, "joined:kinds", &object(&[]))?;
    if listed.len() != MADE.len() {
        return Err(format!("bob lists {} rows that name another", listed.len()));
    }
    world.settle()?;
    let named = rows(&mut world, 1, "nests:list", &run)?;
    if named.first().and_then(|row| text(row, "_id")).as_ref() != Some(&one) {
        return Err(format!("bob lists {named:?}, alice's first is {one}"));
    }
    world.settle()?;
    rows(&mut world, 0, "joined:kinds", &object(&[]))?;
    world.settle()?;
    let missed = [missed(&mut world, 0, &one)?, missed(&mut world, 1, &one)?];
    world.socket.close();
    Ok(missed)
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale late <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = scratch(args.get(2), "late");
    let measured = std::fs::create_dir_all(&dir)
        .map_err(|error| format!("{}: {error}", dir.display()))
        .and_then(|()| {
            let measured = measured(pack, program, &dir);
            std::fs::remove_dir_all(&dir).ok();
            measured
        });
    let missed = match measured {
        Ok(missed) => missed,
        Err(error) => {
            eprintln!("late: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!("late {}", serde_json::json!({ "missed": missed }));
    let [maker, late] = &missed;
    let kept = bench_trace::exact(
        "",
        "rows naming a row its maker's device made and held before they landed, that it misses offline",
        "rows",
        maker.len() as u64,
        0,
    );
    let passes = MADE.map(|kind| {
        bench_trace::exact(
            "",
            &format!(
                "rows named {kind}, landed before the row they name, that the device misses offline"
            ),
            "rows",
            u64::from(late.contains(&kind)),
            0,
        )
    });
    if kept && passes.into_iter().all(|pass| pass) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
