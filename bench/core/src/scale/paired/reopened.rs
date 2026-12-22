//! `reopened <pack> <socket> [dir]`: a forwarded call waiting at its barrier while its store ends
//! corrupt, over the bench application's deployment in process as `paired.rs` plays it. Alice
//! signs out, so the emptied store keeps the partition it stands in, and claims row 0 of a run
//! offline, so its push waits unsent, then claims the row again, refused where it is taken: her
//! device's run throws, so the deployment decides the call and it waits at the barrier of the push
//! before it (docs/spec/mutations/online.yaml, Offline). Her store's engine ends corrupt, and the
//! core empties it and reopens it in place (docs/spec/storage/end.md, Corrupt). The outbox keeps the
//! call's forward, so the call waits for the reopened outbox to place it and answers as it does:
//! once she is online, the deployment runs it once and refuses it as taken. Four variants: the
//! reopen fails, or the reopened store ends corrupt again before she is online, which ends it for
//! good, and the call answers `EMBEDDED_HOSTED_INDETERMINATE` (docs/spec/storage/end.md, Corrupt);
//! the forward's outbox item rots first, so the reopened outbox reads past it
//! (docs/spec/storage/outbox.md, Damaged), and the call answers the same, never sent;
//! she signs in before she is online, and the call answers `left` and is never run in her account
//! (docs/spec/sync/auth/switch.yaml, `PartitionedLane`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bench_trace::gate;
use binding::{CallKind, CallRequest, CoreAnswer, CoreInput, Stand};
use value::Value;

use super::{Driven, Peer, Socket, World, object, request};

const RUN: &str = "reopened";

/// The deployment's refusal of the second claim (`reads:claim`).
const TAKEN: &str = "uncoded";

const INDETERMINATE: &str = "EMBEDDED_HOSTED_INDETERMINATE";

/// What happens between the store's end and the device coming back online.
#[derive(Clone, Copy)]
enum Case {
    /// Nothing.
    Carried,
    /// The reopened store ends corrupt again, which ends it for good.
    Twice,
    /// The reopen fails.
    Failed,
    /// She signs in, so her store leaves the signed-out partition.
    Signed,
    /// The kept forward's outbox item rots before the store ends, so the reopened outbox reads
    /// past it.
    Rotted,
}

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

impl Reopened {
    fn shown(&self) -> serde_json::Value {
        serde_json::json!({ "answered": self.answered, "sent": self.sent, "ended": self.ended })
    }

    /// Whether the call answered a failure whose code and message start with `answer`.
    fn answers(&self, answer: &str) -> u64 {
        u64::from(
            self.answered
                .as_deref()
                .is_some_and(|answered| answered.starts_with(answer)),
        )
    }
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

fn measured(pack: &str, program: &str, dir: &Path, case: Case) -> Result<Reopened, String> {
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
    if matches!(case, Case::Failed) {
        peer.driven.core.reend(kernel::Reend::Unopened);
    }
    if matches!(case, Case::Rotted) {
        peer.driven.core.rot().map_err(|error| error.to_string())?;
    }
    peer.driven.corrupted();
    peer.driven.drive(Vec::new())?;
    match case {
        Case::Carried | Case::Failed | Case::Rotted => {}
        Case::Twice => {
            peer.driven.corrupted();
            peer.driven.drive(Vec::new())?;
        }
        Case::Signed => {
            peer.token = signed_in;
            let auth = peer.driven.next_call();
            peer.driven.drive(vec![CoreInput::Auth {
                call: auth,
                provider,
                source: true,
                fresh: true,
            }])?;
        }
    }
    let peer = world.peers.first_mut().ok_or("no device")?;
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

/// Every case, each in its own directory under `dir`.
fn measured_all(pack: &str, program: &str, dir: &Path) -> Result<Vec<Reopened>, String> {
    let cases = [
        ("carried", Case::Carried),
        ("twice", Case::Twice),
        ("failed", Case::Failed),
        ("signed", Case::Signed),
        ("rotted", Case::Rotted),
    ];
    let mut shown = Vec::new();
    for (name, case) in cases {
        let measured = measured(pack, program, &dir.join(name), case);
        std::fs::remove_dir_all(dir.join(name)).ok();
        shown.push(measured.map_err(|error| format!("{name}: {error}"))?);
    }
    std::fs::remove_dir_all(dir).ok();
    Ok(shown)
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
    let shown = match measured_all(pack, program, &dir) {
        Ok(shown) => shown,
        Err(error) => {
            eprintln!("reopened {error}");
            return ExitCode::FAILURE;
        }
    };
    let [carried, twice, failed, signed, rotted] = shown.as_slice() else {
        return ExitCode::FAILURE;
    };
    println!(
        "reopened {}",
        serde_json::json!({
            "carried": carried.shown(),
            "twice": twice.shown(),
            "failed": failed.shown(),
            "signed": signed.shown(),
            "rotted": rotted.shown(),
        })
    );
    let passes = [
        (
            "forwarded calls at their barrier when their store ends corrupt that answer as their kept forward does",
            carried.answers(TAKEN),
            1,
        ),
        (
            "forwarded calls at their barrier when their store ends corrupt the deployment runs",
            carried.sent as u64,
            1,
        ),
        (
            "forwarded calls at their barrier whose corrupt store ends corrupt again that answer hosted indeterminate",
            twice.answers(INDETERMINATE),
            1,
        ),
        (
            "forwarded calls at their barrier whose corrupt store's reopen fails that answer hosted indeterminate",
            failed.answers(INDETERMINATE),
            1,
        ),
        (
            "forwarded calls at their barrier whose kept forward rots before their store ends corrupt that answer hosted indeterminate",
            rotted.answers(INDETERMINATE),
            1,
        ),
        (
            "forwarded calls at their barrier whose kept forward rots before their store ends corrupt the deployment runs",
            rotted.sent as u64,
            0,
        ),
        (
            "forwarded calls at their barrier when their store ends corrupt that answer left once it signs in",
            u64::from(signed.answered.as_deref() == Some("left")),
            1,
        ),
        (
            "forwarded calls at their barrier when their store ends corrupt the deployment runs once it signs in",
            signed.sent as u64,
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
