//! `denied <pack> <socket> [dir]`: the device's answered writes a reset cleared with no device told
//! their outcome (docs/spec/sync/reset.md, Denied), over the real kernel and driver and the bench
//! application's deployment in process (`heavy.rs`, `packages/embedded/bench/oracle/socket.ts`).
//! Another client creates two notes and types into each one's held text (`plain`) and the first's
//! rich text (`body`), settled, so a control holds each. The device holds both on hosted watches
//! and, offline, blindly writes the first's held text and rich text and the second's held text
//! (`notes:retitle`, `notes:write`), each a deferred record a settle folds. Its push is answered
//! with the deployment's scheduler held, and the device goes offline before any settle runs. The
//! first note's held text is then wedged, every patch of both rows refused as the application's
//! validator refuses a value, so the rich text's settle wedges its field and the second note's
//! settle flips the device's write (a marker the device never reads), the stamp rotated and a reset
//! begun, and every held job run: the settles, and the slices waiting on them. The device then
//! comes online, meets the new epoch, and its store empties and opens afresh.
//!
//! Three cases: `online`, the driver that pushed reconnecting idle, its standing identity read
//! answered anew with the reset's end and no write of its own sent (sync/reset.md, Identity);
//! `reopened`, the core closed and reopened over the same store before it, so the driver holds no
//! read of its own yet, and a note created once it met the new epoch; `crashed`, the core ended with no close
//! before it, so the store reopens under a fresh writer and the three writes stand under a retired
//! one (sync/reclaim.yaml, Fresh). Judged: the store keeps one `rejected` revision for each of the
//! three writes and none more (principles.NoLoss, principles.Typed), and no push stays queued.

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreInput};
use storage::EmbeddedStore;
use value::{Object, Value};

use super::device::{Driven, now, request};
use super::heavy::Socket;

const REVISIONS: &str = "__e_revisions";
/// The device's writes the reset clears untold: a wedged held text, a wedged rich text, a flipped
/// held text.
const WRITES: u64 = 3;

#[derive(Clone, Copy)]
enum Case {
    Online,
    Reopened,
    Crashed,
}

impl Case {
    const fn name(self) -> &'static str {
        match self {
            Self::Online => "online",
            Self::Reopened => "reopened",
            Self::Crashed => "crashed",
        }
    }
}

struct Denied {
    kept: u64,
    pending: u64,
}

impl Denied {
    const fn pass(&self) -> bool {
        self.kept == WRITES && self.pending == 0
    }
}

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

/// Installs the pack at `root` and starts replication, as a host opening its store does.
fn start(driven: &mut Driven, root: &str) -> Result<(), String> {
    let options = super::device::remote_options(root)?;
    if let Some(failure) = driven.install(root.to_owned(), None, Vec::new())? {
        return Err(format!("install: {}", failure.message));
    }
    let call = driven.next_call();
    driven.drive(vec![
        CoreInput::Jobs { local: true },
        CoreInput::Start { call, options },
    ])
}

fn created(socket: &mut Socket) -> Result<String, String> {
    let created = socket.write("notes:create", &serde_json::json!({}))?;
    created
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("notes:create answered {created}"))
}

