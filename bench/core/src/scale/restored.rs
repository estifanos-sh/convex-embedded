//! `restored <pack> <socket> [dir]`: the `revisions` check's `restore` and `refused` stages
//! (`packages/embedded/bench/revisions.ts`) in process, against the bench application's deployment
//! behind one sync socket (`heavy.rs`, `packages/embedded/bench/oracle/socket.ts`). Another client
//! writes a flagged run's note with a text and five items; the device holds `history:get`,
//! `history:list`, `notes:whole` and `history:whole` of it as the check's device does, saves it,
//! and types a keystroke the deployment refuses (`notes:edit`'s `fail`), while the other client
//! drops the first item and appends `100`. Offline, the device restores the savepoint while the
//! other client appends `101`; online, its push lands after that append. The note then holds the
//! saved items and `101` (docs/spec/mutations/revisions.yaml, Patch: the restore's write merges with
//! what landed since), the restore keeps no `rejected` revision of its own (Archive: it applied),
//! and restoring the refused keystroke's revision leaves the note its after-image (Restore).

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

const RUN: &str = "r:restored";
const TEXT: &str = "abcdefghij";

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

fn field<'a>(value: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter().try_fold(value, |held, key| match held {
        Value::Object(object) => object.get(key),
        _ => None,
    })
}

