//! `parked <pack> <socket> [dir]`: a device action's replicated `runMutation` that waits on keys
//! the device has not loaded, over the bench application's deployment in process as `paired.rs`
//! plays it. Bob seats himself in a sealed vault and stashes a secret in it; his network drops and
//! returns, and before his keys answer again his device action `local/spreads:repay` sets the
//! secret's pay, a sealed argument: its `vaults:repay` waits (docs/spec/fields/sealed.yaml,
//! Unkeyed; docs/spec/runtime/kernel.yaml, Awaited, Loaded). He then calls `spreads:seed`, a write
//! made after it. His device pushes the pay before the later write, as it called them, once, under
//! the mutation id its wait was laid under: a crash while it waits keeps it, and a relaunch after it
//! landed pushes it no second time (docs/spec/storage/outbox.md, Parked). Where the deployment
//! refuses it after its action ended across a crash, Bob's device keeps it as a `rejected` revision
//! of the secret (docs/spec/mutations/revisions.yaml, Called; Principle 5).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bench_trace::gate;
use binding::{CallKind, CoreInput};
use value::Value;

use super::{Driven, Peer, Socket, World, object, request, token};

const RUN: &str = "parked";
const LATER: &str = "parked-later";
const REPAID: &str = "vaults:repay";

/// How the run ends while the pay waits.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Close {
    /// Bob's device relaunches cleanly once the pay landed.
    Kept,
    /// Bob's device crashes while the pay waits.
    Crashed,
    /// The deployment flagged the run, so it refuses the pay, and Bob's device crashes while it
    /// waits.
    Refused,
}

/// What Bob's device pushed, and what it kept of the secret.
struct Pushed {
    /// The functions of the records his pushes carried, in the order they were sent.
    order: Vec<String>,
    /// The mutation ids the pay's records were pushed under.
    ids: Vec<String>,
    /// The codes of the secret's `rejected` revisions his device holds.
    rejected: Vec<String>,
}

fn drive(world: &mut World, kind: CallKind, name: &str, args: &Value) -> Result<(), String> {
    let peer = world.peers.get_mut(1).ok_or("no bob")?;
    let call = peer.driven.next_call();
    peer.driven.drive(vec![CoreInput::Call {
        call,
        request: request(kind, name, args),
    }])
}

fn text(value: &str) -> Value {
    Value::String(value.to_owned())
}

/// The functions Bob's pushes carried in order, and the mutation ids the pay was pushed under.
fn pushes(world: &mut World) -> (Vec<String>, Vec<String>) {
    let (mut order, mut ids) = (Vec::new(), Vec::new());
    for frame in world
        .socket
        .heard
        .take()
        .unwrap_or_default()
        .iter()
        .filter_map(|text| serde_json::from_str::<serde_json::Value>(text).ok())
        .filter(|frame| frame["type"] == "Mutation" && frame["udfPath"] == "embedded:push")
    {
        let record = &frame["args"][0]["request"]["record"];
        let Some(function) = record["n"].as_str() else {
            continue;
        };
        if function == REPAID {
            ids.push(record["s"].as_str().unwrap_or_default().to_owned());
        }
        if order.last().is_none_or(|last| last != function) {
            order.push(function.to_owned());
        }
    }
    (order, ids)
}

