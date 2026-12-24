//! `refenced <bench pack> <socket> [dir]`: what a device sends a room once its store ends and
//! reopens in place (docs/spec/storage/end.md, Reopen), over the bench application's deployment in
//! process as `paired.rs` plays it. Alice creates a sealed vault, seats Bob and writes `WRITES`
//! memos, each framed to him over their link, so her store counts more fences than a fresh one
//! does. Her store then ends, corrupt or by a failed sync, and the core reopens it. She writes a
//! memo, which reaches Bob over a link of the reopened core's own, then one while her host's sync
//! thread holds every fence, whose frame waits for the fence that covers it
//! (docs/spec/storage/durability.md, Marker). A write she makes with the fences held, both devices
//! out of the deployment's reach, is unheard as her store ends: Bob shows it once, by the room
//! alone where the store kept its frame, and once both are in reach again however it ended.

use std::path::Path;
use std::process::ExitCode;

use bench_trace::gate;
use binding::CallKind;
use value::Value;

use super::ordered::{Vault, booted, opened, watch};
use super::{World, object};
use crate::scale::scratch;

const ITEM: &str = "core refenced room";
const RUN: &str = "refenced";
const LINKS: &str = "a device whose store reopened in place frames its room again";
const WAITS: &str = "a room frame of a store reopened in place waits for the fence that covers it";
const ROOM: &str =
    "a write unheard as its store ended reaches the room once from the reopened store";
const ONCE: &str = "a write unheard as its store ended is shown once in reach";
const NAMED: u32 = 9_501;
const MEMBERS: u32 = 9_502;
/// The memos Alice writes before her store ends.
const WRITES: u32 = 12;
/// The mark of the write unheard as Alice's store ends.
const UNHEARD: f64 = 7.0;

fn frames(world: &World) -> u64 {
    world.frames.get(&(0, 1)).copied().unwrap_or_default()
}

/// How Alice's store ends (docs/spec/storage/end.md, Corrupt, Sync).
#[derive(Clone, Copy)]
enum End {
    Corrupt,
    Unsynced,
}

fn memo(vault: &Vault, n: u32) -> Value {
    object(&[
        ("vault", vault.hosted.clone()),
        ("n", Value::Float64(f64::from(n))),
        ("text", Value::String("x".to_owned())),
    ])
}

/// Alice and Bob in one room, each watching its vault, `WRITES` memos of hers framed to him.
fn roomed(pack: &str, program: &str, dir: &Path) -> Result<(World, Vault), String> {
    let mut world = booted(pack, program, dir, &["bob"])?;
    let vault = opened(&mut world, 1, RUN)?;
    let named = object(&[("vault", vault.hosted.clone())]);
    for at in 0..2 {
        watch(&mut world, at, NAMED, "vaults:named", &named)?;
        watch(&mut world, at, MEMBERS, "vaults:members", &named)?;
    }
    for n in 0..WRITES {
        world.call(0, CallKind::Mutation, "vaults:memo", &memo(&vault, n))?;
        world.settle()?;
    }
    if frames(&world) == 0 {
        return Err("alice's memos framed Bob nothing".to_owned());
    }
    Ok((world, vault))
}

/// Alice's store ends and the core reopens it in place.
fn ended(world: &mut World, end: End) -> Result<(), String> {
    match end {
        End::Corrupt => {
            let peer = world.peer_mut(0)?;
            peer.driven.unslow();
            peer.driven.corrupted();
            peer.driven.drive(Vec::new())?;
        }
        End::Unsynced => {
            world.unflush(0, storage::outbox::Fault::Fails)?;
        }
    }
    world.settle()
}

/// The room frames Alice's reopened device gave Bob by a write of hers, and by one more while its
/// host's sync thread held every fence.
fn refenced(pack: &str, program: &str, dir: &Path, end: End) -> Result<(u64, u64), String> {
    let (mut world, vault) = roomed(pack, program, dir)?;
    ended(&mut world, end)?;
    let before = frames(&world);
    world.call(0, CallKind::Mutation, "vaults:memo", &memo(&vault, WRITES))?;
    world.settle()?;
    let reached = frames(&world);
    world.peer_mut(0)?.driven.slow();
    world.call(
        0,
        CallKind::Mutation,
        "vaults:memo",
        &memo(&vault, WRITES + 1),
    )?;
    world.settle()?;
    let early = frames(&world) - reached;
    world.socket.close();
    Ok((reached - before, early))
}

/// How many times Bob's device shows the write unheard as Alice's store ended, once her core
/// reopened it, first with both out of the deployment's reach, then in it.
fn unheard(pack: &str, program: &str, dir: &Path, end: End) -> Result<(u64, u64), String> {
    let (mut world, vault) = roomed(pack, program, dir)?;
    for at in 0..2 {
        world.refuse(at, true)?;
    }
    world.peer_mut(0)?.driven.slow();
    let heard = frames(&world);
    let marked = object(&[
        ("reads", Value::Array(Vec::new())),
        ("after", Value::Array(Vec::new())),
        ("vault", vault.hosted.clone()),
        ("field", Value::String("marks".to_owned())),
        ("n", Value::Float64(UNHEARD)),
    ]);
    world.call(0, CallKind::Mutation, "vaults:heavy", &marked)?;
    if frames(&world) != heard {
        return Err("the write left before its fence".to_owned());
    }
    ended(&mut world, end)?;
    let named = object(&[("vault", vault.hosted)]);
    let shows = |world: &mut World| -> Result<u64, String> {
        let row = world.call(1, CallKind::Query, "vaults:named", &named)?;
        let marks = row.get("marks").and_then(Value::as_array);
        let subs = marks
            .into_iter()
            .flatten()
            .filter_map(|mark| mark.get("sub"));
        let marks = subs.filter_map(Value::as_array).flatten();
        Ok(marks
            .filter(|mark| **mark == Value::Float64(UNHEARD))
            .count() as u64)
    };
    let room = shows(&mut world)?;
    for at in 0..2 {
        world.refuse(at, false)?;
        world.network(at, true)?;
    }
    let once = shows(&mut world)?;
    world.socket.close();
    Ok((room, once))
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale refenced <bench pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = scratch(args.get(2), RUN);
    let mut held = true;
    for (end, name) in [(End::Corrupt, "corrupt"), (End::Unsynced, "a failed sync")] {
        let seen = refenced(pack, program, &dir.join(name), end);
        let shown = unheard(pack, program, &dir.join(format!("{name} unheard")), end);
        // An emptied store holds no frame of the room, so the deployment carries the write.
        let room = u64::from(matches!(end, End::Unsynced));
        let linked = seen.clone().map(|(reached, _)| u64::from(reached > 0));
        for (check, unit, at, wanted) in [
            (LINKS, "devices framed by its next write", linked, 1),
            (
                WAITS,
                "frames sent with no fence returned",
                seen.map(|(_, early)| early),
                0,
            ),
            (
                ROOM,
                "times shown out of reach",
                shown.clone().map(|(room, _)| room),
                room,
            ),
            (ONCE, "times shown in reach", shown.map(|(_, once)| once), 1),
        ] {
            let (at, error) = match at {
                Ok(at) => (at, String::new()),
                Err(error) => (u64::MAX, format!(", {error}")),
            };
            let pass = at == wanted;
            held &= pass;
            let unit = format!("{unit}, ended by {name}");
            let bound = format!("= {wanted}{error}");
            println!(
                "{}",
                gate(ITEM, check, &unit, (1, 1), (at, at), &bound, pass)
            );
        }
    }
    std::fs::remove_dir_all(&dir).ok();
    if held {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
