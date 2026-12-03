//! `overrun <pack> <socket> [dir]`: a call the deployment runs for the device
//! (docs/spec/mutations/online.yaml, Deployment) whose run crosses a Convex limit is answered once
//! with a typed refusal and never sent again, and the device's write made after it, which fits,
//! still applies (docs/spec/sync/push.yaml, Forward and Closed; principles.NoLoss), over the bench
//! application's deployment behind one sync socket (`heavy.rs`,
//! `packages/embedded/bench/oracle/socket.ts`). Another client seeds the run's first row, which
//! the device holds none of, so the device's run of `ceilings:spends` throws and goes as a forward;
//! the device then writes a row of its own with `nests:seed`, and the gate answers both through
//! reconnects, a minute run out between each.
//!
//! `typed`: the forward reads past Convex's index ranges inside its handler, a deterministic error
//! the deployment answers. `lost`: every forward's transaction is lost as a nested call crossing a
//! limit as its module loads loses it, which Convex's sync worker answers by closing the socket with
//! 1011 and the limit's code rather than a response; a device that sends it again on every socket
//! closes it once a reconnect and never answers the call.
//!
//! Judged, each: the forward goes once and is answered `EMBEDDED_INADMISSIBLE` `limitExceeded`, the
//! socket closes at most once, the device's own write applies, and nothing is left queued or in
//! flight.

use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput, ReplicationPhase};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

/// The run another client seeds, whose first row the device holds none of.
const RUN: &str = "r:overrun";
/// The forwarded call's own transport, whose call `lost` loses.
const LOST: &str = "_embedded/transport/ceilings:spends";
/// More reads than a transaction's index ranges.
const PAST: f64 = 5_000.0;
/// The reconnects the gate runs the device through.
const RECONNECTS: u32 = 8;

struct Overrun {
    lost: bool,
    forwards: usize,
    closes: Vec<String>,
    /// The forward's answer in words, and whether it is typed `limitExceeded`.
    answered: Option<(String, bool)>,
    applied: bool,
    rejected: usize,
    phase: Option<ReplicationPhase>,
    queued: bool,
    inflight: u32,
}

impl Overrun {
    fn pass(&self) -> bool {
        self.forwards == 1
            && self.closes.len() == usize::from(self.lost)
            && self.answered.as_ref().is_some_and(|(_, typed)| *typed)
            && self.applied
            && self.rejected == 0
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

/// The call's answer in words, and whether it is `EMBEDDED_INADMISSIBLE` `limitExceeded`.
fn said(answer: Option<&CoreAnswer>) -> Option<(String, bool)> {
    match answer? {
        CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure } => {
            let data = failure.data.as_ref();
            let field = |key: &str| data.and_then(|data| data.get(key)).and_then(Value::as_str);
            let code = failure.code.as_deref().or_else(|| field("code"));
            let refusal = failure.refusal.as_deref().or_else(|| field("refusal"));
            Some((
                format!(
                    "{} {}: {}",
                    code.unwrap_or("untyped"),
                    refusal.unwrap_or(""),
                    failure.message.chars().take(160).collect::<String>()
                ),
                code == Some("EMBEDDED_INADMISSIBLE") && refusal == Some("limitExceeded"),
            ))
        }
        CoreAnswer::Returned { .. } => Some(("returned".to_owned(), false)),
        _ => None,
    }
}

fn overrun(
    pack: &str,
    program: &str,
    dir: &std::path::Path,
    lost: bool,
) -> Result<Overrun, String> {
    let name = if lost { "lost" } else { "typed" };
    let mut driven = Driven::opened(pack, &dir.join(name), true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Overrun, String> {
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        socket.write(
            "nests:seed",
            &serde_json::json!({ "run": RUN, "from": 0, "count": 1, "body": "a" }),
        )?;
        socket.answer(&mut driven)?;
        if lost {
            socket.lose(Some(LOST))?;
        }
        socket.sent.clear();
        socket.heard = Some(Vec::new());
        driven.heard = Some(Vec::new());
        let call = driven.next_call();
        driven.drive(vec![CoreInput::Call {
            call,
            request: request(
                CallKind::Mutation,
                "ceilings:spends",
                &object(&[
                    ("run", Value::String(RUN.to_owned())),
                    ("reads", Value::Float64(if lost { 0.0 } else { PAST })),
                    ("dry", Value::Boolean(false)),
                    ("text", Value::Boolean(false)),
                ]),
            ),
        }])?;
        let own = driven.next_call();
        driven.drive(vec![CoreInput::Call {
            call: own,
            request: request(
                CallKind::Mutation,
                "nests:seed",
                &object(&[
                    ("run", Value::String(format!("{RUN}-own"))),
                    ("from", Value::Float64(0.0)),
                    ("count", Value::Float64(1.0)),
                    ("body", Value::String("b".to_owned())),
                ]),
            ),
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
        let heard = socket.heard.take().unwrap_or_default();
        let forwards = heard
            .iter()
            .filter(|text| {
                text.contains(r#""type":"Mutation""#) && text.contains(r#""kind":"forward""#)
            })
            .count();
        let applied = heard.iter().any(|text| {
            text.contains(r#""type":"MutationResponse""#)
                && text.contains(r#""success":true"#)
                && text.contains(r#""answers":[{"#)
                && !text.contains(r#""outcome":"rejected""#)
        });
        let rejected = heard
            .iter()
            .filter(|text| text.contains(r#""outcome":"rejected""#))
            .count();
        let status = driven
            .heard
            .take()
            .into_iter()
            .flatten()
            .filter_map(|effect| match effect {
                CoreEffect::Status { status } => Some(status),
                _ => None,
            })
            .next_back();
        Ok(Overrun {
            lost,
            forwards,
            closes: std::mem::take(&mut socket.closes),
            answered,
            applied,
            rejected,
            phase: status.as_ref().map(|status| status.phase),
            queued: status.as_ref().is_some_and(|status| status.queued),
            inflight: status.map_or(0, |status| status.inflight_mutations),
        })
    })();
    socket.close();
    ran
}

fn line(overrun: &Result<Overrun, String>) -> serde_json::Value {
    match overrun {
        Ok(overrun) => serde_json::json!({
            "reconnects": RECONNECTS,
            "forwards": overrun.forwards,
            "closes": overrun.closes.len(),
            "reasons": overrun.closes,
            "answered": overrun.answered.as_ref().map(|(said, _)| said),
            "typed": overrun.answered.as_ref().is_some_and(|(_, typed)| *typed),
            "own write applied": overrun.applied,
            "rejected": overrun.rejected,
            "phase": overrun.phase.map(|phase| format!("{phase:?}")),
            "queued": overrun.queued,
            "inflight": overrun.inflight,
            "pass": overrun.pass(),
        }),
        Err(error) => serde_json::json!({ "error": error, "pass": false }),
    }
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale overrun <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/overrun"),
        std::path::PathBuf::from,
    );
    let typed = overrun(pack, program, &dir, false);
    let lost = overrun(pack, program, &dir, true);
    std::fs::remove_dir_all(&dir).ok();
    let pass = [&typed, &lost]
        .iter()
        .all(|overrun| overrun.as_ref().is_ok_and(Overrun::pass));
    let line = serde_json::json!({
        "gate": "a forwarded call whose run crosses a Convex limit is answered once, typed limitExceeded, never sent again on every reconnect, and the device's write after it applies",
        "typed": line(&typed),
        "lost": line(&lost),
        "pass": pass,
    });
    println!("gate {line}");
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
