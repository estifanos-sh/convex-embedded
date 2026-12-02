//! `unread <pack> <socket> [dir]`: the `unread` check's `base0` stage
//! (`packages/embedded/bench/unread.ts`) over the real kernel and driver and the bench
//! application's deployment in process (`heavy.rs`, `packages/embedded/bench/oracle/socket.ts`).
//! Another client creates a note whose plain text no write has started; device A holds it whole on a
//! hosted watch (`notes:whole`) and, offline, types into the plain text on the row's value
//! (`notes:edit`, at position 0). Two cases:
//!
//! - `started`: the other client types one character at position 0, which starts the field from
//!   the row's value;
//! - `rewritten`: the other client rewrites the text whole three times (`notes:set`), past a
//!   page's bytes, so its folds bury what each rewrite removed and raise the field's floor.
//!
//! A started field's first state is the seed of the row's value, the one A keyed its write on, so
//! A's record merges on return with what the other client wrote beside it
//! (docs/spec/fields/log.yaml, Unlanded; docs/spec/fields/log.yaml, Hosted): judged, the
//! deployment's text holds A's keystroke beside every character the other client wrote, A's queue
//! ends, its store keeps no pending push and no revision (docs/spec/mutations/revisions.yaml,
//! Archive), and no push of A's is answered `replaced` or `rejected`. Reported, never gated: the
//! documents the other client's first write read and wrote, and those of the scheduled jobs it
//! woke.

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreEffect, CoreInput};
use storage::EmbeddedStore;
use value::{Object, Value};

use super::device::{Driven, now, request};
use super::heavy::Socket;

const REVISIONS: &str = "__e_revisions";
/// Characters each rewrite holds, past a page's bytes as the `unread` check's.
const BULK: usize = 4096;
/// The whole-text rewrites of the `rewritten` case.
const REWRITES: usize = 3;

#[derive(Clone, Copy)]
enum Case {
    Started,
    Rewritten,
}

impl Case {
    /// The characters the deployment's text holds once A's keystroke merged beside the other
    /// client's writes.
    const fn chars(self) -> usize {
        match self {
            Self::Started => 2,
            Self::Rewritten => BULK + 1,
        }
    }

    /// Whether `text` holds every character the other client wrote: its keystroke, or its last
    /// rewrite whole.
    fn kept(self, text: &str) -> bool {
        match self {
            Self::Started => text.contains('P'),
            Self::Rewritten => text.matches(Self::last()).count() == BULK,
        }
    }

