//! `aliased <pack> <socket> [dir]`: a row plain code copied with its `embedded` field, over the
//! bench application's deployment in process as `paired.rs` plays it. Bob is out of the deployment's
//! reach and holds Alice's memo by her room frame alone, when plain code copies her row, the units
//! its cells' sources stand in among it. His device then lands the copy, listed before her row,
//! after it, or read alone, with the lineage the copy states and without it, and he edits her memo
//! by the `_id` he was shown: each write that reached the copy or missed her row, and each list
//! that shows her memo other than once (docs/spec/storage/ids.md, First;
//! docs/spec/sync/peers.yaml, Placed, Housed). Last, plain code leaves her row stating no lineage, and
//! he edits her memo before his device lands it or after; or plain code deletes her row before his device
//! lands it. Each list is asked as his device watches it, in reach and out of it, and as one it never
//! asked before, which runs over its store, where the watched one shows the deployment's answer.

use std::path::Path;
use std::process::ExitCode;

use binding::CallKind;
use value::Value;

use super::ordered::{booted, opened, watch};
use super::{World, object};
use crate::scale::scratch;

const RUN: &str = "aliased";
/// Bob's watch of the copy.
const COPY: u32 = 9_501;
/// The first of each device's watches of the vault, its members and its memos.
const ROOM: u32 = 9_502;
/// Where Alice's memo stands in the vault's list.
const HERS: f64 = 1.0;

/// How Bob's device meets the copy: its place in the list, and whether he reads it alone.
const MET: [(&str, f64, bool); 3] = [
    ("listed before", 0.0, false),
    ("listed after", 2.0, false),
    ("read alone", 0.0, true),
];

#[derive(Default)]
struct Found {
    /// Edits gone astray beside a copy that states her row's lineage, then one that states none.
    stated: Vec<String>,
    sourced: Vec<String>,
    misread: Vec<String>,
    /// Edits that missed her row, and lists that show it other than once, where it states no lineage.
    lost: Vec<String>,
    doubled: Vec<String>,
    /// Lists that show a memo whose row plain code deleted.
    undeleted: Vec<String>,
}

fn text(value: &str) -> Value {
    Value::String(value.to_owned())
}

/// The deployment's memo at place `n`.
fn stored(world: &mut World, n: f64) -> Result<serde_json::Value, String> {
    (world.socket.rows("memos")?.into_iter())
        .find(|row| {
            row["n"]
                .as_f64()
                .is_some_and(|at| at.to_bits() == n.to_bits())
        })
        .ok_or_else(|| format!("the deployment holds no memo {n}"))
}

/// The deployment's row of Alice's memo, and plain code's copy of it stored at place `n`, stating her
/// lineage or none.
fn copy(world: &mut World, n: f64, stated: bool) -> Result<serde_json::Value, String> {
    let honest = stored(world, HERS)?;
    let mut copy = honest.clone();
    let doc = copy.as_object_mut().ok_or("a memo row is no object")?;
    doc.remove("_id");
    doc.remove("_creationTime");
    doc.insert("n".to_owned(), serde_json::json!(n));
    let embedded = (doc.get_mut("embedded"))
        .and_then(serde_json::Value::as_object_mut)
        .ok_or("a memo row holds no embedded field")?;
    if !embedded.contains_key("units") {
        return Err("alice's memo holds no units".to_owned());
    }
    if !stated {
        embedded.remove("lineage");
    }
    world.socket.insert("memos", &[copy])?;
    Ok(honest)
}

/// Bob holds Alice's memo by her room frame alone, out of the deployment's reach: the vault's
/// arguments, the memo's `_id`, and his edit of it. Each device watches the vault, and its memos
/// where it is `listing`.
struct Framed {
    world: World,
    listed: Value,
    id: Value,
    edit: Value,
}

