//! `lost <pack> <socket> [dir]`: calls that landed, lost their answer, then saw their store emptied,
//! over the bench application's deployment in process as `paired.rs` plays it, each on a device
//! whose replica is keyed by its slot (docs/spec/fields/ids.yaml, Owner). The deployment runs the
//! call and the socket dies before the device hears anything of it; the app relaunches over a store
//! its layout cannot read, so the open empties it and the outbox replays the call
//! (docs/spec/storage/outbox.md, Recovery, Reconcile) under the name its replica was admitted
//! under, which the deployment names (docs/spec/storage/outbox.md, Named), so the deployment
//! answers it from the receipt it filed (docs/spec/storage/outbox.md, Twice;
//! docs/spec/mutations/admission.yaml, Resend).
//!
//! - `core lost answer`: a call its device ran (`attachments:attach`), replayed under its claim:
//!   the deployment files no receipt again, and the row stands once.
//! - `core lost forward`: a call the deployment decides (`reads:claim` of a row the device holds
//!   and the deployment no longer does, so the device's run refuses it), forwarded again: the
//!   deployment refuses none of it.
//! - `core lost unnamed`: a call its device ran, whose replay asks the name its replica was
//!   admitted under of a deployment that fails every such pull: the device's replication ends
//!   `EMBEDDED_REPLICATION`, and nothing replays under a name the deployment never gave.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bench_trace::gate;
use binding::{CallKind, CallRequest, CoreInput, Stand};
use value::Value;

use super::{Driven, Peer, Socket, World, object, request};

const RUN: &str = "lost";

/// One case's counts: `(name, unit, count, bound)` each.
type Counted = Vec<(&'static str, &'static str, u64, u64)>;
/// One case: its gate item and its harness.
type Case = (
    &'static str,
    fn(&str, &str, &Path) -> Result<Counted, String>,
);

fn world(program: &str) -> Result<World, String> {
    Ok(World {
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
    })
}

/// Alice's device calls `name` with `args`, the deployment runs it and the device hears nothing;
/// the app relaunches over a store its layout cannot read and settles. The pushes the deployment
/// ran since the relaunch.
fn severed(world: &mut World, name: &str, args: &Value) -> Result<Vec<serde_json::Value>, String> {
    severed_failing(world, name, args, None)
}

/// [`severed`], every pull of `failing` failing untyped from the relaunch on.
fn severed_failing(
    world: &mut World,
    name: &str,
    args: &Value,
    failing: Option<&str>,
) -> Result<Vec<serde_json::Value>, String> {
    let peer = world.peers.first_mut().ok_or("no device")?;
    let call = peer.driven.next_call();
    let stand = Stand::Provider {
        provider: peer.provider,
    };
    peer.driven.drive(vec![CoreInput::Call {
        call,
        request: CallRequest {
            stand,
            ..request(CallKind::Mutation, name, args)
        },
    }])?;
    world.socket.seat(peer.session);
    if !world.socket.severed(&mut peer.driven)? {
        return Err(format!("{name}: its push was never sent"));
    }
    let before = world.socket.pushes()?.len();
    if let Some(kind) = failing {
        world.socket.fail(Some(kind))?;
    }
    world.relaunched(0, true, &mut |mut driven| {
        driven.unlaid()?;
        driven.relaunch_between(true, &|_| Ok(()))?;
        Ok(driven)
    })?;
    world.settle()?;
    let pushes = world.socket.pushes()?;
    Ok(pushes.get(before..).unwrap_or_default().to_vec())
}

fn alice(world: &mut World, pack: &str, dir: &Path) -> Result<(), String> {
    let mut alice = Peer::new("alice", 1, Driven::apart(pack, &dir.join("alice"))?);
    alice.boot()?;
    world.peers.push(alice);
    world.settle()
}

