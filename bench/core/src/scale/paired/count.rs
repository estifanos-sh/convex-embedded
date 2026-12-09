//! `peercount <pack> <socket> [dir]`: what one keystroke costs a device with its session open, on
//! the principal session's path and on a room's, interleaved in one world (designs 1210-peers, P0,
//! R1). One account, two devices: Alice's first device creates a vault, so its audience room seats
//! her account alone, and approves her second device, her sibling, into the account; both hold the
//! vault row and watch nothing else. A round is two keystrokes of the first device, online: a
//! `vaults:ledger` row (`ledgers`, no audience, framed on the principal session's channel 0) then
//! a `vaults:write` row of the same pay sealed to the vault (`secrets`, framed in the room's
//! stream), each settled whole before the next. Counted, a keystroke: the store keys written and
//! read across both devices' stores (the keystroke's commit, its push and answer at the writer,
//! and the sibling's placement), the bytes the writer's streams carried to the sibling, split by
//! channel, and back; the documents the deployment's `embedded:push` transactions wrote and the
//! pushes answered. At 10 and 100 rounds, each in a fresh world.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreInput};
use value::Value;

use super::{AUDIENCE, Driven, Peer, RUN, Socket, World, object, request, row};

/// The two keystrokes a round types: the principal session's, then the room's.
const PATHS: [(&str, &str); 2] = [("session", "vaults:ledger"), ("room", "vaults:write")];

/// What one keystroke cost.
#[derive(Clone, Copy, Default)]
struct Counted {
    writes: u64,
    reads: u64,
    /// Bytes to the sibling on channel 0 (the principal session) and on room streams.
    session: u64,
    room: u64,
    back: u64,
    documents: u64,
    pushes: u64,
}

/// Every keystroke of one path, and what they wrote by store keyspace and deployment table.
#[derive(Default)]
struct Typed {
    counted: Vec<Counted>,
    keyspaces: BTreeMap<String, u64>,
    tables: BTreeMap<String, u64>,
}

fn world(pack: &str, program: &str, dir: &Path) -> Result<(World, Value), String> {
    let mut world = World {
        socket: Socket::open(program)?,
        peers: Vec::new(),
        links: BTreeMap::new(),
        dialers: BTreeSet::new(),
        next: 1,
        dials: 0,
        dialed: BTreeMap::new(),
        transmitted: 0,
        keyed: (0, 0),
        sent: BTreeMap::new(),
        streams: BTreeMap::new(),
    };
    let mut first = Peer::new("alice", 1, Driven::apart(pack, &dir.join("alice"))?);
    first.boot()?;
    world.peers.push(first);
    world.settle()?;
    world.call(
        0,
        CallKind::Mutation,
        "vaults:create",
        &object(&[("run", Value::String(RUN.to_owned()))]),
    )?;
    let vault = world
        .socket
        .rows("vaults")?
        .first()
        .and_then(|row| row["_id"].as_str())
        .map(|id| Value::String(id.to_owned()))
        .ok_or("the deployment holds no vault")?;
    let mut second = Peer::new("alice", 2, Driven::apart(pack, &dir.join("alice-second"))?);
    second.boot()?;
    world.peers.push(second);
    world.settle()?;
    let asked = world.call(1, CallKind::Query, "_embedded/keys:state", &object(&[]))?;
    let text = asked
        .get("request")
        .and_then(Value::as_str)
        .ok_or("the second device shows no request")?
        .to_owned();
    world.call(
        0,
        CallKind::Mutation,
        "_embedded/keys:unlock",
        &object(&[("value", Value::String(text))]),
    )?;
    let args = object(&[("vault", vault.clone())]);
    for peer in &mut world.peers {
        let provider = peer.provider;
        peer.driven.drive(vec![CoreInput::Watch {
            watch: AUDIENCE,
            provider,
            request: request(CallKind::Query, "vaults:vault", &args),
            hosted: true,
        }])?;
    }
    world.settle()?;
    if !world.links.keys().any(|(near, _)| *near == 1) {
        return Err("the sibling never linked".to_owned());
    }
    Ok((world, vault))
}

fn keystroke(
    world: &mut World,
    vault: &Value,
    name: &str,
    n: u32,
    path: &mut Typed,
) -> Result<(), String> {
    let stream = |world: &World, from: usize, to: usize, session: bool| {
        world
            .streams
            .get(&(from, to, session))
            .copied()
            .unwrap_or(0)
    };
    let before = (
        stream(world, 0, 1, true),
        stream(world, 0, 1, false),
        stream(world, 1, 0, true) + stream(world, 1, 0, false),
    );
    let tables = world.socket.tables_written()?;
    world.socket.heard = Some(Vec::new());
    let args = row(vault, f64::from(n), "alice");
    let mut outcome = Ok(Value::Null);
    let touched = storage::operated(&mut || {
        outcome = world.call(0, CallKind::Mutation, name, &args);
        Ok(())
    })
    .map_err(|error| error.to_string())?;
    outcome?;
    let answered: Vec<serde_json::Value> = world
        .socket
        .heard
        .take()
        .unwrap_or_default()
        .iter()
        .filter_map(|text| serde_json::from_str::<serde_json::Value>(text).ok())
        .filter(|frame| {
            frame["type"] == "MutationResponse" && frame["result"]["answers"].is_array()
        })
        .collect();
    for (table, bytes) in world.socket.tables_written()? {
        let grew = bytes - tables.get(&table).copied().unwrap_or(0);
        if grew > 0 {
            *path.tables.entry(table).or_default() += grew;
        }
    }
    for (label, [_, writes, _]) in &touched {
        if *writes > 0 {
            *path.keyspaces.entry(label.clone()).or_default() += writes;
        }
    }
    path.counted.push(Counted {
        writes: touched.values().map(|[_, writes, _]| writes).sum(),
        reads: touched
            .values()
            .map(|[reads, _, scans]| reads + scans)
            .sum(),
        session: stream(world, 0, 1, true) - before.0,
        room: stream(world, 0, 1, false) - before.1,
        back: stream(world, 1, 0, true) + stream(world, 1, 0, false) - before.2,
        documents: answered
            .iter()
            .filter_map(|frame| frame["spent"]["written"].as_u64())
            .sum(),
        pushes: answered.len() as u64,
    });
    Ok(())
}

