//! `restored <pack> <socket> [dir]`: a replay across a restore gap, over the bench application's
//! deployment in process as `paired.rs` plays it. Alice creates sheet `a`, the deployment is
//! exported, she creates `b`, and offline she lays `c`. The export is imported back over every
//! table (`convex import --replace-all`), so her writer's admission stands at `a`'s counter, below
//! `b`'s that her store holds answered. Online, her store meets that as another epoch, empties and
//! replays `c` under its retired writer at its own counter; every earlier counter of that writer
//! settled on her store, the deployment admits it there, once, and the world quiets
//! (docs/spec/mutations/admission.yaml, Gap; docs/spec/sync/drift.yaml, Diverged).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bench_trace::gate;
use binding::CallKind;
use value::Value;

use super::{Driven, Peer, World, object};

const RUN: &str = "restored";

/// What the world showed once Alice came back online.
struct Restored {
    /// Why the world did not quiet, if it did not.
    stalled: Option<String>,
    /// The deployment's sheets of the run, by name.
    names: Vec<String>,
}

fn create(world: &mut World, name: &str) -> Result<Option<Value>, String> {
    world.loaded(
        0,
        CallKind::Mutation,
        "structured:create",
        &object(&[
            ("run", Value::String(RUN.to_owned())),
            ("name", Value::String(name.to_owned())),
        ]),
    )
}

fn measured(pack: &str, program: &str, dir: &Path) -> Result<Restored, String> {
    let mut world = World::open(program)?;
    let mut alice = Peer::new("alice", 1, Driven::apart(pack, &dir.join("alice"))?);
    alice.boot()?;
    world.peers.push(alice);
    world.settle()?;
    create(&mut world, "a")?;
    world.socket.snapshot()?;
    create(&mut world, "b")?;
    world.network(0, false)?;
    create(&mut world, "c")?;
    world.socket.restore()?;
    let stalled = world.network(0, true).err();
    let names = world
        .socket
        .rows("sheets")?
        .iter()
        .filter(|row| row["run"] == RUN)
        .filter_map(|row| row["name"].as_str().map(str::to_owned))
        .collect();
    world.socket.close();
    Ok(Restored { stalled, names })
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale restored <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness").join("restored"),
        PathBuf::from,
    );
    let measured = measured(pack, program, &dir);
    std::fs::remove_dir_all(&dir).ok();
    let restored = match measured {
        Ok(restored) => restored,
        Err(error) => {
            eprintln!("restored: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "restored {}",
        serde_json::json!({ "stalled": restored.stalled, "names": restored.names })
    );
    let held = |name: &str| restored.names.iter().filter(|held| *held == name).count() as u64;
    let passes = [
        (
            "worlds that never quieted once the device met the restore",
            "worlds",
            u64::from(restored.stalled.is_some()),
            0,
        ),
        ("sheets the offline write landed as", "sheets", held("c"), 1),
        (
            "sheets the export held, imported back",
            "sheets",
            held("a"),
            1,
        ),
    ]
    .map(|(name, unit, count, bound)| {
        let pass = count == bound;
        println!(
            "{}",
            gate(
                "core restored replay",
                name,
                unit,
                (1, 1),
                (count, count),
                &format!("= {bound}"),
                pass
            )
        );
        pass
    });
    if passes.into_iter().all(|pass| pass) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
