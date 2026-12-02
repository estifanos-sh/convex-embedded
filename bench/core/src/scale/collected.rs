//! `collected <pack> <socket> [dir]`: a held field's writes ended by its row's delete, over the
//! real kernel and driver and the bench application's deployment in process (`heavy.rs`,
//! `packages/embedded/bench/oracle/socket.ts`). Another client creates a note; device A holds it on
//! a hosted watch (`notes:whole`) and, offline, writes its plain text twice by blind patches
//! (`notes:retitle`, deferred: their rows are logged for a settle). Three cases:
//!
//! - `before`: the other client deletes the note while A is offline; A's push finds it gone, so
//!   each write is refused as Convex refuses a patch of a deleted document, and kept;
//! - `between`: A's push is answered while the deployment's scheduler is held, the other client
//!   deletes the note, and the released settle finds the row gone and collects the log holding A's
//!   rows: Convex applied each write before the delete, so none is refused
//!   (docs/spec/fields/log.yaml, Collected);
//! - `own`: A deletes the note itself after its writes, in the same push; none is refused.
//!
//! Judged: A's queue ends (its last status not `queued`: no held record waits on a fold,
//! docs/spec/fields/sequencer.yaml, Lag; principles.Events), its store keeps no pending push, it
//! keeps a `rejected` revision for each record the deployment refused and for no other
//! (principles.NoLoss, principles.Deterministic), and the note is gone from its watch and its store.

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreEffect, CoreInput};
use storage::EmbeddedStore;
use value::{Object, Value};

use super::device::{Driven, now, request};
use super::heavy::Socket;

const REVISIONS: &str = "__e_revisions";
/// The writes A makes to the note's plain text.
const WRITES: usize = 2;

#[derive(Clone, Copy)]
enum Case {
    Before,
    Between,
    Own,
}

