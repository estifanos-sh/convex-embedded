//! `forwarded <pack> <socket> [dir]`: a call the deployment runs for the device
//! (docs/spec/mutations/online.yaml, Deployment) resolves only once the device's watches read its
//! write, as Convex's client resolves a mutation only once its queries reflect it
//! (docs/spec/sync/hosted.yaml, Resolved). Over the bench application's deployment behind one sync
//! socket (`packages/embedded/bench/oracle/socket.ts`), each case watches a query, then calls a
//! mutation the device does not run, and reads what the core had published for the watch as the
//! call settled:
//!
//! - `held`: `papers:order` names a block another client inserted, which the device holds no row
//!   of (docs/spec/mutations/online.yaml, Unheld), and appends it to the paper's collaborative body
//!   the device watches through `papers:outline`, which the deployment renders at the fold
//!   (docs/spec/fields/sequencer.yaml, Lag): the call may resolve reading the last fold, and the
//!   fold must follow.
//! - `plain`: `papers:insert` of a block into a second paper, after that block, neither of which
//!   the device holds a row of, inserts the row the device's `papers:page` of that paper lists.

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

fn text(value: &serde_json::Value, what: &str) -> Result<String, String> {
    value
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("{what} answered {value}"))
}

/// What a case's watch read before the call, as its call settled, and once the core quieted.
struct Case {
    name: &'static str,
    /// docs/spec/fields/sequencer.yaml, Lag
    lags: bool,
    before: Option<Value>,
    settled: Option<Value>,
    after: Option<Value>,
    answer: String,
}

impl Case {
    fn pass(&self) -> bool {
        let read = if self.lags {
            self.settled == self.before || self.settled == self.after
        } else {
            self.settled == self.after
        };
        self.settled.is_some() && read && self.after != self.before
    }
}

fn shown(driven: &Driven, watch: u32) -> Result<Option<Value>, String> {
    driven
        .shown(watch)
        .map(|bytes| Value::decode(bytes).map_err(|_| "an undecodable answer".to_owned()))
        .transpose()
}

/// Watches `query` with `args`, then calls `mutation` with `called`: what the watch read.
fn case(
    (name, lags): (&'static str, bool),
    driven: &mut Driven,
    socket: &mut Socket,
    watch: u32,
    query: (&str, &Value),
    mutation: (&str, &Value),
) -> Result<Case, String> {
    driven.drive(vec![CoreInput::Watch {
        watch,
        provider: 0,
        request: request(CallKind::Query, query.0, query.1),
        hosted: true,
    }])?;
    socket.answer(driven)?;
    let before = shown(driven, watch)?;
    let call = driven.next_call();
    driven.settles = Some(Vec::new());
    driven.drive(vec![CoreInput::Call {
        call,
        request: request(CallKind::Mutation, mutation.0, mutation.1),
    }])?;
    socket.answer(driven)?;
    let settles = driven.settles.take().unwrap_or_default();
    let settled = settles
        .iter()
        .find(|settled| settled.call == call)
        .and_then(|settled| settled.shown.get(&watch))
        .map(|bytes| Value::decode(bytes).map_err(|_| "an undecodable answer".to_owned()))
        .transpose()?;
    let answer = match driven.settled(call) {
        Some(CoreAnswer::Returned { .. }) => "returned".to_owned(),
        Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => failure.message,
        Some(_) => "answered".to_owned(),
        None => "unsettled".to_owned(),
    };
    Ok(Case {
        name,
        lags,
        before,
        settled,
        after: shown(driven, watch)?,
        answer,
    })
}

fn forwarded(pack: &str, program: &str, dir: &Path) -> Result<Vec<Case>, String> {
    let mut driven = Driven::opened(pack, &dir.join("forwarded"), true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Vec<Case>, String> {
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        let paper = text(
            &socket.write(
                "papers:create",
                &serde_json::json!({ "run": "r:forwarded" }),
            )?,
            "papers:create",
        )?;
        let block = text(
            &socket.write(
                "papers:insert",
                &serde_json::json!({ "paper": paper, "after": null, "text": "theirs" }),
            )?,
            "papers:insert",
        )?;
        let held = case(
            ("held", true),
            &mut driven,
            &mut socket,
            1,
            (
                "papers:outline",
                &object(&[("paper", Value::String(paper.clone()))]),
            ),
            (
                "papers:order",
                &object(&[
                    ("paper", Value::String(paper)),
                    ("ids", Value::Array(vec![Value::String(block.clone())])),
                ]),
            ),
        )?;
        let second = text(
            &socket.write(
                "papers:create",
                &serde_json::json!({ "run": "r:forwarded:2" }),
            )?,
            "papers:create",
        )?;
        let paged = object(&[
            ("paper", Value::String(second.clone())),
            (
                "paginationOpts",
                object(&[("numItems", Value::Float64(10.0)), ("cursor", Value::Null)]),
            ),
        ]);
        let plain = case(
            ("plain", false),
            &mut driven,
            &mut socket,
            2,
            ("papers:page", &paged),
            (
                "papers:insert",
                &object(&[
                    ("paper", Value::String(second)),
                    ("after", Value::String(block)),
                    ("text", Value::String("forwarded".to_owned())),
                ]),
            ),
        )?;
        Ok(vec![held, plain])
    })();
    socket.close();
    ran
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale forwarded <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/forwarded"),
        std::path::PathBuf::from,
    );
    let cases = forwarded(pack, program, &dir);
    std::fs::remove_dir_all(&dir).ok();
    let shown = |value: &Option<Value>| {
        value
            .as_ref()
            .map_or_else(|| "none".to_owned(), |value| format!("{value:?}"))
    };
    let (pass, line) = match &cases {
        Ok(cases) => {
            let pass = cases.iter().all(Case::pass);
            let each: Vec<serde_json::Value> = cases
                .iter()
                .map(|case| {
                    serde_json::json!({
                        "case": case.name,
                        "lags": case.lags,
                        "answer": case.answer,
                        "before": shown(&case.before),
                        "settled": shown(&case.settled),
                        "after": shown(&case.after),
                        "pass": case.pass(),
                    })
                })
                .collect();
            (
                pass,
                serde_json::json!({
                    "gate": "a call the deployment runs for the device resolves once the device's watch reads its write",
                    "cases": each,
                    "pass": pass,
                }),
            )
        }
        Err(error) => (
            false,
            serde_json::json!({ "gate": "forwarded", "error": error, "pass": false }),
        ),
    };
    println!("gate {line}");
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
