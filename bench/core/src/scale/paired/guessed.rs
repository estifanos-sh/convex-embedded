//! `guessed <pack> <socket> [dir]`: a member writes the hosted id of a row he was never shown into a
//! `v.id` field of a row of his own, over the bench application's deployment in process as
//! `paired.rs` plays it. Convex checks such an id's table and never whether its row exists
//! (docs/spec/principles.yaml, Convex), and no handler reads the row, so plain Convex shows him the id he
//! wrote and nothing more. Alice's device makes the row; Bob's writes its id and lists his own.

use std::path::Path;
use std::process::ExitCode;

use binding::CallKind;
use value::Value;

use super::{Driven, Peer, World, object};
use crate::scale::scratch;

fn seed(world: &mut World, at: usize, run: &str) -> Result<(), String> {
    let args = object(&[
        ("run", Value::String(run.to_owned())),
        ("from", Value::Float64(0.0)),
        ("count", Value::Float64(1.0)),
        ("body", Value::String("x".to_owned())),
    ]);
    world.call(at, CallKind::Mutation, "nests:seed", &args)?;
    world.settle()
}

/// The hosted id of the one row of `run`.
fn hosted(world: &mut World, run: &str) -> Result<String, String> {
    (world.socket.rows("nests")?.iter())
        .find(|row| row["run"] == run)
        .and_then(|row| row["_id"].as_str().map(str::to_owned))
        .ok_or_else(|| format!("the deployment holds no row of {run}"))
}

/// One row's id as Bob wrote it, as Alice's device minted it, and as Bob's device reads it.
struct Named {
    wrote: String,
    minted: String,
    read: String,
}

/// The id Alice's own device reads her one row by.
fn minted(world: &mut World) -> Result<String, String> {
    let run = object(&[("run", Value::String("hers".to_owned()))]);
    let listed = world.call(0, CallKind::Query, "nests:list", &run)?;
    let Value::Array(rows) = &listed else {
        return Err(format!("alice lists {listed:?}"));
    };
    let [row] = rows.as_slice() else {
        return Err(format!("alice lists {} rows", rows.len()));
    };
    (row.get("_id").and_then(Value::as_str))
        .map(str::to_owned)
        .ok_or_else(|| "alice's row reads no id".to_owned())
}

fn measured(pack: &str, program: &str, dir: &Path) -> Result<Named, String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    let mut bob = Peer::new("bob", 2, Driven::apart(pack, &dir.join("bob"))?);
    bob.boot()?;
    world.peers.push(bob);
    world.settle()?;
    seed(&mut world, 0, "hers")?;
    seed(&mut world, 1, "his")?;
    let (hers, his) = (hosted(&mut world, "hers")?, hosted(&mut world, "his")?);
    let minted = minted(&mut world)?;
    if minted == hers {
        return Err(format!(
            "alice's device reads her row by its hosted id {hers}"
        ));
    }
    let pair = object(&[
        ("one", Value::String(hers.clone())),
        ("two", Value::String(his)),
    ]);
    world.call(1, CallKind::Mutation, "joined:paired", &pair)?;
    world.settle()?;
    let listed = world.call(1, CallKind::Query, "joined:pairs", &object(&[]))?;
    world.socket.close();
    let Value::Array(pairs) = &listed else {
        return Err(format!("bob lists {listed:?}"));
    };
    let [pair] = pairs.as_slice() else {
        return Err(format!("bob lists {} pairs", pairs.len()));
    };
    let read = (pair.get("one").and_then(Value::as_str)).ok_or("a pair names no row")?;
    Ok(Named {
        read: read.to_owned(),
        wrote: hers,
        minted,
    })
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale guessed <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = scratch(args.get(2), "guessed");
    let measured = std::fs::create_dir_all(&dir)
        .map_err(|error| format!("{}: {error}", dir.display()))
        .and_then(|()| {
            let measured = measured(pack, program, &dir);
            std::fs::remove_dir_all(&dir).ok();
            measured
        });
    let Named {
        wrote,
        minted,
        read,
    } = match measured {
        Ok(found) => found,
        Err(error) => {
            eprintln!("guessed: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "guessed {}",
        serde_json::json!({ "wrote": wrote, "minted": minted, "reads": read })
    );
    let disclosed = bench_trace::exact(
        "",
        "ids a member wrote into a v.id field of his own row, of a row no query showed him, that his device reads as the id its maker's device minted",
        "ids",
        u64::from(read == minted),
        0,
    );
    let strange = bench_trace::exact(
        "",
        "ids a member wrote into a v.id field of his own row that his device reads as neither the id he wrote nor the one its maker's device minted",
        "ids",
        u64::from(read != minted && read != wrote),
        0,
    );
    if disclosed && strange {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
