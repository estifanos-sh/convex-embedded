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
//! - `core lost relaunched`: calls its device ran offline under a writer the deployment never
//!   admitted, one inserting a row and one inserting a row with a collaborative text, its store
//!   emptied before they were sent: each replays under its claim's writer and key, the ids it
//!   minted owned by that writer's prefix, and each row stands once, the text whole.
//! - `core lost renamed`: a call its device ran offline under a writer the deployment never
//!   admitted, replayed under the device's own writer, whose answer is lost and whose store empties
//!   again: the second replay claims the writer the first ran under, and the row stands once.
//! - `core lost reforwarded`: the same of a call the deployment decides, forwarded offline over
//!   a row the deployment removed before it ran: the second forward names the writer the first ran
//!   under, and the deployment refuses none of it.
//! - `core lost reordered`: a call its device ran offline under a writer the deployment never
//!   admitted, then a call the deployment decides that reads its row, forwarded offline, the store
//!   emptied twice before either was sent: the call replays before the forward, which the
//!   deployment refuses over the call's row (docs/spec/storage/outbox.md, Reconcile).
//! - `core lost unnamed`: a call the deployment decides, forwarded offline, its store emptied, whose
//!   forward asks the name its replica was admitted under of a deployment that fails every such
//!   pull: the device's replication ends `EMBEDDED_REPLICATION`, and nothing stands under a name
//!   the deployment never gave.
//! - `core lost foreign`: the same, the deployment answering that another identity was admitted
//!   under the replica: replication ends `EMBEDDED_REPLICATION` and the forward is never renamed.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bench_trace::gate;
use binding::{CallKind, CallRequest, CoreInput, Stand};
use value::Value;

use super::{Cut, Dies, Driven, Peer, Severs, Socket, World, object, request};

const RUN: &str = "lost";
const TITLE: &str = "a title written offline";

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
    if !world.socket.severed(&mut peer.driven, Severs::Carried)? {
        return Err(format!("{name}: its push was never sent"));
    }
    let before = world.socket.pushes()?.len();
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

/// The app relaunches online over a store its layout cannot read.
fn emptied(world: &mut World) -> Result<(), String> {
    world.relaunched(0, true, &mut |mut driven| {
        driven.unlaid()?;
        driven.relaunch_between(true, &|_| Ok(()))?;
        Ok(driven)
    })
}

/// Alice's device runs each of `calls` offline, the app relaunches online over an emptied store
/// and its socket dies at the first push `severs` names as `dies` says, the device hearing nothing
/// of it; then the store empties again and settles. The pushes the deployment ran since the first
/// relaunch.
fn renaming(
    world: &mut World,
    calls: &[(&str, Value)],
    (severs, dies): (Severs, Dies),
) -> Result<Vec<serde_json::Value>, String> {
    world.network(0, false)?;
    for (name, args) in calls {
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
    }
    let before = world.socket.pushes()?.len();
    world.socket.cut = Cut::Armed { severs, dies };
    emptied(world)?;
    world.settle()?;
    let cut = world.socket.cut == Cut::Died;
    world.socket.cut = Cut::Whole;
    if !cut {
        return Err("the emptied store's replay was never sent".to_owned());
    }
    emptied(world)?;
    world.settle()?;
    let pushes = world.socket.pushes()?;
    Ok(pushes.get(before..).unwrap_or_default().to_vec())
}

/// `core lost relaunched`
fn relaunched(pack: &str, program: &str, dir: &Path) -> Result<Counted, String> {
    let mut world = world(program)?;
    alice(&mut world, pack, dir)?;
    world.network(0, false)?;
    for (name, args) in [
        (
            "attachments:attach",
            object(&[
                ("run", Value::String(RUN.to_owned())),
                ("n", Value::Float64(0.0)),
            ]),
        ),
        (
            "titles:seed",
            object(&[
                ("run", Value::String(RUN.to_owned())),
                ("n", Value::Float64(0.0)),
                ("title", Value::String(TITLE.to_owned())),
            ]),
        ),
    ] {
        world.call(0, CallKind::Mutation, name, &args)?;
    }
    emptied(&mut world)?;
    world.settle()?;
    let rows = world
        .socket
        .rows("attachments")?
        .iter()
        .filter(|row| row["run"] == RUN)
        .count() as u64;
    let titles = world
        .socket
        .rows("titles")?
        .iter()
        .filter(|row| row["run"] == RUN && row["title"] == TITLE)
        .count() as u64;
    world.socket.close();
    Ok(vec![
        ("rows the call stands as", "rows", rows, 1),
        (
            "rows the field-writing call stands as, its text whole",
            "rows",
            titles,
            1,
        ),
    ])
}

