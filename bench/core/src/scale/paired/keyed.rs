//! `keyed <pack> <socket> [dir]`: a device's first key arriving over calls it never sent, over the
//! bench application's deployment in process as `paired.rs` plays it. A device whose keychain
//! refuses every read holds no device key, so its replica writes keyless; it calls offline, and the
//! app opens again offline with its keychain readable, then comes online: its replica rotates to the
//! keyed writer only once no call is unanswered (docs/spec/sync/reclaim.yaml, Rotate;
//! docs/spec/fields/ids.yaml, Owner), so the deployment admits the keyless writer with the call and
//! refuses none of it.
//!
//! - `core first key`: the call lands once, under the keyless writer, and the keyed writer is
//!   admitted after it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bench_trace::gate;
use binding::CallKind;
use value::Value;

use super::{Driven, Keychain, Peer, Socket, World, object};

const RUN: &str = "keyed";

/// The calls the deployment refused, the writers it admitted and the rows the call stands as.
fn measured(pack: &str, program: &str, dir: &Path) -> Result<(u64, u64, u64), String> {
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
    alice.keychain = Keychain::Refused;
    alice.boot()?;
    world.peers.push(alice);
    world.settle()?;
    world.network(0, false)?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    let ran = peer.driven.call(
        CallKind::Mutation,
        "attachments:attach",
        &object(&[
            ("run", Value::String(RUN.to_owned())),
            ("n", Value::Float64(0.0)),
        ]),
    )?;
    if ran.is_none() {
        return Err("attachments:attach did not run offline".to_owned());
    }
    peer.keychain = Keychain::Read;
    world.restart_between(0, false, &|_| Ok(()))?;
    world.network(0, true)?;
    let refused = world.socket.refused()?.len() as u64;
    let admitted = world
        .socket
        .pushes()?
        .iter()
        .filter_map(|push| push["tabled"]["written"]["admissions"].as_u64())
        .sum();
    let rows = world
        .socket
        .rows("attachments")?
        .iter()
        .filter(|row| row["run"] == RUN)
        .count() as u64;
    world.socket.close();
    Ok((refused, admitted, rows))
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale keyed <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness").join("keyed"),
        PathBuf::from,
    );
    let measured = measured(pack, program, &dir);
    std::fs::remove_dir_all(dir.join("alice")).ok();
    let (refused, admitted, rows) = match measured {
        Ok(measured) => measured,
        Err(error) => {
            eprintln!("core first key: {error}");
            return ExitCode::FAILURE;
        }
    };
    let item = "core first key";
    let pass = [
        ("calls the deployment refused", "calls", refused, 0),
        (
            "writers the deployment admitted, the keyless one with its call, then the keyed one",
            "writers",
            admitted,
            2,
        ),
        ("rows the call stands as", "rows", rows, 1),
    ]
    .into_iter()
    .fold(true, |pass, (name, unit, count, bound)| {
        let held = count == bound;
        println!(
            "{}",
            gate(
                item,
                name,
                unit,
                (1, 1),
                (count, count),
                &format!("= {bound}"),
                held
            )
        );
        pass && held
    });
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
