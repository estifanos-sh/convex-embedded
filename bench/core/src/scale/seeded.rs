//! `seeded <pack> <socket> [dir]`: the log-kind fields of a row a device inserts, over the real
//! kernel and driver and the bench application's deployment in process (`heavy.rs`,
//! `packages/embedded/bench/oracle/socket.ts`) (docs/spec/fields/log.yaml, Born). The insert
//! sends no row of them: the row is their only copy, and the device holds each on the seed every
//! start of the unmoved row writes (docs/spec/fields/log.yaml, Seeded). Six cases:
//!
//! - `bulk`: `NOTES` notes of `SIZE` characters each, inserted online one call each: the bytes the
//!   deployment wrote, at most `BULK` times the texts' own, as a plain Convex insert writes the
//!   rows alone;
//! - `fed`: a note inserted with `ITEMS` list items, held on a hosted watch, which another client
//!   then types into, starting the field from the row: the feed brings back the deployment's first
//!   row, which must be the device's seed byte for byte (counted as `sown`), and the device's later
//!   keystroke merges beside the other client's;
//! - `same`: a note inserted and typed into in the same call, then typed into by a later call:
//!   the later record carries the seed's digest, starts the field from the row and merges;
//! - `moved`: a note inserted online, its text rewritten by a plain mutation (`raw:patch`) while
//!   the device is offline and types into it: the seed is not the row's, so the record runs at head and the
//!   device lets the field go (docs/spec/fields/log.yaml, Unlanded);
//! - `split`: a note inserted empty and rewritten whole by a later call in the same push, as an
//!   editor's split inserts a block and types into it: the empty value seeds no row on either side,
//!   so the later record names no seed the deployment never logs (docs/spec/fields/log.yaml,
//!   Stated);
//! - `refiled`: a note inserted offline and its plain text typed into by a later call, both sent
//!   in one call, the deployment refusing the typing (`notes:edit`'s `fail` mode, its run's flag
//!   written by another client): the insert's settlement refiles the held field under the hosted
//!   id before the call's held answer is taken up, which must find the refused record under that
//!   name (docs/spec/storage/ids.md, Settled) rather than end the driver.
//!
//! In every case but `refiled` each record lands: none is refused, the device's queue ends, and the
//! deployment's text holds every keystroke. In `refiled` the typing alone is refused, the queue
//! ends with no failure, and the deployment holds the inserted text and no typing. In `fed` and `same` the row's list items, inserted without `_id`s,
//! each hold the one its commit assigned, the same on the deployment as on the device
//! (docs/spec/fields/merge.yaml, Assigned).

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreEffect, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

/// Notes the `bulk` case inserts.
const NOTES: usize = 20;
/// Characters each `bulk` note holds.
const SIZE: usize = 4096;
/// List items each `fed` and `same` note holds.
const ITEMS: usize = 3;
/// The most bytes a bulk insert writes, as a multiple of its texts' own (the oracle's `BULK`).
const BULK: f64 = 1.6;

#[derive(Clone, Copy)]
enum Case {
    Bulk,
    Fed,
    Same,
    Moved,
    Split,
    Refiled,
}

impl Case {
    const fn name(self) -> &'static str {
        match self {
            Self::Bulk => "bulk",
            Self::Fed => "fed",
            Self::Same => "same",
            Self::Moved => "moved",
            Self::Split => "split",
            Self::Refiled => "refiled",
        }
    }

    /// The text the deployment holds at the end, and the seeds the feed brought back and the
    /// fields the device let go.
    const fn expected(self) -> (&'static str, u64, u64) {
        match self {
            Self::Bulk => ("", 0, 0),
            Self::Fed => ("zPhello", 1, 0),
            Self::Same => ("zQhello", 0, 0),
            Self::Moved => ("zworld", 0, 1),
            Self::Split => ("z", 0, 0),
            Self::Refiled => ("hello", 0, 0),
        }
    }
}

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

#[derive(Default)]
struct Seeded {
    written: u64,
    data: u64,
    text: String,
    plain: String,
    items: usize,
    /// The row's list items each name an `_id`, the device's read of them the same ones.
    named: bool,
    /// The `_id`s of the note's list items as the device's store held them once it inserted it.
    device: Vec<Option<String>>,
    sown: u64,
    let_go: u64,
    queued: Option<bool>,
    replaced: usize,
    refused: usize,
    failures: Vec<String>,
}

