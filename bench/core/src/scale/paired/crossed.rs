//! `crossed <pack> <socket> [dir]`: a sealed call that waits on Bob's keys, carried across what
//! may cross it, over the bench application's deployment in process as `paired.rs` plays it
//! (docs/spec/storage/outbox.md, Crossed; docs/spec/mutations/online.yaml, Crossed). Three runs:
//!
//! - **relaunched**: Bob's `vaults:memo`, a sealed text for his vault, waits on his keys and his
//!   device crashes: the open that puts it back reads its witness uncrossed before it runs again,
//!   and it lands, pushed once.
//! - **entered**: Bob's `vaults:repay` waits on his keys as a provider whose token Carol's
//!   replaces, so his store stands in her partition and lays the call again there: the open that
//!   puts it back reads its witness uncrossed, and the pay is pushed once his own token stands
//!   again (docs/spec/storage/outbox.md, Parked).
//! - **emptied**: Bob's `vaults:memo` waits on his keys, the deployment resets and his device
//!   crashes, so its relaunch empties his store: the call, crossed, reads his membership from the
//!   emptied store and is refused `EMBEDDED_UNHELD`, never `NOT_A_MEMBER`, kept as a `rejected`
//!   revision of the call holding the memo as laid, sealed, and his store holds no plaintext of it
//!   (docs/spec/mutations/revisions.yaml, Called; docs/spec/fields/sealed.yaml, Relaid).

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::CallKind;
use value::Value;

use super::parked::{booted, drive, pay, replaced, seated, text};
use super::{World, object, token};

const MEMO: &str = "vaults:memo";
const NOTE: &str = "crossed memo the store never holds in plaintext";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Run {
    Relaunched,
    Entered,
    Emptied,
}

impl Run {
    const fn name(self) -> &'static str {
        match self {
            Self::Relaunched => "relaunched",
            Self::Entered => "entered",
            Self::Emptied => "emptied",
        }
    }
}

/// What a run found.
#[derive(Default)]
struct Found {
    /// The waiting calls Bob's relaunching store put back crossed, and those it put back
    /// uncrossed.
    crossed: usize,
    uncrossed: usize,
    /// The records of the waiting call pushed.
    pushed: usize,
    /// The codes of the call revisions of the waiting call Bob's device keeps.
    rejected: Vec<String>,
    /// Those revisions, and calls Bob's closed store holds, that hold the memo in plaintext.
    plain: usize,
    /// Those revisions holding the memo as its envelope's bytes (docs/spec/mutations/revisions.yaml,
    /// Called).
    sealed: usize,
}

fn holds(value: &Value) -> bool {
    match value {
        Value::String(text) => text.contains(NOTE),
        Value::Array(items) => items.iter().any(holds),
        Value::Object(object) => object.iter().any(|(_, value)| holds(value)),
        _ => false,
    }
}

/// The waiting calls the closed store at `path`, standing in `standing`, puts back as an open
/// does, crossed and uncrossed, and those of its calls holding the memo in plaintext.
fn reopened(path: &Path, standing: &str) -> Result<(usize, usize, usize), String> {
    let store = storage::EmbeddedStore::open(
        &path.to_string_lossy(),
        "",
        standing,
        super::super::device::entropy(),
        crate::KEY,
        super::super::device::now(1),
    )
    .map_err(|error| error.to_string())?;
    let requeued = store
        .outbox()
        .carry(&[], &[])
        .map_err(|error| error.to_string())?;
    let crossed = requeued
        .loading
        .iter()
        .filter(|(_, waited)| waited.witness == storage::Witness::Crossed)
        .count();
    let uncrossed = requeued.loading.len() - crossed;
    let plain = requeued
        .replays
        .iter()
        .chain(requeued.waiting.iter().map(|(carried, ..)| carried))
        .chain(requeued.loading.iter().map(|(carried, _)| carried))
        .filter(|carried| holds(&carried.args))
        .count();
    store.close().map_err(|error| error.to_string())?;
    Ok((crossed, uncrossed, plain))
}

/// Bob's memo of `vault`, made while his keys answer only once the deployment does: its call.
fn noted(world: &mut World, vault: Value) -> Result<u32, String> {
    drive(
        world,
        CallKind::Mutation,
        MEMO,
        &object(&[
            ("vault", vault),
            ("n", Value::Float64(1.0)),
            ("text", text(NOTE)),
        ]),
    )
}

/// The pushes of the memo Bob's device sent.
fn memos(world: &mut World) -> usize {
    world
        .socket
        .heard
        .take()
        .unwrap_or_default()
        .iter()
        .filter_map(|frame| serde_json::from_str::<serde_json::Value>(frame).ok())
        .filter(|frame| frame["type"] == "Mutation" && frame["udfPath"] == "embedded:push")
        .filter(|frame| frame["args"][0]["request"]["record"]["n"] == MEMO)
        .count()
}

