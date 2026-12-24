//! `rejoined <pack> <socket> [dir]`: a page's replays answered from their receipts, over the bench
//! application's deployment in process as `paired.rs` plays it. Bob's page carries what it posted
//! to its next worker: its client calls `spreads:seed` `n` times under its own mutation ids and
//! each commits, its answer kept as the client's receipt (docs/spec/runtime/tabs.yaml, Receipt).
//! A second worker attaches for the page and replays every one of them as a provider whose sign-in
//! its host has not answered, so each waits laid in the outbox for that admission
//! (docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/outbox.md, Parked); once the token
//! names Bob, each is answered from its receipt and runs nothing. A laid call settled leaves no
//! row behind it, on the live core or after a relaunch (docs/spec/storage/outbox.md, Parked, Live).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CallRequest, CoreAnswer, CoreEffect, CoreInput, Replay, Replays, Stand};
use value::Value;

use super::parked::{booted, text};
use super::{World, object, request};

pub(super) const RUN: &str = "rejoined";
const CLIENT: &str = "page";

/// What the device's outbox and the deployment held once the replays were answered.
struct Rejoined {
    /// The outbox's rows once every replay was laid, before the token named Bob.
    laid: u64,
    /// The replays answered with the very id their original returned.
    answered: u64,
    /// The outbox's rows on the live core once the world was quiet.
    live: u64,
    /// Its rows once the device relaunched and settled.
    relaunched: u64,
    /// The rows the deployment holds of the run, the originals' two each and nothing else.
    rows: u64,
}

pub(super) fn attached(
    world: &mut World,
    worker: &str,
    generation: i64,
    mutations: &[String],
) -> Result<u32, String> {
    let peer = world.peers.get_mut(1).ok_or("no bob")?;
    let call = peer.driven.next_call();
    peer.driven.drive(vec![CoreInput::Attach {
        call,
        worker: worker.to_owned(),
        client: CLIENT.to_owned(),
        generation,
        hosted: true,
        carries: true,
        held: false,
        reset: false,
        landed: None,
        carried: mutations
            .iter()
            .map(|mutation| binding::Carried {
                kind: Replays::Mutation,
                sent: true,
                mutation_id: Some(mutation.clone()),
                fresh: false,
                owner: CLIENT.to_owned(),
            })
            .collect(),
    }])?;
    match peer.driven.settled(call) {
        Some(CoreAnswer::Attached { provider, .. }) => Ok(provider),
        _ => Err(format!("{worker} attached as no provider")),
    }
}

pub(super) fn seed(at: usize, mutation: &str, provider: u32) -> CallRequest {
    CallRequest {
        stand: Stand::Provider { provider },
        replay: Some(Replay {
            mutation_id: mutation.to_owned(),
            owner: CLIENT.to_owned(),
            carried: false,
        }),
        ..request(
            CallKind::Mutation,
            "spreads:seed",
            &object(&[
                ("run", text(RUN)),
                (
                    "n",
                    Value::Float64(f64::from(u32::try_from(at).unwrap_or(0))),
                ),
            ]),
        )
    }
}

fn rejoined(pack: &str, program: &str, dir: &Path, n: usize) -> Result<Rejoined, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = replayed(&mut world, n);
    world.socket.close();
    ran
}

/// Bob's page client's writes, one under each of `mutations`, committed and settled: the id each
/// returned.
fn originals(world: &mut World, mutations: &[String]) -> Result<Vec<Value>, String> {
    attached(world, "first", 1, &[])?;
    let peer = world.peers.get_mut(1).ok_or("no bob")?;
    let own = peer.provider;
    let calls: Vec<(u32, CallRequest)> = mutations
        .iter()
        .enumerate()
        .map(|(at, mutation)| (peer.driven.next_call(), seed(at, mutation, own)))
        .collect();
    peer.driven.drive(
        calls
            .iter()
            .map(|(call, request)| CoreInput::Call {
                call: *call,
                request: request.clone(),
            })
            .collect(),
    )?;
    world.settle()?;
    let peer = world.peers.get_mut(1).ok_or("no bob")?;
    let mut answers = peer.driven.answered();
    calls
        .iter()
        .map(|(call, _)| match answers.remove(call) {
            Some(CoreAnswer::Returned { value }) => {
                Value::decode(&value).map_err(|error| error.to_string())
            }
            other => Err(format!("an original answered {other:?}")),
        })
        .collect()
}