impl Seeded {
    fn pass(&self, case: Case) -> bool {
        let (text, sown, let_go) = case.expected();
        let ended = self.queued == Some(false) && self.failures.is_empty();
        let refused = usize::from(matches!(case, Case::Refiled));
        ended
            && self.refused == refused
            && match case {
                Case::Bulk => self.ratio() <= BULK,
                Case::Fed | Case::Same => {
                    self.text == text
                        && self.items == ITEMS
                        && self.named
                        && self.replaced == 0
                        && self.sown == sown
                        && self.let_go == let_go
                }
                Case::Moved => self.text == text && self.sown == sown && self.let_go == let_go,
                Case::Split => self.text == text && self.replaced == 0 && self.let_go == let_go,
                Case::Refiled => self.text == text && self.plain.is_empty(),
            }
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "byte counts far below f64's exact range"
    )]
    fn ratio(&self) -> f64 {
        self.written as f64 / self.data.max(1) as f64
    }
}

/// The hosted id of `run`'s note, read over a connection of its own.
fn hosted(socket: &mut Socket, run: &str) -> Result<String, String> {
    let note = query(socket, "notes:first", &serde_json::json!({ "run": run }))?;
    note["_id"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("notes:first answered {note}"))
}

/// What query `name` answers `args` on the deployment.
fn query(
    socket: &mut Socket,
    name: &str,
    args: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let frame = serde_json::json!({
        "type": "ModifyQuerySet",
        "baseVersion": 0,
        "newVersion": 1,
        "modifications": [{ "type": "Add", "queryId": 0, "udfPath": name, "args": [args] }],
    });
    let answered = socket.read(&frame.to_string())?;
    let transition: serde_json::Value = answered
        .first()
        .and_then(|text| serde_json::from_str(text).ok())
        .ok_or("the deployment answered no transition")?;
    let value = &transition["modifications"][0]["value"];
    if value.is_null() {
        return Err(format!("{name} answered {transition}"));
    }
    Ok(value.clone())
}

/// The rich text and the plain text the deployment holds of note `id`, and its list items' `_id`s.
fn held(socket: &mut Socket, id: &str) -> Result<(String, String, Vec<Option<String>>), String> {
    let whole = query(socket, "notes:whole", &serde_json::json!({ "id": id }))?;
    let text = |field: &serde_json::Value| {
        field
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| format!("notes:whole answered {whole}"))
    };
    let items = whole["doc"]["items"]
        .as_array()
        .map_or_else(Vec::new, |items| {
            items
                .iter()
                .map(|item| item["_id"].as_str().map(str::to_owned))
                .collect()
        });
    Ok((text(&whole["body"]["text"])?, text(&whole["plain"])?, items))
}

/// The `_id`s of note `id`'s list items as the device's store holds them, read offline, where the
/// store is the device's whole truth, before its push is answered.
fn read(driven: &mut Driven, id: &Value) -> Result<Vec<Option<String>>, String> {
    driven.drive(vec![CoreInput::Network { online: false }])?;
    let whole = driven
        .call(
            CallKind::Query,
            "notes:whole",
            &object(&[("id", id.clone())]),
        )?
        .ok_or_else(|| "notes:whole did not settle on the device".to_owned())?;
    let Some(Value::Array(items)) = whole.get("doc").and_then(|doc| doc.get("items")) else {
        return Err(format!("the device read note {id:?} as {whole:?}"));
    };
    let read = items
        .iter()
        .map(|item| match item.get("_id") {
            Some(Value::String(id)) => Some(id.clone()),
            _ => None,
        })
        .collect();
    driven.drive(vec![CoreInput::Network { online: true }])?;
    Ok(read)
}

/// Holds `run`'s first note on a hosted watch, its page pulled, so the device keeps the row it
/// inserts there once its insert lands.
fn watched(driven: &mut Driven, socket: &mut Socket, run: &str) -> Result<(), String> {
    driven.drive(vec![CoreInput::Watch {
        watch: 1,
        provider: 0,
        request: request(
            CallKind::Query,
            "notes:first",
            &object(&[("run", Value::String(run.to_owned()))]),
        ),
        hosted: true,
    }])?;
    socket.answer(driven)?;
    // The first connection pulls no page for a watch added on it; the next one does.
    driven.drive(vec![CoreInput::Network { online: false }])?;
    socket.answer(driven)?;
    driven.drive(vec![CoreInput::Network { online: true }])?;
    socket.answer(driven)?;
    Ok(())
}

