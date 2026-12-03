//! `removed <pack> <socket> [dir]`: the `removed` check's last stage
//! (`packages/embedded/bench/removed.ts`) over the real kernel and driver and the bench
//! application's deployment in process (`heavy.rs`, `packages/embedded/bench/oracle/socket.ts`).
//! Another client writes a row's optional held text (`nests.second`); the device holds the row on a
//! hosted watch (`nests:get`), writes the text again (`nests:second`), which lands and folds, and
//! the other client then removes it (docs/spec/fields/log.yaml, Removed), which the core's session
//! reads on its next connection: the device's watch shows the row with no key for the text, as the
//! deployment's row holds none, never its empty value. The page lands the row without the key before
//! the chunks that empty the field's head, which trails it (docs/spec/fields/base.yaml, Device).
//!
//! Then the negative case: the device writes the held text `borns.text` of a row holding no key
//! for it and of one holding it, by id alone, so each record waits on the settle that folds it
//! into its row (docs/spec/fields/sequencer.yaml, Lag), which the held scheduler keeps back past
//! the commit: the rows the pages land meanwhile, moved past the commit by another client's insert,
//! hold the deployment's row before that fold, and release it (docs/spec/sync/pages.yaml, Applied). The
//! device then inserts a row the watched page lists, its push answered only after the transitions
//! it moved, so the page write naming that row waits on the device's resolve
//! (docs/spec/sync/pages.yaml, Echo) while the settle's transition folds both records. Each write
//! stays visible through that wait and after it, as the deployment's rows hold it.

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreEffect, CoreInput};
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

/// What the device's watch showed of each row's `text` while the page write waited on its resolve
/// and once everything was answered, and what the deployment's rows held.
struct Kept {
    resolving: bool,
    /// The jobs the held scheduler ran at its release: the settles that fold the two records.
    settles: u64,
    during: (String, String),
    after: (String, String),
    deployed: (String, String),
}

impl Kept {
    fn pass(&self) -> bool {
        let folded = || ("\"folded\"".to_owned(), "\"folded\"".to_owned());
        self.resolving
            && self.settles > 0
            && self.during == folded()
            && self.after == folded()
            && self.deployed == folded()
    }
}

fn text(rows: Option<&Value>, id: &str) -> String {
    let Some(Value::Array(rows)) = rows else {
        return format!("no rows: {rows:?}");
    };
    let row = rows.iter().find_map(|row| match row {
        Value::Object(fields) if fields.get("_id") == Some(&Value::String(id.to_owned())) => {
            Some(fields)
        }
        _ => None,
    });
    match row.map(|fields| fields.get("text")) {
        None => "no row".to_owned(),
        Some(None) => "absent".to_owned(),
        Some(Some(Value::String(text))) => format!("{text:?}"),
        Some(Some(other)) => format!("{other:?}"),
    }
}

fn texts(driven: &Driven, ids: (&str, &str)) -> Result<(String, String), String> {
    let rows = driven
        .shown(1)
        .map(|bytes| Value::decode(bytes).map_err(|_| "an undecodable answer".to_owned()))
        .transpose()?;
    Ok((text(rows.as_ref(), ids.0), text(rows.as_ref(), ids.1)))
}

