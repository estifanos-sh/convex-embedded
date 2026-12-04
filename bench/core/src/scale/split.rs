//! `split <pack> <socket> [dir]`: the notes demo's Enter inside a line it typed, in process, over
//! the real kernel and driver and the bench application's deployment (`heavy.rs`,
//! `packages/embedded/bench/oracle/socket.ts`). The device inserts a note (`notes:create`), watches
//! it and types `TYPED` into its plain text one keystroke a call (`notes:edit`) before the insert's
//! push is answered, as the demo chains keys on a block before its id lands, then
//! removes the text past `CUT`, types `ENTERED` at the head's end and inserts a second note, as the
//! Swift demo's Enter at a line's middle keeps the head and opens a block of the rest. The
//! `relaunched` case closes the core and opens it again before the cut, and the `crashed` case ends it with no close, so the store opens
//! under a fresh writer (docs/spec/sync/reclaim.yaml, Fresh), as each of the demo's drill steps
//! runs in a process of its own the drill kills. The `granted` case types only once the watch's page
//! handed the row's capability, then crashes; the `offline` case types offline, crashes before
//! anything was sent, and cuts while still offline, under the fresh writer, before the retired
//! one's records went. The `unhanded` case crashes once the keystrokes' pushes were answered but
//! before any page handed the capability, so no record of the retired writer remains while the
//! view still holds its characters under its own name, and the fresh writer types beside them.
//! The note's text is held as chunks, and no page handed its row's capability before the first
//! keystroke, so each keystroke's chunk read goes without one and is refused `capabilityMissing`;
//! the record then goes as it stands (docs/spec/fields/log.yaml, Unlanded), and the page that
//! hands the capability asks the read again (docs/spec/fields/feeds.yaml, Reasked). Judged: the driver never ends, no status names a
//! failure, the queue empties, and the note shows the text before the cut and `ENTERED`.

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreEffect, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

const TYPED: &str = "hello world";
const CUT: usize = 5;
const ENTERED: &str = "!";

#[derive(Clone, Copy)]
enum Case {
    Live,
    Relaunched,
    Crashed,
    /// Typed once the insert's push was answered and the watch's page handed the capability.
    Granted,
    /// Typed offline, the core crashed before anything was sent.
    Offline,
    /// Typed, the pushes answered, the core crashed before any page handed the capability.
    Unhanded,
}

impl Case {
    const ALL: [Self; 6] = [
        Self::Live,
        Self::Relaunched,
        Self::Crashed,
        Self::Granted,
        Self::Offline,
        Self::Unhanded,
    ];

