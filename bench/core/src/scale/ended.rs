//! `ended <pack> <socket> [dir]`: every wait on the deployment ends once replication ends for good
//! (docs/spec/sync/replication.yaml, Terminal; principles.Events), over the bench application's
//! deployment behind one sync socket (`heavy.rs`, `packages/embedded/bench/oracle/socket.ts`). The
//! device goes online and idle; then the deployment fails every `embedded:push` untyped, as Convex
//! fails a call past a transaction limit, and has not answered a query set's change yet, as a slow
//! one has not. The device inserts a note, and while its push is out calls an action and a mutation
//! of the deployment's naming the note's local id, watches a query of the deployment's naming it,
//! and watches and queries a replicated query whose page has not landed. The push goes alone, then
//! as its stub, which fails too, and the stub's failure ends replication (sync/push.yaml, Untyped).
//! Judged: the status reads `error` with that failure, every call is answered and every watch is
//! handed a failure; none is left waiting on a mapping, a page or a session that cannot come until
//! the host starts replication again.

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput, ReplicationPhase};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

const RUN: &str = "r:ended";

/// A wait the device made while its push was out, and what ended it, if anything did.
struct Wait {
    what: &'static str,
    ended: Option<String>,
}

struct Ended {
    /// The failure the status reported replication ending by, if it reported one.
    status: Option<String>,
    waits: Vec<Wait>,
    sent: u64,
}

impl Ended {
    fn pass(&self) -> bool {
        self.status.is_some() && self.waits.iter().all(|wait| wait.ended.is_some())
    }
}

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

/// What a settled call or a published answer says, `None` while it waits.
fn said(answer: Option<&CoreAnswer>) -> Option<String> {
    match answer? {
        CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure } => Some(format!(
            "{}: {}",
            failure.code.as_deref().unwrap_or("untyped"),
            failure.message.chars().take(120).collect::<String>()
        )),
        CoreAnswer::Returned { .. } => Some("returned".to_owned()),
        _ => None,
    }
}

/// The failure the last status reported replication ending by, when it reads `error`.
fn ended_by(heard: Option<Vec<CoreEffect>>) -> Option<String> {
    heard
        .into_iter()
        .flatten()
        .rev()
        .find_map(|effect| match effect {
            CoreEffect::Status { status } => Some(status),
            _ => None,
        })
        .filter(|status| matches!(status.phase, ReplicationPhase::Error))
        .and_then(|status| status.failure)
        .map(|failure| {
            format!(
                "{}: {}",
                failure.code.as_deref().unwrap_or("untyped"),
                failure.message.chars().take(160).collect::<String>()
            )
        })
}

fn ended(pack: &str, program: &str, dir: &Path) -> Result<Ended, String> {
    let mut driven = Driven::opened(pack, &dir.join("ended"), true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Ended, String> {
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        socket.fail(Some("embedded:push"))?;
        driven.heard = Some(Vec::new());
        driven.published = Some(Vec::new());
        let note = driven.note()?;
        let run = object(&[("run", Value::String(RUN.to_owned()))]);
        let mut inputs: Vec<CoreInput> = Vec::new();
        let mut calls: Vec<(&'static str, u32)> = Vec::new();
        for (what, kind, name, args) in [
            (
                "a deployment action naming the note",
                CallKind::Action,
                "actions:echo",
                object(&[
                    ("text", Value::String("ended".to_owned())),
                    ("note", note.clone()),
                ]),
            ),
            (
                "a deployment mutation naming the note",
                CallKind::Mutation,
                "plain:create",
                object(&[("run", note.clone())]),
            ),
            (
                "a replicated query call loading",
                CallKind::Query,
                "reads:listed",
                run.clone(),
            ),
        ] {
            let call = driven.next_call();
            calls.push((what, call));
            inputs.push(CoreInput::Call {
                call,
                request: request(kind, name, &args),
            });
        }
        let watches = [
            (
                "a deployment watch naming the note",
                1,
                "sequencer:control",
                object(&[("field", note)]),
            ),
            ("a replicated watch loading", 2, "reads:listed", run),
        ];
        for (_, watch, name, args) in &watches {
            inputs.push(CoreInput::Watch {
                watch: *watch,
                provider: 0,
                request: request(CallKind::Query, name, args),
                hosted: true,
            });
        }
        driven.drive(inputs)?;
        socket.sent.clear();
        socket.answering(&mut driven, &|kind| kind == "ModifyQuerySet")?;
        let status = ended_by(driven.heard.take());
        let mut waits: Vec<Wait> = calls
            .iter()
            .map(|(what, call)| Wait {
                what,
                ended: said(driven.settled(*call).as_ref()),
            })
            .collect();
        let published = driven.published.take().unwrap_or_default();
        for (what, watch, _, _) in &watches {
            let last = published
                .iter()
                .rev()
                .find(|publication| publication.subscribers.contains(watch));
            waits.push(Wait {
                what,
                ended: said(last.and_then(|publication| publication.answer.as_ref()))
                    .filter(|ended| ended != "returned"),
            });
        }
        Ok(Ended {
            status,
            waits,
            sent: socket.sent.get("Mutation").copied().unwrap_or(0),
        })
    })();
    socket.close();
    ran
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale ended <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/ended"),
        std::path::PathBuf::from,
    );
    let ended = ended(pack, program, &dir);
    std::fs::remove_dir_all(&dir).ok();
    let (pass, line) = match &ended {
        Ok(ended) => (
            ended.pass(),
            serde_json::json!({
                "gate": "once replication ends for good, every call and watch waiting on the deployment is answered its failure and the status reads error",
                "status": ended.status,
                "pushes": ended.sent,
                "waits": ended.waits.iter().map(|wait| serde_json::json!({ "wait": wait.what, "ended": wait.ended })).collect::<Vec<_>>(),
                "pass": ended.pass(),
            }),
        ),
        Err(error) => (
            false,
            serde_json::json!({ "gate": "ended", "error": error, "pass": false }),
        ),
    };
    println!("gate {line}");
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