/// Inserts a note of `run` holding `text` and `items` list items, with `edit` typed at its start
/// in the same call: the device's id of it.
fn born(
    driven: &mut Driven,
    run: &str,
    text: &str,
    items: usize,
    edit: Option<&str>,
) -> Result<Value, String> {
    let mut args = vec![
        ("run", Value::String(run.to_owned())),
        ("text", Value::String(text.to_owned())),
        (
            "items",
            Value::Float64(f64::from(u32::try_from(items).unwrap_or(0))),
        ),
    ];
    if let Some(edit) = edit {
        args.push(("edit", Value::String(edit.to_owned())));
    }
    driven
        .call(CallKind::Mutation, "notes:born", &object(&args))?
        .ok_or_else(|| "notes:born did not settle".to_owned())
}

/// Types `text` at the start of note `id`'s rich text on the device.
fn typed(driven: &mut Driven, id: &Value, text: &str) -> Result<(), String> {
    driven.call(
        CallKind::Mutation,
        "notes:edit",
        &object(&[
            ("id", id.clone()),
            ("pos", Value::Float64(0.0)),
            ("remove", Value::Float64(0.0)),
            ("text", Value::String(text.to_owned())),
        ]),
    )?;
    Ok(())
}

/// The seeds the feed brought back and the fields the device let go, as its stall report counts
/// them.
fn counted(driven: &Driven) -> (u64, u64) {
    let stall = driven.core.stall().unwrap_or_default();
    let count = |key: &str| {
        stall
            .split_whitespace()
            .find_map(|word| word.strip_prefix(key))
            .and_then(|count| count.trim_end_matches(['|', ',']).parse().ok())
            .unwrap_or(0)
    };
    (count("sown="), count("letGo="))
}

/// Drives `case` to its end, its counts filed in `seeded`: the hosted id of the note it typed into,
/// none for `bulk`.
#[expect(
    clippy::too_many_lines,
    reason = "one arm a case, each driving the core and the deployment in its own order"
)]
fn drove(
    case: Case,
    driven: &mut Driven,
    socket: &mut Socket,
    seeded: &mut Seeded,
) -> Result<Option<String>, String> {
    let run = case.name();
    let mut id = None;
    match case {
        Case::Bulk => {
            let before = socket.written()?;
            let text = "a".repeat(SIZE);
            for _ in 0..NOTES {
                born(driven, run, &text, 0, None)?;
            }
            socket.heard = Some(Vec::new());
            driven.heard = Some(Vec::new());
            socket.answer(driven)?;
            seeded.written = socket.written()? - before;
            seeded.data = u64::try_from(NOTES * SIZE).unwrap_or(u64::MAX);
        }
        Case::Fed => {
            watched(driven, socket, run)?;
            let note = born(driven, run, "hello", ITEMS, None)?;
            seeded.device = read(driven, &note)?;
            socket.answer(driven)?;
            let at = hosted(socket, run)?;
            socket.write(
                "notes:edit",
                &serde_json::json!({ "id": at, "pos": 0, "remove": 0, "text": "P" }),
            )?;
            socket.answer(driven)?;
            // The other client's write reaches the device's session in its next transition.
            driven.drive(vec![CoreInput::Network { online: false }])?;
            socket.answer(driven)?;
            driven.drive(vec![CoreInput::Network { online: true }])?;
            socket.answer(driven)?;
            typed(driven, &note, "z")?;
            socket.heard = Some(Vec::new());
            driven.heard = Some(Vec::new());
            socket.answer(driven)?;
            id = Some(at);
        }
        Case::Same => {
            let note = born(driven, run, "hello", ITEMS, Some("Q"))?;
            seeded.device = read(driven, &note)?;
            socket.answer(driven)?;
            typed(driven, &note, "z")?;
            socket.heard = Some(Vec::new());
            driven.heard = Some(Vec::new());
            socket.answer(driven)?;
            id = Some(hosted(socket, run)?);
        }
        Case::Moved => {
            watched(driven, socket, run)?;
            born(driven, run, "hello", 0, None)?;
            socket.answer(driven)?;
            let at = hosted(socket, run)?;
            driven.drive(vec![CoreInput::Network { online: false }])?;
            socket.answer(driven)?;
            socket.write(
                "raw:patch",
                &serde_json::json!({ "id": at, "run": run, "body": "world" }),
            )?;
            typed(driven, &Value::String(at.clone()), "z")?;
            socket.heard = Some(Vec::new());
            driven.heard = Some(Vec::new());
            driven.drive(vec![CoreInput::Network { online: true }])?;
            socket.answer(driven)?;
            id = Some(at);
        }
        Case::Split => {
            let note = born(driven, run, "", 0, None)?;
            driven.call(
                CallKind::Mutation,
                "notes:write",
                &object(&[
                    ("id", note),
                    (
                        "body",
                        object(&[
                            ("text", Value::String("z".to_owned())),
                            ("marks", Value::Array(Vec::new())),
                        ]),
                    ),
                ]),
            )?;
            socket.heard = Some(Vec::new());
            driven.heard = Some(Vec::new());
            socket.answer(driven)?;
            id = Some(hosted(socket, run)?);
        }
        Case::Refiled => {
            socket.write("notes:flag", &serde_json::json!({ "run": run }))?;
            driven.drive(vec![CoreInput::Network { online: false }])?;
            socket.answer(driven)?;
            let note = born(driven, run, "hello", 0, None)?;
            driven.call(
                CallKind::Mutation,
                "notes:edit",
                &object(&[
                    ("id", note),
                    ("pos", Value::Float64(0.0)),
                    ("remove", Value::Float64(0.0)),
                    ("text", Value::String("z".to_owned())),
                    ("plain", Value::Boolean(true)),
                    ("mode", Value::String("fail".to_owned())),
                ]),
            )?;
            socket.heard = Some(Vec::new());
            driven.heard = Some(Vec::new());
            driven.drive(vec![CoreInput::Network { online: true }])?;
            socket.answer(driven)?;
            id = Some(hosted(socket, run)?);
        }
    }
    Ok(id)
}