fn denied(pack: &str, program: &str, dir: &Path, case: Case) -> Result<Denied, String> {
    let path = dir.join(case.name());
    let (mut driven, root) = Driven::prepared(pack, None, &path, true, &|_| Ok(()))?;
    start(&mut driven, &root)?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Driven, String> {
        socket.answer(&mut driven)?;
        let (wedged, flipped) = (created(&mut socket)?, created(&mut socket)?);
        for (id, plain) in [(&wedged, true), (&wedged, false), (&flipped, true)] {
            socket.write(
                "notes:type",
                &serde_json::json!({ "id": id, "text": "a", "plain": plain }),
            )?;
        }
        for (watch, id) in [(1, &wedged), (2, &flipped)] {
            driven.drive(vec![CoreInput::Watch {
                watch,
                provider: 0,
                request: request(
                    CallKind::Query,
                    "notes:whole",
                    &object(&[("id", Value::String(id.clone()))]),
                ),
                hosted: true,
            }])?;
        }
        socket.answer(&mut driven)?;
        // The first connection pulls no page for a watch added on it; the next one does.
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        let id = |id: &String| ("id", Value::String(id.clone()));
        driven.call(
            CallKind::Mutation,
            "notes:retitle",
            &object(&[id(&wedged), ("title", Value::String("wedged".to_owned()))]),
        )?;
        driven.call(
            CallKind::Mutation,
            "notes:write",
            &object(&[
                id(&wedged),
                (
                    "body",
                    object(&[
                        ("text", Value::String("wedged".to_owned())),
                        ("marks", Value::Array(Vec::new())),
                    ]),
                ),
            ]),
        )?;
        driven.call(
            CallKind::Mutation,
            "notes:retitle",
            &object(&[id(&flipped), ("title", Value::String("flipped".to_owned()))]),
        )?;
        socket.hold()?;
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        socket.tell(&serde_json::json!({
            "wedge": { "table": "notes", "id": wedged, "name": "plain" },
        }))?;
        socket.tell(&serde_json::json!({
            "refuse": { "table": "notes", "ids": [wedged, flipped] },
        }))?;
        socket.tell(&serde_json::json!({ "rotate": true }))?;
        socket.write("contracts:reset", &serde_json::json!({}))?;
        socket.released()?;
        socket.tell(&serde_json::json!({ "refuse": null }))?;
        if matches!(case, Case::Reopened | Case::Crashed) {
            driven = relaunched(driven, case, &path, &root)?;
        }
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        if matches!(case, Case::Reopened) {
            driven.call(CallKind::Mutation, "notes:create", &object(&[]))?;
            socket.answer(&mut driven)?;
        }
        // The reopened store's driver starts on the reconnect backoff (sync/replication.yaml,
        // Terminal): its wake, past the longest backoff, connects it again.
        for _ in 0..2 {
            driven.step += 60_000;
            driven.drive(Vec::new())?;
            socket.answer(&mut driven)?;
        }
        Ok(driven)
    })();
    socket.close();
    drop(ran?);
    kept(pack, &path)
}

/// The core ended, closed or crashed as `case` names, and a fresh one opened over its store at
/// `path`, installing `root` and starting, as a host's relaunch does.
fn relaunched(mut driven: Driven, case: Case, path: &Path, root: &str) -> Result<Driven, String> {
    if matches!(case, Case::Reopened) {
        let call = driven.next_call();
        driven.drive(vec![CoreInput::Close { call }])?;
    } else {
        driven.core.crash();
    }
    let step = driven.step;
    drop(driven);
    let db = path.join("device.db").to_string_lossy().into_owned();
    let mut driven = Driven::after(&db, true, 7, step + 1)?;
    start(&mut driven, root)?;
    Ok(driven)
}

/// The revisions the store at `path` keeps and the pushes it holds queued.
fn kept(pack: &str, path: &Path) -> Result<Denied, String> {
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
    Ok(Denied { kept, pending })
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale denied <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/denied"),
        std::path::PathBuf::from,
    );
    let mut red = Vec::new();
    for case in [Case::Online, Case::Reopened, Case::Crashed] {
        match denied(pack, program, &dir, case) {
            Ok(denied) => {
                println!(
                    "denied {}",
                    serde_json::json!({
                        "case": case.name(),
                        "kept": denied.kept,
                        "expected": WRITES,
                        "pending": denied.pending,
                    })
                );
                if !denied.pass() {
                    red.push(case.name());
                }
            }
            Err(error) => {
                eprintln!("denied {}: {error}", case.name());
                red.push(case.name());
            }
        }
    }
    std::fs::remove_dir_all(&dir).ok();
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "the device's answered writes a reset cleared untold, a wedged held text, a wedged rich text and a flip it never read, are each kept rejected and nothing more, learned idle online, across a reopen before the identity answer and across a crash that retired their writer",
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
