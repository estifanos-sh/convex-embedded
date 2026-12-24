//! `saved <pack> <socket> [dir]`: the ids a revision's value holds, over the bench application's
//! deployment in process as `paired.rs` plays it. Alice makes two rows and one that names them by
//! its `v.id` fields, and saves a revision of that one. Bob watches it and its revision, as
//! `get`, `list`, `newest` and `scoped` each read it, before his device holds the rows named, then
//! lists those. Each device then reads online and offline, and restores the revision offline.
//! Plain Convex reads one id for a row wherever it is named, so each answer names both rows as the
//! row beside it does (docs/spec/storage/ids.md, Unnamed), and `scoped` finds the revision by the
//! id its reader holds (docs/spec/mutations/revisions.yaml, Scope). A watch Bob opens online of a
//! row his device holds shows its revision once the deployment answered
//! (docs/spec/queries/watches.yaml, Online).

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreInput};
use value::Value;

use super::ordered::{booted, watch};
use super::{World, object};
use crate::scale::scratch;

const RUN: &str = "saved";
/// Bob's watch of the row beside its revision.
const RECORDS: u32 = 9_401;
/// Bob's watch of every pair.
const PAIRS: u32 = 9_402;
/// Bob's watch of the same row and its revisions, asked by another revision's id.
const ANOTHER: u32 = 9_403;
/// The kind of pair the deployment refuses.
const FLAGGED: &str = "flagged";
const READS: [&str; 4] = ["get", "list", "newest", "scoped"];
const NAMED: [&str; 2] = ["one", "two"];

fn text(value: &str) -> Value {
    Value::String(value.to_owned())
}

/// The ids the revisions `answer` holds under `reads` name other than `ids`, the two rows' own, and
/// the revisions not there at all.
fn apart(who: &str, answer: &Value, reads: &[&str], ids: &[Value; 2]) -> Vec<String> {
    let mut apart = Vec::new();
    for read in reads {
        let Some(value) = answer.get(read).and_then(|revision| revision.get("value")) else {
            apart.push(format!("{who} {read}: none"));
            continue;
        };
        for (field, id) in NAMED.into_iter().zip(ids) {
            let named = value.get(field);
            if named != Some(id) {
                apart.push(format!(
                    "{who} {read} {field}: {named:?}, the row's _id {id:?}"
                ));
            }
        }
    }
    apart
}

/// What Bob's watch last showed.
fn shown(world: &World) -> Result<Value, String> {
    let published = world
        .peers
        .get(1)
        .and_then(|peer| peer.driven.published.as_ref())
        .ok_or("bob publishes nothing")?;
    match published
        .iter()
        .rfind(|publication| publication.subscribers.contains(&RECORDS))
        .and_then(|publication| publication.answer.as_ref())
    {
        Some(CoreAnswer::Returned { value }) => {
            Value::decode(value).map_err(|error| error.to_string())
        }
        _ => Err("bob's watch shows no answer".to_owned()),
    }
}

/// The reads apart, by the state they were made in.
#[derive(Default)]
struct Apart {
    unlanded: Vec<String>,
    refused: Vec<String>,
    watched: Vec<String>,
    online: Vec<String>,
    offline: Vec<String>,
    restored: Vec<String>,
    missed: Vec<String>,
    kept: Vec<String>,
    lineaged: Vec<String>,
}

/// The devices of Alice and Bob, and the two rows Alice makes, which only her device holds.
fn seeded(pack: &str, program: &str, dir: &Path) -> Result<(World, [Value; 2]), String> {
    let mut world = booted(pack, program, dir, &["bob"])?;
    let seed = [
        ("run", text(RUN)),
        ("from", Value::Float64(0.0)),
        ("count", Value::Float64(2.0)),
        ("body", text("x")),
    ];
    world.call(0, CallKind::Mutation, "nests:seed", &object(&seed))?;
    world.settle()?;
    let run = object(&[("run", text(RUN))]);
    let listed = world.call(0, CallKind::Query, "nests:list", &run)?;
    let ids = match &listed {
        Value::Array(rows) => rows.iter().filter_map(|row| row.get("_id")).cloned(),
        read => return Err(format!("alice lists {read:?}")),
    }
    .collect::<Vec<_>>();
    let ids = (ids.try_into()).map_err(|ids: Vec<_>| format!("alice lists {} rows", ids.len()))?;
    Ok((world, ids))
}

