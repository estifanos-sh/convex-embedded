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
/// Alice's watch of the row stating her row's lineage, alone, then of every pair.
const STATED: u32 = 9_404;
const BOTH: u32 = 9_405;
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
    published(world, 1, RECORDS)?.ok_or_else(|| "bob's watch shows no answer".to_owned())
}

/// What `watch` of device `at` last showed, where it shows an answer.
fn published(world: &World, at: usize, watch: u32) -> Result<Option<Value>, String> {
    let published =
        (world.peer(at)?.driven.published.as_ref()).ok_or("the device publishes nothing")?;
    match published
        .iter()
        .rfind(|publication| publication.subscribers.contains(&watch))
        .and_then(|publication| publication.answer.as_ref())
    {
        Some(CoreAnswer::Returned { value }) => Value::decode(value)
            .map(Some)
            .map_err(|error| error.to_string()),
        _ => Ok(None),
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
    disagreed: Vec<String>,
    strayed: Vec<String>,
    early: Vec<String>,
    hidden: Vec<String>,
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
    found.disagreed = disagreed(pack, program, &dir.join("disagreed"))?;
    [found.strayed, found.early, found.hidden] =
        unanswered(pack, program, &dir.join("unanswered"))?;
    found
        .strayed
        .extend(barred(pack, program, &dir.join("barred"))?);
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

/// The rows Alice's device and Bob's read under different ids, where plain code wrote a row stating
/// her row's lineage as its own and his device lands that row's page before hers
/// (docs/spec/storage/ids.md, First).
fn disagreed(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let (mut world, ids) = seeded(pack, program, dir)?;
    let id = named(&mut world, &ids)?;
    let Value::String(lineage) = &id else {
        return Err(format!("alice's row is {id:?}"));
    };
    planted(&mut world, &ids, lineage)?;
    let [_, two] = &ids;
    let naming = object(&[("one", two.clone())]);
    watch(&mut world, 1, STATED, "joined:naming", &naming)?;
    world.settle()?;
    let everything = object(&[]);
    let mut reads = Vec::new();
    for at in 0..2 {
        let Value::Array(rows) = world.call(at, CallKind::Query, "joined:pairs", &everything)?
        else {
            return Err(format!("device {at} lists no pairs"));
        };
        if rows.len() != 2 {
            return Err(format!("device {at} lists {rows:?}"));
        }
        reads.push(rows);
    }
    world.socket.close();
    let own = |rows: &[Value], kind: Option<&Value>| {
        (rows.iter())
            .find(|row| row.get("kind") == kind)
            .and_then(|row| row.get("_id"))
            .cloned()
    };
    let [alice, bob] = reads.as_slice() else {
        return Err("two devices read".to_owned());
    };
    Ok((alice.iter())
        .filter(|row| own(bob, row.get("kind")).as_ref() != row.get("_id"))
        .map(|row| format!("alice {row:?}, bob {:?}", own(bob, row.get("kind"))))
        .collect())
}

/// Bob's plain code writes a row stating `lineage` as its own.
fn planted(world: &mut World, [one, two]: &[Value; 2], lineage: &str) -> Result<(), String> {
    let nests = world.socket.rows("nests")?;
    let hosted = |id: &Value| {
        (nests.iter())
            .find(|row| row["embedded"]["lineage"].as_str().map(text).as_ref() == Some(id))
            .and_then(|row| row["_id"].as_str())
            .map(text)
            .ok_or_else(|| format!("the deployment holds no {id:?}"))
    };
    let row = object(&[
        ("one", hosted(two)?),
        ("two", hosted(one)?),
        ("kind", text("stated")),
        (
            "lineage",
            Value::Array(lineage.split('|').map(text).collect()),
        ),
    ]);
    world.call(1, CallKind::Mutation, "raw:lineaged", &row)?;
    Ok(())
}

/// Alice inserts a row the deployment refuses and writes it again, offline. Bob's row states its
/// lineage, and her device lands it before the refusal arrives: what that write left the row.
fn barred(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let (mut world, ids) = seeded(pack, program, dir)?;
    let [one, two] = &ids;
    world
        .socket
        .insert("flags", &[serde_json::json!({ "run": FLAGGED })])?;
    world.network(0, false)?;
    let pair = object(&[
        ("one", one.clone()),
        ("two", two.clone()),
        ("kind", text(FLAGGED)),
    ]);
    let id = world.call(0, CallKind::Mutation, "joined:barred", &pair)?;
    let Value::String(lineage) = &id else {
        return Err(format!("alice's row is {id:?}"));
    };
    let wrote = object(&[("id", id.clone()), ("kind", text("wrote"))]);
    world.call(0, CallKind::Mutation, "joined:kinded", &wrote)?;
    planted(&mut world, &ids, lineage)?;
    world.late = Some((0, "push", Vec::new()));
    world.network(0, true)?;
    watch(
        &mut world,
        0,
        STATED,
        "joined:naming",
        &object(&[("one", two.clone())]),
    )?;
    let kept = world.late.take().map_or_else(Vec::new, |(.., kept)| kept);
    if kept.is_empty() {
        return Err("no refusal of alice's insert came late".to_owned());
    }
    world.peer_mut(0)?.driven.drive(kept)?;
    world.settle()?;
    let rows = world.socket.rows("pairs")?;
    world.socket.close();
    Ok((rows.iter())
        .filter(|row| rows.len() != 1 || row["kind"] != "stated")
        .map(|row| format!("refused: {row}"))
        .collect())
}

/// Alice inserts a row the deployment applies and answers late. Bob's plain code writes one stating
/// its lineage as its own, which her device lands alone, and she writes her row by its `_id`: the
/// rows other than hers that write reached, and what her reads show other than her row once and,
/// once answered, both rows (docs/spec/storage/ids.md, First; docs/spec/sync/pages.yaml, Echo).
fn unanswered(pack: &str, program: &str, dir: &Path) -> Result<[Vec<String>; 3], String> {
    const WROTE: &str = "wrote";
    let [mut strayed, mut early, mut hidden] = [Vec::new(), Vec::new(), Vec::new()];
    for (stated, offline) in [(false, false), (false, true), (true, false), (true, true)] {
        let (mut world, ids) = seeded(pack, program, &dir.join(format!("{stated}-{offline}")))?;
        world.late = Some((0, "push", Vec::new()));
        let id = named(&mut world, &ids)?;
        let Value::String(lineage) = &id else {
            return Err(format!("alice's row is {id:?}"));
        };
        let misread = if stated { &mut hidden } else { &mut early };
        let everything = object(&[]);
        let [_, two] = &ids;
        if stated {
            planted(&mut world, &ids, lineage)?;
            let naming = object(&[("one", two.clone())]);
            watch(&mut world, 0, STATED, "joined:naming", &naming)?;
        }
        watch(&mut world, 0, BOTH, "joined:pairs", &everything)?;
        let own = |read: &Option<Value>| match read {
            Some(Value::Array(rows)) => (rows.iter())
                .filter(|row| row.get("_id") == Some(&id))
                .filter(|row| matches!(row.get("kind"), Some(kind) if *kind != text("stated")))
                .count(),
            _ => 0,
        };
        let shows = |read: &Option<Value>, held: usize| {
            own(read) == 1 && matches!(read, Some(Value::Array(rows)) if rows.len() == held)
        };
        let held = 1 + usize::from(stated);
        let wrote = object(&[("id", id.clone()), ("kind", text(WROTE))]);
        world.loaded(0, CallKind::Mutation, "joined:kinded", &wrote)?;
        let kept = world.late.take().map_or_else(Vec::new, |(.., kept)| kept);
        if kept.is_empty() {
            return Err("no answer of alice's insert came late".to_owned());
        }
        if offline {
            world.network(0, false)?;
            let read = world.loaded(0, CallKind::Query, "joined:pairs", &everything)?;
            if !shows(&read, held) {
                misread.push(format!("stated {stated}, unanswered and offline: {read:?}"));
            }
            world.network(0, true)?;
        } else {
            world.peer_mut(0)?.driven.drive(kept)?;
            world.settle()?;
        }
        for (at, row) in world.socket.rows("pairs")?.iter().enumerate() {
            if row["kind"] != if at == 0 { WROTE } else { "stated" } {
                strayed.push(format!("stated {stated} offline {offline}: {row}"));
            }
        }
        let read = published(&world, 0, BOTH)?;
        if !shows(&read, held) {
            misread.push(format!(
                "stated {stated} offline {offline}, answered: {read:?}"
            ));
        }
        world.socket.close();
    }
    Ok([strayed, early, hidden])
}

impl Apart {
    /// Prints each gate; whether all hold.
    fn gated(&self) -> bool {
        [
            (
                "ids a revision its device wrote names its rows by before it lands, other than their own",
                "ids",
                &self.unlanded,
            ),
            (
                "ids a refused write's revision names its rows by, once they land, other than their own",
                "ids",
                &self.refused,
            ),
            (
                "ids a watched revision names its rows by, once they land, other than their own",
                "ids",
                &self.watched,
            ),
            (
                "ids a revision read online names its rows by, other than their own",
                "ids",
                &self.online,
            ),
            (
                "ids a revision read offline names its rows by, other than their own",
                "ids",
                &self.offline,
            ),
            (
                "ids a restore answers its rows by, other than their own",
                "ids",
                &self.restored,
            ),
            (
                "reads of a revision a watch opened over a row its device holds misses, once the deployment answered",
                "reads",
                &self.missed,
            ),
            (
                "reads that show a revision another device removed, in a watch opened again, once the deployment answered",
                "reads",
                &self.kept,
            ),
            (
                "orders in which a row stating another row's lineage as its own keeps a reader from listing both",
                "orders",
                &self.lineaged,
            ),
            (
                "rows two devices read under different ids, where one lands a row stating another's lineage first",
                "rows",
                &self.disagreed,
            ),
            (
                "rows a write to a device's own unanswered insert left other than it wrote them, beside one stating its lineage",
                "rows",
                &self.strayed,
            ),
            (
                "reads that show a device's own insert other than once before or after its answer",
                "reads",
                &self.early,
            ),
            (
                "reads that show a device's own insert other than once before or after its answer, beside one stating its lineage",
                "reads",
                &self.hidden,
            ),
        ]
        .map(|(name, unit, found)| bench_trace::exact("", name, unit, found.len() as u64, 0))
        .into_iter()
        .all(|pass| pass)
    }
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
            "offline": found.offline, "restored": found.restored, "missed": found.missed, "kept": found.kept, "lineaged": found.lineaged, "disagreed": found.disagreed,
            "strayed": found.strayed, "early": found.early, "hidden": found.hidden,
        })
    );
    if found.gated() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