    const fn name(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Relaunched => "relaunched",
            Self::Crashed => "crashed",
            Self::Granted => "granted",
            Self::Offline => "offline",
            Self::Unhanded => "unhanded",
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

fn edit(id: &str, pos: usize, remove: usize, text: &str) -> Value {
    let number = |n: usize| Value::Float64(f64::from(u32::try_from(n).unwrap_or(u32::MAX)));
    object(&[
        ("id", Value::String(id.to_owned())),
        ("pos", number(pos)),
        ("remove", number(remove)),
        ("text", Value::String(text.to_owned())),
        ("plain", Value::Boolean(true)),
    ])
}

#[derive(Default)]
struct Split {
    ended: Vec<String>,
    failures: Vec<String>,
    queued: Option<bool>,
    refusals: usize,
    text: Option<String>,
}

impl Split {
    fn pass(&self) -> bool {
        self.ended.is_empty()
            && self.failures.is_empty()
            && self.queued == Some(false)
            && self.text == TYPED.get(..CUT).map(|head| format!("{head}{ENTERED}"))
    }

    fn heard(&mut self, driven: &mut Driven) {
        for effect in driven.heard.replace(Vec::new()).into_iter().flatten() {
            match effect {
                CoreEffect::Ended { failure } => self.ended.push(failure.message),
                CoreEffect::Status { status } => {
                    self.queued = Some(status.queued);
                    self.failures
                        .extend(status.failure.map(|failure| failure.message));
                }
                _ => {}
            }
        }
    }
}

fn watch(driven: &mut Driven, id: &str) -> Result<(), String> {
    driven.drive(vec![CoreInput::Watch {
        watch: 1,
        provider: 0,
        request: request(
            CallKind::Query,
            "notes:whole",
            &object(&[("id", Value::String(id.to_owned()))]),
        ),
        hosted: true,
    }])
}

/// Enter at `CUT`: the head keeps the text before it, and `ENTERED` is typed at its end, then
/// another note is inserted for the rest.
fn cut(driven: &mut Driven, id: &str, rest: usize) -> Result<(), String> {
    driven.call(CallKind::Mutation, "notes:edit", &edit(id, CUT, rest, ""))?;
    driven.call(CallKind::Mutation, "notes:edit", &edit(id, CUT, 0, ENTERED))?;
    driven.call(
        CallKind::Mutation,
        "notes:create",
        &Value::Object(Object::new()),
    )?;
    Ok(())
}

fn split(pack: &str, program: &str, dir: &Path, case: Case) -> Result<Split, String> {
    let driven = Driven::opened(pack, &dir.join(case.name()), true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let ran = (|mut driven: Driven| -> Result<Split, String> {
        let mut split = Split::default();
        socket.heard = Some(Vec::new());
        driven.heard = Some(Vec::new());
        socket.answer(&mut driven)?;
        if matches!(case, Case::Offline) {
            driven.drive(vec![CoreInput::Network { online: false }])?;
            socket.answer(&mut driven)?;
        }
        let created = driven
            .call(
                CallKind::Mutation,
                "notes:create",
                &Value::Object(Object::new()),
            )?
            .ok_or("notes:create did not settle")?;
        let Value::String(id) = created else {
            return Err(format!("notes:create returned {created:?}"));
        };
        watch(&mut driven, &id)?;
        if matches!(case, Case::Granted) {
            socket.answer(&mut driven)?;
        }
        for (at, typed) in TYPED.chars().enumerate() {
            driven.call(
                CallKind::Mutation,
                "notes:edit",
                &edit(&id, at, 0, &typed.to_string()),
            )?;
        }
        match case {
            Case::Offline => {}
            Case::Unhanded => {
                socket.answering(&mut driven, &|kind| kind == "ModifyQuerySet")?;
            }
            _ => {
                socket.answer(&mut driven)?;
            }
        }
        split.heard(&mut driven);
        if !matches!(case, Case::Live) {
            socket.drop_queued();
            if matches!(case, Case::Relaunched) {
                driven.reopen()?;
            } else {
                driven = driven.crashed()?;
            }
            driven.heard = Some(Vec::new());
        }
        let rest = TYPED.chars().count() - CUT;
        if matches!(case, Case::Offline) {
            driven.drive(vec![CoreInput::Network { online: false }])?;
            cut(&mut driven, &id, rest)?;
        }
        if !matches!(case, Case::Live) {
            driven.drive(vec![CoreInput::Network { online: true }])?;
            socket.answer(&mut driven)?;
            watch(&mut driven, &id)?;
            socket.answer(&mut driven)?;
        }
        if !matches!(case, Case::Offline) {
            cut(&mut driven, &id, rest)?;
        }
        socket.answer(&mut driven)?;
        split.heard(&mut driven);
        split.refusals = socket
            .heard
            .take()
            .into_iter()
            .flatten()
            .map(|frame| frame.matches("capabilityMissing").count())
            .sum();
        let shown = driven
            .shown(1)
            .map(|bytes| Value::decode(bytes).map_err(|_| "an undecodable answer".to_owned()))
            .transpose()?;
        if let Some(Value::Object(note)) = shown
            && let Some(Value::String(plain)) = note.get("plain")
        {
            split.text = Some(plain.clone());
        }
        Ok(split)
    })(driven);
    socket.close();
    ran
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale split <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/split"),
        std::path::PathBuf::from,
    );
    let mut pass = true;
    for case in Case::ALL {
        let line = match split(pack, program, &dir, case) {
            Ok(split) => {
                pass &= split.pass();
                serde_json::json!({
                    "case": case.name(),
                    "ended": split.ended,
                    "failures": split.failures.iter().take(3).collect::<Vec<_>>(),
                    "queued": split.queued,
                    "capabilityMissing": split.refusals,
                    "text": split.text,
                    "pass": split.pass(),
                })
            }
            Err(error) => {
                pass = false;
                serde_json::json!({ "case": case.name(), "error": error })
            }
        };
        println!("split {line}");
    }
    std::fs::remove_dir_all(&dir).ok();
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "an Enter inside a typed line of a row the device inserted keeps the driver running",
            "pass": pass,
        })
    );
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