fn replayed(world: &mut World, n: usize) -> Result<Rejoined, String> {
    let count = |count: usize| u64::try_from(count).unwrap_or(u64::MAX);
    let mutations: Vec<String> = (0..n).map(|at| format!("m{at:08}")).collect();
    let originals = originals(world, &mutations)?;
    let provider = attached(world, "second", 2, &mutations)?;
    let peer = world.peers.get_mut(1).ok_or("no bob")?;
    peer.driven.heard = Some(Vec::new());
    let auth = peer.driven.next_call();
    let mut inputs = vec![CoreInput::Auth {
        call: auth,
        provider,
        source: true,
        fresh: true,
    }];
    let replays: Vec<u32> = mutations
        .iter()
        .enumerate()
        .map(|(at, mutation)| {
            let call = peer.driven.next_call();
            inputs.push(CoreInput::Call {
                call,
                request: CallRequest {
                    replay: Some(Replay {
                        mutation_id: mutation.clone(),
                        owner: CLIENT.to_owned(),
                        carried: true,
                    }),
                    ..seed(at, mutation, provider)
                },
            });
            call
        })
        .collect();
    peer.driven.drive(inputs)?;
    let laid = peer.driven.core.live().map_err(|error| error.to_string())?;
    let heard = peer.driven.heard.replace(Vec::new()).unwrap_or_default();
    let op = heard
        .into_iter()
        .find_map(|effect| match effect {
            CoreEffect::Auth {
                op, provider: of, ..
            } if of == provider => Some(op),
            _ => None,
        })
        .ok_or("the second worker's token was never read")?;
    let token = peer.answer(op, provider, None);
    peer.driven.drive(vec![token])?;
    world.settle()?;
    let peer = world.peers.get_mut(1).ok_or("no bob")?;
    let mut answers = peer.driven.answered();
    let answered = replays
        .iter()
        .zip(&originals)
        .filter(|(call, original)| {
            matches!(answers.remove(call), Some(CoreAnswer::Returned { value })
                if Value::decode(&value).is_ok_and(|value| value == **original))
        })
        .count();
    let live = peer.driven.core.live().map_err(|error| error.to_string())?;
    world.restart(1, true, &mut |mut driven| {
        driven.relaunch_between(true, &|_| Ok(()))?;
        Ok(driven)
    })?;
    let peer = world.peers.get_mut(1).ok_or("no bob")?;
    let relaunched = peer.driven.core.live().map_err(|error| error.to_string())?;
    let rows = world
        .socket
        .rows("spreads")?
        .iter()
        .filter(|row| row["run"] == RUN)
        .count();
    Ok(Rejoined {
        laid: count(laid),
        answered: count(answered),
        live: count(live),
        relaunched: count(relaunched),
        rows: count(rows),
    })
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale rejoined <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness").join("rejoined"),
        PathBuf::from,
    );
    let n = 100;
    std::fs::create_dir_all(&dir).ok();
    let private = dir.join(format!("run-{}", std::process::id()));
    if let Err(error) = std::fs::create_dir(&private) {
        eprintln!("rejoined: {}: {error}", private.display());
        return ExitCode::FAILURE;
    }
    let ran = rejoined(pack, program, &private, n);
    std::fs::remove_dir_all(&private).ok();
    let Ok(ran) = ran.inspect_err(|error| eprintln!("rejoined: {error}")) else {
        return ExitCode::FAILURE;
    };
    println!(
        "rejoined {}",
        serde_json::json!({ "laid": ran.laid, "answered": ran.answered, "live": ran.live, "relaunched": ran.relaunched, "rows": ran.rows })
    );
    let n = u64::try_from(n).unwrap_or(u64::MAX);
    let passes = [
        (
            "replays laid",
            "outbox rows once every replay was laid",
            ran.laid,
            n,
        ),
        (
            "replays answered",
            "replays answered with their original's id",
            ran.answered,
            n,
        ),
        (
            "deployed rows",
            "rows of the run the deployment holds",
            ran.rows,
            2 * n,
        ),
        ("live rows", "outbox rows on the live core", ran.live, 0),
        (
            "relaunched rows",
            "outbox rows after a relaunch",
            ran.relaunched,
            0,
        ),
    ]
    .map(|(name, unit, count, bound)| {
        bench_trace::exact("core receipt replays", name, unit, count, bound)
    });
    if passes.into_iter().all(|pass| pass) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
