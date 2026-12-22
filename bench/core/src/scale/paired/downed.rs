//! `downed <notes pack> <socket> [dir]`: what one link-down costs the device of a user who holds
//! many rooms, real kernel cores over the notes demo's pack and its deployment's functions in
//! process, as `spaced.rs` plays them. Alice creates `n` private spaces online, each its own
//! audience and so its own room, holding her space list as the app does, then her network goes.
//!
//! Gated: the allocations the link-down's turns make and the segment blocks they fetch grow at
//! most linearly as her rooms grow tenfold, for a departure touches only the rows of the rooms it
//! departs, each found by its room (docs/spec/sync/peers.yaml, Released, Departed;
//! principles.Cost), so no cost moves out of memory into reads. And the rooms one more space's
//! landing visits, each room a landed row is tried against or drafted for, stay flat: a row lands
//! in the rooms its own scope names (Released, Scope), so her other rooms see none of it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use crate::HEAP;
use binding::{CallKind, CoreInput};
use value::Value;

use super::{Driven, Peer, Socket, World, object, paginated, request, token};

const ROOMS: u64 = 30;
const SPACES: u32 = 41;

/// The allocations and segment blocks fetched of Alice's link-down holding `rooms` spaces, and the
/// rooms one more space's landing visits before it.
fn downed(pack: &str, program: &str, dir: &Path, rooms: u64) -> Result<(u64, u64, u64), String> {
    let mut world = World {
        socket: Socket::serving(program, "notes", 0)?,
        peers: Vec::new(),
        links: BTreeMap::new(),
        dialers: BTreeSet::new(),
        next: 1,
        dials: 0,
        dialed: BTreeMap::new(),
        unlinked: 0,
        transmitted: 0,
        keyed: (0, 0),
        sent: BTreeMap::new(),
        late: None,
    };
    let mut alice = Peer::new(
        "alice",
        1,
        Driven::apart(pack, &dir.join(format!("downed-{rooms}")))?,
    );
    alice.token = token("alice");
    alice.boot()?;
    world.peers.push(alice);
    world.settle()?;
    let first = world.peers.first_mut().ok_or("no such device")?;
    let provider = first.provider;
    first.driven.drive(vec![CoreInput::Watch {
        watch: SPACES,
        provider,
        request: request(CallKind::Query, "spaces:list", &paginated(&[])),
        hosted: true,
    }])?;
    world.settle()?;
    for at in 0..rooms {
        world.call(
            0,
            CallKind::Mutation,
            "spaces:create",
            &object(&[
                ("kind", Value::String("private".to_owned())),
                ("name", Value::String(format!("Team {at}"))),
            ]),
        )?;
    }
    world.settle()?;
    let visited = kernel::LANDED.load(std::sync::atomic::Ordering::Relaxed);
    world.call(
        0,
        CallKind::Mutation,
        "spaces:create",
        &object(&[
            ("kind", Value::String("private".to_owned())),
            ("name", Value::String(format!("Team {rooms}"))),
        ]),
    )?;
    world.settle()?;
    let visited = kernel::LANDED.load(std::sync::atomic::Ordering::Relaxed) - visited;
    let fetched = storage::FILES.read()[2].fetched;
    let (usage, downed) = HEAP.measure(|| world.network(0, false));
    downed?;
    let fetched = storage::FILES.read()[2].fetched - fetched;
    Ok((usage.blocks, fetched, visited))
}

pub(in crate::scale) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale downed <notes pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/downed"),
        PathBuf::from,
    );
    let (small, large) = match (
        downed(pack, program, &dir, ROOMS),
        downed(pack, program, &dir, 10 * ROOMS),
    ) {
        (Ok(small), Ok(large)) => (small, large),
        (Err(error), _) | (_, Err(error)) => {
            eprintln!("downed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let name = "rooms: a link-down touches only the rows of the rooms it departs";
    let allocations = bench_trace::linear(
        "P7",
        name,
        "allocations a link-down",
        ROOMS,
        small.0,
        large.0,
    );
    let blocks = bench_trace::linear(
        "P7",
        name,
        "segment blocks a link-down fetches",
        ROOMS,
        small.1,
        large.1,
    );
    let visited = bench_trace::flat(
        "P7",
        "rooms: a space's landing visits only the rooms its rows name",
        "rooms one more space's landing visits",
        ROOMS,
        small.2,
        large.2,
    );
    if allocations && blocks && visited {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
