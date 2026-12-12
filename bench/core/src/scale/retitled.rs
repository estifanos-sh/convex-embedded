//! `retitled <pack> [dir]`: a held field of a row the device inserted, written by later calls
//! whose client was handed a landing before the first of them landed (docs/spec/fields/base.yaml,
//! Restart, Landed), as PGO training's `typing` writes it (`packages/embedded/bench/pgo.ts`): offline,
//! the device inserts a note (`notes:create`), then retitles it `KEYS` times (`notes:retitle`), each
//! call naming the landing the core last told its host before the first retitle. The field holds
//! no state but its seed before its first landing, so every retitle reads it there: judged, each
//! call returns, none refused `EMBEDDED_UNHELD`, and the note's title is the last one written.

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};

/// The retitles after the insert.
const KEYS: usize = 3;

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

struct Retitled {
    failures: Vec<String>,
    title: Option<String>,
}

impl Retitled {
    fn pass(&self) -> bool {
        self.failures.is_empty() && self.title.as_deref() == Some(&"t".repeat(KEYS))
    }
}

fn retitled(pack: &str, dir: &Path) -> Result<Retitled, String> {
    let mut driven = Driven::open(pack, &dir.join("retitled"))?;
    driven.drive(vec![CoreInput::Network { online: false }])?;
    let id = driven
        .call(CallKind::Mutation, "notes:create", &object(&[]))?
        .ok_or("notes:create did not settle")?;
    let handed = driven.landed;
    let mut failures = Vec::new();
    for key in 1..=KEYS {
        let call = driven.next_call();
        let mut asked = request(
            CallKind::Mutation,
            "notes:retitle",
            &object(&[
                ("id", id.clone()),
                ("title", Value::String("t".repeat(key))),
            ]),
        );
        asked.landed = handed;
        driven.drive(vec![CoreInput::Call {
            call,
            request: asked,
        }])?;
        match driven.settled(call) {
            Some(binding::CoreAnswer::Returned { .. }) => {}
            Some(
                binding::CoreAnswer::Threw { failure } | binding::CoreAnswer::Failed { failure },
            ) => failures.push(format!("retitle {key}: {}", failure.message)),
            _ => failures.push(format!("retitle {key} did not settle")),
        }
    }
    let note = driven.call(CallKind::Query, "notes:whole", &object(&[("id", id)]))?;
    let title = match note {
        Some(Value::Object(note)) => match note.get("plain") {
            Some(Value::String(title)) => Some(title.clone()),
            _ => None,
        },
        _ => None,
    };
    Ok(Retitled { failures, title })
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench-core scale retitled <pack> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("device-harness/retitled"),
        std::path::PathBuf::from,
    );
    let retitled = retitled(pack, &dir);
    std::fs::remove_dir_all(&dir).ok();
    let (pass, line) = match &retitled {
        Ok(retitled) => (
            retitled.pass(),
            serde_json::json!({
                "gate": "a held field of a row the device inserted takes every later write whose client was handed a landing before its first",
                "keys": KEYS,
                "failures": retitled.failures,
                "title": retitled.title,
                "pass": retitled.pass(),
            }),
        ),
        Err(error) => (
            false,
            serde_json::json!({ "gate": "retitled", "error": error, "pass": false }),
        ),
    };
    println!("gate {line}");
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
