//! `stored <pack> <socket> [dir]`: a file a replicated mutation stores, carried by its push, over
//! the bench application's deployment in process as `paired.rs` plays it. Alice's device, its
//! replica keyed by its slot (docs/spec/fields/ids.yaml, Owner), runs `attachments:store`, which
//! stores a file with `ctx.storage.store` and inserts a row naming it. Its upload binds the file
//! to her replica, and the replay the push carries holds it under that replica whatever writer the
//! push names (docs/spec/files/storage.yaml, Replayed; docs/spec/sync/push.yaml, Sent): the
//! deployment holds the row, naming the file.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bench_trace::gate;
use binding::CallKind;
use value::Value;

use super::{Driven, Peer, Socket, World, object};

const RUN: &str = "stored";

/// The deployment's rows of the run that name a file, once the device's push settled.
fn measured(pack: &str, program: &str, dir: &Path) -> Result<usize, String> {
    let mut world = World {
        socket: Socket::open(program)?,
        peers: Vec::new(),
        links: BTreeMap::new(),
        dialers: BTreeSet::new(),
        next: 1,
        dials: 0,
        dialed: BTreeMap::new(),
        unlinked: 0,
        transmitted: 0,
        keyed: (0, 0),
        sent: BTreeMap::new(),
        late: None,
    };
    let mut alice = Peer::new("alice", 1, Driven::apart(pack, &dir.join("alice"))?);
    alice.boot()?;
    world.peers.push(alice);
    world.settle()?;
    world.call(
        0,
        CallKind::Mutation,
        "attachments:store",
        &object(&[
            ("run", Value::String(RUN.to_owned())),
            ("n", Value::Float64(0.0)),
            ("bytes", Value::Bytes(vec![7; 64])),
            ("type", Value::String(String::new())),
        ]),
    )?;
    world.settle()?;
    let filed = world
        .socket
        .rows("attachments")?
        .iter()
        .filter(|row| row["run"] == RUN && row["file"].is_string())
        .count();
    world.socket.close();
    Ok(filed)
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale stored <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness").join("stored"),
        PathBuf::from,
    );
    let measured = measured(pack, program, &dir);
    std::fs::remove_dir_all(&dir).ok();
    let filed = match measured {
        Ok(filed) => filed,
        Err(error) => {
            eprintln!("stored: {error}");
            return ExitCode::FAILURE;
        }
    };
    let pass = filed == 1;
    println!(
        "{}",
        gate(
            "core stored file",
            "rows a keyed replica's mutation inserted naming the file it stored",
            "rows",
            (1, 1),
            (filed as u64, filed as u64),
            "= 1",
            pass
        )
    );
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
