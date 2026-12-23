//! `guessed <pack> <socket> [dir]`: a member writes the hosted id of a row he was never shown into a
//! `v.id` field of a row of his own, over the bench application's deployment in process as
//! `paired.rs` plays it. Convex checks such an id's table and never whether its row exists
//! (docs/spec/principles.yaml, Convex), and no handler reads the row, so plain Convex shows him the id he
//! wrote and nothing more. Alice's device makes the row; Bob's writes its id and lists his own. Then,
//! shown one row of Alice's, he counts on from its id to the next her device made, which a query that
//! gets a row by its id is asked for. Convex's ids carry 14 random bytes (convex-backend
//! `transaction_id_generator.rs`), so there he could name no row he was not shown.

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

/// The minted id `steps` past `shown` in its maker's order, spelled from `shown` alone.
fn counted(shown: &str, steps: u64) -> Result<String, String> {
    let shown = value::Minted::decode(shown).ok_or("bob is shown no minted id")?;
    let mut bits = shown.bits;
    let (_, count) = bits.split_last_chunk_mut::<8>().ok_or("no counter")?;
    *count = (u64::from_be_bytes(*count) + steps).to_be_bytes();
    let table = shown.table;
    Ok(value::Minted { table, bits }.text())
}

/// What Bob reaches by the id one past the one he was shown: Alice's next row by `ctx.db.get`, the
/// rows naming it by an index range, and it by a mutation's argument, which stores its hosted id.
struct Reached {
    got: bool,
    named: usize,
    stored: bool,
}

fn reached(pack: &str, program: &str, dir: &Path) -> Result<Reached, String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    let mut bob = Peer::new("bob", 2, Driven::apart(pack, &dir.join("bob"))?);
    bob.boot()?;
    world.peers.push(bob);
    world.settle()?;
    seed(&mut world, 0, "shown")?;
    seed(&mut world, 0, "hidden")?;
    seed(&mut world, 1, "his")?;
    let hidden = read(&mut world, 0, "hidden")?;
    let both = |one: &str, two: &str| {
        object(&[
            ("one", Value::String(one.to_owned())),
            ("two", Value::String(two.to_owned())),
        ])
    };
    world.call(
        0,
        CallKind::Mutation,
        "joined:paired",
        &both(&hidden, &hidden),
    )?;
    world.settle()?;
    let (shown, his) = (read(&mut world, 1, "shown")?, read(&mut world, 1, "his")?);
    let (next, absent) = (counted(&shown, 1)?, counted(&shown, 2)?);
    let mut get = |id: &str| {
        let args = object(&[
            ("holder", Value::String(his.clone())),
            ("other", Value::String(id.to_owned())),
        ]);
        let row = world.call(1, CallKind::Query, "joined:tallied", &args)?;
        Ok::<_, String>(row.get("named").is_some())
    };
    if !get(&shown)? || get(&absent)? {
        return Err("bob gets no row by the id he was shown, or one by an id of none".to_owned());
    }
    let got = get(&next)?;
    let mut naming = |id: &str| {
        let args = object(&[("one", Value::String(id.to_owned()))]);
        match world.call(1, CallKind::Query, "joined:naming", &args)? {
            Value::Array(rows) => Ok(rows.len()),
            read => Err(format!("bob's index range answers {read:?}")),
        }
    };
    if naming(&absent)? != 0 {
        return Err("an index range on an id of no row answers bob a row".to_owned());
    }
    let named = naming(&next)?;
    world.call(1, CallKind::Mutation, "joined:paired", &both(&next, &his))?;
    world.settle()?;
    let (hidden, his) = (hosted(&mut world, "hidden")?, hosted(&mut world, "his")?);
    let pairs = world.socket.rows("pairs")?;
    let wrote = (pairs.iter())
        .find(|row| row["two"] == *his)
        .ok_or("the deployment holds no pair of bob's")?;
    let stored = wrote["one"] == *hidden;
    world.socket.close();
    Ok(Reached { got, named, stored })
}

/// One row's id as Bob wrote it, as Alice's device minted it, and as Bob's device reads it.
struct Named {
    wrote: String,
    minted: String,
    read: String,
}

/// The id device `at` reads the one row of `run` by.
fn read(world: &mut World, at: usize, run: &str) -> Result<String, String> {
    let args = object(&[("run", Value::String(run.to_owned()))]);
    let listed = world.call(at, CallKind::Query, "nests:list", &args)?;
    let Value::Array(rows) = &listed else {
        return Err(format!("device {at} lists {listed:?}"));
    };
    let [row] = rows.as_slice() else {
        return Err(format!("device {at} lists {} rows of {run}", rows.len()));
    };
    (row.get("_id").and_then(Value::as_str))
        .map(str::to_owned)
        .ok_or_else(|| format!("the row of {run} reads no id"))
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
    let minted = read(&mut world, 0, "hers")?;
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
            let aside = dir.join("counted");
            let measured = measured(pack, program, &dir).and_then(|named| {
                std::fs::create_dir_all(&aside).map_err(|error| error.to_string())?;
                Ok((named, reached(pack, program, &aside)?))
            });
            std::fs::remove_dir_all(&dir).ok();
            measured
        });
    let (
        Named {
            wrote,
            minted,
            read,
        },
        reached,
    ) = match measured {
        Ok(found) => found,
        Err(error) => {
            eprintln!("guessed: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "guessed {}",
        serde_json::json!({ "wrote": wrote, "minted": minted, "reads": read, "got": reached.got, "named": reached.named, "stored": reached.stored })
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
    let uncounted = [
        (
            "rows no query showed a member that he gets by the id one past an id he was shown",
            u64::from(reached.got),
        ),
        (
            "rows naming a row no query showed a member that an index range on the id one past an id he was shown answers him",
            reached.named as u64,
        ),
        (
            "rows no query showed a member whose hosted id the deployment stores for the id one past an id he was shown",
            u64::from(reached.stored),
        ),
    ]
    .map(|(gate, count)| bench_trace::exact("", gate, "rows", count, 0));
    if disclosed && strange && uncounted.into_iter().all(|pass| pass) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