/// Alice's row naming the two.
fn named(world: &mut World, ids: &[Value; 2]) -> Result<Value, String> {
    let [one, two] = ids;
    let pair = [
        ("one", one.clone()),
        ("two", two.clone()),
        ("kind", text(RUN)),
    ];
    let id = world.call(0, CallKind::Mutation, "joined:named", &object(&pair))?;
    world.settle()?;
    Ok(id)
}

/// The arguments that read the revision Alice saves of the row `id`.
fn recorded(world: &mut World, id: Value) -> Result<Value, String> {
    let saved = object(&[("id", id.clone())]);
    let rev = world.call(0, CallKind::Mutation, "joined:recorded", &saved)?;
    Ok(object(&[("id", id), ("revId", rev)]))
}

fn measured(pack: &str, program: &str, dir: &Path) -> Result<Apart, String> {
    let (mut world, ids) = seeded(pack, program, &dir.join("saved"))?;
    let run = object(&[("run", text(RUN))]);
    let id = named(&mut world, &ids)?;
    let mut found = Apart::default();
    world.network(0, false)?;
    let asked = recorded(&mut world, id)?;
    let read = world.call(0, CallKind::Query, "joined:records", &asked)?;
    found.unlanded = apart("alice", &read, &READS, &ids);
    world.network(0, true)?;
    watch(&mut world, 1, RECORDS, "joined:records", &asked)?;
    world.call(1, CallKind::Query, "nests:list", &run)?;
    world.settle()?;
    found.watched = apart("bob", &shown(&world)?, &READS, &ids);
    for (at, user) in ["alice", "bob"].into_iter().enumerate() {
        for _ in 0..2 {
            let read = world.call(at, CallKind::Query, "joined:records", &asked)?;
            found.online.extend(apart(user, &read, &READS, &ids));
            world.settle()?;
        }
        world.network(at, false)?;
        let read = world.call(at, CallKind::Query, "joined:records", &asked)?;
        found.offline.extend(apart(user, &read, &READS, &ids));
        let restored = world.call(at, CallKind::Mutation, "joined:reinstated", &asked)?;
        found
            .restored
            .extend(apart(user, &restored, &["restore"], &ids));
        world.network(at, true)?;
        world.settle()?;
    }
    world.socket.close();
    found.refused = refused(pack, program, &dir.join("refused"))?;
    found.missed = missed(pack, program, &dir.join("missed"))?;
    found.kept = kept(pack, program, &dir.join("kept"))?;
    found.lineaged = lineaged(pack, program, &dir.join("lineaged"))?;
    Ok(found)
}

/// Bob's write of a pair the deployment's own code made, refused while his device holds neither row
/// it names: the arguments that read the revision his device keeps of it.
fn flagged(world: &mut World, ids: &[Value; 2]) -> Result<Value, String> {
    let [one, two] = ids;
    let flag = object(&[("run", text(FLAGGED))]);
    world.call(0, CallKind::Mutation, "notes:flag", &flag)?;
    let pair = object(&[("one", one.clone()), ("two", two.clone())]);
    let made = world.call(0, CallKind::Mutation, "raw:paired", &pair)?;
    world.settle()?;
    watch(world, 1, PAIRS, "joined:pairs", &object(&[]))?;
    let kind = object(&[("id", made.clone()), ("kind", text(FLAGGED))]);
    world.call(1, CallKind::Mutation, "joined:kinded", &kind)?;
    world.settle()?;
    Ok(object(&[("id", made), ("revId", text("main"))]))
}

