//! `copied <pack> <socket> [dir]`: a backup of a store restored on a second device, replayed after
//! the first passed the gap, over the bench application's deployment in process as `paired.rs`
//! plays it. Alice creates a note, the deployment is exported, and offline she sets its `run` to
//! `b`; her store is copied as a backup holds it. Online, `b` lands; offline she sets it to `c`, and the
//! export is imported back, so her writer's admission stands at the create's counter. Online
//! again her store meets that as another epoch and replays `c` past the gap `b`'s counter leaves
//! (docs/spec/mutations/admission.yaml, Gap). Then a second device opens the backup: a writer
//! belongs to one store, so the copy's `b`, at a counter the deployment admitted past with no
//! receipt of it, is refused `EMBEDDED_REPLAY_RECLAIMED` and kept there as one `rejected`
//! revision holding `b`, never applied and never lost (docs/spec/mutations/admission.yaml, Clone).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bench_trace::gate;
use binding::CallKind;
use value::Value;

use super::{Driven, Peer, World, object};

/// What the world showed once the copy replayed.
struct Copied {
    /// Why the world did not quiet, if it did not.
    stalled: Option<String>,
    /// The note's `run` as the deployment holds it.
    run: Option<String>,
    /// The code and `run` of each `rejected` revision of the note the copy keeps.
    rejected: Vec<(String, Option<String>)>,
}

fn rerun(world: &mut World, note: &Value, run: &str) -> Result<Option<Value>, String> {
    world.loaded(
        0,
        CallKind::Mutation,
        "notes:rerun",
        &object(&[("id", note.clone()), ("run", Value::String(run.to_owned()))]),
    )
}

/// A `rejected` revision's code, as the oracle reads one, and the `run` it holds
/// (docs/spec/mutations/revisions.yaml).
fn rejected(revision: &Value) -> Option<(String, Option<String>)> {
    let Value::Object(fields) = revision else {
        return None;
    };
    if !matches!(fields.get("origin"), Some(Value::String(origin)) if origin == "rejected") {
        return None;
    }
    let code = |held: Option<&Value>| match held {
        Some(Value::String(code)) => Some(code.clone()),
        _ => None,
    };
    let data = match fields.get("data") {
        Some(Value::Object(data)) => code(data.get("code")),
        _ => None,
    };
    let run = match fields.get("value") {
        Some(Value::Object(value)) => code(value.get("run")),
        _ => None,
    };
    Some((
        data.or_else(|| code(fields.get("code")))
            .unwrap_or_else(|| "no code".to_owned()),
        run,
    ))
}

/// Every file of the store at `db` copied into `to`.
fn backup(db: &Path, to: &Path) -> Result<(), String> {
    let (Some(dir), Some(name)) = (db.parent(), db.file_name().and_then(|name| name.to_str()))
    else {
        return Err("a store path names no file".to_owned());
    };
    std::fs::create_dir_all(to).map_err(|error| error.to_string())?;
    for entry in std::fs::read_dir(dir).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        if entry.file_type().is_ok_and(|kind| kind.is_file())
            && entry
                .file_name()
                .to_str()
                .is_some_and(|file| file.starts_with(name))
        {
            std::fs::copy(entry.path(), to.join(entry.file_name()))
                .map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

fn measured(pack: &str, program: &str, dir: &Path) -> Result<Copied, String> {
    let mut world = World::open(program)?;
    let mut alice = Peer::new("alice", 1, Driven::apart(pack, &dir.join("alice"))?);
    alice.boot()?;
    world.peers.push(alice);
    world.settle()?;
    let note = world.call(0, CallKind::Mutation, "notes:create", &object(&[]))?;
    world.socket.snapshot()?;
    world.network(0, false)?;
    rerun(&mut world, &note, "b")?;
    let copy = dir.join("copy");
    world.restart_between(0, false, &|db| backup(db, &copy))?;
    world.network(0, true)?;
    world.network(0, false)?;
    rerun(&mut world, &note, "c")?;
    world.socket.restore()?;
    world.network(0, true)?;
    let first = world.peers.first().ok_or("no device")?;
    let mut second = Peer::new("alice", 2, first.driven.copy(&copy.join("device.db"))?);
    second.boot()?;
    world.peers.push(second);
    let stalled = world.network(1, true).err();
    let run = world
        .socket
        .rows("notes")?
        .first()
        .and_then(|row| row["run"].as_str().map(str::to_owned));
    // Offline the store is the device's whole truth, and a `rejected` revision is its alone
    // (docs/spec/mutations/revisions.yaml, Own).
    world.network(1, false)?;
    let rejected = match world.loaded(
        1,
        CallKind::Query,
        "history:whole",
        &object(&[("id", note)]),
    )? {
        Some(Value::Array(revisions)) => revisions.iter().filter_map(rejected).collect(),
        _ => Vec::new(),
    };
    world.socket.close();
    Ok(Copied {
        stalled,
        run,
        rejected,
    })
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale copied <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness").join("copied"),
        PathBuf::from,
    );
    let measured = measured(pack, program, &dir);
    std::fs::remove_dir_all(&dir).ok();
    let copied = match measured {
        Ok(copied) => copied,
        Err(error) => {
            eprintln!("copied: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "copied {}",
        serde_json::json!({ "stalled": copied.stalled, "run": copied.run, "rejected": copied.rejected })
    );
    let reclaimed = matches!(
        copied.rejected.as_slice(),
        [(code, Some(run))] if code == "EMBEDDED_REPLAY_RECLAIMED" && run == "b"
    );
    let passes = [
        (
            "worlds that never quieted once the copy replayed",
            "worlds",
            u64::from(copied.stalled.is_some()),
            0,
        ),
        (
            "notes whose deployed value is other than the first device's replay",
            "notes",
            u64::from(copied.run.as_deref() != Some("c")),
            0,
        ),
        (
            "copies keeping other than one rejected revision of run b refused EMBEDDED_REPLAY_RECLAIMED",
            "copies",
            u64::from(!reclaimed),
            0,
        ),
    ]
    .map(|(name, unit, count, bound)| {
        let pass = count == bound;
        println!(
            "{}",
            gate(
                "core copied replay",
                name,
                unit,
                (1, 1),
                (count, count),
                &format!("= {bound}"),
                pass
            )
        );
        pass
    });
    if passes.into_iter().all(|pass| pass) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