/// `core lost renamed`
fn renamed(pack: &str, program: &str, dir: &Path) -> Result<Counted, String> {
    let mut world = world(program)?;
    alice(&mut world, pack, dir)?;
    let attach = object(&[
        ("run", Value::String(RUN.to_owned())),
        ("n", Value::Float64(0.0)),
    ]);
    let replayed = renaming(
        &mut world,
        &[("attachments:attach", attach)],
        (Severs::Carried, Dies::Ran { first: None }),
    )?;
    let rows = world
        .socket
        .rows("attachments")?
        .iter()
        .filter(|row| row["run"] == RUN)
        .count() as u64;
    world.socket.close();
    Ok(vec![
        (
            "receipts the deployment filed for one call",
            "receipts",
            replayed
                .iter()
                .filter_map(|push| push["tabled"]["written"]["receipts"].as_u64())
                .sum(),
            1,
        ),
        ("rows the call stands as", "rows", rows, 1),
    ])
}

/// `core lost reforwarded`
fn reforwarded(pack: &str, program: &str, dir: &Path) -> Result<Counted, String> {
    let mut world = world(program)?;
    alice(&mut world, pack, dir)?;
    renaming(
        &mut world,
        &[
            ("reads:claim", claim("first", false)),
            ("reads:claim", claim("second", true)),
        ],
        (
            Severs::Forward,
            Dies::Ran {
                first: Some(("reads:remove", serde_json::json!({ "run": RUN, "n": 0.0 }))),
            },
        ),
    )?;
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

/// `core lost reordered`
fn reordered(pack: &str, program: &str, dir: &Path) -> Result<Counted, String> {
    let mut world = world(program)?;
    alice(&mut world, pack, dir)?;
    renaming(
        &mut world,
        &[
            ("reads:claim", claim("first", false)),
            ("reads:claim", claim("second", true)),
        ],
        (Severs::Carried, Dies::Unsent),
    )?;
    let bodies: Vec<String> = world
        .socket
        .rows("reads")?
        .iter()
        .filter(|row| row["run"] == RUN)
        .filter_map(|row| row["body"].as_str().map(str::to_owned))
        .collect();
    world.socket.close();
    let stood = |body: &str| bodies.iter().filter(|each| *each == body).count() as u64;
    Ok(vec![
        ("rows the call stands as", "rows", stood("first"), 1),
        (
            "rows the forward stands as, which reads the call's row",
            "rows",
            stood("second"),
            0,
        ),
    ])
}

/// A call the deployment decides, forwarded offline over a row the deployment removed, `then` run
/// on the deployment, and the store emptied before the forward was sent: the typed failures that
/// ended the device's replication, and the rows the forward stands as.
fn forwarded_then(
    pack: &str,
    program: &str,
    dir: &Path,
    then: &mut dyn FnMut(&mut Socket) -> Result<(), String>,
) -> Result<Counted, String> {
    let mut world = world(program)?;
    alice(&mut world, pack, dir)?;
    world.call(0, CallKind::Mutation, "reads:claim", &claim("first", false))?;
    world
        .socket
        .write("reads:remove", &serde_json::json!({ "run": RUN, "n": 0.0 }))?;
    world.network(0, false)?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    let call = peer.driven.next_call();
    let stand = Stand::Provider {
        provider: peer.provider,
    };
    peer.driven.drive(vec![CoreInput::Call {
        call,
        request: CallRequest {
            stand,
            ..request(CallKind::Mutation, "reads:claim", &claim("second", true))
        },
    }])?;
    then(&mut world.socket)?;
    emptied(&mut world)?;
    world.settle()?;
    let ended = world.peers.first().map_or(0, |peer| {
        peer.ended
            .iter()
            .filter(|ended| ended.starts_with("EMBEDDED_REPLICATION "))
            .count() as u64
    });
    let stood = world
        .socket
        .rows("reads")?
        .iter()
        .filter(|row| row["run"] == RUN && row["body"] == "second")
        .count() as u64;
    world.socket.close();
    Ok(vec![
        (
            "typed failures that ended the device's replication",
            "failures",
            ended,
            1,
        ),
        (
            "rows the forward stands as under a name the deployment never gave",
            "rows",
            stood,
            0,
        ),
    ])
}

/// `core lost unnamed`
fn unnamed(pack: &str, program: &str, dir: &Path) -> Result<Counted, String> {
    forwarded_then(pack, program, dir, &mut |socket| {
        socket.fail(Some("admitted"))
    })
}

/// `core lost foreign`
fn foreign(pack: &str, program: &str, dir: &Path) -> Result<Counted, String> {
    forwarded_then(pack, program, dir, &mut Socket::foreign)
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
    let cases: [Case; 8] = [
        ("core lost answer", answer),
        ("core lost forward", forward),
        ("core lost relaunched", relaunched),
        ("core lost renamed", renamed),
        ("core lost reforwarded", reforwarded),
        ("core lost reordered", reordered),
        ("core lost unnamed", unnamed),
        ("core lost foreign", foreign),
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