/// `core lost answer`
fn answer(pack: &str, program: &str, dir: &Path) -> Result<Counted, String> {
    let mut world = world(program)?;
    alice(&mut world, pack, dir)?;
    let replayed = severed(
        &mut world,
        "attachments:attach",
        &object(&[
            ("run", Value::String(RUN.to_owned())),
            ("n", Value::Float64(0.0)),
        ]),
    )?;
    let sum = |count: &dyn Fn(&serde_json::Value) -> Option<u64>| {
        replayed.iter().filter_map(count).sum::<u64>()
    };
    let rows = world
        .socket
        .rows("attachments")?
        .iter()
        .filter(|row| row["run"] == RUN)
        .count() as u64;
    world.socket.close();
    Ok(vec![
        (
            "records the emptied store replayed",
            "records",
            sum(&|push| push["sent"].as_u64()),
            1,
        ),
        (
            "receipts the deployment filed again for a call it answered",
            "receipts",
            sum(&|push| push["tabled"]["written"]["receipts"].as_u64()),
            0,
        ),
        ("rows the call stands as", "rows", rows, 1),
    ])
}

fn claim(body: &str, refuse: bool) -> Value {
    object(&[
        ("run", Value::String(RUN.to_owned())),
        ("n", Value::Float64(0.0)),
        ("body", Value::String(body.to_owned())),
        ("refuse", Value::Boolean(refuse)),
    ])
}

/// `core lost forward`
fn forward(pack: &str, program: &str, dir: &Path) -> Result<Counted, String> {
    let mut world = world(program)?;
    alice(&mut world, pack, dir)?;
    world.call(0, CallKind::Mutation, "reads:claim", &claim("first", false))?;
    world
        .socket
        .write("reads:remove", &serde_json::json!({ "run": RUN, "n": 0.0 }))?;
    severed(&mut world, "reads:claim", &claim("second", true))?;
    let refused = world
        .socket
        .refused()?
        .iter()
        .filter(|forward| forward["path"] == "reads:claim")
        .count() as u64;
    let bodies: Vec<String> = world
        .socket
        .rows("reads")?
        .iter()
        .filter(|row| row["run"] == RUN)
        .filter_map(|row| row["body"].as_str().map(str::to_owned))
        .collect();
    world.socket.close();
    Ok(vec![
        (
            "forwards the deployment refused of a call it applied",
            "calls",
            refused,
            0,
        ),
        (
            "rows the forwarded call stands as",
            "rows",
            u64::from(bodies == ["second"]),
            1,
        ),
    ])
}

/// `core lost unnamed`
fn unnamed(pack: &str, program: &str, dir: &Path) -> Result<Counted, String> {
    let mut world = world(program)?;
    alice(&mut world, pack, dir)?;
    let replayed = severed_failing(
        &mut world,
        "attachments:attach",
        &object(&[
            ("run", Value::String(RUN.to_owned())),
            ("n", Value::Float64(0.0)),
        ]),
        Some("admitted"),
    )?;
    let ended = world.peers.first().map_or(0, |peer| {
        peer.ended
            .iter()
            .filter(|ended| ended.starts_with("EMBEDDED_REPLICATION "))
            .count() as u64
    });
    world.socket.close();
    Ok(vec![
        (
            "typed failures that ended the device's replication",
            "failures",
            ended,
            1,
        ),
        (
            "records replayed under a name the deployment never gave",
            "records",
            replayed
                .iter()
                .filter_map(|push| push["sent"].as_u64())
                .sum(),
            0,
        ),
    ])
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale lost <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness").join("lost"),
        PathBuf::from,
    );
    let cases: [Case; 3] = [
        ("core lost answer", answer),
        ("core lost forward", forward),
        ("core lost unnamed", unnamed),
    ];
    let mut pass = true;
    for (item, case) in cases {
        let at = dir.join(item.replace(' ', "-"));
        let measured = case(pack, program, &at);
        std::fs::remove_dir_all(&at).ok();
        let counted = match measured {
            Ok(counted) => counted,
            Err(error) => {
                eprintln!("{item}: {error}");
                pass = false;
                continue;
            }
        };
        for (name, unit, count, bound) in counted {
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
            pass &= held;
        }
    }
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
