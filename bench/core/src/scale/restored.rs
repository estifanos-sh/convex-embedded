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
//!
//! The scheduler is held across the restore's push, so the note is read as the push's own
//! transaction left it, before any settle folds it: it holds the saved items and `101` at once
//! (principles.Deterministic). A second note runs the restore behind a drop of the device's in the
//! same call, which the other client's own drop of the first item makes its deployment handler run
//! on the second, so the call corrects it (fields/merge.yaml, Head) and prepares the restore again
//! on what that correction left: the restore's ops re-insert the item its device dropped, the
//! second item stays as the correction left it, and `101` stays, at once as the push leaves the row
//! and after its settles (Patch).

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

const RUN: &str = "r:restored";
const TEXT: &str = "abcdefghij";
/// The short note's text, which one fold's records outweigh as a rendered value.
const SHORT: &str = "a";
/// The keystroke the device types after its save, which its restore takes out again.
const OWN: &str = "Y";
/// The keystroke the other client types at the note's start while the device restores.
const TYPED: &str = "X";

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
    pushed: Vec<f64>,
    landed: Vec<f64>,
    /// The saved text, and the note's text as the push left it and settled.
    saved_text: String,
    pushed_text: String,
    landed_text: String,
    rejected_before: Vec<String>,
    rejected_after: Vec<String>,
    outcomes: Vec<String>,
    image: Option<(String, Vec<f64>)>,
    after: Option<(String, Vec<f64>)>,
}

/// The second note's restore, behind a drop the call corrects.
#[derive(Default)]
struct Corrected {
    saved: Vec<f64>,
    pushed: Vec<f64>,
    landed: Vec<f64>,
    outcomes: Vec<String>,
}

impl Corrected {
    fn failures(&self) -> Vec<String> {
        let kept = self
            .saved
            .iter()
            .enumerate()
            .filter_map(|(at, n)| (at != 1).then_some(*n));
        let expected = sorted(kept.chain([101.0]).collect());
        let mut failures = Vec::new();
        for (when, items) in [
            ("as the push left the row", &self.pushed),
            ("settled", &self.landed),
        ] {
            let items = sorted(items.clone());
            if items != expected {
                failures.push(format!(
                    "corrected: items {items:?} {when}, not {expected:?}: saved {:?} past the corrected drop, and 101 concurrent",
                    self.saved
                ));
            }
        }
        failures
    }
}