    /// The glyph of the last rewrite.
    fn last() -> char {
        char::from(b'a' + u8::try_from(REWRITES - 1).unwrap_or(0))
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Started => "started",
            Self::Rewritten => "rewritten",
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

/// The documents the first hosted write's own transaction read and wrote, and the scheduled jobs
/// it woke: their runs and the documents they read and wrote.
#[derive(Clone, Copy, Default)]
struct Spent {
    read: u64,
    written: u64,
    jobs: u64,
    jobs_read: u64,
    jobs_written: u64,
}

/// What the write the socket last ran spent, its jobs counted from `before`.
fn spent(socket: &mut Socket, before: (u64, u64, u64)) -> Result<Spent, String> {
    let (read, written) = socket
        .spent
        .ok_or("the deployment counted no documents for the write")?;
    let (runs, jobs_read, jobs_written) = socket.jobs()?;
    Ok(Spent {
        read,
        written,
        jobs: runs - before.0,
        jobs_read: jobs_read - before.1,
        jobs_written: jobs_written - before.2,
    })
}

struct Unread {
    case: Case,
    first: Spent,
    queued: Option<bool>,
    replaced: usize,
    refused: usize,
    text: String,
    kept: u64,
    pending: u64,
    failures: Vec<String>,
}

impl Unread {
    fn pass(&self) -> bool {
        self.queued == Some(false)
            && self.replaced == 0
            && self.refused == 0
            && self.text.contains('z')
            && self.case.kept(&self.text)
            && self.text.chars().count() == self.case.chars()
            && self.kept == 0
            && self.pending == 0
            && self.failures.is_empty()
    }
}

/// The plain text the deployment holds of note `id`, read over a connection of its own.
fn text(socket: &mut Socket, id: &str) -> Result<String, String> {
    let frame = serde_json::json!({
        "type": "ModifyQuerySet",
        "baseVersion": 0,
        "newVersion": 1,
        "modifications": [{ "type": "Add", "queryId": 0, "udfPath": "notes:whole", "args": [{ "id": id }] }],
    });
    let answered = socket.read(&frame.to_string())?;
    let transition: serde_json::Value = answered
        .first()
        .and_then(|text| serde_json::from_str(text).ok())
        .ok_or("the deployment answered no transition")?;
    transition["modifications"][0]["value"]["plain"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("notes:whole answered {transition}"))
}

/// A note another client creates, held whole on A's hosted watch with its first page pulled: its
/// id.
fn held(driven: &mut Driven, socket: &mut Socket) -> Result<String, String> {
    socket.answer(driven)?;
    let created = socket.write("notes:create", &serde_json::json!({}))?;
    let id = created
        .as_str()
        .ok_or_else(|| format!("notes:create answered {created}"))?
        .to_owned();
    driven.drive(vec![CoreInput::Watch {
        watch: 1,
        provider: 0,
        request: request(
            CallKind::Query,
            "notes:whole",
            &object(&[("id", Value::String(id.clone()))]),
        ),
        hosted: true,
    }])?;
    socket.answer(driven)?;
    // The first connection pulls no page for a watch added on it; the next one does.
    driven.drive(vec![CoreInput::Network { online: false }])?;
    socket.answer(driven)?;
    driven.drive(vec![CoreInput::Network { online: true }])?;
    socket.answer(driven)?;
    let shown = driven
        .shown(1)
        .map(|bytes| Value::decode(bytes).map_err(|_| "an undecodable answer".to_owned()))
        .transpose()?;
    if !matches!(shown, Some(Value::Object(_))) {
        return Err(format!("A's watch holds {shown:?}"));
    }
    Ok(id)
}

fn unread(pack: &str, program: &str, dir: &Path, case: Case) -> Result<Unread, String> {
    let path = dir.join(case.name());
    let mut driven = Driven::opened(pack, &path, true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Unread, String> {
        let id = held(&mut driven, &mut socket)?;
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        driven.call(
            CallKind::Mutation,
            "notes:edit",
            &object(&[
                ("id", Value::String(id.clone())),
                ("pos", Value::Float64(0.0)),
                ("remove", Value::Float64(0.0)),
                ("text", Value::String("z".to_owned())),
                ("plain", Value::Boolean(true)),
            ]),
        )?;
        let before = socket.jobs()?;
        let mut first = None;
        match case {
            Case::Started => {
                socket.write(
                    "notes:edit",
                    &serde_json::json!({ "id": id, "pos": 0, "remove": 0, "text": "P", "plain": true }),
                )?;
                first = Some(spent(&mut socket, before)?);
            }
            Case::Rewritten => {
                for at in 0..REWRITES {
                    let glyph = char::from(b'a' + u8::try_from(at).unwrap_or(0));
                    socket.write(
                        "notes:set",
                        &serde_json::json!({ "id": id, "plain": glyph.to_string().repeat(BULK) }),
                    )?;
                    if first.is_none() {
                        first = Some(spent(&mut socket, before)?);
                    }
                }
            }
        }
        socket.heard = Some(Vec::new());
        driven.heard = Some(Vec::new());
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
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
        let replaced = count(r#""verdict":"replaced""#);
        let refused = count(r#""outcome":"rejected""#);
        let mut queued = None;
        let mut failures = Vec::new();
        for effect in driven.heard.take().into_iter().flatten() {
            if let CoreEffect::Status { status } = effect {
                queued = Some(status.queued);
                failures.extend(status.failure.map(|failure| failure.message));
            }
        }
        let text = text(&mut socket, &id)?;
        Ok(Unread {
            case,
            first: first.unwrap_or_default(),
            queued,
            replaced,
            refused,
            text,
            kept: 0,
            pending: 0,
            failures,
        })
    })();
    socket.close();
    drop(driven);
    let mut unread = ran?;
    (unread.kept, unread.pending) = kept(pack, &path)?;
    Ok(unread)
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
        eprintln!("usage: bench-core scale unread <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/unread"),
        std::path::PathBuf::from,
    );
    let mut red = Vec::new();
    for case in [Case::Started, Case::Rewritten] {
        match unread(pack, program, &dir, case) {
            Ok(unread) => {
                println!(
                    "unread {}",
                    serde_json::json!({
                        "case": case.name(),
                        "queued": unread.queued,
                        "replaced": unread.replaced,
                        "refused": unread.refused,
                        "text": unread.text.chars().take(8).collect::<String>(),
                        "chars": unread.text.chars().count(),
                        "theirs": case.kept(&unread.text),
                        "kept": unread.kept,
                        "pending": unread.pending,
                        "failures": unread.failures,
                        "first": {
                            "read": unread.first.read,
                            "written": unread.first.written,
                            "jobs": unread.first.jobs,
                            "jobsRead": unread.first.jobs_read,
                            "jobsWritten": unread.first.jobs_written,
                        },
                    })
                );
                if !unread.pass() {
                    red.push(case.name());
                }
            }
            Err(error) => {
                eprintln!("unread {}: {error}", case.name());
                red.push(case.name());
            }
        }
    }
    std::fs::remove_dir_all(&dir).ok();
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "an offline write on an unstarted held field another client then starts merges: the deployment holds it and A archives no revision",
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