/// What the deployment's rows `ids` hold of `text`, read over a connection of its own.
fn deployed_texts(socket: &mut Socket, ids: (&str, &str)) -> Result<(String, String), String> {
    let frame = serde_json::json!({
        "type": "ModifyQuerySet",
        "baseVersion": 0,
        "newVersion": 1,
        "modifications": [{ "type": "Add", "queryId": 0, "udfPath": "borns:rows", "args": [{ "run": KEPT }] }],
    });
    let answered = socket.read(&frame.to_string())?;
    let transition: serde_json::Value = answered
        .first()
        .and_then(|text| serde_json::from_str(text).ok())
        .ok_or("the deployment answered no transition")?;
    let rows = transition["modifications"][0]["value"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let of = |id: &str| {
        rows.iter().find(|row| row["_id"] == id).map_or_else(
            || "no row".to_owned(),
            |row| match row.get("text") {
                None => "absent".to_owned(),
                Some(value) => value.to_string(),
            },
        )
    };
    Ok((of(ids.0), of(ids.1)))
}

const KEPT: &str = "removed-kept";

/// Hands the core the transitions its insert's push moved, that push's answer withheld, then the
/// held scheduler's settles: whether the core asked a resolve meanwhile, the settles run, and what
/// the watch showed of `ids` before the answer. The answer is handed last, and every frame the core
/// sent meanwhile is left for the deployment to answer.
fn withheld(
    driven: &mut Driven,
    socket: &mut Socket,
    ids: (&str, &str),
) -> Result<(bool, u64, (String, String)), String> {
    let mut stashed = Vec::new();
    let mut answers = Vec::new();
    let mut on = None;
    for effect in std::mem::take(&mut driven.wire) {
        match &effect {
            CoreEffect::Send {
                socket: at,
                message,
            } if message.contains(r#""type":"Mutation""#) => {
                on = Some(*at);
                for text in socket.sent(message)? {
                    let input = CoreInput::Frame {
                        socket: *at,
                        text: text.clone().into(),
                    };
                    if text.contains(r#""type":"MutationResponse""#) {
                        answers.push(input);
                    } else {
                        driven.drive(vec![input])?;
                    }
                }
            }
            _ => stashed.push(effect),
        }
    }
    let on = on.ok_or("the device sent no push of its insert")?;
    let (held, ..) = socket.jobs()?;
    let released = socket.released()?;
    let (ran, ..) = socket.jobs()?;
    driven.drive(
        released
            .into_iter()
            .map(|text| CoreInput::Frame {
                socket: on,
                text: text.into(),
            })
            .collect(),
    )?;
    let during = texts(driven, ids)?;
    stashed.append(&mut driven.wire);
    let resolving = stashed.iter().any(
        |effect| matches!(effect, CoreEffect::Send { message, .. } if message.contains("resolve")),
    );
    driven.wire = stashed;
    driven.drive(answers)?;
    Ok((resolving, ran - held, during))
}

fn kept(pack: &str, program: &str, dir: &Path) -> Result<Kept, String> {
    let mut driven = Driven::opened(pack, &dir.join("kept"), true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Kept, String> {
        socket.answer(&mut driven)?;
        let keyless = socket.write(
            "borns:insertUnset",
            &serde_json::json!({ "run": KEPT, "field": "text", "how": "patch", "last": "gone" }),
        )?;
        let keyed = socket.write(
            "borns:insert",
            &serde_json::json!({ "run": KEPT, "how": "alone", "field": "text", "last": "seed" }),
        )?;
        let (Some(keyless), Some(keyed)) = (keyless.as_str(), keyed.as_str()) else {
            return Err(format!("the inserts answered {keyless} and {keyed}"));
        };
        let ids = (keyless.to_owned(), keyed.to_owned());
        let ids = (ids.0.as_str(), ids.1.as_str());
        driven.drive(vec![CoreInput::Watch {
            watch: 1,
            provider: 0,
            request: request(
                CallKind::Query,
                "borns:rows",
                &object(&[("run", Value::String(KEPT.to_owned()))]),
            ),
            hosted: true,
        }])?;
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        socket.hold()?;
        for id in [ids.0, ids.1] {
            driven.call(
                CallKind::Mutation,
                "borns:put",
                &object(&[
                    ("id", Value::String(id.to_owned())),
                    ("field", Value::String("text".to_owned())),
                    ("value", Value::String("folded".to_owned())),
                ]),
            )?;
        }
        socket.answer(&mut driven)?;
        // Another client's insert moves the page past the writes' commit, so on the next
        // connection its rows land, and release, the deployment's rows before the settles.
        socket.write(
            "borns:insert",
            &serde_json::json!({ "run": KEPT, "how": "alone", "field": "count", "last": 5 }),
        )?;
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        driven.call(
            CallKind::Mutation,
            "borns:insert",
            &object(&[
                ("run", Value::String(KEPT.to_owned())),
                ("how", Value::String("alone".to_owned())),
                ("field", Value::String("count".to_owned())),
                ("last", Value::Float64(2.0)),
            ]),
        )?;
        let (resolving, settles, during) = withheld(&mut driven, &mut socket, ids)?;
        socket.answer(&mut driven)?;
        let after = texts(&driven, ids)?;
        let deployed = deployed_texts(&mut socket, ids)?;
        Ok(Kept {
            resolving,
            settles,
            during,
            after,
            deployed,
        })
    })();
    socket.close();
    ran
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
    let held = kept(pack, program, &dir);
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
    let (kept, line) = match &held {
        Ok(held) => (
            held.pass(),
            serde_json::json!({
                "gate": "a folded own write of a held text stays shown over a keyless row and a keyed one while a page write waits on its resolve",
                "resolving": held.resolving,
                "settles": held.settles,
                "during": [held.during.0, held.during.1],
                "after": [held.after.0, held.after.1],
                "deployed": [held.deployed.0, held.deployed.1],
                "pass": held.pass(),
            }),
        ),
        Err(error) => (
            false,
            serde_json::json!({ "gate": "removed kept", "error": error, "pass": false }),
        ),
    };
    println!("gate {line}");
    if pass && kept {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