impl Restored {
    fn failures(&self) -> Vec<String> {
        let mut failures = Vec::new();
        let expected = sorted([self.saved.as_slice(), &[101.0]].concat());
        let pushed = sorted(self.pushed.clone());
        if pushed != expected {
            failures.push(format!(
                "restore: items {pushed:?} as the push left the row, saved {:?} and 101 concurrent",
                self.saved
            ));
        }
        let landed = sorted(self.landed.clone());
        if landed != expected {
            failures.push(format!(
                "restore: items {landed:?}, saved {:?} and 101 concurrent",
                self.saved
            ));
        }
        let expected = format!("{TYPED}{}", self.saved_text);
        for (when, text) in [
            ("as the push left the row", &self.pushed_text),
            ("settled", &self.landed_text),
        ] {
            if *text != expected {
                failures.push(format!(
                    "restore: text {text:?} {when}, not {expected:?}: saved {:?} and {TYPED:?} typed concurrently",
                    self.saved_text
                ));
            }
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
/// device holds it, and its savepoint by the device, its watches numbered from `first`: the note's
/// id and what the save answered.
fn held(
    driven: &mut Driven,
    socket: &mut Socket,
    first: u32,
    text: &str,
) -> Result<(String, Value), String> {
    let born = socket.write(
        "notes:born",
        &serde_json::json!({ "run": RUN, "text": text, "items": 5 }),
    )?;
    let id = born.as_str().ok_or("notes:born returned no id")?.to_owned();
    socket.write("notes:flag", &serde_json::json!({ "run": RUN }))?;
    socket.answer(driven)?;
    driven.drive(vec![CoreInput::Network { online: true }])?;
    socket.answer(driven)?;
    let note = object(&[("id", Value::String(id.clone()))]);
    let watches = [
        (first, "history:get"),
        (first + 1, "history:list"),
        (first + 2, "notes:whole"),
        (first + 3, "history:whole"),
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

/// The note's text and items as the device's push left its row, the scheduler held across it so no
/// settle runs before the read; then every held job run and answered.
fn pushed(
    driven: &mut Driven,
    socket: &mut Socket,
    id: &str,
) -> Result<(String, Vec<f64>), String> {
    socket.hold()?;
    driven.drive(vec![CoreInput::Network { online: true }])?;
    socket.answer(driven)?;
    let note = hosted(socket, id)?;
    socket.release(driven)?;
    Ok(note)
}

/// Each outcome and held verdict the frames heard since `heard` was set answered.
fn outcomes(socket: &mut Socket) -> Vec<String> {
    let mut outcomes = Vec::new();
    for frame in socket.heard.take().into_iter().flatten() {
        for key in [r#""outcome":""#, r#""verdict":""#] {
            outcomes.extend(frame.match_indices(key).filter_map(|(at, _)| {
                let rest = &frame[at + key.len()..];
                rest.find('"').map(|end| rest[..end].to_owned())
            }));
        }
    }
    outcomes
}

/// A third note of one character, the device's own keystroke typed after its save: offline, the
/// device restores the savepoint while the other client types at its start, so the restore's push
/// rebuilds the field's frontier from the folds its floor keeps (docs/spec/fields/merge.yaml,
/// Floor), which a short field keeps as a long one does.
#[derive(Default)]
struct Short {
    saved: String,
    pushed: String,
    landed: String,
    rejected_before: usize,
    rejected_after: usize,
    outcomes: Vec<String>,
}

impl Short {
    fn failures(&self) -> Vec<String> {
        let mut failures = Vec::new();
        let expected = format!("{TYPED}{}", self.saved);
        for (when, text) in [
            ("as the push left the row", &self.pushed),
            ("settled", &self.landed),
        ] {
            if *text != expected {
                failures.push(format!(
                    "short: text {text:?} {when}, not {expected:?}: saved {:?} and {TYPED:?} typed concurrently",
                    self.saved
                ));
            }
        }
        if self.rejected_after != self.rejected_before {
            failures.push(format!(
                "short: rejected revisions {} before, {} after",
                self.rejected_before, self.rejected_after
            ));
        }
        failures
    }
}

fn short(driven: &mut Driven, socket: &mut Socket) -> Result<Short, String> {
    let (id, saved) = held(driven, socket, 9, SHORT)?;
    let rev_id = text(field(&saved, &["revId"])).ok_or("history:save named no revId")?;
    let mut short = Short {
        saved: text(field(&saved, &["text"])).unwrap_or_default(),
        ..Short::default()
    };
    driven.call(
        CallKind::Mutation,
        "notes:edit",
        &object(&[
            ("id", Value::String(id.clone())),
            ("pos", Value::Float64(1.0)),
            ("remove", Value::Float64(0.0)),
            ("text", Value::String(OWN.to_owned())),
            ("mode", Value::String("type".to_owned())),
        ]),
    )?;
    socket.answer(driven)?;
    short.rejected_before = rejected(driven, socket, &id)?.len();
    socket.heard = Some(Vec::new());
    driven.drive(vec![CoreInput::Network { online: false }])?;
    socket.answer(driven)?;
    driven.call(
        CallKind::Mutation,
        "history:restore",
        &object(&[
            ("id", Value::String(id.clone())),
            ("revId", Value::String(rev_id)),
        ]),
    )?;
    socket.write(
        "notes:edit",
        &serde_json::json!({ "id": id, "pos": 0, "remove": 0, "text": TYPED, "mode": "type" }),
    )?;
    short.pushed = pushed(driven, socket, &id)?.0;
    short.outcomes = outcomes(socket);
    short.landed = hosted(socket, &id)?.0;
    short.rejected_after = rejected(driven, socket, &id)?.len();
    Ok(short)
}

/// A second note, saved; offline, the device drops its first item and restores the savepoint in
/// one call while the other client drops the first item too and appends `101`, so the drop's
/// deployment handler drops the next and the call corrects it before it judges the restore.
fn corrected(driven: &mut Driven, socket: &mut Socket) -> Result<Corrected, String> {
    let (id, saved) = held(driven, socket, 5, TEXT)?;
    let rev_id = text(field(&saved, &["revId"])).ok_or("history:save named no revId")?;
    let mut corrected = Corrected {
        saved: ns(field(&saved, &["items"])),
        ..Corrected::default()
    };
    socket.heard = Some(Vec::new());
    driven.drive(vec![CoreInput::Network { online: false }])?;
    socket.answer(driven)?;
    let note = |extra: (&str, Value)| object(&[("id", Value::String(id.clone())), extra]);
    driven.call(
        CallKind::Mutation,
        "history:drop",
        &note(("at", Value::Float64(0.0))),
    )?;
    driven.call(
        CallKind::Mutation,
        "history:restore",
        &note(("revId", Value::String(rev_id))),
    )?;
    socket.write("history:drop", &serde_json::json!({ "id": id, "at": 0 }))?;
    socket.write("notes:append", &serde_json::json!({ "id": id, "n": 101 }))?;
    corrected.pushed = pushed(driven, socket, &id)?.1;
    corrected.outcomes = outcomes(socket);
    corrected.landed = hosted(socket, &id)?.1;
    Ok(corrected)
}

fn restored(pack: &str, program: &str, dir: &Path) -> Result<(Restored, Corrected, Short), String> {
    let mut driven = Driven::opened(pack, &dir.join("restored"), true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<(Restored, Corrected, Short), String> {
        let (id, saved) = held(&mut driven, &mut socket, 1, TEXT)?;
        let rev_id = text(field(&saved, &["revId"])).ok_or("history:save named no revId")?;
        let mut restored = Restored {
            saved: ns(field(&saved, &["items"])),
            saved_text: text(field(&saved, &["text"])).unwrap_or_default(),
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
        driven.call(
            CallKind::Mutation,
            "notes:edit",
            &object(&[
                ("id", Value::String(id.clone())),
                ("pos", Value::Float64(5.0)),
                ("remove", Value::Float64(0.0)),
                ("text", Value::String(OWN.to_owned())),
                ("mode", Value::String("type".to_owned())),
            ]),
        )?;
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
        socket.write(
            "notes:edit",
            &serde_json::json!({ "id": id, "pos": 0, "remove": 0, "text": TYPED, "mode": "type" }),
        )?;
        (restored.pushed_text, restored.pushed) = pushed(&mut driven, &mut socket, &id)?;
        restored.outcomes = outcomes(&mut socket);
        (restored.landed_text, restored.landed) = hosted(&mut socket, &id)?;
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
        let corrected = corrected(&mut driven, &mut socket)?;
        let short = short(&mut driven, &mut socket)?;
        Ok((restored, corrected, short))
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
        Ok((restored, corrected, short)) => {
            let failures = [restored.failures(), corrected.failures(), short.failures()].concat();
            println!(
                "gate {}",
                serde_json::json!({
                    "gate": "a restore keeps the concurrent append and keystroke as its push leaves the row, behind a corrected drop too and on a short field, archives nothing, and a refused write's revision restores",
                    "saved": restored.saved,
                    "pushed": restored.pushed,
                    "restored": restored.landed,
                    "text": { "saved": restored.saved_text, "pushed": restored.pushed_text, "restored": restored.landed_text },
                    "corrected": {
                        "saved": corrected.saved,
                        "pushed": corrected.pushed,
                        "restored": corrected.landed,
                        "outcomes": corrected.outcomes,
                    },
                    "short": {
                        "text": { "saved": short.saved, "pushed": short.pushed, "restored": short.landed },
                        "rejectedBefore": short.rejected_before,
                        "rejectedAfter": short.rejected_after,
                        "outcomes": short.outcomes,
                    },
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
