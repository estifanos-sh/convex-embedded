//! `built <pack> <socket> [dir]`: keys an application builds from rows' ids, over the bench
//! application's deployment in process as `paired.rs` plays it. On plain Convex a row has one id,
//! so a key a handler or a client builds from it reads as the same key built anywhere else. Here
//! Alice's device makes the rows, each in a mutation of its own, and builds: a string around one
//! id, in a handler and in the client; two ids sorted and joined; and a row holding each id in a
//! `v.id` field, indexed by both. She reads each back, and Bob's device, which made none of them,
//! online and offline. The deployment names a row by its hosted id and a device by its lineage
//! (docs/spec/storage/ids.md, First, Bound), and only a whole id is translated. Last, a row is
//! inserted into a table declaring a `v.record` keyed by `v.id`, the field left out.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::CallKind;
use value::{Object, Value};

use super::{Driven, Peer, World, object};

const RUN: &str = "built";
/// The rows paired with the first, one way round and the other by turns.
const PAIRS: usize = 8;
/// The first, those, and the two of the pair both devices open.
const ROWS: u32 = 11;

#[derive(Default)]
struct Built {
    /// Strings around one id, built by a handler, that a device reads apart from its own.
    handler: Vec<String>,
    /// Strings around one id, built by a client, that name the row otherwise on the deployment.
    client: Vec<String>,
    /// Strings of two sorted ids, built by a handler, that a device reads apart from its own.
    sorted: Vec<String>,
    /// Pairs held in two fields that a device misses, asked either way round.
    missed: Vec<String>,
    /// The rows the deployment holds of the one pair both devices opened offline.
    opened: usize,
    /// Refusals of the insert into the table whose record is keyed by `v.id`.
    refused: Vec<serde_json::Value>,
}

fn text(row: &Object, field: &str) -> Result<String, String> {
    row.get(field)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| format!("a row reads no {field}"))
}

fn both(one: &str, two: &str) -> Value {
    object(&[
        ("one", Value::String(one.to_owned())),
        ("two", Value::String(two.to_owned())),
    ])
}

fn seed(world: &mut World, run: &str, n: u32) -> Result<(), String> {
    let args = object(&[
        ("run", Value::String(run.to_owned())),
        ("from", Value::Float64(f64::from(n))),
        ("count", Value::Float64(1.0)),
        ("body", Value::String("x".to_owned())),
    ]);
    world.call(0, CallKind::Mutation, "nests:seed", &args)?;
    world.settle()
}

/// The run's rows as device `at` reads them, each with its id: every one it was seeded with, by `n`.
fn rows(world: &mut World, at: usize) -> Result<Vec<(String, Object)>, String> {
    let args = object(&[("run", Value::String(RUN.to_owned()))]);
    let Value::Array(read) = world.call(at, CallKind::Query, "nests:list", &args)? else {
        return Err(format!("device {at} lists no rows"));
    };
    let held = read
        .into_iter()
        .map(|row| match row {
            Value::Object(row) => Ok((text(&row, "_id")?, row)),
            other => Err(format!("a row reads {other:?}")),
        })
        .collect::<Result<Vec<_>, _>>()?;
    let seeded = (0..ROWS)
        .map(|n| Value::Float64(f64::from(n)))
        .collect::<Vec<_>>();
    let numbered = held
        .iter()
        .map(|(_, row)| row.get("n"))
        .eq(seeded.iter().map(Some));
    let distinct = held.iter().map(|(id, _)| id).collect::<BTreeSet<_>>();
    if !numbered || distinct.len() != held.len() {
        return Err(format!(
            "device {at} lists other rows than the {ROWS} seeded: {held:?}"
        ));
    }
    Ok(held)
}

/// What device `at` reads of each key, beside the same key built from the ids it reads.
fn read(world: &mut World, at: usize, when: &str, built: &mut Built) -> Result<(), String> {
    let rows = rows(world, at)?;
    let (first, _) = &rows[0];
    for (id, row) in &rows[1..=PAIRS] {
        let Some(Value::Object(keys)) = row.get("spent") else {
            return Err(format!("{when}, a row holds no key"));
        };
        let mut pair = [first.as_str(), id.as_str()];
        pair.sort_unstable();
        for (found, field, own) in [
            (&mut built.handler, "one", format!("dm:{first}")),
            (&mut built.sorted, "pair", pair.join(":")),
        ] {
            let held = text(keys, field)?;
            if held != own {
                found.push(format!("{when} reads {held}, builds {own}"));
            }
        }
        for asked in [both(first, id), both(id, first)] {
            let found = world.call(at, CallKind::Query, "joined:pairing", &asked)?;
            let Value::Object(found) = found else {
                built.missed.push(format!("{when} misses {asked:?}"));
                continue;
            };
            let mut held = [text(&found, "one")?, text(&found, "two")?];
            held.sort_unstable();
            if held != pair {
                built
                    .missed
                    .push(format!("{when} finds {held:?} by {asked:?}"));
            }
        }
    }
    Ok(())
}