/// Tenths of the mean, the least and the most of `pick` over `counted`.
fn spread(counted: &[Counted], pick: Pick) -> (u64, u64, u64) {
    let values: Vec<u64> = counted.iter().map(pick).collect();
    let total: u64 = values.iter().sum();
    let mean = total * 10 / (values.len() as u64).max(1);
    (
        mean,
        values.iter().copied().min().unwrap_or(0),
        values.iter().copied().max().unwrap_or(0),
    )
}

fn listed(counts: &BTreeMap<String, u64>) -> String {
    counts
        .iter()
        .map(|(name, count)| format!("{name} {count}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn tenths(value: u64) -> String {
    format!("{}.{}", value / 10, value % 10)
}

/// One count of a keystroke.
type Pick = fn(&Counted) -> u64;

/// The counts each verdict compares, by name, each a keystroke's.
const COUNTS: [(&str, Pick); 7] = [
    ("store writes", |counted| counted.writes),
    ("store reads", |counted| counted.reads),
    ("bytes to sibling", |counted| counted.session + counted.room),
    ("bytes to sibling, channel 0", |counted| counted.session),
    ("bytes to sibling, room streams", |counted| counted.room),
    ("bytes back", |counted| counted.back),
    ("deployment documents written", |counted| counted.documents),
];

fn scale(pack: &str, program: &str, dir: &Path, rounds: u32) -> Result<[Typed; 2], String> {
    let (mut world, vault) = world(pack, program, &dir.join(format!("rounds-{rounds}")))?;
    let mut paths = [Typed::default(), Typed::default()];
    for n in 0..rounds {
        for ((_, name), path) in PATHS.iter().zip(&mut paths) {
            keystroke(&mut world, &vault, name, n, path)?;
        }
    }
    Ok(paths)
}

pub(in crate::scale) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale peercount <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || {
            std::env::temp_dir()
                .join("device-harness")
                .join("peercount")
        },
        std::path::PathBuf::from,
    );
    let mut means: BTreeMap<(u32, usize, &str), u64> = BTreeMap::new();
    for rounds in [10, 100] {
        let paths = match scale(pack, program, &dir, rounds) {
            Ok(paths) => paths,
            Err(error) => {
                eprintln!("peercount {rounds}: {error}");
                return ExitCode::FAILURE;
            }
        };
        for (at, ((label, name), path)) in PATHS.iter().zip(&paths).enumerate() {
            let pushes: u64 = path.counted.iter().map(|counted| counted.pushes).sum();
            let documents: u64 = path.counted.iter().map(|counted| counted.documents).sum();
            println!(
                "peercount {rounds} {label} ({name}): {} keystrokes, {pushes} pushes answered, {} documents a push",
                path.counted.len(),
                tenths(documents * 10 / pushes.max(1))
            );
            for (count, pick) in COUNTS {
                let (mean, least, most) = spread(&path.counted, pick);
                means.insert((rounds, at, count), mean);
                println!(
                    "peercount {rounds} {label} {count}: mean {} (least {least}, most {most})",
                    tenths(mean)
                );
            }
            println!(
                "peercount {rounds} {label} store writes by keyspace {}",
                listed(&path.keyspaces)
            );
            println!(
                "peercount {rounds} {label} deployment bytes by table {}",
                listed(&path.tables)
            );
        }
    }
    for rounds in [10, 100] {
        for (count, _) in COUNTS {
            let session = means.get(&(rounds, 0, count)).copied().unwrap_or(0);
            let room = means.get(&(rounds, 1, count)).copied().unwrap_or(0);
            let within = room * 10 <= session * 16;
            println!(
                "peercount {rounds} {count}: session {} room {} ({}within 1.6x)",
                tenths(session),
                tenths(room),
                if within { "" } else { "not " }
            );
        }
    }
    for (at, (label, _)) in PATHS.iter().enumerate() {
        for (count, _) in COUNTS {
            let small = means.get(&(10, at, count)).copied().unwrap_or(0);
            let large = means.get(&(100, at, count)).copied().unwrap_or(0);
            println!(
                "peercount {label} {count}: 10 -> 100 rounds {} -> {} ({})",
                tenths(small),
                tenths(large),
                if large <= small.max(1) * 2 {
                    "flat"
                } else {
                    "grows"
                }
            );
        }
    }
    ExitCode::SUCCESS
}
