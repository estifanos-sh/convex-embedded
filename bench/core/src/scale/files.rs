//! `files <bench pack> <dir>`: the `files` gate (docs/spec/files/storage.yaml, Delete). A device's
//! action or mutation deletes a file it stored, and returns or throws after: its URL asked later and
//! the watch of its document answer `null`, save where the mutation threw, which leaves the file.
//! One `gate` line a case.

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

/// A local function that deletes, and whether it throws after its delete.
struct Case {
    gate: &'static str,
    kind: CallKind,
    function: &'static str,
    refuse: bool,
}

const CASES: [Case; 4] = [
    Case {
        gate: "files: an action's delete stays applied where it returns after",
        kind: CallKind::Action,
        function: "local/files:fileDrop",
        refuse: false,
    },
    Case {
        gate: "files: an action's delete stays applied where it throws after",
        kind: CallKind::Action,
        function: "local/files:fileDrop",
        refuse: true,
    },
    Case {
        gate: "files: a mutation's delete applies where it returns",
        kind: CallKind::Mutation,
        function: "local/files:fileDiscard",
        refuse: false,
    },
    Case {
        gate: "files: a mutation's delete leaves the file where it throws",
        kind: CallKind::Mutation,
        function: "local/files:fileDiscard",
        refuse: true,
    },
];

/// A file stored and watched, then deleted as `case` says.
fn dropped(driven: &mut Driven, provider: u32, watch: u32, case: &Case) -> (bool, String) {
    let refuse = case.refuse;
    // docs/spec/files/storage.yaml, Delete
    let kept = refuse && matches!(case.kind, CallKind::Mutation);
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
        let deleted = call(driven, case.kind, case.function, args);
        let mut args = Object::new();
        args.insert("id", id);
        let url = call(driven, CallKind::Action, "local/files:fileUrl", args)?;
        Ok::<_, String>((before, deleted, url, shown(driven, watch)?))
    };
    match run(driven) {
        Ok((before, deleted, url, watched)) => {
            let ran = match &deleted {
                Ok(Value::Array(answers)) => {
                    !refuse
                        && matches!(answers.as_slice(), [Value::Null, Value::String(again)]
                            if again.contains("not found"))
                }
                Ok(_) => false,
                Err(message) => refuse && message.contains("refused after its delete"),
            };
            let left = if kept {
                matches!(url, Value::String(_)) && watched == before
            } else {
                url == Value::Null && watched == Value::Null
            };
            let pass = matches!(before, Value::String(_)) && ran && left;
            (
                pass,
                format!("delete {deleted:?}, url {url:?}, watch {watched:?}"),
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
            CASES
                .iter()
                .zip(1..)
                .map(|(case, watch)| (case.gate, dropped(&mut driven, provider, watch, case)))
                .collect::<Vec<_>>(),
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
    for (gate, (pass, found)) in cases {
        println!(
            "gate {}",
            serde_json::json!({ "gate": gate, "pass": pass, "found": found })
        );
        if !pass {
            code = ExitCode::FAILURE;
        }
    }
    code
}