fn measured(pack: &str, program: &str, dir: &Path, close: Close) -> Result<Pushed, String> {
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
    let ran = (|| -> Result<Pushed, String> {
        for (user, name) in [(1, "alice"), (2, "bob")] {
            let mut peer = Peer::new(name, user, Driven::apart(pack, &dir.join(name))?);
            peer.token = token(name);
            peer.boot()?;
            world.peers.push(peer);
        }
        world.settle()?;
        if close == Close::Refused {
            world.call(
                0,
                CallKind::Mutation,
                "notes:flag",
                &object(&[("run", text(RUN))]),
            )?;
        }
        let created = world.call(
            1,
            CallKind::Mutation,
            "vaults:create",
            &object(&[
                ("run", text(RUN)),
                (
                    "pay",
                    object(&[("owner", text("bob")), ("salary", Value::Float64(1.0))]),
                ),
            ]),
        )?;
        let field = |name: &str| {
            created
                .get(name)
                .cloned()
                .ok_or_else(|| format!("vaults:create answered no {name}"))
        };
        let (vault, secret) = (field("vault")?, field("secret")?);
        world.settle()?;
        world.socket.heard = Some(Vec::new());
        world.peers.get_mut(1).ok_or("no bob")?.driven.drive(vec![
            CoreInput::Network { online: false },
            CoreInput::Network { online: true },
        ])?;
        drive(
            &mut world,
            CallKind::Action,
            "local/spreads:repay",
            &object(&[
                ("secret", secret.clone()),
                ("vault", vault),
                ("run", text(RUN)),
                ("salary", Value::Float64(2.0)),
            ]),
        )?;
        drive(
            &mut world,
            CallKind::Mutation,
            "spreads:seed",
            &object(&[("run", text(LATER)), ("n", Value::Float64(1.0))]),
        )?;
        if close != Close::Kept {
            world.relaunched(1, true, &mut |driven| driven.relaunch_crashed(true))?;
        }
        world.settle()?;
        if close == Close::Kept {
            world.restart_between(1, true, &|_| Ok(()))?;
        }
        let (order, ids) = pushes(&mut world);
        let history = world.call(
            1,
            CallKind::Query,
            "vaults:history",
            &object(&[("secret", secret)]),
        )?;
        let rejected = history
            .get("page")
            .and_then(Value::as_array)
            .map_or_else(Vec::new, |page| {
                page.iter().filter_map(super::oracle::rejected).collect()
            });
        Ok(Pushed {
            order,
            ids,
            rejected,
        })
    })();
    world.socket.close();
    ran
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale parked <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness").join("parked"),
        PathBuf::from,
    );
    let runs = [Close::Kept, Close::Crashed, Close::Refused].map(|close| {
        let at = dir.join(match close {
            Close::Kept => "kept",
            Close::Crashed => "crashed",
            Close::Refused => "refused",
        });
        let measured = measured(pack, program, &at, close);
        std::fs::remove_dir_all(&at).ok();
        measured
    });
    let [kept, crashed, refused] = match runs {
        [Ok(kept), Ok(crashed), Ok(refused)] => [kept, crashed, refused],
        [Err(error), _, _] | [_, Err(error), _] | [_, _, Err(error)] => {
            eprintln!("parked: {error}");
            return ExitCode::FAILURE;
        }
    };
    let shown = |pushed: &Pushed| serde_json::json!({ "order": pushed.order, "ids": pushed.ids, "rejected": pushed.rejected });
    println!(
        "parked {}",
        serde_json::json!({ "kept": shown(&kept), "crashed": shown(&crashed), "refused": shown(&refused) })
    );
    let overtaken = |pushed: &Pushed| {
        let waited = pushed.order.iter().position(|function| function == REPAID);
        let later = pushed
            .order
            .iter()
            .position(|function| function == "spreads:seed");
        waited.is_none_or(|waited| later.is_some_and(|later| later < waited))
    };
    let passes = [
        (
            "an action's waiting write pushed after a write its device called later",
            u64::from(overtaken(&kept)) + u64::from(overtaken(&crashed)),
            0,
        ),
        (
            "an action's waiting write pushed after its device crashed",
            crashed.ids.len() as u64,
            1,
        ),
        (
            "pushes of an action's waiting write, its device relaunched after",
            kept.ids.len() as u64,
            1,
        ),
        (
            "rejected revisions of a waiting write refused after its action ended",
            refused.rejected.len() as u64,
            1,
        ),
    ]
    .map(|(name, count, bound)| {
        let pass = count == bound;
        println!(
            "{}",
            gate(
                "core parked action",
                name,
                "calls",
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
