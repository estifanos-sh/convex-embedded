//! `removed <pack> <socket> [dir]`: the `removed` check's last stage
//! (`packages/embedded/bench/removed.ts`) over the real kernel and driver and the bench
//! application's deployment in process (`heavy.rs`, `packages/embedded/bench/oracle/socket.ts`).
//! Another client writes a row's optional held text (`nests.second`); the device holds the row on a
//! hosted watch (`nests:get`), writes the text again (`nests:second`), which lands and folds, and
//! the other client then removes it (docs/spec/fields/log.yaml, Removed), which the core's session
//! reads on its next connection: the device's watch shows the row with no key for the text, as the
//! deployment's row holds none, never its empty value. The page lands the row without the key before
//! the chunks that empty the field's head, which trails it (docs/spec/fields/base.yaml, Device).

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

const RUN: &str = "removed";

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

fn shown(driven: &Driven) -> Result<Option<Value>, String> {
    driven
        .shown(1)
        .map(|bytes| Value::decode(bytes).map_err(|_| "an undecodable answer".to_owned()))
        .transpose()
}

/// What the device's watch showed of `second` after each step: written, then removed; and what
/// the deployment's row held then.
struct Shown {
    written: String,
    removed: String,
    deployed: String,
}

impl Shown {
    fn pass(&self) -> bool {
        self.written == "\"written and pushed\""
            && self.removed == "absent"
            && self.deployed == "absent"
    }
}

fn second(row: Option<&Value>) -> String {
    match row {
        Some(Value::Object(fields)) => match fields.get("second") {
            None => "absent".to_owned(),
            Some(Value::String(text)) => format!("{text:?}"),
            Some(other) => format!("{other:?}"),
        },
        other => format!("no row: {other:?}"),
    }
}

/// What the deployment's row holds of `second`, read over a connection of its own.
fn deployed(socket: &mut Socket) -> Result<String, String> {
    let frame = serde_json::json!({
        "type": "ModifyQuerySet",
        "baseVersion": 0,
        "newVersion": 1,
        "modifications": [{ "type": "Add", "queryId": 0, "udfPath": "nests:get", "args": [{ "run": RUN, "n": 0 }] }],
    });
    let answered = socket.read(&frame.to_string())?;
    let transition: serde_json::Value = answered
        .first()
        .and_then(|text| serde_json::from_str(text).ok())
        .ok_or("the deployment answered no transition")?;
    let row = &transition["modifications"][0]["value"];
    Ok(match row.get("second") {
        None => "absent".to_owned(),
        Some(value) => value.to_string(),
    })
}

fn removed(pack: &str, program: &str, dir: &Path) -> Result<Shown, String> {
    let mut driven = Driven::opened(pack, &dir.join("removed"), true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Shown, String> {
        socket.answer(&mut driven)?;
        socket.write(
            "nests:seed",
            &serde_json::json!({ "run": RUN, "from": 0, "count": 1, "body": "body" }),
        )?;
        socket.write(
            "nests:second",
            &serde_json::json!({ "run": RUN, "n": 0, "second": "written" }),
        )?;
        driven.drive(vec![CoreInput::Watch {
            watch: 1,
            provider: 0,
            request: request(
                CallKind::Query,
                "nests:get",
                &object(&[
                    ("run", Value::String(RUN.to_owned())),
                    ("n", Value::Float64(0.0)),
                ]),
            ),
            hosted: true,
        }])?;
        socket.answer(&mut driven)?;
        // The first connection pulls no page for a watch added on it; the next one does.
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        driven.call(
            CallKind::Mutation,
            "nests:second",
            &object(&[
                ("run", Value::String(RUN.to_owned())),
                ("n", Value::Float64(0.0)),
                ("second", Value::String("written and pushed".to_owned())),
            ]),
        )?;
        socket.answer(&mut driven)?;
        let written = second(shown(&driven)?.as_ref());
        socket.write("nests:second", &serde_json::json!({ "run": RUN, "n": 0 }))?;
        // The core's session reads another client's commit in the next transition it is handed.
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        let removed = second(shown(&driven)?.as_ref());
        let deployed = deployed(&mut socket)?;
        Ok(Shown {
            written,
            removed,
            deployed,
        })
    })();
    socket.close();
    ran
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale removed <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/removed"),
        std::path::PathBuf::from,
    );
    let ran = removed(pack, program, &dir);
    std::fs::remove_dir_all(&dir).ok();
    let (pass, line) = match &ran {
        Ok(shown) => (
            shown.pass(),
            serde_json::json!({
                "gate": "a held text another client removes after the device's write folded shows no key on the device",
                "written": shown.written,
                "removed": shown.removed,
                "deployed": shown.deployed,
                "pass": shown.pass(),
            }),
        ),
        Err(error) => (
            false,
            serde_json::json!({ "gate": "removed", "error": error, "pass": false }),
        ),
    };
    println!("gate {line}");
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
