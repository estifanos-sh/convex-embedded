//! `reopened <pack> <socket> [dir]`: a forwarded call waiting at its barrier while its store ends
//! corrupt, over the bench application's deployment in process as `paired.rs` plays it. Alice
//! signs out, so the emptied store keeps the partition it stands in, and claims row 0 of a run
//! offline, so its push waits unsent, then claims the row again, refused where it is taken: her
//! device's run throws, so the deployment decides the call and it waits at the barrier of the push
//! before it (docs/spec/mutations/online.yaml, Offline). Her store's engine ends corrupt, and the
//! core empties it and reopens it in place (docs/spec/storage/end.md, Corrupt). The ended store
//! cannot name the call's barrier, a failure that ends the store, so the call is refused unsent and
//! the deployment never runs it (docs/spec/runtime/kernel.yaml, Barred; docs/spec/sync/reset.md,
//! Carried).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bench_trace::gate;
use binding::{CallKind, CallRequest, CoreAnswer, CoreInput, Stand};
use value::Value;

use super::{Driven, Peer, Socket, World, object, request};

const RUN: &str = "reopened";

/// What the device and the deployment showed once the store reopened and the device came back
/// online.
struct Reopened {
    /// What the call answered.
    answered: Option<String>,
    /// The claims the deployment ran of the call.
    sent: usize,
    /// Whether the core said its store ended for good.
    ended: bool,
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

fn measured(pack: &str, program: &str, dir: &Path) -> Result<Reopened, String> {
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
    peer.token.clear();
    let provider = peer.provider;
    let auth = peer.driven.next_call();
    peer.driven.drive(vec![CoreInput::Auth {
        call: auth,
        provider,
        source: false,
        fresh: true,
    }])?;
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
    if let Some(answer) = peer.driven.settled(call) {
        return Err(format!(
            "the claim settled before the store ended: {}",
            kind(&answer)
        ));
    }
    peer.driven.corrupted();
    peer.driven.drive(Vec::new())?;
    peer.online = true;
    peer.driven
        .drive(vec![CoreInput::Network { online: true }])?;
    world.settle()?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    let answered = peer.driven.settled(call).map(|answer| kind(&answer));
    let ended = peer.driven.ended;
    let sent = claimed(&mut world.socket)?;
    world.socket.close();
    Ok(Reopened {
        answered,
        sent,
        ended,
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
        eprintln!("usage: bench-core scale reopened <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness").join("reopened"),
        PathBuf::from,
    );
    let measured = measured(pack, program, &dir);
    std::fs::remove_dir_all(&dir).ok();
    let reopened = match measured {
        Ok(reopened) => reopened,
        Err(error) => {
            eprintln!("reopened: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "reopened {}",
        serde_json::json!({
            "answered": reopened.answered,
            "sent": reopened.sent,
            "ended": reopened.ended,
        })
    );
    let refused = reopened
        .answered
        .as_deref()
        .is_some_and(|answer| answer.starts_with("EMBEDDED_STORE_ENDED"));
    let passes = [
        (
            "forwarded calls at their barrier when their store ends corrupt that are refused unsent",
            u64::from(refused),
            1,
        ),
        (
            "forwarded calls at their barrier when their store ends corrupt the deployment runs",
            reopened.sent as u64,
            0,
        ),
    ]
    .map(|(name, count, bound)| {
        let pass = count == bound;
        println!(
            "{}",
            gate(
                "core reopen forwarded",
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
