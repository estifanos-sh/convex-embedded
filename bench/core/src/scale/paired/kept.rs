//! `kept <notes pack> <socket.mjs> [dir]`: the frame bodies a device keeps once its writes settled,
//! real kernel cores over the notes demo's pack and its deployment's functions in process, as
//! `spaced.rs` plays them.
//!
//! Gated: Alice's device, online, holds her space list and one space's top level as the app does,
//! and creates `n` and `10n` pages there (`pages:create`, which writes the page and its `meta`
//! row). Once every create settled and her device is idle, the frame bodies her store keeps grow
//! at most twofold from `n` to `10n`: a frame whose writes the deployment applied is let go
//! (docs/spec/sync/peers.yaml, Released, Frame; principles.Cost).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bench_trace::gate;
use binding::{CallKind, CoreInput};
use value::Value;

use super::spaced::id;
use super::{Driven, Peer, Socket, World, object, paginated, request, token};

const LIST: u32 = 41;
const PAGES: u32 = 42;
const ALICE: u32 = 1;
const SIZES: [u64; 2] = [20, 200];
const GROWTH: u64 = 2;

fn watched(world: &mut World, watch: u32, name: &str, args: &Value) -> Result<(), String> {
    let peer = world.peers.first_mut().ok_or("no such device")?;
    let provider = peer.provider;
    peer.driven.drive(vec![CoreInput::Watch {
        watch,
        provider,
        request: request(CallKind::Query, name, args),
        hosted: true,
    }])?;
    world.settle()
}

/// Refuses unless the deployment holds a `pages` row for each of `pages` creates and a `meta` row
/// naming each, so a frame let go because its writes were refused or never pushed counts as no
/// body only after the check.
fn landed(socket: &mut Socket, pages: u64) -> Result<(), String> {
    let ids: Vec<String> = socket
        .rows("pages")?
        .iter()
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

/// The frame bodies Alice's store keeps once `pages` creates in one space settled.
fn bodied(pack: &str, program: &str, dir: &Path, pages: u64) -> Result<usize, String> {
    let mut world = World::on(Socket::serving(program, "notes", 0)?);
    let dir = dir.join(format!("kept-{pages}"));
    let mut alice = Peer::new("alice", ALICE, Driven::apart(pack, &dir)?);
    alice.token = token("alice");
    alice.boot()?;
    world.peers.push(alice);
    world.settle()?;
    watched(&mut world, LIST, "spaces:list", &paginated(&[]))?;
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
    watched(
        &mut world,
        PAGES,
        "pages:children",
        &paginated(&[("space", space.clone()), ("parent", Value::Null)]),
    )?;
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
    world.settle()?;
    landed(&mut world.socket, pages)?;
    let mut bodied = 0;
    world
        .peer(0)?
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
    let measured = bodied(pack, program, &dir, small)
        .and_then(|first| Ok((first, bodied(pack, program, &dir, large)?)));
    let (first, second) = match measured {
        Ok(measured) => measured,
        Err(error) => {
            eprintln!("kept: {error}");
            return ExitCode::FAILURE;
        }
    };
    eprintln!("kept: {first} frame bodies after {small} creates, {second} after {large}");
    let held = second as u64 <= GROWTH * (first as u64).max(1);
    println!(
        "{}",
        gate(
            "P7",
            "kept: the frame bodies a device keeps once its creates settled",
            "frame bodies kept",
            (small, large),
            (first as u64, second as u64),
            "10n <= 2 x n",
            held,
        )
    );
    if held {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
