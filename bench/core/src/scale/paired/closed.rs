//! `closed <pack> <socket> [dir]`: a forwarded call waiting at its barrier while its host closes,
//! over the bench application's deployment in process as `paired.rs` plays it. Alice claims row 0
//! of a run offline, so its push waits unsent, then claims the row again, refused where it is
//! taken: her device's run throws, so the deployment decides the call and it waits at the barrier
//! of the push before it (docs/spec/mutations/online.yaml, Offline). Her host closes the store.
//! The close answers the call as it answers every unanswered call, and keeps it: her next launch,
//! online, sends it, and the deployment refuses it as taken (docs/spec/mutations/online.yaml,
//! Offline; docs/spec/storage/outbox.md, Forwarded).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bench_trace::gate;
use binding::{CallKind, CallRequest, CoreAnswer, CoreInput, Stand};
use value::Value;

use super::{Driven, Peer, Socket, World, object, request};

const RUN: &str = "closed";

/// What the device and the deployment showed at each step.
struct Closed {
    /// What the call answered before its host closed the store.
    early: Option<String>,
    /// What the call answered once its host closed the store.
    answered: Option<String>,
    /// The claims the deployment ran of the call once the store opened again online.
    relaunched: usize,
}

/// The forwards of `reads:claim` the deployment ran and refused.
fn claimed(socket: &mut Socket) -> Result<usize, String> {
    Ok(socket
        .refused()?
        .iter()
        .filter(|forward| forward["path"] == "reads:claim")
        .count())
}

fn claim(body: &str, refuse: bool) -> Value {
    object(&[
        ("run", Value::String(RUN.to_owned())),
        ("n", Value::Float64(0.0)),
        ("body", Value::String(body.to_owned())),
        ("refuse", Value::Boolean(refuse)),
    ])
}

fn measured(pack: &str, program: &str, dir: &Path) -> Result<Closed, String> {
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
    let peer = world.peers.first_mut().ok_or("no device")?;
    peer.online = false;
    peer.driven
        .drive(vec![CoreInput::Network { online: false }])?;
    world.call(0, CallKind::Mutation, "reads:claim", &claim("first", false))?;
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
    world.settle()?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    let early = peer.driven.settled(call).map(|answer| kind(&answer));
    let close = peer.driven.next_call();
    peer.driven.drive(vec![CoreInput::Close { call: close }])?;
    let answered = peer.driven.settled(call).map(|answer| kind(&answer));
    world.relaunched(0, true, &mut |mut driven| {
        driven.relaunch_between(true, &|_| Ok(()))?;
        Ok(driven)
    })?;
    world.settle()?;
    let relaunched = claimed(&mut world.socket)?;
    world.socket.close();
    Ok(Closed {
        early,
        answered,
        relaunched,
    })
}

fn kind(answer: &CoreAnswer) -> String {
    match answer {
        CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure } => format!(
            "{} {}",
            failure.code.as_deref().unwrap_or("uncoded"),
            failure.message
        ),
        CoreAnswer::Left => "left".to_owned(),
        CoreAnswer::Returned { .. } => "returned".to_owned(),
        _ => "other".to_owned(),
    }
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale closed <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness").join("closed"),
        PathBuf::from,
    );
    let measured = measured(pack, program, &dir);
    std::fs::remove_dir_all(&dir).ok();
    let closed = match measured {
        Ok(closed) => closed,
        Err(error) => {
            eprintln!("closed: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "closed {}",
        serde_json::json!({
            "early": closed.early,
            "answered": closed.answered,
            "relaunched": closed.relaunched,
        })
    );
    let unanswered = closed
        .answered
        .as_deref()
        .is_some_and(|answer| answer.starts_with("EMBEDDED_CLOSED"));
    let passes = [
        (
            "forwarded calls at their barrier answered before their host closes",
            u64::from(closed.early.is_some()),
            0,
        ),
        (
            "forwarded calls at their barrier the close answers as unanswered",
            u64::from(unanswered),
            1,
        ),
        (
            "forwarded calls the deployment runs once their store opens again online",
            closed.relaunched as u64,
            1,
        ),
    ]
    .map(|(name, count, bound)| {
        let pass = count == bound;
        println!(
            "{}",
            gate(
                "core close forwarded",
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
