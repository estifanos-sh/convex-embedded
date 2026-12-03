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
//! The cases: `online`, the driver that pushed reconnecting idle, its standing identity read
//! answered anew with the reset's end and no write of its own sent (sync/reset.md, Identity);
//! `reopened`, the core closed and reopened over the same store before it, so the driver holds no
//! read of its own yet, and a note created once it met the new epoch; `crashed`, the core ended with no close
//! before it, so the store reopens under a fresh writer and the three writes stand under a retired
//! one (sync/reclaim.yaml, Fresh); `rotated`, the store a copy of one closed clean whose other copy
//! pushed a write to a third note at the counter its own write to it took, so its push is answered `taken` and it
//! rotates to a fresh writer while its identity read stands, the writes then going under that
//! writer (sync/reclaim.yaml, Copies, Taken); `taken`, the three writes answered under the
//! store's writer and the store, closed clean, copied, its other copy then pushing a write to a
//! third note at the counter the store's own write to it takes next, so the store's push is
//! answered `taken` and it rotates before the reset, idle, the writes standing under the writer it
//! retired (sync/reclaim.yaml, Rotate); `retaken`, `taken` with the held texts' writes alone and
//! the core closed and reopened between the rotation and the reset, so no row of a log holds the
//! retired writer and only the held texts' records keep it (sync/reclaim.yaml, Sealed);
//! `resealed`, the held texts' writes alone, the core ended with no close once they are answered,
//! and the reopened store online, its call naming the retired writer answered, before the reset
//! (sync/reclaim.yaml, Fresh, Sealed). Judged: the store keeps one `rejected` revision for
//! each write the reset cleared untold and none more (principles.NoLoss, principles.Typed), and no
//! push stays queued.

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
/// The device's writes to its held texts alone, the wedged and the flipped.
const HELD: u64 = 2;

#[derive(Clone, Copy)]
enum Case {
    Online,
    Reopened,
    Crashed,
    Rotated,
    Taken,
    Retaken,
    Resealed,
}

impl Case {
    /// The writes a reset clears untold: in `rotated`, the first write alone, for the fresh
    /// writer's lane sends one record a call while the deployment's scheduler is held, and the
    /// other two, unanswered when the device goes offline, run on the new state.
    const fn writes(self) -> u64 {
        match self {
            Self::Online | Self::Reopened | Self::Crashed | Self::Taken => WRITES,
            Self::Rotated => 1,
            Self::Retaken | Self::Resealed => HELD,
        }
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Online => "online",
            Self::Reopened => "reopened",
            Self::Crashed => "crashed",
            Self::Rotated => "rotated",
            Self::Taken => "taken",
            Self::Retaken => "retaken",
            Self::Resealed => "resealed",
        }
    }
}

struct Denied {
    kept: u64,
    pending: u64,
    /// The identity reads the device's socket added, each connect's resend of the standing one
    /// counted.
    identities: u64,
}