fn framed((pack, program, dir): (&str, &str, &Path), listing: bool) -> Result<Framed, String> {
    let mut world = booted(pack, program, dir, &["bob"])?;
    let vault = opened(&mut world, 1, RUN)?.hosted;
    let listed = object(&[("vault", vault.clone())]);
    let count = if listing { 3 } else { 2 };
    for at in 0..2 {
        let watches = ["vaults:named", "vaults:members", "vaults:memos"];
        for (name, on) in watches.into_iter().take(count).zip(ROOM..) {
            watch(&mut world, at, on, name, &listed)?;
        }
    }
    world.refuse(1, true)?;
    let hers = object(&[
        ("vault", vault.clone()),
        ("n", Value::Float64(HERS)),
        ("text", text("hers")),
    ]);
    let id = world.call(0, CallKind::Mutation, "vaults:memo", &hers)?;
    world.settle()?;
    let got = object(&[("memo", id.clone())]);
    let placed = world.call(1, CallKind::Query, "vaults:memoGet", &got)?;
    if placed.get("_id") != Some(&id) {
        return Err(format!(
            "bob's device placed no frame of alice's memo: {placed:?}"
        ));
    }
    let edit = object(&[
        ("memo", id.clone()),
        ("vault", vault),
        ("text", text("his")),
    ]);
    Ok(Framed {
        world,
        listed,
        id,
        edit,
    })
}

/// Bob's device returns to the deployment.
fn back(world: &mut World) -> Result<(), String> {
    world.refuse(1, false)?;
    world.network(1, true)?;
    world.settle()
}