fn measured(pack: &str, program: &str, dir: &Path, run: Run) -> Result<Found, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<Found, String> {
        let (vault, secret) = seated(&mut world)?;
        let seen = Cell::new((0, 0, 0));
        let probe = |path: &Path, standing: &str| -> Result<(), String> {
            seen.set(reopened(path, standing)?);
            Ok(())
        };
        let mut found = Found::default();
        match run {
            Run::Relaunched => {
                noted(&mut world, vault)?;
                let standing = world.peers.get(1).ok_or("no bob")?.driven.core.standing();
                world.restart_between(1, true, &|path| probe(path, &standing))?;
                world.settle()?;
                found.pushed = memos(&mut world);
            }
            Run::Entered => {
                let args = object(&[
                    ("secret", secret),
                    ("vault", vault),
                    ("run", text("crossed")),
                    ("pay", pay()),
                ]);
                let replaced = replaced(&mut world, &args, &token("bob"), &probe)?;
                found.pushed = replaced.returned;
            }
            Run::Emptied => {
                noted(&mut world, vault)?;
                world.socket.rotate()?;
                world.relaunched(1, true, &mut |driven| driven.relaunch_crashed(true))?;
                world.settle()?;
                found.pushed = memos(&mut world);
                let called = world.call(1, CallKind::Query, "vaults:called", &object(&[]))?;
                let revisions: Vec<&Value> = called
                    .get("page")
                    .and_then(Value::as_array)
                    .map_or_else(Vec::new, |page| {
                        page.iter()
                            .filter(|revision| {
                                revision.get("path").and_then(Value::as_str) == Some(MEMO)
                            })
                            .collect()
                    });
                found.rejected = revisions
                    .iter()
                    .filter_map(|revision| super::oracle::rejected(revision))
                    .collect();
                found.plain = revisions.iter().filter(|revision| holds(revision)).count();
                found.sealed = revisions
                    .iter()
                    .filter(|revision| {
                        matches!(
                            revision
                                .get("data")
                                .and_then(|data| data.get("args")?.get("text")),
                            Some(Value::Bytes(_))
                        )
                    })
                    .count();
                let standing = world.peers.get(1).ok_or("no bob")?.driven.core.standing();
                world.restart_between(1, true, &|path| probe(path, &standing))?;
            }
        }
        let (crossed, uncrossed, plain) = seen.get();
        found.crossed = crossed;
        found.uncrossed = uncrossed;
        found.plain += plain;
        Ok(found)
    })();
    world.socket.close();
    ran
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale crossed <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness").join("crossed"),
        PathBuf::from,
    );
    let [relaunched, entered, emptied] = [Run::Relaunched, Run::Entered, Run::Emptied].map(|run| {
        let at = dir.join(run.name());
        let measured = measured(pack, program, &at, run);
        std::fs::remove_dir_all(&at).ok();
        measured.unwrap_or_else(|error| {
            eprintln!("crossed: {} {error}", run.name());
            Found {
                crossed: usize::MAX,
                plain: usize::MAX,
                ..Found::default()
            }
        })
    });
    let shown = |found: &Found| serde_json::json!({ "crossed": found.crossed, "uncrossed": found.uncrossed, "pushed": found.pushed, "rejected": found.rejected, "plain": found.plain, "sealed": found.sealed });
    println!(
        "crossed {}",
        serde_json::json!({ "relaunched": shown(&relaunched), "entered": shown(&entered), "emptied": shown(&emptied) })
    );
    let unheld = |found: &Found| {
        found
            .rejected
            .iter()
            .filter(|code| code.as_str() == "EMBEDDED_UNHELD")
            .count() as u64
    };
    let passes = [
        (
            "waiting calls a relaunch put back crossed, read before they ran again",
            (relaunched.crossed + relaunched.uncrossed.saturating_sub(1)) as u64
                + u64::from(relaunched.uncrossed == 0),
            0,
        ),
        (
            "pushes of a waiting call put back after a relaunch",
            relaunched.pushed as u64,
            1,
        ),
        (
            "waiting calls put back crossed after a lay again in another partition",
            (entered.crossed + entered.uncrossed.saturating_sub(1)) as u64
                + u64::from(entered.uncrossed == 0),
            0,
        ),
        (
            "pushes of a waiting call laid again in another partition",
            entered.pushed as u64,
            1,
        ),
        (
            "call revisions of a crossed sealed call refused EMBEDDED_UNHELD",
            unheld(&emptied),
            1,
        ),
        (
            "call revisions of a crossed sealed call holding its argument sealed as laid",
            emptied.sealed as u64,
            1,
        ),
        (
            "call revisions of a crossed sealed call with another code, and its pushes",
            (emptied.rejected.len() as u64 - unheld(&emptied)) + emptied.pushed as u64,
            0,
        ),
        (
            "revisions and calls holding a crossed call's sealed argument in plaintext",
            (relaunched.plain + entered.plain + emptied.plain) as u64,
            0,
        ),
    ]
    .map(|(name, count, bound)| bench_trace::exact("", name, "calls", count, bound));
    if passes.into_iter().all(|pass| pass) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
