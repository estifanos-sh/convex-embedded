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
//! handed a failure, except that a replicated query call and watch answer from the store (a driver
//! fault ends replication, docs/spec/sync/replication.yaml, Terminal); none is left waiting on a
//! mapping, a page or a session that cannot come until the host starts replication again. The status's `ended` (sync/status.yaml, Failed), what a
//! host's `failure()` publishes, moves once to the failure's connection code as replication ends,
//! and once back to none when the network goes down and comes back up, the event that starts
//! replication again, with the deployment no longer failing pushes.

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput, ReplicationPhase, Status};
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
    /// Each move of the status's `ended` code while replication ended, from none.
    failed: Vec<Option<String>>,
    /// Each move of it once the network went down and came back up.
    cleared: Vec<Option<String>>,
}

impl Ended {
    fn pass(&self) -> bool {
        self.status.is_some()
            && self.waits.iter().all(|wait| wait.ended.is_some())
            && matches!(self.failed.as_slice(), [Some(_)])
            && matches!(self.cleared.first(), Some(None))
            && self.cleared.iter().filter(|moved| moved.is_none()).count() == 1
    }
}

/// The statuses `heard` reported, in order.
fn statuses(heard: &[CoreEffect]) -> Vec<&Status> {
    heard
        .iter()
        .filter_map(|effect| match effect {
            CoreEffect::Status { status } => Some(status),
            _ => None,
        })
        .collect()
}

/// Each move of `ended`'s code across `statuses`, from `from`: what a host's failure subscription
/// hears, as it hears a value only when it changes.
fn moves(statuses: &[&Status], mut from: Option<String>) -> Vec<Option<String>> {
    let mut moved = Vec::new();
    for status in statuses {
        let code = status
            .ended
            .as_ref()
            .map(|failure| failure.code.clone().unwrap_or_default());
        if code != from {
            moved.push(code.clone());
            from = code;
        }
    }
    moved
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
fn ended_by(heard: &[CoreEffect]) -> Option<String> {
    statuses(heard)
        .last()
        .filter(|status| matches!(status.phase, ReplicationPhase::Error))
        .and_then(|status| status.failure.as_ref())
        .map(|failure| {
            format!(
                "{}: {}",
                failure.code.as_deref().unwrap_or("untyped"),
                failure.message.chars().take(160).collect::<String>()
            )
        })
}

/// Each move of `ended`'s code, from `from`, once the deployment stops failing pushes and the
/// network goes down and comes back up.
fn cleared(
    driven: &mut Driven,
    socket: &mut Socket,
    from: Option<String>,
) -> Result<Vec<Option<String>>, String> {
    socket.fail(None)?;
    driven.heard = Some(Vec::new());
    driven.drive(vec![CoreInput::Network { online: false }])?;
    driven.drive(vec![CoreInput::Network { online: true }])?;
    socket.answer(driven)?;
    let heard = driven.heard.take().unwrap_or_default();
    Ok(moves(&statuses(&heard), from))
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
                false,
            ),
            ("a replicated watch loading", 2, "reads:listed", run, true),
        ];
        for (_, watch, name, args, _) in &watches {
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
        let heard = driven.heard.take().unwrap_or_default();
        let status = ended_by(&heard);
        let failed = moves(&statuses(&heard), None);
        let mut waits: Vec<Wait> = calls
            .iter()
            .map(|(what, call)| Wait {
                what,
                ended: said(driven.settled(*call).as_ref()),
            })
            .collect();
        let published = driven.published.take().unwrap_or_default();
        for (what, watch, _, _, from_store) in &watches {
            let last = published
                .iter()
                .rev()
                .find(|publication| publication.subscribers.contains(watch));
            waits.push(Wait {
                what,
                ended: said(last.and_then(|publication| publication.answer.as_ref()))
                    .filter(|ended| *from_store || ended != "returned"),
            });
        }
        let sent = socket.sent.get("Mutation").copied().unwrap_or(0);
        let cleared = cleared(&mut driven, &mut socket, failed.last().cloned().flatten())?;
        Ok(Ended {
            status,
            waits,
            sent,
            failed,
            cleared,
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
                "gate": "once replication ends for good, every call and watch waiting on the deployment is answered its failure and the status reads error; its ended code moves once to the failure and once back to none when the network returns",
                "status": ended.status,
                "failed": ended.failed,
                "cleared": ended.cleared,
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
