//! `closed <pack> <socket> [dir]`: a record whose replay loses the deployment's transaction is
//! refused, never sent again on every reconnect, and a record on a socket another call's lost
//! transaction closed goes again as it was (docs/spec/sync/push.yaml, Closed; principles.NoLoss),
//! over the bench application's deployment behind one sync socket (`heavy.rs`,
//! `packages/embedded/bench/oracle/socket.ts`). The device goes online and idle, then runs
//! `ceilings:keeps` of one call, whose record replays a nested call of `ceilings:write`, and the
//! gate answers it through reconnects, a minute run out between each (the reconnect clock, and
//! Convex's inactivity close of an idle socket).
//!
//! `lost`: every `embedded:push` whose replay calls `ceilings:write` loses its transaction, as a
//! nested call crossing a Convex limit as its module loads does (convex-backend `run_udf` upgrades
//! the error to a system error), which Convex's sync worker answers by closing the socket with 1011
//! and the limit's code (`TooManyReads`) rather than a response. Judged: the deployment closes the
//! socket once, the record then goes as its stub, which runs nothing and is refused, two mutations
//! in all; a device that sends the record again on every socket closes it once a reconnect and
//! stays queued.
//!
//! `innocent`: the device first calls the deployment's action `actions:echo`, which the socket
//! holds unanswered, and the socket closes with 1011 and `TooManyReads` at the push, which never
//! runs, as Convex closes it when the action's nested mutation crossed a limit: the close names no
//! request, and with an action on the socket the push is not the one it can be laid on. Judged:
//! one close, the record sent again as it was and applied, two mutations in all; a device that
//! blames the push refuses a record nothing was wrong with.
//!
//! Both end with nothing queued or in flight and no error.

use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput, ReplicationPhase};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

/// The nested call whose module load loses the push's transaction.
const LOST: &str = "_embedded/transport/ceilings:write";
/// The limit's code the socket closes with when another call on it lost its transaction.
const LIMIT: &str = "TooManyReads";
/// The reconnects the gate runs the device through.
const RECONNECTS: u32 = 8;

struct Closed {
    innocent: bool,
    closes: Vec<String>,
    pushes: u64,
    /// The pushes that carried the record as a failed record's stub.
    stubs: usize,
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
            && self.stubs == usize::from(!self.innocent)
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

fn closed(
    pack: &str,
    program: &str,
    dir: &std::path::Path,
    innocent: bool,
) -> Result<Closed, String> {
    let name = if innocent { "innocent" } else { "lost" };
    let mut driven = Driven::opened(pack, &dir.join(name), true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Closed, String> {
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        if innocent {
            socket.closing(LIMIT)?;
        } else {
            socket.lose(Some(LOST))?;
        }
        socket.sent.clear();
        socket.heard = Some(Vec::new());
        driven.heard = Some(Vec::new());
        if innocent {
            let action = driven.next_call();
            driven.drive(vec![CoreInput::Call {
                call: action,
                request: request(
                    CallKind::Action,
                    "actions:echo",
                    &object(&[("text", Value::String("innocent".to_owned()))]),
                ),
            }])?;
        }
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
        let stubs = socket
            .heard
            .take()
            .into_iter()
            .flatten()
            .filter(|text| {
                text.contains(r#""type":"Mutation""#)
                    && (text.contains(r#""x":"#) || text.contains(r#"\"x\":"#))
            })
            .count();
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
            innocent,
            closes: std::mem::take(&mut socket.closes),
            pushes: socket.sent.get("Mutation").copied().unwrap_or(0),
            stubs,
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

fn line(closed: &Result<Closed, String>) -> serde_json::Value {
    match closed {
        Ok(closed) => serde_json::json!({
            "reconnects": RECONNECTS,
            "closes": closed.closes.len(),
            "reasons": closed.closes,
            "mutations": closed.pushes,
            "stubs": closed.stubs,
            "answered": closed.answered,
            "statuses": closed.phases,
            "phase": closed.phase.map(|phase| format!("{phase:?}")),
            "queued": closed.queued,
            "inflight": closed.inflight,
            "pass": closed.pass(),
        }),
        Err(error) => serde_json::json!({ "error": error, "pass": false }),
    }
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
    let lost = closed(pack, program, &dir, false);
    let innocent = closed(pack, program, &dir, true);
    std::fs::remove_dir_all(&dir).ok();
    let pass = [&lost, &innocent]
        .iter()
        .all(|closed| closed.as_ref().is_ok_and(Closed::pass));
    let line = serde_json::json!({
        "gate": "a record whose replay loses the deployment's transaction, which Convex answers by closing the socket with the limit's code, goes as its stub once and is refused, never sent again on every reconnect; a record on a socket another call's lost transaction closed goes again as it was",
        "lost": line(&lost),
        "innocent": line(&innocent),
        "pass": pass,
    });
    println!("gate {line}");
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
