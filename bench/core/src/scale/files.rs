//! `files <bench pack> <dir>`: the `files` gate (docs/spec/files/storage.yaml, Delete). A device's
//! action deletes a file it stored, and returns or throws after: its URL asked later and the watch
//! of its document answer `null`. One `gate` line a case.

use binding::{CallKind, CoreAnswer, CoreInput};
use std::path::Path;
use std::process::ExitCode;
use value::{Object, Value};

use super::device::{Driven, request};

fn answered(answer: Option<CoreAnswer>) -> Result<Value, String> {
    match answer {
        Some(CoreAnswer::Returned { value }) => {
            Value::decode(&value).map_err(|error| error.to_string())
        }
        Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => {
            Err(failure.message)
        }
        _ => Err("the core answered no value".to_owned()),
    }
}

fn call(driven: &mut Driven, kind: CallKind, name: &str, args: Object) -> Result<Value, String> {
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Call {
        call,
        request: request(kind, name, &Value::Object(args)),
    }])?;
    answered(driven.settled(call))
}

/// What the core last published to `watch`.
fn shown(driven: &Driven, watch: u32) -> Result<Value, String> {
    answered(
        driven
            .published
            .iter()
            .flatten()
            .rev()
            .filter(|publication| publication.subscribers.contains(&watch))
            .find_map(|publication| publication.answer.clone()),
    )
}

/// A file stored and watched, then deleted by an action that `refuse`s after its delete or returns.
fn dropped(driven: &mut Driven, provider: u32, watch: u32, refuse: bool) -> (bool, String) {
    let run = |driven: &mut Driven| {
        let mut args = Object::new();
        args.insert("bytes", Value::Float64(8.0));
        let id = call(driven, CallKind::Action, "local/files:fileStore", args)?;
        let mut args = Object::new();
        args.insert("id", id.clone());
        driven.drive(vec![CoreInput::Watch {
            watch,
            provider,
            request: request(
                CallKind::Query,
                "local/files:fileSeen",
                &Value::Object(args.clone()),
            ),
            hosted: false,
        }])?;
        let before = shown(driven, watch)?;
        args.insert("refuse", Value::Boolean(refuse));
        let action = call(driven, CallKind::Action, "local/files:fileDrop", args);
        let mut args = Object::new();
        args.insert("id", id);
        let url = call(driven, CallKind::Action, "local/files:fileUrl", args)?;
        Ok::<_, String>((before, action, url, shown(driven, watch)?))
    };
    match run(driven) {
        Ok((before, action, url, watched)) => {
            let ran = match &action {
                Ok(Value::Array(answers)) => {
                    !refuse
                        && matches!(answers.as_slice(), [Value::Null, Value::String(again)]
                            if again.contains("not found"))
                }
                Ok(_) => false,
                Err(message) => refuse && message.contains("refused after its delete"),
            };
            let pass = matches!(before, Value::String(_))
                && ran
                && url == Value::Null
                && watched == Value::Null;
            (
                pass,
                format!("action {action:?}, url {url:?}, watch {watched:?}"),
            )
        }
        Err(error) => (false, error),
    }
}

pub(super) fn run(args: &[String]) -> ExitCode {
    let [pack, dir] = args else {
        eprintln!("usage: bench-core scale files <bench pack> <dir>");
        return ExitCode::FAILURE;
    };
    let cases = || {
        let mut driven = Driven::apart(pack, &Path::new(dir).join("device"))?;
        driven.published = Some(Vec::new());
        let arrive = driven.next_call();
        driven.drive(vec![CoreInput::Arrive {
            call: arrive,
            hosted: false,
        }])?;
        let Some(CoreAnswer::Provider { provider }) = driven.settled(arrive) else {
            return Err("no provider arrived".to_owned());
        };
        Ok::<_, String>(
            [(1, false), (2, true)]
                .map(|(watch, refuse)| (refuse, dropped(&mut driven, provider, watch, refuse))),
        )
    };
    let cases = match cases() {
        Ok(cases) => cases,
        Err(error) => {
            eprintln!("files: {error}");
            return ExitCode::FAILURE;
        }
    };
    let mut code = ExitCode::SUCCESS;
    for (refuse, (pass, found)) in cases {
        let then = if refuse { "throws" } else { "returns" };
        println!(
            "gate {}",
            serde_json::json!({
                "gate": format!("files: an action's delete stays applied where it {then} after"),
                "pass": pass,
                "found": found,
            })
        );
        if !pass {
            code = ExitCode::FAILURE;
        }
    }
    code
}