/// The revision of Bob's refused write, read once he lists the rows it names.
fn refused(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let (mut world, ids) = seeded(pack, program, dir)?;
    let asked = flagged(&mut world, &ids)?;
    let run = object(&[("run", text(RUN))]);
    world.call(1, CallKind::Query, "nests:list", &run)?;
    world.settle()?;
    let read = world.call(1, CallKind::Query, "joined:records", &asked)?;
    world.socket.close();
    Ok(apart("bob", &read, &["list", "newest", "scoped"], &ids))
}

/// The reads of a revision Alice saved that Bob's watch misses once the deployment answered
/// (docs/spec/queries/watches.yaml, Kept): his device held the row before the watch opened and not
/// that revision, beside none of the row's, and beside his own refused write's.
fn missed(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut missed = Vec::new();
    for refusing in [false, true] {
        let (mut world, ids) = seeded(pack, program, &dir.join(refusing.to_string()))?;
        let id = if refusing {
            let asked = flagged(&mut world, &ids)?;
            asked.get("id").cloned().ok_or("no row is flagged")?
        } else {
            let id = named(&mut world, &ids)?;
            world.settle()?;
            watch(&mut world, 1, PAIRS, "joined:pairs", &object(&[]))?;
            world.settle()?;
            id
        };
        let asked = recorded(&mut world, id)?;
        world.settle()?;
        watch(&mut world, 1, RECORDS, "joined:records", &asked)?;
        world.settle()?;
        let answer = shown(&world)?;
        world.socket.close();
        let rev = asked.get("revId");
        for read in READS {
            if answer.get(read).and_then(|revision| revision.get("revId")) != rev {
                missed.push(format!(
                    "refusing {refusing} {read}: {:?}",
                    answer.get(read)
                ));
            }
        }
    }
    Ok(missed)
}

