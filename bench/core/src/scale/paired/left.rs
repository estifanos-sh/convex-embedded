//! `left <pack> <socket> [dir]`: a forwarded call parked on an upload in flight, across a sign-out,
//! over the bench application's deployment in process as `paired.rs` plays it. Alice claims row 0
//! of a run, then stores a file on her device (`local/files:fileStore`), whose upload stays in
//! flight, and claims the row again naming the file, refused where it is taken: her device's run
//! throws, so the deployment decides the call (docs/spec/mutations/online.yaml, Deployment), and
//! sent at its barrier it parks on the file it names (docs/spec/files/upload.yaml, Order). She signs
//! out. The call answers its caller `left`, is never sent while her store stands in another
//! partition, and stays in the outbox: once she signs in again and the upload lands, her next
//! session sends it, and the deployment refuses it as taken (docs/spec/sync/auth/switch.yaml,
//! `PartitionedLane`; docs/spec/sync/auth/partitions.yaml, Unpushed). Retired: a query made on her
//! admitted provider and that provider's retire, in one batch with no other provider, answers
//! `left`, never waiting for a provider that can no longer come (docs/spec/runtime/kernel.yaml,
//! Gated). Withdrawn: a read its caller abandoned before it ran, ready, behind a provider's token or
//! waiting for the deployment's first answer, leaves the core no record of it, and a mutation
//! abandoned behind that token keeps its own (docs/spec/runtime/calls.yaml, Call).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CallRequest, CoreAnswer, CoreInput, Stand};
use value::Value;

use super::{Driven, Peer, Socket, World, object, request};

const RUN: &str = "left";

/// What the device and the deployment showed at each step.
struct Left {
    /// What the call answered once its store signed out, while the upload was still in flight.
    answered: Option<String>,
    /// The claims the deployment ran of the call while the store stood signed out.
    sent: usize,
    /// The claims the deployment ran of the call once she signed in again and the upload landed.
    landed: usize,
}

/// The forwards of `reads:claim` the deployment ran and refused.
fn claimed(socket: &mut Socket) -> Result<usize, String> {
    Ok(socket
        .refused()?
        .iter()
        .filter(|forward| forward["path"] == "reads:claim")
        .count())
}

fn claim(body: Value, refuse: bool) -> Value {
    object(&[
        ("run", Value::String(RUN.to_owned())),
        ("n", Value::Float64(0.0)),
        ("body", body),
        ("refuse", Value::Boolean(refuse)),
    ])
}

fn measured(pack: &str, program: &str, dir: &Path) -> Result<Left, String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    world.call(
        0,
        CallKind::Mutation,
        "reads:claim",
        &claim(Value::String("first".to_owned()), false),
    )?;
    world.hold_uploads(0, true)?;
    let file = world.call(
        0,
        CallKind::Action,
        "local/files:fileStore",
        &object(&[("bytes", Value::Float64(64.0))]),
    )?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    if peer.posting.as_ref().is_none_or(Vec::is_empty) {
        return Err("the file's upload was never posted".to_owned());
    }
    let call = peer.driven.next_call();
    let stand = Stand::Provider {
        provider: peer.provider,
    };
    peer.driven.drive(vec![CoreInput::Call {
        call,
        request: CallRequest {
            stand,
            ..request(CallKind::Mutation, "reads:claim", &claim(file, true))
        },
    }])?;
    world.settle()?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    if let Some(answer) = peer.driven.settled(call) {
        return Err(format!(
            "the claim settled before the sign-out: {}",
            kind(&answer)
        ));
    }
    // Signed out: the host's source answers no token.
    let signed_in = std::mem::take(&mut peer.token);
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
    let answered = peer.driven.settled(call).map(|answer| kind(&answer));
    let sent = claimed(&mut world.socket)?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    peer.token = signed_in;
    let auth = peer.driven.next_call();
    peer.driven.drive(vec![CoreInput::Auth {
        call: auth,
        provider,
        source: true,
        fresh: true,
    }])?;
    world.settle()?;
    world.hold_uploads(0, false)?;
    let landed = claimed(&mut world.socket)?;
    world.socket.close();
    Ok(Left {
        answered,
        sent,
        landed,
    })
}

/// What a query made on Alice's admitted provider answered once, in the same batch, that provider
/// retired or (`signed`) its host's source answered no token, no other provider standing.
fn batched(
    pack: &str,
    program: &str,
    dir: &Path,
    (name, args): (&str, &Value),
    signed: bool,
) -> Result<Option<String>, String> {
    let mut world = World::open(program)?;
    let mut alice = Peer::new("alice", 1, Driven::apart(pack, &dir.join(name))?);
    alice.boot()?;
    world.peers.push(alice);
    world.settle()?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    let provider = peer.provider;
    let call = peer.driven.next_call();
    let ends = if signed {
        peer.token = String::new();
        CoreInput::Auth {
            call: peer.driven.next_call(),
            provider,
            source: false,
            fresh: true,
        }
    } else {
        CoreInput::Retire { provider }
    };
    peer.driven.drive(vec![
        CoreInput::Call {
            call,
            request: CallRequest {
                stand: Stand::Provider { provider },
                ..request(CallKind::Query, name, args)
            },
        },
        ends,
    ])?;
    world.settle()?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    let answered = peer.driven.settled(call).map(|answer| kind(&answer));
    world.socket.close();
    Ok(answered)
}

