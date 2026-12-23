//! `crowded <pack> <socket> [dir]`: a row naming more rows than a Convex record holds entries,
//! over the bench application's deployment in process as `paired.rs` plays it. Alice, offline, files
//! a child naming one parent at 1,025 paths, then one naming 1,025 parents, each parent made on her
//! device; a plain write meanwhile changes the first parent's status, which the child copies, so her
//! push must answer the row it wrote. Plain Convex stores both rows, and every reference in them
//! names its parent on her device and on Bob's (docs/spec/fields/lineage.yaml, Inline).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::CallKind;
use value::Value;

use super::{Driven, Peer, World, object};

const RUN: &str = "crowded";
/// One more than the entries a Convex record holds.
const NAMED: u32 = 1_025;

/// What one crowded child came to.
struct Crowded {
    /// The children the deployment holds that name every row the call named and copy the status the
    /// plain write left.
    stored: u64,
    refused: Vec<String>,
    /// The references each device reads that name no parent it reads, one missing counted so.
    astray: [u64; 2],
}

fn listed(world: &mut World, at: usize, name: &str) -> Result<Vec<Value>, String> {
    let run = object(&[("run", Value::String(RUN.to_owned()))]);
    match world.call(at, CallKind::Query, name, &run)? {
        Value::Array(rows) => Ok(rows),
        read => Err(format!("{name} answered {read:?}")),
    }
}

/// Of the `paths` references the child holds, those device `at` reads naming no parent it reads.
fn astray(world: &mut World, at: usize, paths: usize) -> Result<u64, String> {
    let parents = listed(world, at, "settled:parents")?;
    let held: BTreeSet<&str> = parents
        .iter()
        .filter_map(|row| row.get("_id").and_then(Value::as_str))
        .collect();
    let kin = listed(world, at, "settled:kin")?;
    let named = kin.iter().flat_map(|child| {
        let also = match child.get("also") {
            Some(Value::Array(also)) => also.as_slice(),
            _ => &[],
        };
        child.get("parent").into_iter().chain(also)
    });
    let found = named
        .filter(|id| id.as_str().is_some_and(|id| held.contains(id)))
        .count();
    Ok(paths.saturating_sub(found) as u64)
}

fn crowded(
    (pack, program): (&str, &str),
    dir: &Path,
    (parents, also): (u32, u32),
) -> Result<Crowded, String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    let run = ("run", Value::String(RUN.to_owned()));
    let count = |count: u32| ("count", Value::Float64(f64::from(count)));
    world.call(
        0,
        CallKind::Mutation,
        "settled:seed",
        &object(&[run.clone(), count(parents)]),
    )?;
    world.settle()?;
    let first = world
        .socket
        .rows("parents")?
        .into_iter()
        .find(|row| row["run"] == RUN && row["n"].as_f64() == Some(0.0))
        .ok_or("the deployment holds no first parent")?["_id"]
        .clone();
    world.network(0, false)?;
    world.call(
        0,
        CallKind::Mutation,
        "settled:crowd",
        &object(&[run, count(also), ("distinct", Value::Boolean(parents > 1))]),
    )?;
    world.socket.write(
        "raw:status",
        &serde_json::json!({ "id": first, "status": "moved" }),
    )?;
    let pushed = world.socket.pushes()?.len();
    world.network(0, true)?;
    world.settle()?;
    let refused = world.socket.pushes()?[pushed..]
        .iter()
        .filter_map(|push| push["refusals"].as_array())
        .flatten()
        .map(ToString::to_string)
        .collect();
    let stored = world
        .socket
        .rows("children")?
        .iter()
        .filter(|row| {
            row["run"] == RUN
                && row["body"] == "moved"
                && row["also"].as_array().map(Vec::len) == Some(also as usize)
        })
        .count() as u64;
    let mut bob = Peer::new("bob", 2, Driven::apart(pack, &dir.join("bob"))?);
    bob.boot()?;
    world.peers.push(bob);
    world.settle()?;
    let astray = [
        astray(&mut world, 0, also as usize + 1)?,
        astray(&mut world, 1, also as usize + 1)?,
    ];
    world.socket.close();
    Ok(Crowded {
        stored,
        refused,
        astray,
    })
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale crowded <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args
        .get(2)
        .map_or_else(
            || std::env::temp_dir().join("device-harness"),
            PathBuf::from,
        )
        .join(format!("crowded-{}", std::process::id()));
    let mut passes = true;
    for (what, shape) in [
        ("one parent at 1,025 paths", (1, NAMED - 1)),
        ("1,025 parents", (NAMED, NAMED)),
    ] {
        let at = dir.join(shape.0.to_string());
        let found = std::fs::create_dir_all(&at)
            .map_err(|error| format!("{}: {error}", at.display()))
            .and_then(|()| crowded((pack, program), &at, shape));
        let found = match found {
            Ok(found) => found,
            Err(error) => {
                eprintln!("crowded {what}: {error}");
                std::fs::remove_dir_all(&dir).ok();
                return ExitCode::FAILURE;
            }
        };
        println!(
            "crowded {what} {}",
            serde_json::json!({ "stored": found.stored, "refused": found.refused,
                "astray": found.astray })
        );
        for (name, unit, count, bound) in [
            (
                "rows the deployment stores of the one filed offline",
                "rows",
                found.stored,
                1,
            ),
            (
                "pushes of that row refused",
                "refusals",
                found.refused.len() as u64,
                0,
            ),
            (
                "references its writer reads naming no parent",
                "references",
                found.astray[0],
                0,
            ),
            (
                "references another device reads naming no parent",
                "references",
                found.astray[1],
                0,
            ),
        ] {
            passes &= bench_trace::exact(
                "",
                &format!("a child naming {what}: {name}"),
                unit,
                count,
                bound,
            );
        }
    }
    std::fs::remove_dir_all(&dir).ok();
    if passes {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