/// The reads that show Bob a revision Alice removed while his watches were closed, once the
/// deployment answered the one he opens again (docs/spec/queries/watches.yaml, Upgraded): his store
/// holds the revision by another watch's page he leaves closed.
fn kept(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let (mut world, ids) = seeded(pack, program, dir)?;
    let id = named(&mut world, &ids)?;
    let asked = recorded(&mut world, id.clone())?;
    let other = object(&[("id", id), ("revId", text("another"))]);
    let run = object(&[("run", text(RUN))]);
    world.call(1, CallKind::Query, "nests:list", &run)?;
    world.settle()?;
    watch(&mut world, 1, RECORDS, "joined:records", &asked)?;
    watch(&mut world, 1, ANOTHER, "joined:records", &other)?;
    world.settle()?;
    let rev = asked.get("revId");
    let lists = |answer: &Value| {
        (READS.into_iter())
            .filter(|read| answer.get(read).and_then(|revision| revision.get("revId")) == rev)
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    let before = lists(&shown(&world)?);
    if before.len() != READS.len() {
        return Err(format!(
            "bob's watch shows the revision by {before:?} alone"
        ));
    }
    let bob = world.peers.get_mut(1).ok_or("no bob")?;
    bob.driven.drive(vec![
        CoreInput::Unwatch { watch: RECORDS },
        CoreInput::Unwatch { watch: ANOTHER },
    ])?;
    world.settle()?;
    world.call(0, CallKind::Mutation, "joined:discarded", &asked)?;
    world.settle()?;
    let alice = lists(&world.call(0, CallKind::Query, "joined:records", &asked)?);
    if !alice.is_empty() {
        return Err(format!(
            "alice still reads the revision she removed by {alice:?}"
        ));
    }
    watch(&mut world, 1, RECORDS, "joined:records", &asked)?;
    world.settle()?;
    let left = lists(&shown(&world)?);
    world.network(1, false)?;
    let held = lists(&world.call(1, CallKind::Query, "joined:records", &other)?);
    world.socket.close();
    if held.is_empty() {
        return Err("bob's store no longer holds the removed revision".to_owned());
    }
    Ok(left)
}

/// The orders in which Bob's list does not show Alice's row and one plain code wrote stating her
/// row's lineage as its own, each under an id of its own: the stated row lands beside hers, or after
/// it (docs/spec/storage/ids.md, First).
fn lineaged(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut found = Vec::new();
    for after in [false, true] {
        let (mut world, ids) = seeded(pack, program, &dir.join(after.to_string()))?;
        let id = named(&mut world, &ids)?;
        let Value::String(lineage) = &id else {
            return Err(format!("alice's row is {id:?}"));
        };
        let everything = object(&[]);
        if after {
            watch(&mut world, 1, PAIRS, "joined:pairs", &everything)?;
        }
        let [one, two] = &ids;
        let stated = object(&[
            ("one", two.clone()),
            ("two", one.clone()),
            ("kind", text("stated")),
            (
                "lineage",
                Value::Array(lineage.split('|').map(text).collect()),
            ),
        ]);
        world.call(0, CallKind::Mutation, "raw:lineaged", &stated)?;
        let listed = world
            .settle()
            .and_then(|()| world.call(1, CallKind::Query, "joined:pairs", &everything));
        world.socket.close();
        let shown = match listed {
            Ok(Value::Array(rows)) => rows,
            read => {
                found.push(format!("after {after}: {read:?}"));
                continue;
            }
        };
        let own = |kind: &str| {
            (shown.iter())
                .find(|row| row.get("kind") == Some(&text(kind)))
                .and_then(|row| row.get("_id"))
        };
        if shown.len() != 2 || own(RUN) != Some(&id) || own("stated").is_none_or(|own| *own == id) {
            found.push(format!("after {after}: {shown:?}"));
        }
    }
    Ok(found)
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale saved <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = scratch(args.get(2), RUN);
    let measured = std::fs::create_dir_all(&dir)
        .map_err(|error| format!("{}: {error}", dir.display()))
        .and_then(|()| {
            let measured = measured(pack, program, &dir);
            std::fs::remove_dir_all(&dir).ok();
            measured
        });
    let found = match measured {
        Ok(found) => found,
        Err(error) => {
            eprintln!("{RUN}: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "{RUN} {}",
        serde_json::json!({
            "unlanded": found.unlanded, "refused": found.refused, "watched": found.watched, "online": found.online,
            "offline": found.offline, "restored": found.restored, "missed": found.missed, "kept": found.kept, "lineaged": found.lineaged,
        })
    );
    let passes = [
        (
            "ids a revision its device wrote names its rows by before it lands, other than their own",
            &found.unlanded,
        ),
        (
            "ids a refused write's revision names its rows by, once they land, other than their own",
            &found.refused,
        ),
        (
            "ids a watched revision names its rows by, once they land, other than their own",
            &found.watched,
        ),
        (
            "ids a revision read online names its rows by, other than their own",
            &found.online,
        ),
        (
            "ids a revision read offline names its rows by, other than their own",
            &found.offline,
        ),
        (
            "ids a restore answers its rows by, other than their own",
            &found.restored,
        ),
    ]
    .map(|(name, apart)| bench_trace::exact("", name, "ids", apart.len() as u64, 0));
    let missed = bench_trace::exact(
        "",
        "reads of a revision a watch opened over a row its device holds misses, once the deployment answered",
        "reads",
        found.missed.len() as u64,
        0,
    );
    let kept = bench_trace::exact(
        "",
        "reads that show a revision another device removed, in a watch opened again, once the deployment answered",
        "reads",
        found.kept.len() as u64,
        0,
    );
    let lineaged = bench_trace::exact(
        "",
        "orders in which a row stating another row's lineage as its own keeps a reader from listing both",
        "orders",
        found.lineaged.len() as u64,
        0,
    );
    if missed && kept && lineaged && passes.into_iter().all(|pass| pass) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