/// The records the core keeps of reads withdrawn ready, gated and waiting for their first answer,
/// and of a gated mutation withdrawn too.
struct Withdrawn {
    ready: usize,
    gated: usize,
    first: usize,
    mutation: usize,
}

fn withdrawn(
    pack: &str,
    program: &str,
    dir: &Path,
    read: &Value,
    mutation: &Value,
) -> Result<Withdrawn, String> {
    let mut world = World::open(program)?;
    world.alice(pack, &dir.join("withdrawn"))?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    let standing = peer.provider;
    let made = |driven: &mut Driven, provider, kind, name, args: &Value| {
        let call = driven.next_call();
        let request = CallRequest {
            stand: Stand::Provider { provider },
            ..request(kind, name, args)
        };
        (call, CoreInput::Call { call, request })
    };
    let kept = peer.driven.core.recorded_calls();
    let since = |driven: &Driven| driven.core.recorded_calls().saturating_sub(kept);

    let (call, asked) = made(
        &mut peer.driven,
        standing,
        CallKind::Query,
        "reads:all",
        read,
    );
    peer.driven
        .drive(vec![asked, CoreInput::Abandon { call }])?;
    let ready = since(&peer.driven);

    let (call, asked) = made(
        &mut peer.driven,
        standing,
        CallKind::Query,
        "reads:all",
        read,
    );
    peer.driven.drive(vec![asked])?;
    if peer.driven.settled(call).is_some() || since(&peer.driven) == ready {
        return Err("the read did not wait for the deployment's answer".to_owned());
    }
    peer.driven.drive(vec![CoreInput::Abandon { call }])?;
    let first = since(&peer.driven) - ready;

    let arrive = peer.driven.next_call();
    peer.driven.drive(vec![CoreInput::Arrive {
        call: arrive,
        hosted: true,
    }])?;
    let Some(CoreAnswer::Provider { provider }) = peer.driven.settled(arrive) else {
        return Err("arrive numbered no provider".to_owned());
    };
    // Its token stays unread: the harness answers none.
    let auth = CoreInput::Auth {
        call: peer.driven.next_call(),
        provider,
        source: true,
        fresh: true,
    };
    peer.driven.drive(vec![auth])?;
    let mut gated = |kind, name, args: &Value| -> Result<usize, String> {
        let before = since(&peer.driven);
        let (call, asked) = made(&mut peer.driven, provider, kind, name, args);
        peer.driven.drive(vec![asked])?;
        if peer.driven.settled(call).is_some() || since(&peer.driven) == before {
            return Err(format!("{name} did not wait for its provider's token"));
        }
        peer.driven.drive(vec![CoreInput::Abandon { call }])?;
        Ok(since(&peer.driven) - before)
    };
    let read = gated(CallKind::Query, "reads:all", read)?;
    let mutation = gated(CallKind::Mutation, "reads:claim", mutation)?;
    world.socket.close();
    Ok(Withdrawn {
        ready,
        gated: read,
        first,
        mutation,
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
        eprintln!("usage: bench-core scale left <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness").join("left"),
        PathBuf::from,
    );
    let read = object(&[("run", Value::String(RUN.to_owned()))]);
    let mutation = claim(Value::String("first".to_owned()), false);
    let measured = measured(pack, program, &dir).and_then(|left| {
        Ok((
            left,
            batched(pack, program, &dir, ("reads:all", &read), false)?,
            batched(pack, program, &dir, ("reads:claim", &mutation), true)?,
            withdrawn(pack, program, &dir, &read, &mutation)?,
        ))
    });
    std::fs::remove_dir_all(&dir).ok();
    let (left, retired, wrong, withdrawn) = match measured {
        Ok(measured) => measured,
        Err(error) => {
            eprintln!("left: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "left {}",
        serde_json::json!({
            "answered": left.answered,
            "sent": left.sent,
            "landed": left.landed,
            "retired": retired,
            "wrong kind": wrong,
        })
    );
    let passes = [
        (
            "queries made on an admitted provider retired in the same batch that answer left",
            "calls",
            u64::from(retired.as_deref() == Some("left")),
            1,
        ),
        (
            "queries naming a replicated mutation, made on an admitted provider signed out in the same batch, refused signed out",
            "calls",
            u64::from(wrong.as_deref().is_none_or(|answer| answer.starts_with("EMBEDDED_REJECTED"))),
            0,
        ),
        (
            "forwarded calls parked on an upload in flight that answer left when their store signs out",
            "calls",
            u64::from(left.answered.as_deref() == Some("left")),
            1,
        ),
        (
            "forwarded calls the deployment runs while their partition is signed out",
            "calls",
            left.sent as u64,
            0,
        ),
        (
            "forwarded calls the deployment runs once their partition signs in again and the upload lands",
            "calls",
            left.landed as u64,
            1,
        ),
        (
            "records kept of a read withdrawn before it was served",
            "calls",
            withdrawn.ready as u64,
            0,
        ),
        (
            "records kept of a read withdrawn behind its provider's token",
            "calls",
            withdrawn.gated as u64,
            0,
        ),
        (
            "records kept of a read withdrawn before the deployment's first answer",
            "calls",
            withdrawn.first as u64,
            0,
        ),
        (
            "records kept of a mutation withdrawn behind its provider's token",
            "calls",
            withdrawn.mutation as u64,
            1,
        ),
    ]
    .map(|(name, unit, count, bound)| {
        bench_trace::exact("", name, unit, count, bound)
    });
    if passes.into_iter().all(|pass| pass) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