/// The `n` of each item of `items`, in order.
fn ns(items: Option<&Value>) -> Vec<f64> {
    match items {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|item| match field(item, &["n"]) {
                Some(Value::Float64(n)) => Some(*n),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn sorted(mut ns: Vec<f64>) -> Vec<f64> {
    ns.sort_by(f64::total_cmp);
    ns
}

fn text(value: Option<&Value>) -> Option<String> {
    match value {
        Some(Value::String(text)) => Some(text.clone()),
        _ => None,
    }
}

/// A `rejected` revision the device holds: its `revId`, and its text and items.
#[derive(Clone)]
struct Rejected {
    rev_id: String,
    text: Option<String>,
    items: Vec<f64>,
}

#[derive(Default)]
struct Restored {
    saved: Vec<f64>,
    landed: Vec<f64>,
    rejected_before: Vec<String>,
    rejected_after: Vec<String>,
    outcomes: Vec<String>,
    image: Option<(String, Vec<f64>)>,
    after: Option<(String, Vec<f64>)>,
}

impl Restored {
    fn failures(&self) -> Vec<String> {
        let mut failures = Vec::new();
        let expected = sorted([self.saved.as_slice(), &[101.0]].concat());
        let landed = sorted(self.landed.clone());
        if landed != expected {
            failures.push(format!(
                "restore: items {landed:?}, saved {:?} and 101 concurrent",
                self.saved
            ));
        }
        if self.rejected_before.is_empty() {
            failures.push("edit: the refused keystroke kept no rejected revision".to_owned());
        }
        if self.rejected_after != self.rejected_before {
            failures.push(format!(
                "restore: rejected revisions {} before, {} after",
                self.rejected_before.len(),
                self.rejected_after.len()
            ));
        }
        match (&self.image, &self.after) {
            (Some(image), Some(after)) if image == after => {}
            (Some(image), after) => failures.push(format!(
                "refused: the note is {after:?}, not the refused write's after-image {image:?}"
            )),
            (None, _) => failures.push("refused: no refused write to restore".to_owned()),
        }
        failures
    }
}

/// Every `rejected` revision `history:whole` lists of note `id`, read offline, newest first.
fn rejected(driven: &mut Driven, socket: &mut Socket, id: &str) -> Result<Vec<Rejected>, String> {
    driven.drive(vec![CoreInput::Network { online: false }])?;
    socket.answer(driven)?;
    let listed = driven.call(
        CallKind::Query,
        "history:whole",
        &object(&[("id", Value::String(id.to_owned()))]),
    )?;
    driven.drive(vec![CoreInput::Network { online: true }])?;
    socket.answer(driven)?;
    Ok(match listed {
        Some(Value::Array(listed)) => listed
            .iter()
            .filter(|revision| {
                matches!(field(revision, &["origin"]), Some(Value::String(origin)) if origin == "rejected")
            })
            .filter_map(|revision| {
                Some(Rejected {
                    rev_id: text(field(revision, &["revId"]))?,
                    text: text(field(revision, &["value", "body", "text"])),
                    items: ns(field(revision, &["value", "doc", "items"])),
                })
            })
            .collect(),
        _ => Vec::new(),
    })
}

/// The note as the deployment holds it, as another client's savepoint of it answers it.
fn hosted(socket: &mut Socket, id: &str) -> Result<(String, Vec<f64>), String> {
    let got = socket.write("history:save", &serde_json::json!({ "id": id }))?;
    let items = got["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| item["n"].as_f64())
        .collect();
    Ok((got["text"].as_str().unwrap_or("").to_owned(), items))
}

/// A flagged run's note, written by another client, held by the device's watches as the check's
/// device holds it, and its savepoint by the device: the note's id and what the save answered.
fn held(driven: &mut Driven, socket: &mut Socket) -> Result<(String, Value), String> {
    let born = socket.write(
        "notes:born",
        &serde_json::json!({ "run": RUN, "text": TEXT, "items": 5 }),
    )?;
    let id = born.as_str().ok_or("notes:born returned no id")?.to_owned();
    socket.write("notes:flag", &serde_json::json!({ "run": RUN }))?;
    socket.answer(driven)?;
    driven.drive(vec![CoreInput::Network { online: true }])?;
    socket.answer(driven)?;
    let note = object(&[("id", Value::String(id.clone()))]);
    let watches = [
        (1, "history:get"),
        (2, "history:list"),
        (3, "notes:whole"),
        (4, "history:whole"),
    ];
    driven.drive(
        watches
            .iter()
            .map(|(watch, name)| CoreInput::Watch {
                watch: *watch,
                provider: 0,
                request: request(CallKind::Query, name, &note),
                hosted: true,
            })
            .collect(),
    )?;
    socket.answer(driven)?;
    let saved = driven
        .call(CallKind::Mutation, "history:save", &note)?
        .ok_or("history:save did not settle")?;
    socket.answer(driven)?;
    Ok((id, saved))
}

fn restored(pack: &str, program: &str, dir: &Path) -> Result<Restored, String> {
    let mut driven = Driven::opened(pack, &dir.join("restored"), true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Restored, String> {
        let (id, saved) = held(&mut driven, &mut socket)?;
        let rev_id = text(field(&saved, &["revId"])).ok_or("history:save named no revId")?;
        let mut restored = Restored {
            saved: ns(field(&saved, &["items"])),
            ..Restored::default()
        };
        let call = driven.next_call();
        driven.drive(vec![CoreInput::Call {
            call,
            request: request(
                CallKind::Mutation,
                "notes:edit",
                &object(&[
                    ("id", Value::String(id.clone())),
                    ("pos", Value::Float64(0.0)),
                    ("remove", Value::Float64(0.0)),
                    ("text", Value::String("F".to_owned())),
                    ("mode", Value::String("fail".to_owned())),
                ]),
            ),
        }])?;
        socket.answer(&mut driven)?;
        socket.write("history:drop", &serde_json::json!({ "id": id, "at": 0 }))?;
        socket.write("notes:append", &serde_json::json!({ "id": id, "n": 100 }))?;
        socket.answer(&mut driven)?;
        let before = rejected(&mut driven, &mut socket, &id)?;
        restored.rejected_before = before.iter().map(|each| each.rev_id.clone()).collect();

        socket.heard = Some(Vec::new());
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        driven.call(
            CallKind::Mutation,
            "history:restore",
            &object(&[
                ("id", Value::String(id.clone())),
                ("revId", Value::String(rev_id)),
            ]),
        )?;
        socket.write("notes:append", &serde_json::json!({ "id": id, "n": 101 }))?;
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        for frame in socket.heard.take().into_iter().flatten() {
            for key in [r#""outcome":""#, r#""verdict":""#] {
                restored
                    .outcomes
                    .extend(frame.match_indices(key).filter_map(|(at, _)| {
                        let rest = &frame[at + key.len()..];
                        rest.find('"').map(|end| rest[..end].to_owned())
                    }));
            }
        }
        restored.landed = hosted(&mut socket, &id)?.1;
        let after = rejected(&mut driven, &mut socket, &id)?;
        restored.rejected_after = after.iter().map(|each| each.rev_id.clone()).collect();

        if let Some(image) = before.first() {
            restored.image = Some((image.text.clone().unwrap_or_default(), image.items.clone()));
            driven.call(
                CallKind::Mutation,
                "history:restore",
                &object(&[
                    ("id", Value::String(id.clone())),
                    ("revId", Value::String(image.rev_id.clone())),
                ]),
            )?;
            socket.answer(&mut driven)?;
            restored.after = Some(hosted(&mut socket, &id)?);
        }
        Ok(restored)
    })();
    socket.close();
    drop(driven);
    ran
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale restored <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/restored"),
        std::path::PathBuf::from,
    );
    let pass = match restored(pack, program, &dir) {
        Ok(restored) => {
            let failures = restored.failures();
            println!(
                "gate {}",
                serde_json::json!({
                    "gate": "a restore keeps the concurrent append, archives nothing, and a refused write's revision restores",
                    "saved": restored.saved,
                    "restored": restored.landed,
                    "rejectedBefore": restored.rejected_before.len(),
                    "rejectedAfter": restored.rejected_after.len(),
                    "outcomes": restored.outcomes,
                    "image": restored.image,
                    "after": restored.after,
                    "failures": failures,
                    "pass": failures.is_empty(),
                })
            );
            failures.is_empty()
        }
        Err(error) => {
            eprintln!("restored: {error}");
            false
        }
    };
    std::fs::remove_dir_all(&dir).ok();
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
