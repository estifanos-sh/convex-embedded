//! `recovered <pack> <socket> [dir]`: a claim (`reads:claim`) whose commit's cut fails with its
//! frames left whole, over the bench application's deployment in process as `paired.rs` plays it:
//! the instance ends and reopens, and the reopened store's scan reads the claim's frames whole, so
//! its success is held until the restored watches' runs are routed (docs/spec/storage/end.md,
//! Watches). Three devices hold it. One holds no watch: the claim answers its value once the
//! reinstalled schema routes. The others watch the run's rows (`reads:all`). One is offline and its reopened store ends corrupt before it routes,
//! while the deployment already holds the row another client claimed: the emptied store replays the
//! claim, and it answers the deployment's refusal (`EMBEDDED_REJECTED`, docs/spec/sync/push.yaml,
//! Refused), never before the replay is decided. One is
//! offline and its reopened store fails, and the reopen after it fails too: the claim answers
//! `EMBEDDED_COMMIT_INDETERMINATE`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bench_trace::gate;
use binding::{CallKind, CallRequest, CoreAnswer, CoreInput, Stand};
use value::Value;

use super::{Driven, Peer, Socket, World, object, request};

/// What one device's claim answered.
struct Recovered {
    /// Before the device came back online.
    offline: Option<String>,
    /// Once it did.
    online: Option<String>,
}

fn claim(run: &str) -> Value {
    object(&[
        ("run", Value::String(run.to_owned())),
        ("n", Value::Float64(0.0)),
        ("body", Value::String("device".to_owned())),
        ("refuse", Value::Boolean(true)),
    ])
}

fn kind(answer: &CoreAnswer) -> String {
    match answer {
        CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure } => {
            failure.code.as_deref().unwrap_or("threw").to_owned()
        }
        CoreAnswer::Returned { .. } => "returned".to_owned(),
        _ => "other".to_owned(),
    }
}

fn measured(
    pack: &str,
    program: &str,
    dir: &Path,
    end: Option<kernel::Reend>,
) -> Result<Recovered, String> {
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
    let mut alice = Peer::new("alice", 1, Driven::apart(pack, dir)?);
    alice.boot()?;
    world.peers.push(alice);
    world.settle()?;
    let run = match end {
        None => "unwatched",
        Some(kernel::Reend::Corrupt) => "corrupt",
        Some(kernel::Reend::Failed | kernel::Reend::Unopened) => "failed",
    };
    if end.is_some() {
        let peer = world.peers.first_mut().ok_or("no device")?;
        let provider = peer.provider;
        peer.driven.drive(vec![CoreInput::Watch {
            watch: 1,
            provider,
            request: request(
                CallKind::Query,
                "reads:all",
                &object(&[("run", Value::String(run.to_owned()))]),
            ),
            hosted: true,
        }])?;
        world.settle()?;
        world.socket.write(
            "reads:claim",
            &serde_json::json!({ "run": run, "n": 0, "body": "other", "refuse": false }),
        )?;
        let peer = world.peers.first_mut().ok_or("no device")?;
        peer.online = false;
        peer.driven
            .drive(vec![CoreInput::Network { online: false }])?;
    }
    let peer = world.peers.first_mut().ok_or("no device")?;
    peer.driven
        .fail_sync(storage::outbox::Fault::Uncut(storage::outbox::Tear::Whole));
    if let Some(end) = end {
        peer.driven.core.reend(end);
    }
    let call = peer.driven.next_call();
    let stand = Stand::Provider {
        provider: peer.provider,
    };
    peer.driven.drive(vec![CoreInput::Call {
        call,
        request: CallRequest {
            stand,
            ..request(CallKind::Mutation, "reads:claim", &claim(run))
        },
    }])?;
    world.settle()?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    let offline = peer.driven.settled(call).map(|answer| kind(&answer));
    let mut online = None;
    if end.is_some() && offline.is_none() && !peer.driven.ended {
        peer.online = true;
        peer.driven
            .drive(vec![CoreInput::Network { online: true }])?;
        world.settle()?;
        let peer = world.peers.first_mut().ok_or("no device")?;
        online = peer.driven.settled(call).map(|answer| kind(&answer));
    }
    world.socket.close();
    Ok(Recovered { offline, online })
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale recovered <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || {
            std::env::temp_dir()
                .join("device-harness")
                .join("recovered")
        },
        PathBuf::from,
    );
    let cases = [
        ("unwatched", None),
        ("corrupt", Some(kernel::Reend::Corrupt)),
        ("failed", Some(kernel::Reend::Failed)),
    ];
    let mut answers = Vec::new();
    for (name, end) in cases {
        let measured = measured(pack, program, &dir.join(name), end);
        std::fs::remove_dir_all(dir.join(name)).ok();
        match measured {
            Ok(recovered) => answers.push(recovered),
            Err(error) => {
                eprintln!("recovered {name}: {error}");
                return ExitCode::FAILURE;
            }
        }
    }
    std::fs::remove_dir_all(&dir).ok();
    let [unwatched, corrupt, failed] = answers.as_slice() else {
        return ExitCode::FAILURE;
    };
    println!(
        "recovered {}",
        serde_json::json!({
            "unwatched": unwatched.offline,
            "corrupt": [corrupt.offline, corrupt.online],
            "failed": [failed.offline, failed.online],
        })
    );
    let passes = [
        (
            "held successes of a device holding no watch answered once its schema routes",
            unwatched.offline.as_deref() == Some("returned"),
        ),
        (
            "held successes a corrupt end empties answered only by their replay's refusal",
            corrupt.offline.is_none() && corrupt.online.as_deref() == Some("EMBEDDED_REJECTED"),
        ),
        (
            "held successes whose reopen fails answered indeterminate",
            failed.offline.as_deref() == Some("EMBEDDED_COMMIT_INDETERMINATE"),
        ),
    ]
    .map(|(name, pass)| {
        let count = u64::from(pass);
        println!(
            "{}",
            gate(
                "core recovered answers",
                name,
                "calls",
                (1, 1),
                (count, count),
                "= 1",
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
