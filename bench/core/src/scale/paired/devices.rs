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

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CoreInput};

use super::{Driven, Peer, Socket, World, paginated, request, token};

const DEVICES: u64 = 5;
const SPACES: u32 = 41;

/// Each subscription kind's runs and documents read over the last of `devices` of Alice's devices
/// opening after her first.
fn opened(
    pack: &str,
    program: &str,
    dir: &Path,
    devices: u64,
) -> Result<BTreeMap<String, (u64, u64)>, String> {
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
    let dir = dir.join(format!("devices-{devices}"));
    let mut before = BTreeMap::new();
    for at in 0..=devices {
        if at == devices {
            before = counted(&mut world.socket)?;
        }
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
        world.settle()?;
    }
    Ok(counted(&mut world.socket)?
        .into_iter()
        .map(|(kind, (runs, read))| {
            let (was, had) = before.get(&kind).copied().unwrap_or_default();
            (kind, (runs - was, read - had))
        })
        .collect())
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
    if runs && read {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