impl Denied {
    const fn pass(&self, case: Case) -> bool {
        self.kept == case.writes() && self.pending == 0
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

/// Another client's two notes, typed into: the first's held text and rich text, the second's held
/// text, each settled.
fn typed(socket: &mut Socket) -> Result<(String, String), String> {
    let (wedged, flipped) = (created(socket)?, created(socket)?);
    for (note, plain) in [(&wedged, true), (&wedged, false), (&flipped, true)] {
        socket.write(
            "notes:type",
            &serde_json::json!({ "id": note, "text": "a", "plain": plain }),
        )?;
    }
    Ok((wedged, flipped))
}

fn denied(pack: &str, program: &str, dir: &Path, case: Case) -> Result<Denied, String> {
    match case {
        Case::Rotated => return rotated(pack, program, dir),
        Case::Taken | Case::Retaken => return taken(pack, program, dir, case),
        Case::Online | Case::Reopened | Case::Crashed | Case::Resealed => {}
    }
    let path = dir.join(case.name());
    let (mut driven, root) = Driven::prepared(pack, None, &path, true, &|_| Ok(()))?;
    start(&mut driven, &root)?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Driven, String> {
        socket.answer(&mut driven)?;
        let (wedged, flipped) = typed(&mut socket)?;
        held(
            &mut driven,
            &mut socket,
            &[&wedged, &flipped].map(String::as_str),
        )?;
        let rich = !matches!(case, Case::Resealed);
        pushed(
            &mut driven,
            &mut socket,
            (wedged.as_str(), flipped.as_str()),
            rich,
        )?;
        if matches!(case, Case::Resealed) {
            driven = relaunched(driven, case, &path, &root)?;
            online(&mut driven, &mut socket)?;
            driven.drive(vec![CoreInput::Network { online: false }])?;
            socket.answer(&mut driven)?;
        }
        reset(&mut socket, &wedged, &flipped)?;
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
    let identities = identities(&socket);
    socket.close();
    drop(ran?);
    kept(pack, &path, identities)
}

/// The device's three writes, offline, pushed with the deployment's scheduler held and answered
/// before it goes offline again; then the first note's held text wedged, both rows' patches
/// refused, the stamp rotated and a reset begun, and every held job run.
fn wrote(
    driven: &mut Driven,
    socket: &mut Socket,
    wedged: &str,
    flipped: &str,
) -> Result<(), String> {
    pushed(driven, socket, (wedged, flipped), true)?;
    reset(socket, wedged, flipped)
}

/// The device's writes, offline, pushed with the deployment's scheduler held and answered before
/// it goes offline again: the held texts', and with `rich` the rich text's.
fn pushed(
    driven: &mut Driven,
    socket: &mut Socket,
    (wedged, flipped): (&str, &str),
    rich: bool,
) -> Result<(), String> {
    driven.call(
        CallKind::Mutation,
        "notes:retitle",
        &object(&[id(wedged), ("title", Value::String("wedged".to_owned()))]),
    )?;
    if rich {
        driven.call(
            CallKind::Mutation,
            "notes:write",
            &object(&[
                id(wedged),
                (
                    "body",
                    object(&[
                        ("text", Value::String("wedged".to_owned())),
                        ("marks", Value::Array(Vec::new())),
                    ]),
                ),
            ]),
        )?;
    }
    driven.call(
        CallKind::Mutation,
        "notes:retitle",
        &object(&[id(flipped), ("title", Value::String("flipped".to_owned()))]),
    )?;
    socket.hold()?;
    driven.drive(vec![CoreInput::Network { online: true }])?;
    socket.answer(driven)?;
    driven.drive(vec![CoreInput::Network { online: false }])?;
    socket.answer(driven)?;
    Ok(())
}

/// The first note's held text wedged, both rows' patches refused, the stamp rotated and a reset
/// begun, and every held job run.
fn reset(socket: &mut Socket, wedged: &str, flipped: &str) -> Result<(), String> {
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
    Ok(())
}

fn identities(socket: &Socket) -> u64 {
    socket.sent.get("pull identity").copied().unwrap_or(0)
}

fn id(id: &str) -> (&'static str, Value) {
    ("id", Value::String(id.to_owned()))
}

/// Holds each note on a hosted watch and pulls their pages, as `denied` does, then goes offline.
fn held(driven: &mut Driven, socket: &mut Socket, notes: &[&str]) -> Result<(), String> {
    for (watch, note) in (1..).zip(notes) {
        driven.drive(vec![CoreInput::Watch {
            watch,
            provider: 0,
            request: request(CallKind::Query, "notes:whole", &object(&[id(note)])),
            hosted: true,
        }])?;
    }
    socket.answer(driven)?;
    // The first connection pulls no page for a watch added on it; the next one does.
    for online in [false, true, false] {
        driven.drive(vec![CoreInput::Network { online }])?;
        socket.answer(driven)?;
    }
    Ok(())
}

/// Brings a reopened core online: its driver starts on the reconnect backoff
/// (sync/replication.yaml, Terminal), so its wake, past the longest backoff, connects it.
fn online(driven: &mut Driven, socket: &mut Socket) -> Result<(), String> {
    driven.drive(vec![CoreInput::Network { online: true }])?;
    socket.answer(driven)?;
    for _ in 0..2 {
        driven.step += 60_000;
        driven.drive(Vec::new())?;
        socket.answer(driven)?;
    }
    Ok(())
}

fn closed(mut driven: Driven) -> Result<u32, String> {
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Close { call }])?;
    Ok(driven.step)
}

/// Every file of the store at `from` copied beside `to`, as a backup restored does.
fn copied(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|error| error.to_string())?;
    for entry in std::fs::read_dir(from).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let name = entry.file_name();
        if !name.to_string_lossy().starts_with("device.db") {
            continue;
        }
        if entry.path().is_dir() {
            copied_dir(&entry.path(), &to.join(&name))?;
        } else {
            std::fs::copy(entry.path(), to.join(&name)).map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

fn copied_dir(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|error| error.to_string())?;
    for entry in std::fs::read_dir(from).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        if entry.path().is_dir() {
            copied_dir(&entry.path(), &to.join(entry.file_name()))?;
        } else {
            std::fs::copy(entry.path(), to.join(entry.file_name()))
                .map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

/// The `rotated` case: one store closed clean and copied; the first copy, reopened, pushes a
/// write to a third note at the counter the second's own write to it then takes, so the second's
/// push is answered `taken` and it rotates while its identity read, subscribed at its open,
/// stands; its three writes then go under the fresh writer.
fn rotated(pack: &str, program: &str, dir: &Path) -> Result<Denied, String> {
    let path = dir.join(Case::Rotated.name());
    let copy = dir.join("rotated-copy");
    std::fs::remove_dir_all(&copy).ok();
    let (mut driven, root) = Driven::prepared(pack, None, &path, true, &|_| Ok(()))?;
    start(&mut driven, &root)?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Driven, String> {
        socket.answer(&mut driven)?;
        let (wedged, flipped) = typed(&mut socket)?;
        let spare = created(&mut socket)?;
        held(
            &mut driven,
            &mut socket,
            &[&wedged, &flipped, &spare].map(String::as_str),
        )?;
        let step = closed(driven)?;
        copied(&path, &copy)?;
        let db = |at: &Path| at.join("device.db").to_string_lossy().into_owned();
        let mut first = Driven::after(&db(&path), true, 8, step + 1)?;
        start(&mut first, &root)?;
        online(&mut first, &mut socket)?;
        let retitled =
            |title: &str| object(&[id(&spare), ("title", Value::String(title.to_owned()))]);
        first.call(CallKind::Mutation, "notes:retitle", &retitled("first"))?;
        socket.answer(&mut first)?;
        let step = closed(first)?;
        let mut driven = Driven::after(&db(&copy), true, 9, step + 1)?;
        start(&mut driven, &root)?;
        online(&mut driven, &mut socket)?;
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        driven.call(CallKind::Mutation, "notes:retitle", &retitled("copy"))?;
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        wrote(&mut driven, &mut socket, &wedged, &flipped)?;
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        for _ in 0..2 {
            driven.step += 60_000;
            driven.drive(Vec::new())?;
            socket.answer(&mut driven)?;
        }
        Ok(driven)
    })();
    let identities = identities(&socket);
    socket.close();
    drop(ran?);
    let rotated = kept(pack, &copy, identities)?;
    std::fs::remove_dir_all(&copy).ok();
    Ok(rotated)
}

/// The `taken` case: the three writes answered under the store's writer, then the store closed
/// clean and copied; the first copy, reopened, pushes a write to a third note at the next counter,
/// which the second's own write to it then takes, so the second's push is answered `taken` and it
/// rotates; the reset then begins and ends while it idles. In `retaken`, the held texts' writes
/// alone, and the core closed and reopened after the rotation.
fn taken(pack: &str, program: &str, dir: &Path, case: Case) -> Result<Denied, String> {
    let path = dir.join(case.name());
    let copy = dir.join(format!("{}-copy", case.name()));
    std::fs::remove_dir_all(&copy).ok();
    let (mut driven, root) = Driven::prepared(pack, None, &path, true, &|_| Ok(()))?;
    start(&mut driven, &root)?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Driven, String> {
        socket.answer(&mut driven)?;
        let (wedged, flipped) = typed(&mut socket)?;
        let spare = created(&mut socket)?;
        held(
            &mut driven,
            &mut socket,
            &[&wedged, &flipped, &spare].map(String::as_str),
        )?;
        let rich = matches!(case, Case::Taken);
        pushed(
            &mut driven,
            &mut socket,
            (wedged.as_str(), flipped.as_str()),
            rich,
        )?;
        let step = closed(driven)?;
        copied(&path, &copy)?;
        let db = |at: &Path| at.join("device.db").to_string_lossy().into_owned();
        let mut first = Driven::after(&db(&path), true, 8, step + 1)?;
        start(&mut first, &root)?;
        online(&mut first, &mut socket)?;
        let retitled =
            |title: &str| object(&[id(&spare), ("title", Value::String(title.to_owned()))]);
        first.call(CallKind::Mutation, "notes:retitle", &retitled("first"))?;
        socket.answer(&mut first)?;
        let step = closed(first)?;
        let mut driven = Driven::after(&db(&copy), true, 9, step + 1)?;
        start(&mut driven, &root)?;
        online(&mut driven, &mut socket)?;
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        driven.call(CallKind::Mutation, "notes:retitle", &retitled("copy"))?;
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        if matches!(case, Case::Retaken) {
            let step = closed(driven)?;
            driven = Driven::after(&db(&copy), true, 10, step + 1)?;
            start(&mut driven, &root)?;
        }
        reset(&mut socket, &wedged, &flipped)?;
        online(&mut driven, &mut socket)?;
        Ok(driven)
    })();
    let identities = identities(&socket);
    socket.close();
    drop(ran?);
    let taken = kept(pack, &copy, identities)?;
    std::fs::remove_dir_all(&copy).ok();
    Ok(taken)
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
fn kept(pack: &str, path: &Path, identities: u64) -> Result<Denied, String> {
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
    Ok(Denied {
        kept,
        pending,
        identities,
    })
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale denied <pack> <socket.mjs> [dir] [case]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/denied"),
        std::path::PathBuf::from,
    );
    let mut red = Vec::new();
    let only = args.get(3).map(String::as_str);
    for case in [
        Case::Online,
        Case::Reopened,
        Case::Crashed,
        Case::Rotated,
        Case::Taken,
        Case::Retaken,
        Case::Resealed,
    ]
    .into_iter()
    .filter(|case| only.is_none_or(|only| only == case.name()))
    {
        match denied(pack, program, &dir, case) {
            Ok(denied) => {
                println!(
                    "denied {}",
                    serde_json::json!({
                        "case": case.name(),
                        "kept": denied.kept,
                        "expected": case.writes(),
                        "pending": denied.pending,
                        "identities": denied.identities,
                    })
                );
                if !denied.pass(case) {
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
            "gate": "the device's answered writes a reset cleared untold, a wedged held text, a wedged rich text and a flip it never read, are each kept rejected and nothing more, learned idle online, across a reopen before the identity answer, across a crash that retired their writer, across a rotation while the identity read stood, across a rotation that retired their writer, and across a reopen that found a retired writer only held texts hold",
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
