//! `kept <notes pack> <socket.mjs> [dir]`: the frame bodies a device keeps once its writes settled,
//! real kernel cores over the notes demo's pack and its deployment's functions in process, as
//! `spaced.rs` plays them.
//!
//! Gated: Alice's device, online, holds her space list and one space's top level as the app does,
//! and creates `n` and `10n` pages there (`pages:create`, which writes the page and its `meta`
//! row). Once every create settled and her device is idle, the frame bodies her store keeps grow
//! at most twofold from `n` to `10n`: a frame whose writes the deployment applied is let go
//! (docs/spec/sync/peers.yaml, Released, Frame; principles.Cost). Bob's device, a member of a
//! shared space holding its top level, keeps as few of the bodies of Alice's `n` and `10n` creates
//! there once they settled (docs/spec/sync/peers.yaml, Released, Frame; principles.Cost).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bench_trace::gate;
use binding::{CallKind, CoreInput};
use value::Value;

use super::spaced::{id, json, space};
use super::{Driven, Peer, Socket, World, object, paginated, request, token};

const LIST: u32 = 41;
const PAGES: u32 = 42;
const ALICE: u32 = 1;
const SIZES: [u64; 2] = [20, 200];
const GROWTH: u64 = 2;

fn watched(
    world: &mut World,
    at: usize,
    watch: u32,
    (name, args): (&str, &Value),
) -> Result<(), String> {
    let peer = world.peers.get_mut(at).ok_or("no such device")?;
    let provider = peer.provider;
    peer.driven.drive(vec![CoreInput::Watch {
        watch,
        provider,
        request: request(CallKind::Query, name, args),
        hosted: true,
    }])?;
    world.settle()
}

/// Refuses unless the deployment holds `pages` rows in `space` and a `meta` row naming each, so a
/// frame let go because its writes were refused or never pushed counts as no body only after the
/// check.
fn landed(socket: &mut Socket, space: &Value, pages: u64) -> Result<(), String> {
    let space = json(space);
    let ids: Vec<String> = socket
        .rows("pages")?
        .iter()
        .filter(|row| Some(row["space"].clone()) == space)
        .filter_map(|row| row["_id"].as_str().map(str::to_owned))
        .collect();
    let named = socket
        .rows("meta")?
        .iter()
        .filter(|row| {
            row["page"]
                .as_str()
                .is_some_and(|page| ids.iter().any(|id| id == page))
        })
        .count();
    if ids.len() as u64 == pages && named as u64 == pages {
        Ok(())
    } else {
        Err(format!(
            "the deployment holds {} pages rows and {named} meta rows naming them, of {pages} creates",
            ids.len()
        ))
    }
}

/// The frame bodies the store of device `at` keeps.
fn bodies(world: &mut World, at: usize) -> Result<usize, String> {
    let mut bodied = 0;
    world
        .peer(at)?
        .driven
        .core
        .store_held(&mut |store| {
            let rooms = store.rooms();
            for room in rooms.framed()? {
                bodied += rooms
                    .read(&room)?
                    .frames
                    .iter()
                    .filter(|kept| kept.frame.is_some())
                    .count();
            }
            Ok(())
        })
        .map_err(|error| error.to_string())?;
    Ok(bodied)
}

fn created(world: &mut World, space: &Value, pages: u64) -> Result<(), String> {
    for at in 0..pages {
        world.call(
            0,
            CallKind::Mutation,
            "pages:create",
            &object(&[
                ("space", space.clone()),
                ("parent", Value::Null),
                ("after", Value::Null),
                ("title", Value::String(format!("Note {at}"))),
            ]),
        )?;
    }
    world.settle()
}

fn top(space: &Value) -> Value {
    paginated(&[("space", space.clone()), ("parent", Value::Null)])
}

/// The frame bodies Alice's store keeps once `pages` creates in one space settled.
fn bodied(pack: &str, program: &str, dir: &Path, pages: u64) -> Result<usize, String> {
    let mut world = World::on(Socket::serving(program, "notes", 0)?);
    let dir = dir.join(format!("kept-{pages}"));
    let mut alice = Peer::new("alice", ALICE, Driven::apart(pack, &dir)?);
    alice.token = token("alice");
    alice.boot()?;
    world.peers.push(alice);
    world.settle()?;
    watched(&mut world, 0, LIST, ("spaces:list", &paginated(&[])))?;
    world.call(
        0,
        CallKind::Mutation,
        "spaces:create",
        &object(&[
            ("kind", Value::String("private".to_owned())),
            ("name", Value::String("Mine".to_owned())),
        ]),
    )?;
    let space = id(&mut world.socket, "spaces", 0)?;
    watched(&mut world, 0, PAGES, ("pages:children", &top(&space)))?;
    created(&mut world, &space, pages)?;
    landed(&mut world.socket, &space, pages)?;
    let bodied = bodies(&mut world, 0)?;
    world.socket.close();
    std::fs::remove_dir_all(&dir).ok();
    Ok(bodied)
}

/// The frame bodies Bob's store keeps once Alice's `pages` creates in the space they share settled,
/// Bob holding its top level.
fn shared(pack: &str, program: &str, dir: &Path, pages: u64) -> Result<usize, String> {
    let dir = dir.join(format!("shared-{pages}"));
    let (mut world, space, _) = space(pack, program, &dir, 0)?;
    watched(&mut world, 1, PAGES, ("pages:children", &top(&space)))?;
    created(&mut world, &space, pages)?;
    landed(&mut world.socket, &space, pages + 1)?;
    let bodied = bodies(&mut world, 1)?;
    world.socket.close();
    std::fs::remove_dir_all(&dir).ok();
    Ok(bodied)
}

pub(in crate::scale) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale kept <notes pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/kept"),
        PathBuf::from,
    );
    let [small, large] = SIZES;
    let mut held = true;
    for (who, measure, gated) in [
        (
            "alice",
            bodied as fn(&str, &str, &Path, u64) -> Result<usize, String>,
            "kept: the frame bodies a device keeps once its creates settled",
        ),
        (
            "bob",
            shared,
            "kept: the frame bodies a member's device keeps of another member's creates once they settled",
        ),
    ] {
        let measured = measure(pack, program, &dir, small)
            .and_then(|first| Ok((first, measure(pack, program, &dir, large)?)));
        let (first, second) = match measured {
            Ok(measured) => measured,
            Err(error) => {
                eprintln!("kept: {who}: {error}");
                return ExitCode::FAILURE;
            }
        };
        eprintln!(
            "kept: {who}: {first} frame bodies after {small} creates, {second} after {large}"
        );
        let grew = second as u64 <= GROWTH * (first as u64).max(1);
        held &= grew;
        println!(
            "{}",
            gate(
                "P7",
                gated,
                "frame bodies kept",
                (small, large),
                (first as u64, second as u64),
                "10n <= 2 x n",
                grew,
            )
        );
    }
    if held {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
