//! `savepoint <pack> <socket> [dir]`: the `revisions` check's `save` stage
//! (`packages/embedded/bench/revisions.ts`) in process, against the bench application's deployment
//! behind one sync socket (`heavy.rs`, `packages/embedded/bench/oracle/socket.ts`). Another client
//! writes a note of 1,000 characters and five items; the device holds `history:get`,
//! `history:list` and `notes:whole` of it as the check's device does, then saves it
//! (`history:save`) and reads `history:get` and `history:list` once each. The save resolves, both
//! reads answer, and the device goes idle with no write in flight
//! (docs/spec/mutations/revisions.yaml, Replicas; docs/spec/sync/pages.yaml, Applied): each wait
//! that never ends is named.

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

const SCALE: usize = 1_000;

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

/// What each wait of the save stage came to: `None` for one that never ended.
struct Stage {
    held: bool,
    saved: Option<String>,
    got: Option<String>,
    listed: Option<String>,
    inflight: u32,
    queued: bool,
}

/// What `call` settled with, as text: its value, or the failure it answered.
fn answered(driven: &mut Driven, call: u32) -> Result<Option<String>, String> {
    Ok(match driven.settled(call) {
        None => None,
        Some(CoreAnswer::Returned { value }) => Some(format!(
            "{:?}",
            Value::decode(&value).map_err(|_| "an undecodable answer".to_owned())?
        )),
        Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => {
            Some(format!("failed: {}", failure.message))
        }
        Some(_) => Some("no value".to_owned()),
    })
}

/// Calls `name` and answers the deployment until the core asks for nothing: what it settled with.
fn called(
    driven: &mut Driven,
    socket: &mut Socket,
    kind: CallKind,
    name: &str,
    args: &Value,
) -> Result<Option<String>, String> {
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Call {
        call,
        request: request(kind, name, args),
    }])?;
    socket.answer(driven)?;
    answered(driven, call)
}

fn saved(pack: &str, program: &str, dir: &Path) -> Result<Stage, String> {
    let mut driven = Driven::opened(pack, &dir.join("savepoint"), true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Stage, String> {
        let created = socket.write("notes:create", &serde_json::json!({}))?;
        let id = created
            .as_str()
            .ok_or("notes:create returned no id")?
            .to_owned();
        let text = "abcdefghijklmnopqrstuvwxyz ".repeat(SCALE / 27 + 1);
        socket.write(
            "notes:type",
            &serde_json::json!({ "id": id, "text": &text[..SCALE] }),
        )?;
        for n in 0..5 {
            socket.write("notes:append", &serde_json::json!({ "id": id, "n": n }))?;
        }
        // The other client's writes land before the device connects: the socket answers no
        // frame of theirs, so a session open across them would find its version moved.
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        let note = object(&[("id", Value::String(id))]);
        let watches = [(1, "history:get"), (2, "history:list"), (3, "notes:whole")];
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
        socket.answer(&mut driven)?;
        let held = driven.shown(1).is_some_and(|shown| {
            Value::decode(shown).is_ok_and(|value| match value {
                Value::Object(note) => {
                    matches!(note.get("text"), Some(Value::String(text)) if text.len() == SCALE)
                }
                _ => false,
            })
        });
        driven.heard = Some(Vec::new());
        let saved = called(
            &mut driven,
            &mut socket,
            CallKind::Mutation,
            "history:save",
            &note,
        )?;
        let got = called(
            &mut driven,
            &mut socket,
            CallKind::Query,
            "history:get",
            &note,
        )?;
        let listed = called(
            &mut driven,
            &mut socket,
            CallKind::Query,
            "history:list",
            &note,
        )?;
        let status = driven
            .heard
            .take()
            .into_iter()
            .flatten()
            .filter_map(|effect| match effect {
                CoreEffect::Status { status } => Some(status),
                _ => None,
            })
            .next_back();
        Ok(Stage {
            held,
            saved,
            got,
            listed,
            inflight: status
                .as_ref()
                .map_or(0, |status| status.inflight_mutations),
            queued: status.is_some_and(|status| status.queued),
        })
    })();
    socket.close();
    ran
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale savepoint <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/savepoint"),
        std::path::PathBuf::from,
    );
    let pass = match saved(pack, program, &dir) {
        Ok(saved) => {
            let pending = [
                ("the note held whole", saved.held),
                ("history:save resolved", saved.saved.is_some()),
                ("history:get answered", saved.got.is_some()),
                ("history:list answered", saved.listed.is_some()),
                ("no write in flight", saved.inflight == 0 && !saved.queued),
            ]
            .into_iter()
            .filter_map(|(wait, ended)| (!ended).then_some(wait))
            .collect::<Vec<_>>();
            let pass = pending.is_empty();
            println!(
                "gate {}",
                serde_json::json!({
                    "gate": "a savepoint of a held note resolves, its reads answer, and the device goes idle",
                    "saved": saved.saved.map(|saved| saved.chars().take(160).collect::<String>()),
                    "got": saved.got.map(|got| got.chars().take(120).collect::<String>()),
                    "listed": saved.listed.map(|listed| listed.chars().take(400).collect::<String>()),
                    "inflight": saved.inflight,
                    "queued": saved.queued,
                    "pending": pending,
                    "pass": pass,
                })
            );
            pass
        }
        Err(error) => {
            eprintln!("savepoint: {error}");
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
