//! `devtools <pack> <socket> [dir]`: the devtools' row editor over a replicated row, offline, then
//! online against the bench application's deployment in process (`heavy.rs`,
//! `packages/embedded/bench/oracle/socket.ts`). The editor's edit of a replicated row is refused
//! `EMBEDDED_UNSUPPORTED` and writes nothing: no record names `$devtools`, the device's row is
//! unchanged, and the deployment's copy is the application's own write
//! (docs/spec/errors/unsupported.yaml, Devtools).

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CallRequest, CoreAnswer, CoreInput, Stand};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

const RUN: &str = "r:devtools";

/// What the editor's call answered, the device's row after it, each frame exchanged naming
/// `$devtools`, and the deployment's row once its watch landed.
struct Edited {
    answered: String,
    device: Option<String>,
    named: usize,
    deployment: Option<String>,
}

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

/// The `body` of the one row a `reads:listed` answer holds.
fn body(answer: Option<&Value>) -> Option<String> {
    let Some(Value::Array(rows)) = answer else {
        return None;
    };
    match rows.first() {
        Some(Value::Object(row)) => match row.get("body") {
            Some(Value::String(body)) => Some(body.clone()),
            _ => None,
        },
        _ => None,
    }
}

fn edited(pack: &str, program: &str, dir: &Path) -> Result<Edited, String> {
    let mut driven = Driven::opened(pack, &dir.join("devtools"), true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Edited, String> {
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        let id = driven
            .call(
                CallKind::Mutation,
                "reads:insert",
                &object(&[
                    ("run", Value::String(RUN.to_owned())),
                    ("n", Value::Float64(0.0)),
                    ("body", Value::String("x".to_owned())),
                ]),
            )?
            .ok_or("reads:insert did not settle")?;
        let call = driven.next_call();
        let edit = object(&[
            ("table", Value::String("reads".to_owned())),
            ("id", id),
            (
                "fields",
                object(&[
                    ("run", Value::String(RUN.to_owned())),
                    ("n", Value::Float64(0.0)),
                    ("body", Value::String("edited".to_owned())),
                ]),
            ),
        ]);
        driven.drive(vec![CoreInput::Call {
            call,
            request: CallRequest {
                kind: CallKind::Mutation,
                name: "$devtools:replace".to_owned(),
                args: edit.encode(),
                stand: Stand::Any,
                internal: true,
                replay: None,
                job: None,
                landed: None,
            },
        }])?;
        let answered = match driven.settled(call) {
            Some(CoreAnswer::Returned { .. }) => "returned".to_owned(),
            Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => format!(
                "{}: {}",
                failure.code.as_deref().unwrap_or("uncoded"),
                failure.message
            ),
            _ => "unsettled".to_owned(),
        };
        let all = object(&[("run", Value::String(RUN.to_owned()))]);
        let device = body(driven.call(CallKind::Query, "reads:listed", &all)?.as_ref());
        socket.heard = Some(Vec::new());
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        driven.published = Some(Vec::new());
        driven.drive(vec![CoreInput::Watch {
            watch: 1,
            provider: 0,
            request: request(CallKind::Query, "reads:listed", &all),
            hosted: true,
        }])?;
        socket.answer(&mut driven)?;
        let mut deployment = None;
        for publication in driven.published.take().into_iter().flatten() {
            if let (true, Some(CoreAnswer::Returned { value })) =
                (publication.subscribers.contains(&1), publication.answer)
            {
                let value =
                    Value::decode(&value).map_err(|_| "an undecodable answer".to_owned())?;
                deployment = body(Some(&value));
            }
        }
        let named = socket
            .heard
            .take()
            .into_iter()
            .flatten()
            .filter(|frame| frame.contains("$devtools"))
            .count();
        Ok(Edited {
            answered,
            device,
            named,
            deployment,
        })
    })();
    socket.close();
    ran
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale devtools <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/devtools"),
        std::path::PathBuf::from,
    );
    let outcome = edited(pack, program, &dir);
    std::fs::remove_dir_all(&dir).ok();
    match outcome {
        Ok(edited) => {
            let kept = Some("x".to_owned());
            let pass = edited.answered.starts_with("EMBEDDED_UNSUPPORTED")
                && edited.device == kept
                && edited.named == 0
                && edited.deployment == kept;
            println!(
                "gate {}",
                serde_json::json!({
                    "gate": "the devtools' edit of a replicated row is refused and writes nothing",
                    "answered": edited.answered,
                    "device": edited.device,
                    "named": edited.named,
                    "deployment": edited.deployment,
                    "pass": pass,
                })
            );
            if pass {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(error) => {
            eprintln!("devtools: {error}");
            ExitCode::FAILURE
        }
    }
}