fn measured(pack: &str, program: &str, dir: &Path) -> Result<Built, String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    for n in 0..ROWS {
        seed(&mut world, RUN, n)?;
    }
    let ids = rows(&mut world, 0)?
        .into_iter()
        .map(|(id, _)| id)
        .collect::<Vec<_>>();
    let first = &ids[0];
    for (n, id) in (0..ROWS).zip(&ids).skip(1).take(PAIRS) {
        let args = object(&[
            ("id", Value::String(first.clone())),
            ("other", Value::String(id.clone())),
        ]);
        world.call(0, CallKind::Mutation, "joined:keyed", &args)?;
        let pair = if n % 2 == 0 {
            both(first, id)
        } else {
            both(id, first)
        };
        world.call(0, CallKind::Mutation, "joined:paired", &pair)?;
    }
    seed(&mut world, &format!("dm:{first}"), 0)?;

    let mut built = Built::default();
    let held = world.socket.rows("nests")?;
    let hosted = held
        .iter()
        .find(|row| row["run"] == RUN && row["n"].as_f64() == Some(0.0))
        .and_then(|row| row["_id"].as_str())
        .ok_or("the deployment holds no first row")?;
    let own = format!("dm:{hosted}");
    let sent = held
        .iter()
        .filter_map(|row| row["run"].as_str())
        .find(|run| run.starts_with("dm:"))
        .ok_or("the deployment holds no string the client built")?;
    if sent != own {
        built
            .client
            .push(format!("the deployment holds {sent}, builds {own}"));
    }

    read(&mut world, 0, "alice online", &mut built)?;
    let mut bob = Peer::new("bob", 2, Driven::apart(pack, &dir.join("bob"))?);
    bob.boot()?;
    world.peers.push(bob);
    world.settle()?;
    // What an application lists before it goes offline, and no pair asked for by its own ids.
    rows(&mut world, 1)?;
    world.call(1, CallKind::Query, "joined:pairs", &object(&[]))?;
    for (at, when) in [(1, "bob offline"), (0, "alice offline")] {
        world.network(at, false)?;
        read(&mut world, at, when, &mut built)?;
    }

    let (one, two) = (&ids[PAIRS + 1], &ids[PAIRS + 2]);
    world.call(0, CallKind::Mutation, "joined:paired", &both(one, two))?;
    world.call(1, CallKind::Mutation, "joined:paired", &both(two, one))?;
    for at in [0, 1] {
        world.network(at, true)?;
    }
    read(&mut world, 1, "bob online", &mut built)?;
    let refused = world.socket.rejected()?;
    if !refused.is_empty() {
        return Err(format!("the deployment refused {refused:?}"));
    }
    built.opened = world.socket.rows("pairs")?.len().saturating_sub(PAIRS);
    for (at, asked) in [(0, both(two, one)), (1, both(one, two))] {
        if world.call(at, CallKind::Query, "joined:pairing", &asked)? == Value::Null {
            built
                .missed
                .push(format!("device {at} misses the pair both opened"));
        }
    }

    let args = object(&[("n", Value::Float64(0.0))]);
    world.call(0, CallKind::Mutation, "joined:balloted", &args)?;
    world.settle()?;
    built.refused = world.socket.rejected()?;
    let held = world.socket.rows("ballots")?;
    match (built.refused.as_slice(), held.as_slice()) {
        ([refusal], []) if refusal["code"] == "EMBEDDED_DEFINITION" => {}
        ([], [ballot]) if ballot["n"].as_f64() == Some(0.0) => {}
        (refused, held) => {
            return Err(format!(
                "the insert was refused {refused:?} and the deployment holds {held:?}"
            ));
        }
    }
    world.socket.close();
    Ok(built)
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale built <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args
        .get(2)
        .map_or_else(
            || std::env::temp_dir().join("device-harness"),
            PathBuf::from,
        )
        .join(format!("built-{}", std::process::id()));
    let measured = std::fs::create_dir_all(dir.parent().unwrap_or(&dir))
        .and_then(|()| std::fs::create_dir(&dir))
        .map_err(|error| format!("{}: {error}", dir.display()))
        .and_then(|()| {
            let measured = measured(pack, program, &dir);
            std::fs::remove_dir_all(&dir).ok();
            measured
        });
    let built = match measured {
        Ok(built) => built,
        Err(error) => {
            eprintln!("built: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "built {}",
        serde_json::json!({
            "handler": built.handler, "client": built.client, "sorted": built.sorted,
            "missed": built.missed, "refused": built.refused,
        })
    );
    let passes = [
        (
            "strings a handler builds around a row's id that a device reads apart from its own",
            "reads",
            built.handler.len(),
            0,
        ),
        (
            "strings a client builds around a row's id that the deployment holds apart from its own",
            "strings",
            built.client.len(),
            0,
        ),
        (
            "strings a handler builds of two sorted ids that a device reads apart from its own",
            "reads",
            built.sorted.len(),
            0,
        ),
        (
            "pairs held in two v.id fields that a device misses, asked either way round",
            "reads",
            built.missed.len(),
            0,
        ),
        (
            "rows the deployment holds of a pair two devices each opened offline",
            "rows",
            built.opened,
            1,
        ),
        (
            "inserts into a table declaring a v.record keyed by v.id that the deployment refuses",
            "inserts",
            built.refused.len(),
            0,
        ),
    ]
    .map(|(name, unit, count, bound)| bench_trace::exact("", name, unit, count as u64, bound));
    if passes.into_iter().all(|pass| pass) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