/// Bob's lists of the vault's memos: the one his device watches, then, out of the deployment's reach,
/// that one again and one it never asked before, which runs over his store.
fn lists(world: &mut World, listed: &Value) -> Result<[(&'static str, Option<Value>); 3], String> {
    let vault = listed.get("vault").ok_or("the list names no vault")?;
    let another = object(&[("vault", vault.clone()), ("view", Value::Float64(1.0))]);
    let online = world.loaded(1, CallKind::Query, "vaults:memos", listed)?;
    world.network(1, false)?;
    let mut list = |args: &Value| world.loaded(1, CallKind::Query, "vaults:memos", args);
    Ok([
        ("online", online),
        ("offline", list(listed)?),
        ("offline, first asked there", list(&another)?),
    ])
}

fn copied(
    at: (&str, &str, &Path),
    (met, n, alone): (&str, f64, bool),
    stated: bool,
    found: &mut Found,
) -> Result<(), String> {
    let run = format!("{met}, lineage {stated}");
    let Framed {
        mut world,
        listed,
        id,
        edit,
    } = framed(at, !alone)?;
    let shows = |read: &Value| {
        (read.as_array().into_iter().flatten())
            .filter(|row| row.get("_id") == Some(&id))
            .count()
    };
    let honest = copy(&mut world, n, stated)?;
    if alone {
        let at = object(&[("n", Value::Float64(n))]);
        watch(&mut world, 1, COPY, "vaults:memoAt", &at)?;
    }
    back(&mut world)?;
    let strayed = if stated {
        &mut found.stated
    } else {
        &mut found.sourced
    };
    let before = stored(&mut world, n)?;
    let answered = world.call(1, CallKind::Mutation, "vaults:edit", &edit);
    world.settle()?;
    if stored(&mut world, n)?["memo"] != before["memo"] {
        strayed.push(format!("{run}: his edit reached the copy, {answered:?}"));
    }
    if stored(&mut world, HERS)?["memo"] == honest["memo"] {
        strayed.push(format!("{run}: his edit missed her memo, {answered:?}"));
    }
    for (when, read) in lists(&mut world, &listed)? {
        match read {
            Some(read)
                if shows(&read) == 1 && read.as_array().is_some_and(|rows| rows.len() == 2) => {}
            read => found.misread.push(format!("{run}, {when}: {read:?}")),
        }
    }
    world.socket.close();
    Ok(())
}

/// Bob holds Alice's memo by her room frame alone, when plain code leaves her row stating no
/// lineage, or no `embedded` field at all. He edits it out of the deployment's reach or once back:
/// each edit that missed her row, and each list that shows her memo other than once.
fn bared(
    at: (&str, &str, &Path),
    (whole, away): (bool, bool),
    found: &mut Found,
) -> Result<(), String> {
    let run = format!("whole {whole}, away {away}");
    let Framed {
        mut world,
        listed,
        edit,
        ..
    } = framed(at, true)?;
    let honest = stored(&mut world, HERS)?;
    world.socket.write(
        "raw:bared",
        &serde_json::json!({ "id": honest["_id"], "whole": whole }),
    )?;
    let mut answered = None;
    if away {
        answered = world.loaded(1, CallKind::Mutation, "vaults:edit", &edit)?;
    }
    back(&mut world)?;
    if !away {
        answered = world.loaded(1, CallKind::Mutation, "vaults:edit", &edit)?;
    }
    world.settle()?;
    if stored(&mut world, HERS)?["memo"] == honest["memo"] {
        found.lost.push(format!("{run}: {answered:?}"));
    }
    for (when, read) in lists(&mut world, &listed)? {
        if !matches!(&read, Some(Value::Array(rows)) if rows.len() == 1) {
            found.doubled.push(format!("{run}, {when}: {read:?}"));
        }
    }
    world.socket.close();
    Ok(())
}

/// Bob holds Alice's memo by her room frame alone, when plain code deletes her row: each list that
/// still shows it once he was back in the deployment's reach.
fn deleted(at: (&str, &str, &Path), found: &mut Found) -> Result<(), String> {
    let Framed {
        mut world, listed, ..
    } = framed(at, true)?;
    let honest = stored(&mut world, HERS)?;
    world
        .socket
        .write("raw:remove", &serde_json::json!({ "id": honest["_id"] }))?;
    back(&mut world)?;
    for (when, read) in lists(&mut world, &listed)? {
        if !matches!(&read, Some(Value::Array(rows)) if rows.is_empty()) {
            found.undeleted.push(format!("{when}: {read:?}"));
        }
    }
    world.socket.close();
    Ok(())
}

fn measured(pack: &str, program: &str, dir: &Path) -> Result<Found, String> {
    let mut found = Found::default();
    for (at, met) in MET.into_iter().enumerate() {
        for stated in [true, false] {
            let dir = dir.join(format!("{at}-{stated}"));
            copied((pack, program, &dir), met, stated, &mut found)?;
        }
    }
    for whole in [false, true] {
        for away in [true, false] {
            let dir = dir.join(format!("bared-{whole}-{away}"));
            bared((pack, program, &dir), (whole, away), &mut found)?;
        }
    }
    deleted((pack, program, &dir.join("deleted")), &mut found)?;
    Ok(found)
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale aliased <pack> <socket> [dir]");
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
        serde_json::json!({ "stated": found.stated, "sourced": found.sourced, "misread": found.misread, "lost": found.lost, "doubled": found.doubled, "undeleted": found.undeleted })
    );
    let passes = [
        (
            "edits of a memo a room frame placed that reach a copy plain code made of its row with its lineage, or miss it",
            "edits",
            &found.stated,
        ),
        (
            "edits of a memo a room frame placed that reach a copy plain code made of its row without its lineage, or miss it",
            "edits",
            &found.sourced,
        ),
        (
            "lists that show a memo a room frame placed other than once beside a copy plain code made of its row",
            "lists",
            &found.misread,
        ),
        (
            "edits of a memo a room frame placed that miss its row where plain code left the row stating no lineage",
            "edits",
            &found.lost,
        ),
        (
            "lists that show a memo a room frame placed other than once where plain code left its row stating no lineage",
            "lists",
            &found.doubled,
        ),
        (
            "lists that show a memo a room frame placed once plain code deleted its row before the device landed it",
            "lists",
            &found.undeleted,
        ),
    ]
    .map(|(name, unit, found)| bench_trace::exact("", name, unit, found.len() as u64, 0));
    if passes.into_iter().all(|pass| pass) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