fn seeded(pack: &str, program: &str, dir: &Path, case: Case) -> Result<Seeded, String> {
    let path = dir.join(case.name());
    let mut driven = Driven::opened(pack, &path, true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Seeded, String> {
        socket.answer(&mut driven)?;
        let mut seeded = Seeded::default();
        let id = drove(case, &mut driven, &mut socket, &mut seeded)?;
        let heard = socket
            .heard
            .take()
            .into_iter()
            .flatten()
            .collect::<Vec<_>>();
        let count = |what: &str| {
            heard
                .iter()
                .map(|frame| frame.matches(what).count())
                .sum::<usize>()
        };
        seeded.replaced = count(r#""verdict":"replaced""#);
        seeded.refused = count(r#""outcome":"rejected""#);
        for effect in driven.heard.take().into_iter().flatten() {
            if let CoreEffect::Status { status } = effect {
                seeded.queued = Some(status.queued);
                seeded
                    .failures
                    .extend(status.failure.map(|failure| failure.message));
            }
        }
        (seeded.sown, seeded.let_go) = counted(&driven);
        if let Some(id) = id {
            let (text, plain, items) = held(&mut socket, &id)?;
            seeded.text = text;
            seeded.plain = plain;
            seeded.items = items.len();
            seeded.named = items.iter().all(Option::is_some) && items == seeded.device;
            if !seeded.named {
                seeded.failures.push(format!(
                    "items' _ids: deployment {items:?}, device {:?}",
                    seeded.device
                ));
            }
        }
        Ok(seeded)
    })();
    socket.close();
    drop(driven);
    ran
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale seeded <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/seeded"),
        std::path::PathBuf::from,
    );
    let mut red = Vec::new();
    for case in [
        Case::Bulk,
        Case::Fed,
        Case::Same,
        Case::Moved,
        Case::Split,
        Case::Refiled,
    ] {
        match seeded(pack, program, &dir, case) {
            Ok(seeded) => {
                println!(
                    "seeded {}",
                    serde_json::json!({
                        "case": case.name(),
                        "written": seeded.written,
                        "data": seeded.data,
                        "ratio": format!("{:.2}", seeded.ratio()),
                        "text": seeded.text,
                        "plain": seeded.plain,
                        "items": seeded.items,
                        "named": seeded.named,
                        "sown": seeded.sown,
                        "letGo": seeded.let_go,
                        "queued": seeded.queued,
                        "replaced": seeded.replaced,
                        "refused": seeded.refused,
                        "failures": seeded.failures,
                    })
                );
                if !seeded.pass(case) {
                    red.push(case.name());
                }
            }
            Err(error) => {
                eprintln!("seeded {}: {error}", case.name());
                red.push(case.name());
            }
        }
    }
    std::fs::remove_dir_all(&dir).ok();
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "a device's insert sends no row of its log-kind fields: its later records start them from the row's seed, byte for byte the deployment's, an empty row seeds none, a moved row runs them at head, and a record refused in its row's inserting call is found where the settlement refiled it",
            "red": red,
            "pass": red.is_empty(),
        })
    );
    if red.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
