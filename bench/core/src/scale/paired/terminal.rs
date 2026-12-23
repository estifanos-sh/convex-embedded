//! `terminal <pack> <socket> [dir]`: replication ended by an answer the device cannot take, over
//! the bench application's deployment in process as `paired.rs` plays it
//! (docs/spec/sync/replication.yaml, Terminal). The deployment fails every push untyped while Alice
//! writes, so the stub her record is sent as fails too, which no record explains: replication ends
//! `EMBEDDED_INVARIANT`, told her host once, the record kept queued (docs/spec/sync/push.yaml,
//! Untyped), and her driver dials nothing while it stays ended, though the deployment takes pushes
//! again. The network coming back meets the deployment again: the write lands once.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::CallKind;
use value::Value;

use super::{World, object};

const RUN: &str = "terminal";

/// The rows of the run the deployment holds.
fn rows(world: &mut World) -> Result<u64, String> {
    Ok(world
        .socket
        .rows("attachments")?
        .iter()
        .filter(|row| row["run"] == RUN)
        .count() as u64)
}

fn measured(
    pack: &str,
    program: &str,
    dir: &Path,
) -> Result<Vec<(&'static str, &'static str, u64, u64)>, String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    world.socket.fail(Some("embedded:push"))?;
    world.call(
        0,
        CallKind::Mutation,
        "attachments:attach",
        &object(&[
            ("run", Value::String(RUN.to_owned())),
            ("n", Value::Float64(0.0)),
        ]),
    )?;
    world.settle()?;
    world.socket.fail(None)?;
    let connects = world.socket.connects;
    world.settle()?;
    let dialed = u64::from(world.socket.connects - connects);
    let ended = rows(&mut world)?;
    let told = world.peers.first().map_or(0, |peer| {
        peer.ended
            .iter()
            .filter(|ended| ended.starts_with("EMBEDDED_INVARIANT"))
            .count() as u64
    });
    world.network(0, false)?;
    world.network(0, true)?;
    let landed = rows(&mut world)?;
    world.socket.close();
    Ok(vec![
        (
            "endings told the host EMBEDDED_INVARIANT",
            "endings",
            told,
            1,
        ),
        (
            "sockets dialed while replication stayed ended",
            "dials",
            dialed,
            0,
        ),
        (
            "rows the write stands as while replication stayed ended",
            "rows",
            ended,
            0,
        ),
        (
            "rows the write stands as once the network came back",
            "rows",
            landed,
            1,
        ),
    ])
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale terminal <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness").join("terminal"),
        PathBuf::from,
    );
    let measured = measured(pack, program, &dir);
    std::fs::remove_dir_all(&dir).ok();
    let counted = match measured {
        Ok(counted) => counted,
        Err(error) => {
            eprintln!("terminal: {error}");
            return ExitCode::FAILURE;
        }
    };
    let mut pass = true;
    for (name, unit, count, bound) in counted {
        pass &= bench_trace::exact("core terminal ended", name, unit, count, bound);
    }
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