impl Case {
    const fn name(self) -> &'static str {
        match self {
            Self::Before => "before",
            Self::Between => "between",
            Self::Own => "own",
        }
    }

    /// The records of A's the deployment refuses, as plain Convex's run refuses them.
    const fn refused(self) -> usize {
        match self {
            Self::Before => WRITES,
            Self::Between | Self::Own => 0,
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

struct Collected {
    case: Case,
    queued: Option<bool>,
    refused: usize,
    kept: u64,
    pending: u64,
    watched: Option<Value>,
    local: Option<Value>,
    failures: Vec<String>,
    /// What the core's last tick counted waiting.
    waiting: Option<String>,
}

impl Collected {
    fn pass(&self) -> bool {
        self.queued == Some(false)
            && self.refused == self.case.refused()
            && self.kept == self.refused as u64
            && self.pending == 0
            && self.watched == Some(Value::Null)
            && self.local == Some(Value::Null)
            && self.failures.is_empty()
    }
}

/// What the core's statuses said: whether the last was `queued`, and each failure named; and
/// what its last tick counted waiting.
fn statuses(driven: &mut Driven) -> (Option<bool>, Vec<String>, Option<String>) {
    let mut queued = None;
    let mut failures = Vec::new();
    let mut waiting = None;
    for effect in driven.heard.take().into_iter().flatten() {
        match effect {
            CoreEffect::Status { status } => {
                queued = Some(status.queued);
                failures.extend(status.failure.map(|failure| failure.message));
            }
            CoreEffect::Tick { tick } => {
                if let Some(pending) = tick.pending {
                    waiting = Some(format!("{pending:?}"));
                }
            }
            _ => {}
        }
    }
    (queued, failures, waiting)
}

fn watched(driven: &Driven) -> Result<Option<Value>, String> {
    driven
        .shown(1)
        .map(|bytes| Value::decode(bytes).map_err(|_| "an undecodable answer".to_owned()))
        .transpose()
}

fn collected(pack: &str, program: &str, dir: &Path, case: Case) -> Result<Collected, String> {
    let path = dir.join(case.name());
    let mut driven = Driven::opened(pack, &path, true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Collected, String> {
        socket.answer(&mut driven)?;
        let created = socket.write("notes:create", &serde_json::json!({}))?;
        let id = created
            .as_str()
            .ok_or_else(|| format!("notes:create answered {created}"))?
            .to_owned();
        let note = object(&[("id", Value::String(id.clone()))]);
        driven.drive(vec![CoreInput::Watch {
            watch: 1,
            provider: 0,
            request: request(CallKind::Query, "notes:whole", &note),
            hosted: true,
        }])?;
        socket.answer(&mut driven)?;
        // The first connection pulls no page for a watch added on it; the next one does.
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        if !matches!(watched(&driven)?, Some(Value::Object(_))) {
            return Err(format!("A's watch holds {:?}", watched(&driven)?));
        }
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        let mut title = String::new();
        for at in 0..WRITES {
            title.push(char::from(b'a' + u8::try_from(at).unwrap_or(0)));
            driven.call(
                CallKind::Mutation,
                "notes:retitle",
                &object(&[
                    ("id", Value::String(id.clone())),
                    ("title", Value::String(title.clone())),
                ]),
            )?;
        }
        match case {
            Case::Before => {
                socket.write("notes:remove", &serde_json::json!({ "id": id }))?;
            }
            Case::Own => {
                driven.call(CallKind::Mutation, "notes:remove", &note)?;
            }
            Case::Between => socket.hold()?,
        }
        socket.heard = Some(Vec::new());
        driven.heard = Some(Vec::new());
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        if matches!(case, Case::Between) {
            socket.write("notes:remove", &serde_json::json!({ "id": id }))?;
            socket.release(&mut driven)?;
        }
        let refused = socket
            .heard
            .take()
            .into_iter()
            .flatten()
            .map(|frame| frame.matches(r#""outcome":"rejected""#).count())
            .sum();
        let (queued, failures, waiting) = statuses(&mut driven);
        let watched = watched(&driven)?;
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        let local = driven.call(CallKind::Query, "notes:whole", &note)?;
        Ok(Collected {
            case,
            queued,
            refused,
            kept: 0,
            pending: 0,
            watched,
            local,
            failures,
            waiting,
        })
    })();
    socket.close();
    drop(driven);
    let mut collected = ran?;
    (collected.kept, collected.pending) = kept(pack, &path)?;
    Ok(collected)
}

/// The revisions the store at `path` keeps and the pushes it holds queued.
fn kept(pack: &str, path: &Path) -> Result<(u64, u64), String> {
    let failed = |error: storage::StorageError| error.to_string();
    let db = path.join("device.db").to_string_lossy().into_owned();
    let store = EmbeddedStore::open(
        &db,
        "",
        super::driver::SIGNED_OUT,
        [9; 32],
        crate::KEY,
        now(1),
    )
    .map_err(failed)?;
    let schema = super::device::schema(&super::device::place(pack, &path.join("laid"))?)?;
    store.migration().prepare(&schema).map_err(failed)?;
    let kept = u64::try_from(store.doc().count().read(REVISIONS).map_err(failed)?).unwrap_or(0);
    let pending =
        u64::try_from(store.remote().pending().read().map_err(failed)?.mutations).unwrap_or(0);
    Ok((kept, pending))
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale collected <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/collected"),
        std::path::PathBuf::from,
    );
    let mut red = Vec::new();
    for case in [Case::Before, Case::Between, Case::Own] {
        match collected(pack, program, &dir, case) {
            Ok(collected) => {
                println!(
                    "collected {}",
                    serde_json::json!({
                        "case": case.name(),
                        "queued": collected.queued,
                        "refused": collected.refused,
                        "expected": case.refused(),
                        "kept": collected.kept,
                        "pending": collected.pending,
                        "watched": collected.watched.as_ref().map(|value| format!("{value:?}")),
                        "local": collected.local.as_ref().map(|value| format!("{value:?}")),
                        "failures": collected.failures,
                        "waiting": collected.waiting,
                    })
                );
                if !collected.pass() {
                    red.push(case.name());
                }
            }
            Err(error) => {
                eprintln!("collected {}: {error}", case.name());
                red.push(case.name());
            }
        }
    }
    std::fs::remove_dir_all(&dir).ok();
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "a held field's writes ended by its row's delete, before, between and after A's push: A's queue ends, a write Convex applied keeps no rejected revision, and the row leaves A",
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
