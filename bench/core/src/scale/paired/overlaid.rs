//! `overlaid <pack> <socket> [dir]`: rows a device holds whole again, their plain hash as it held
//! it, while its store shows them otherwise than the deployment does, over the bench application's
//! deployment in process as `paired.rs` plays it, at `N` rows and `10N`. Alice makes the rows, each
//! with a collaborative text whose cells are hers and a `v.id` field, and Bob's device lists them,
//! then holds each row again by its own query, which answers it whole. Of a second run's rows Bob
//! edits each while the deployment leaves his pushes unanswered; a write beside them answers his
//! list again, and he holds each again by its own query.
//! Each time nothing the deployment holds of a row changed, so the store writes none of them
//! (docs/spec/sync/pages.yaml, Unchanged), and the compare costs each row the same at both sizes.

use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::Ordering::Relaxed;

use binding::CallKind;
use value::Value;

use super::{Driven, Peer, World, object};
use crate::scale::scratch;

const RUN: &str = "overlaid";
const N: u32 = 10;
const PUSH: &str = "embedded:push";

/// The compares a step made: rows, rows written, hosted id lookups, value decodes.
fn compared(step: &mut dyn FnMut() -> Result<(), String>) -> Result<[u64; 4], String> {
    let before = storage::HELD_COMPARED
        .each_ref()
        .map(|count| count.load(Relaxed));
    step()?;
    let mut after = storage::HELD_COMPARED
        .each_ref()
        .map(|count| count.load(Relaxed));
    for (count, was) in after.iter_mut().zip(before) {
        *count -= was;
    }
    Ok(after)
}

fn text(value: &str) -> Value {
    Value::String(value.to_owned())
}

fn ids(world: &mut World, at: usize, run: &str) -> Result<Vec<String>, String> {
    match world.call(
        at,
        CallKind::Query,
        "nests:list",
        &object(&[("run", text(run))]),
    )? {
        Value::Array(rows) => rows
            .iter()
            .map(|row| {
                row.get("_id")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .ok_or_else(|| "a row reads no id".to_owned())
            })
            .collect(),
        read => Err(format!("nests:list answers device {at} {read:?}")),
    }
}

/// Device 1 holds each row again by `nests:get` at `n`: its first answer names the row whole.
fn got(world: &mut World, run: &str, count: u32) -> Result<(), String> {
    for n in 0..count {
        let args = object(&[("run", text(run)), ("n", Value::Float64(f64::from(n)))]);
        world.call(1, CallKind::Query, "nests:get", &args)?;
    }
    Ok(())
}

fn seeded(world: &mut World, run: &str, count: u32) -> Result<Vec<String>, String> {
    world.call(
        0,
        CallKind::Mutation,
        "nests:seed",
        &object(&[
            ("run", text(run)),
            ("from", Value::Float64(0.0)),
            ("count", Value::Float64(f64::from(count))),
            ("body", text("x")),
        ]),
    )?;
    world.settle()?;
    let rows = ids(world, 1, run)?;
    if rows.len() == count as usize {
        Ok(rows)
    } else {
        Err(format!("bob lists {} rows of {count}", rows.len()))
    }
}

fn measured(pack: &str, program: &str, dir: &Path) -> Result<Vec<(String, [u64; 4])>, String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    let mut bob = Peer::new("bob", 2, Driven::apart(pack, &dir.join("bob"))?);
    bob.boot()?;
    world.peers.push(bob);
    world.settle()?;
    let mut steps = Vec::new();
    for count in [N, 10 * N] {
        let run = format!("{RUN}-cells-{count}");
        seeded(&mut world, &run, count)?;
        let cells = compared(&mut || {
            got(&mut world, &run, count)?;
            world.settle()
        })?;
        steps.push((format!("{count} rows of foreign cells, held again"), cells));
        let run = format!("{RUN}-pending-{count}");
        let rows = seeded(&mut world, &run, count)?;
        world.socket.withhold(PUSH);
        for id in &rows {
            let args = object(&[("id", text(id)), ("into", text(id))]);
            world.loaded(1, CallKind::Mutation, "nests:echo", &args)?;
        }
        world.settle()?;
        if world.socket.withholds() == 0 {
            return Err("bob's device sends no push to hold".to_owned());
        }
        let listed = compared(&mut || {
            let one = serde_json::json!({ "run": run, "from": count, "count": 1, "body": "x" });
            world.socket.write("nests:seed", &one)?;
            world.settle()
        })?;
        steps.push((format!("{count} rows edited unsent, listed again"), listed));
        let held = compared(&mut || {
            got(&mut world, &run, count)?;
            world.settle()
        })?;
        steps.push((format!("{count} rows edited unsent, held again"), held));
        let bob = world.peers.get_mut(1).ok_or("no bob")?;
        world.socket.unwithhold(&mut bob.driven)?;
        world.settle()?;
    }
    world.socket.close();
    Ok(steps)
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale overlaid <pack> <socket> [dir]");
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
    let steps = match measured {
        Ok(steps) => steps,
        Err(error) => {
            eprintln!("{RUN}: {error}");
            return ExitCode::FAILURE;
        }
    };
    let mut held = true;
    for (step, [rows, written, reads, decodes]) in &steps {
        println!(
            "{RUN} {step}: {rows} compared, {written} written, {reads} id lookups, {decodes} decodes"
        );
        held &= bench_trace::exact(
            "",
            &format!("rows answered again whole, unchanged, that the store writes ({step})"),
            "rows",
            *written,
            0,
        );
    }
    if held {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
