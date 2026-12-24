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
//!
//! Then one backup restored twice ([`copies`]): the store and both restores write under the one
//! writer they share, each creating a row in the same table; each restore meets the counter the
//! store took, takes a fresh writer, and every write of the three lands once, one the backup held
//! queued among them
//! (docs/spec/sync/reclaim.yaml, Copies, Taken).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::CallKind;
use value::Value;

use super::{Peer, World, object};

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
pub(super) fn backup(db: &Path, to: &Path) -> Result<(), String> {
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
    world.alice(pack, dir)?;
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

/// What a world of one store and two restores of its backup showed once each had written.
struct Copies {
    /// Each store's replication failures.
    ended: Vec<String>,
    /// Each row a caller was handed whose write the deployment holds other than once.
    unlanded: Vec<String>,
    /// Those of `unlanded` the deployment still lacks once each store whose replication ended is
    /// reopened.
    stuck: Vec<String>,
    /// Those of `unlanded` a store still replicating keeps no `rejected` revision of, one row a store.
    unkept: Vec<String>,
}

/// A row a store's caller was handed: the store, the row's `run` and its id.
type Made = (usize, String, Value);

/// Store `at` creates the row `run`.
fn create(world: &mut World, at: usize, run: String) -> Result<Made, String> {
    let args = object(&[
        ("run", Value::String(run.clone())),
        ("how", Value::String("alone".to_owned())),
        ("field", Value::String("text".to_owned())),
        ("last", Value::String(run.clone())),
    ]);
    let id = world.loaded(at, CallKind::Mutation, "borns:insert", &args)?;
    Ok((at, run, id.ok_or("a create never answered")?))
}

/// `made` without the rows the deployment holds once.
fn unlanded(world: &mut World, made: &mut Vec<Made>) -> Result<(), String> {
    let rows = world.socket.rows("borns")?;
    made.retain(|(_, run, _)| rows.iter().filter(|row| row["run"] == run.as_str()).count() != 1);
    Ok(())
}

/// Alice's store, backed up clean with its host's slots and markers beside it, as Node, Bun and
/// the browser carry them, and the backup restored twice. Her store creates one row more; each
/// restore then creates one at the counter that row took, so each rotates from the one writer the
/// three share (docs/spec/sync/reclaim.yaml, Copies), and another under its own. With `queued`,
/// the backup holds a row she created offline, which all three push, and each restore creates its
/// first row before it connects, so its queue holds both.
fn copies(pack: &str, program: &str, dir: &Path, queued: bool) -> Result<Copies, String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    let mut made: Vec<Made> = Vec::new();
    create(&mut world, 0, "before".to_owned())?;
    world.settle()?;
    if queued {
        world.network(0, false)?;
        made.push(create(&mut world, 0, "queued".to_owned())?);
    }
    let first = world.peers.first().ok_or("no device")?;
    let (slots, markers) = (first.slots.clone(), first.markers.clone());
    let backups = [dir.join("first"), dir.join("second")];
    world.restart_between(0, true, &|db| {
        backups.iter().try_for_each(|to| backup(db, to))
    })?;
    if queued {
        world.network(0, true)?;
    }
    world.settle()?;
    for at in 0..=backups.len() {
        if let Some(from) = at.checked_sub(1).and_then(|at| backups.get(at)) {
            let first = world.peers.first().ok_or("no device")?;
            let driven = first.driven.copy(&from.join("device.db"))?;
            let place = u32::try_from(at).map_err(|error| error.to_string())?;
            let mut copy = Peer::new("alice", place + 1, driven);
            (copy.slots, copy.markers) = (slots.clone(), markers.clone());
            copy.boot()?;
            world.peers.push(copy);
            if queued {
                world.network(at, false)?;
            }
            world.settle()?;
        }
        // A second write would acknowledge the first, and the restores would be answered `acked`.
        for turn in 0..if at == 0 { 1 } else { 2 } {
            made.push(create(&mut world, at, format!("store {at} write {turn}"))?);
            if queued && at > 0 && turn == 0 {
                world.network(at, true)?;
            }
            world.settle()?;
        }
    }
    let ended = (world.peers.iter().enumerate())
        .flat_map(|(at, peer)| {
            peer.ended
                .iter()
                .map(move |why| format!("store {at}: {why}"))
        })
        .collect();
    unlanded(&mut world, &mut made)?;
    let mut unkept = Vec::new();
    for (at, run, id) in &made {
        if world
            .peers
            .get(*at)
            .is_none_or(|peer| !peer.ended.is_empty())
        {
            continue;
        }
        world.network(*at, false)?;
        let history = world.loaded(
            *at,
            CallKind::Query,
            "borns:history",
            &object(&[("id", id.clone())]),
        )?;
        let page = history
            .as_ref()
            .and_then(|history| history.get("page"))
            .and_then(Value::as_array);
        if !(page.into_iter().flatten()).any(|revision| super::oracle::rejected(revision).is_some())
        {
            unkept.push(run.clone());
        }
    }
    let missed = made.iter().map(|(_, run, _)| run.clone()).collect();
    made.retain(|(at, ..)| {
        world
            .peers
            .get(*at)
            .is_some_and(|peer| !peer.ended.is_empty())
    });
    let reopened: BTreeSet<usize> = made.iter().map(|(at, ..)| *at).collect();
    for at in reopened {
        world.restart_between(at, true, &|_| Ok(()))?;
    }
    unlanded(&mut world, &mut made)?;
    world.socket.close();
    Ok(Copies {
        ended,
        unlanded: missed,
        stuck: made.into_iter().map(|(_, run, _)| run).collect(),
        unkept,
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
    let mut twice = Vec::new();
    for (queued, held) in [(false, "nothing queued"), (true, "a write queued")] {
        let world = copies(pack, program, &dir, queued);
        std::fs::remove_dir_all(&dir).ok();
        let world = match world {
            Ok(world) => world,
            Err(error) => {
                eprintln!("copied: {held}: {error}");
                return ExitCode::FAILURE;
            }
        };
        println!(
            "copied twice, {held} {}",
            serde_json::json!({ "ended": world.ended, "unlanded": world.unlanded, "stuck": world.stuck, "unkept": world.unkept })
        );
        twice.extend(
            [
                ("stores whose replication ended", "stores", &world.ended),
                (
                    "writes the deployment holds other than once",
                    "writes",
                    &world.unlanded,
                ),
                (
                    "writes no reopening of a store whose replication ended sends",
                    "writes",
                    &world.stuck,
                ),
                (
                    "unlanded writes their running store keeps no rejected revision of",
                    "writes",
                    &world.unkept,
                ),
            ]
            .map(|(what, unit, found)| {
                let name = format!("{what}, one backup with {held} restored twice");
                bench_trace::exact("", &name, unit, found.len() as u64, 0)
            }),
        );
    }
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
        bench_trace::exact("", name, unit, count, bound)
    });
    if passes.into_iter().chain(twice).all(|pass| pass) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
