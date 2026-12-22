//! `devices <notes pack> <socket> [dir]`: what the deployment runs while one account's devices
//! open one after another, real kernel cores over the notes demo's pack and its deployment's
//! functions in process, as `spaced.rs` plays them. Alice's first device signs in and holds her
//! space list, then `n` more of her devices sign in one after another, each holding the list once
//! the one before it settled, as `bench/scale.ts`'s devices axis opens them.
//!
//! Gated: the runs of every device's subscriptions over the last device's open, and the documents
//! they read, every kind summed, grow at most linearly as her devices grow tenfold: the open tells
//! each other device of one new member, which costs that device what changed, not every member
//! again (sync/peers.yaml, Members; principles.Cost). Reported: each kind's runs and reads.
//!
//! Retired: `replicas:retire` deletes the newest device's row, the highest change her directory
//! held, and its tombstone takes a change past it, so a device that read through it reads the
//! tombstone (Members).
//! Rehomed: a device's first row is refused, its refusal arriving after an answer that names the
//! deployment's moved relay; the device writes its row at that relay (sync/remote.yaml, Listed).
//! Succeeded: as Rehomed, but the row lands at the first relay and its success arrives late; the
//! device writes its row again at the moved relay (Listed).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bench_trace::gate;
use binding::{CallKind, CoreInput};

use super::{Driven, Peer, Socket, World, paginated, request, token};

const DEVICES: u64 = 5;
const SPACES: u32 = 41;

fn world(program: &str) -> Result<World, String> {
    Ok(World {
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
    })
}

/// Alice's device `at` signs in and, once it settles, holds her space list.
fn join(world: &mut World, pack: &str, dir: &Path, at: u64) -> Result<(), String> {
    let session = u32::try_from(2 * at + 1).map_err(|error| error.to_string())?;
    let mut peer = Peer::new(
        "alice",
        session,
        Driven::apart(pack, &dir.join(format!("device-{at}")))?,
    );
    peer.token = token("alice");
    peer.boot()?;
    let provider = peer.provider;
    world.peers.push(peer);
    world.settle()?;
    let last = world.peers.last_mut().ok_or("no such device")?;
    last.driven.drive(vec![CoreInput::Watch {
        watch: SPACES,
        provider,
        request: request(CallKind::Query, "spaces:list", &paginated(&[])),
        hosted: true,
    }])?;
    world.settle()
}

/// Each subscription kind's runs and documents read over the last of `devices` of Alice's devices
/// opening after her first.
fn opened(
    pack: &str,
    program: &str,
    dir: &Path,
    devices: u64,
) -> Result<BTreeMap<String, (u64, u64)>, String> {
    let mut world = world(program)?;
    let dir = dir.join(format!("devices-{devices}"));
    let mut before = BTreeMap::new();
    for at in 0..=devices {
        if at == devices {
            before = counted(&mut world.socket)?;
        }
        join(&mut world, pack, &dir, at)?;
    }
    Ok(counted(&mut world.socket)?
        .into_iter()
        .map(|(kind, (runs, read))| {
            let (was, had) = before.get(&kind).copied().unwrap_or_default();
            (kind, (runs - was, read - had))
        })
        .collect())
}

/// Whether the tombstone `replicas:retire` leaves of Alice's newest device takes a change past
/// the one its row held, the highest of her directory, so every device past that change reads it
/// (docs/spec/sync/peers.yaml, Members).
fn retired(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let mut world = world(program)?;
    let dir = dir.join("retired");
    for at in 0..=DEVICES {
        join(&mut world, pack, &dir, at)?;
    }
    let newest = world
        .socket
        .pushes()?
        .iter()
        .rev()
        .find(|push| push["components"]["directory:write"].as_u64() > Some(0))
        .and_then(|push| push["replica"].as_str().map(str::to_owned))
        .ok_or("no directory row was written")?;
    let held: BTreeMap<String, serde_json::Value> = world
        .socket
        .rows("directory")?
        .into_iter()
        .filter_map(|row| Some((row["key"].as_str()?.to_owned(), row["changed"].clone())))
        .collect();
    world
        .socket
        .write("replicas:retire", &serde_json::json!({ "replica": newest }))?;
    world.settle()?;
    let gone = world.socket.rows("directoryGone")?;
    let [tombstone] = gone.as_slice() else {
        return Err(format!("{} tombstones", gone.len()));
    };
    let was = tombstone["key"].as_str().and_then(|key| held.get(key));
    Ok(was.is_some_and(|was| *was != tombstone["changed"]))
}

