//! `closed <pack> <socket> [dir]`: a record whose replay loses the deployment's transaction is
//! refused, never sent again on every reconnect (docs/spec/sync/push.yaml, Closed; principles.NoLoss),
//! over the bench application's deployment behind one sync socket (`heavy.rs`,
//! `packages/embedded/bench/oracle/socket.ts`). The device goes online and idle; then every
//! `embedded:push` whose replay calls `ceilings:write` loses its transaction, as a nested call
//! crossing a Convex limit as its module loads does (convex-backend `run_udf` upgrades the error to
//! a system error), which Convex's sync worker answers by closing the socket with 1011 and the
//! limit's code (`TooManyReads`) rather than a response. The device runs `ceilings:keeps` of one
//! call, whose record replays that nested call, and the gate answers it through reconnects, a
//! minute run out between each (the reconnect clock, and Convex's inactivity close of an idle
//! socket). Judged: the deployment closes the socket once, the record then goes as its stub, which
//! runs nothing and is refused, two mutations in all, and replication ends with nothing queued or
//! in flight and no error; a device that sends the record again on every socket closes it once a
//! reconnect and stays queued.

use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput, ReplicationPhase};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

/// The nested call whose module load loses the push's transaction.
const LOST: &str = "_embedded/transport/ceilings:write";
/// The reconnects the gate runs the device through.
const RECONNECTS: u32 = 8;

struct Closed {
    closes: Vec<String>,
    pushes: u64,
    answered: Option<String>,
    phases: Vec<String>,
    phase: Option<ReplicationPhase>,
    queued: bool,
    inflight: u32,
}

impl Closed {
    fn pass(&self) -> bool {
        self.closes.len() == 1
            && self.pushes == 2
            && self.answered.is_some()
            && !matches!(self.phase, Some(ReplicationPhase::Error))
            && !self.queued
            && self.inflight == 0
    }
}

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

fn said(answer: Option<&CoreAnswer>) -> Option<String> {
    match answer? {
        CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure } => Some(format!(
            "{}: {}",
            failure.code.as_deref().unwrap_or("untyped"),
            failure.message.chars().take(160).collect::<String>()
        )),
        CoreAnswer::Returned { .. } => Some("returned".to_owned()),
        _ => None,
    }
}

fn closed(pack: &str, program: &str, dir: &std::path::Path) -> Result<Closed, String> {
    let mut driven = Driven::opened(pack, &dir.join("closed"), true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Closed, String> {
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        socket.lose(Some(LOST))?;
        socket.sent.clear();
        driven.heard = Some(Vec::new());
        let call = driven.next_call();
        let args = object(&[
            ("run", Value::String("r:closed".to_owned())),
            ("calls", Value::Float64(1.0)),
            ("mode", Value::String("inserted".to_owned())),
            ("revIds", Value::Array(Vec::new())),
        ]);
        driven.drive(vec![CoreInput::Call {
            call,
            request: request(CallKind::Mutation, "ceilings:keeps", &args),
        }])?;
        let mut answered = None;
        for _ in 0..RECONNECTS {
            socket.answer(&mut driven)?;
            answered = answered.or_else(|| said(driven.settled(call).as_ref()));
            driven.step += 60_000;
            driven.drive(Vec::new())?;
        }
        socket.answer(&mut driven)?;
        answered = answered.or_else(|| said(driven.settled(call).as_ref()));
        socket.lose(None)?;
        let statuses: Vec<_> = driven
            .heard
            .take()
            .into_iter()
            .flatten()
            .filter_map(|effect| match effect {
                CoreEffect::Status { status } => Some(status),
                _ => None,
            })
            .collect();
        let phases = statuses
            .iter()
            .map(|status| {
                format!(
                    "{:?} connected {} queued {}",
                    status.phase, status.is_web_socket_connected, status.queued
                )
            })
            .collect();
        let status = statuses.last();
        Ok(Closed {
            closes: std::mem::take(&mut socket.closes),
            pushes: socket.sent.get("Mutation").copied().unwrap_or(0),
            answered,
            phases,
            phase: status.map(|status| status.phase),
            queued: status.is_some_and(|status| status.queued),
            inflight: status.map_or(0, |status| status.inflight_mutations),
        })
    })();
    socket.close();
    ran
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale closed <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/closed"),
        std::path::PathBuf::from,
    );
    let closed = closed(pack, program, &dir);
    std::fs::remove_dir_all(&dir).ok();
    let (pass, line) = match &closed {
        Ok(closed) => (
            closed.pass(),
            serde_json::json!({
                "gate": "a record whose replay loses the deployment's transaction, which Convex answers by closing the socket with the limit's code, goes as its stub once and is refused, never sent again on every reconnect",
                "reconnects": RECONNECTS,
                "closes": closed.closes.len(),
                "reasons": closed.closes,
                "mutations": closed.pushes,
                "answered": closed.answered,
                "statuses": closed.phases,
                "phase": closed.phase.map(|phase| format!("{phase:?}")),
                "queued": closed.queued,
                "inflight": closed.inflight,
                "pass": closed.pass(),
            }),
        ),
        Err(error) => (
            false,
            serde_json::json!({ "gate": "closed", "error": error, "pass": false }),
        ),
    };
    println!("gate {line}");
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