/// Whether Alice's device lists itself at the deployment's moved relay once the answer to its row
/// at the first one, a refusal where `refused` and else a success, arrives after an answer naming
/// the second (docs/spec/sync/remote.yaml, Listed).
fn rehomed(pack: &str, program: &str, dir: &Path, refused: bool) -> Result<bool, String> {
    const MOVED: &str = "https://moved.oracle.test/";
    let mut world = world(program)?;
    let dir = dir.join(if refused { "rehomed" } else { "succeeded" });
    join(&mut world, pack, &dir, 0)?;
    if refused {
        world.socket.fail(Some("directory"))?;
    }
    world.late = Some((1, "directory", Vec::new()));
    join(&mut world, pack, &dir, 1)?;
    world.socket.fail(None)?;
    world.socket.relay(MOVED)?;
    join(&mut world, pack, &dir, 2)?;
    let (_, _, kept) = world.late.take().ok_or("no late answers")?;
    world
        .peers
        .get_mut(1)
        .ok_or("no such device")?
        .driven
        .drive(kept)?;
    world.settle()?;
    let rows = world.socket.rows("directory")?;
    Ok(rows.len() == 3 && rows.iter().all(|row| row["relay"] == MOVED))
}

fn counted(socket: &mut Socket) -> Result<BTreeMap<String, (u64, u64)>, String> {
    let count = |counts: &serde_json::Value, key: &str| counts[key].as_u64().unwrap_or(0);
    Ok(socket
        .kinds()?
        .as_object()
        .into_iter()
        .flatten()
        .map(|(kind, counts)| (kind.clone(), (count(counts, "runs"), count(counts, "read"))))
        .collect())
}

pub(in crate::scale) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale devices <notes pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/devices"),
        PathBuf::from,
    );
    let planted = match (
        retired(pack, program, &dir),
        rehomed(pack, program, &dir, true),
        rehomed(pack, program, &dir, false),
    ) {
        (Ok(retired), Ok(rehomed), Ok(succeeded)) => (retired, rehomed, succeeded),
        (Err(error), _, _) | (_, Err(error), _) | (_, _, Err(error)) => {
            eprintln!("devices: {error}");
            return ExitCode::FAILURE;
        }
    };
    let (small, large) = match (
        opened(pack, program, &dir, DEVICES),
        opened(pack, program, &dir, 10 * DEVICES),
    ) {
        (Ok(small), Ok(large)) => (small, large),
        (Err(error), _) | (_, Err(error)) => {
            eprintln!("devices: {error}");
            return ExitCode::FAILURE;
        }
    };
    for (devices, kinds) in [(DEVICES, &small), (10 * DEVICES, &large)] {
        let each: Vec<String> = kinds
            .iter()
            .filter(|(_, (runs, _))| *runs > 0)
            .map(|(kind, (runs, read))| format!("{kind} {runs} runs {read} read"))
            .collect();
        println!("devices: the open after {devices}: {}", each.join(", "));
    }
    let name = "devices: an account's device opens at a cost linear in the devices it tells";
    let total = |kinds: &BTreeMap<String, (u64, u64)>, at: fn(&(u64, u64)) -> u64| {
        kinds.values().map(at).sum::<u64>()
    };
    let runs = bench_trace::linear(
        "P7",
        name,
        "subscription runs an open",
        DEVICES,
        total(&small, |(runs, _)| *runs),
        total(&large, |(runs, _)| *runs),
    );
    let read = bench_trace::linear(
        "P7",
        name,
        "documents read an open",
        DEVICES,
        total(&small, |(_, read)| *read),
        total(&large, |(_, read)| *read),
    );
    let retired = gate(
        "P5",
        "devices: a retired device's tombstone takes a change past its row's, the newest",
        "tombstones past the row",
        (1, 1),
        (u64::from(planted.0), 1),
        "= 1",
        planted.0,
    );
    let rehomed = gate(
        "P5",
        "devices: a row refused at the old home relay is written at the home relay an answer moved it to",
        "rows at the moved relay",
        (1, 1),
        (u64::from(planted.1), 1),
        "= 1",
        planted.1,
    );
    let succeeded = gate(
        "P5",
        "devices: a row whose success lands after an answer moved its home relay is written there again",
        "rows at the moved relay",
        (1, 1),
        (u64::from(planted.2), 1),
        "= 1",
        planted.2,
    );
    println!("{retired}\n{rehomed}\n{succeeded}");
    if runs && read && planted.0 && planted.1 && planted.2 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
