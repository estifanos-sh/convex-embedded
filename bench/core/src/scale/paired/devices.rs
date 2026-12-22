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
//! Paged: a device joins past one Convex array of its principal's rows and lists itself; Tombstoned:
//! devices past one Convex array of pending tombstones write their rows at a moved home relay;
//! Late: as Sized, but its last rows' relays outgrow every earlier one, so no earlier read bounds
//! the next (Members).
//! Sized: a device joins past Convex's read and return bytes of rows under one array and lists
//! itself; each sync reads in pages within one array and Convex's read and return limits (Members). Exact: an open's directory reads are its
//! predecessors' rows and the one row each device's watch is told, none past them (Members; Cost).
//! Shared: Alice's second device holds the space list her first holds, which withholds nothing,
//! with no commit between that touches what it reads: Convex's query cache answers its open from
//! the first device's run (sync/pages.yaml, Caller, Unreturned; principles.Cost).
//! Succeeded: as Rehomed, but the row lands at the first relay and its success arrives late; the
//! device writes its row again at the moved relay (Listed).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bench_driver::scale::driver::{base64, unbase64};
use bench_trace::gate;
use binding::{CallKind, CoreInput};

use super::{Driven, Peer, Socket, World, paginated, request, token};

const DEVICES: u64 = 5;
const SPACES: u32 = 41;

pub(super) fn world(program: &str) -> Result<World, String> {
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
pub(super) fn join(world: &mut World, pack: &str, dir: &Path, at: u64) -> Result<(), String> {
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

/// The opens of Alice's second device that Convex's query cache answers from her first device's
/// run of the same space list (docs/spec/sync/pages.yaml, Caller, Unreturned).
fn shared(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let mut world = world(program)?;
    let dir = dir.join("shared");
    join(&mut world, pack, &dir, 0)?;
    let cached = |world: &mut World| -> Result<u64, String> {
        Ok(world.socket.pulls("open")?["cached"].as_u64().unwrap_or(0))
    };
    let before = cached(&mut world)?;
    join(&mut world, pack, &dir, 1)?;
    Ok(cached(&mut world)? > before)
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

/// Rows under Convex's array limit whose 2,100-byte relays pass its 16 MiB read and return limits.
const SIZED: u64 = 8_000;

/// The rows before the late ones whose 900,000-byte relays outgrow every earlier row, as many
/// as leave less of Convex's 16 MiB read limit than one late row reads and more than two earlier
/// ones read.
const LATE: u64 = 6_950;

/// A directory row's relay, by its place among the rows seeded.
type Relay<'a> = &'a dyn Fn(u64) -> Option<String>;

/// A relay URL of `bytes` bytes of host name.
fn relayed(bytes: usize) -> String {
    format!("https://{}.test/", "r".repeat(bytes))
}

/// One past Convex's array limit (convex-backend `value/src/array.rs`, `MAX_ARRAY_LEN`).
const PAST: u64 = 8_193;

/// A Convex JSON int64 as its eight little-endian bytes in base64.
fn integer(value: u64) -> serde_json::Value {
    serde_json::json!({ "$integer": base64(&value.to_le_bytes()) })
}

/// The highest change Alice's directory holds, and her principal, as her rows and tombstones
/// name them.
pub(super) fn reached(world: &mut World) -> Result<(String, u64), String> {
    let mut principal = None;
    let mut highest = 0;
    for table in ["directory", "directoryGone"] {
        for row in world.socket.rows(table)? {
            principal = principal.or_else(|| row["principal"].as_str().map(str::to_owned));
            let bytes = unbase64(row["changed"]["$integer"].as_str().unwrap_or_default());
            let changed = u64::from_le_bytes(bytes.try_into().unwrap_or_default());
            highest = highest.max(changed);
        }
    }
    Ok((
        principal.ok_or("no directory row names a principal")?,
        highest,
    ))
}

/// Seeds `count` of Alice's directory rows, the `at`th at the relay `relay(at)` names, or her
/// tombstones where `gone`, each past every change she holds, as one commit.
fn seeded(world: &mut World, gone: bool, count: u64, relay: Relay) -> Result<(), String> {
    let (principal, highest) = reached(world)?;
    let docs: Vec<serde_json::Value> = (1..=count)
        .map(|at| {
            let key = format!("{at:064x}");
            if gone {
                serde_json::json!({ "key": key, "principal": principal, "changed": integer(highest + at) })
            } else {
                let mut row = serde_json::json!({
                    "key": key,
                    "principal": principal,
                    "index": integer(1_000 + at),
                    "writer": "seeded",
                    "changed": integer(highest + at),
                });
                if let Some(relay) = relay(at) {
                    row["relay"] = relay.into();
                }
                row
            }
        })
        .collect();
    world
        .socket
        .insert(if gone { "directoryGone" } else { "directory" }, &docs)?;
    world.settle()
}

/// Whether a device of Alice's that joins past `count` of her rows, the `at`th at `relay(at)`,
/// lists itself, its first sync read in pages each within Convex's array, read and return limits
/// (docs/spec/sync/peers.yaml, Members).
fn paged(
    pack: &str,
    program: &str,
    dir: &Path,
    (named, count): (&str, u64),
    relay: Relay,
) -> Result<bool, String> {
    let mut world = world(program)?;
    let dir = dir.join(named);
    join(&mut world, pack, &dir, 0)?;
    seeded(&mut world, false, count, relay)?;
    join(&mut world, pack, &dir, 1)?;
    let listed = world
        .socket
        .rows("directory")?
        .iter()
        .filter(|row| row["writer"] != "seeded")
        .count();
    Ok(listed == 2)
}

/// Whether Alice's devices past [`PAST`] of her pending tombstones each write their row at the
/// home relay the deployment then moves to, every later answer read in pages each within one
/// Convex array (docs/spec/sync/peers.yaml, Members; docs/spec/sync/remote.yaml, Listed).
fn tombstoned(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    const MOVED: &str = "https://moved.oracle.test/";
    let mut world = world(program)?;
    let dir = dir.join("tombstoned");
    join(&mut world, pack, &dir, 0)?;
    join(&mut world, pack, &dir, 1)?;
    seeded(&mut world, true, PAST, &|_| None)?;
    world.socket.relay(MOVED)?;
    join(&mut world, pack, &dir, 2)?;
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

/// Prints each kind's runs and reads over an open and the open's gates: whether they pass.
fn opens(small: &BTreeMap<String, (u64, u64)>, large: &BTreeMap<String, (u64, u64)>) -> bool {
    for (devices, kinds) in [(DEVICES, small), (10 * DEVICES, large)] {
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
        total(small, |(runs, _)| *runs),
        total(large, |(runs, _)| *runs),
    );
    let read = bench_trace::linear(
        "P7",
        name,
        "documents read an open",
        DEVICES,
        total(small, |(_, read)| *read),
        total(large, |(_, read)| *read),
    );
    // docs/spec/sync/peers.yaml, Members: the open reads its `n` predecessors' rows, then each of
    // the `n + 1` devices' watches reads the one row it wrote, and their replacements read none.
    let exact = |devices: u64, kinds: &BTreeMap<String, (u64, u64)>| {
        let read = kinds.get("directory").map_or(0, |(_, read)| *read);
        (read, 2 * devices + 1)
    };
    let (small_read, small_want) = exact(DEVICES, small);
    let (large_read, large_want) = exact(10 * DEVICES, large);
    let reads = small_read == small_want && large_read == large_want;
    let exactly = gate(
        "P7",
        "devices: an open's directory reads are its predecessors' rows and the one row each watch is told",
        "directory documents read an open",
        (DEVICES, 10 * DEVICES),
        (small_read, large_read),
        &format!("= {small_want}, {large_want}"),
        reads,
    );
    println!("{exactly}");
    runs && read && reads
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
    let relayed_late = |at| Some(relayed(if at <= LATE { 2_080 } else { 900_000 }));
    let planted: Result<Vec<bool>, String> = [
        retired(pack, program, &dir),
        rehomed(pack, program, &dir, true),
        rehomed(pack, program, &dir, false),
        paged(pack, program, &dir, ("paged", PAST), &|_| None),
        tombstoned(pack, program, &dir),
        paged(pack, program, &dir, ("sized", SIZED), &|_| {
            Some(relayed(2_080))
        }),
        paged(pack, program, &dir, ("late", LATE + 3), &relayed_late),
        shared(pack, program, &dir),
    ]
    .into_iter()
    .collect();
    let planted = match planted {
        Ok(planted) => planted,
        Err(error) => {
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
    let opens = opens(&small, &large);
    let rows: [(&str, &str, &str); 8] = [
        (
            "P5",
            "devices: a retired device's tombstone takes a change past its row's, the newest",
            "tombstones past the row",
        ),
        (
            "P5",
            "devices: a row refused at the old home relay is written at the home relay an answer moved it to",
            "rows at the moved relay",
        ),
        (
            "P5",
            "devices: a row whose success lands after an answer moved its home relay is written there again",
            "rows at the moved relay",
        ),
        (
            "P1",
            "devices: a device joining past one Convex array of its principal's rows lists itself",
            "devices listed",
        ),
        (
            "P1",
            "devices: devices past one Convex array of tombstones write their rows at the moved home relay",
            "rows at the moved relay",
        ),
        (
            "P1",
            "devices: a device joining past Convex's read and return bytes of its principal's rows lists itself",
            "devices listed",
        ),
        (
            "P1",
            "devices: a device joining past rows whose late relays outgrow every earlier one lists itself",
            "devices listed",
        ),
        (
            "P7",
            "devices: two callers of one withhold-nothing page are one run",
            "opens Convex's cache answers",
        ),
    ];
    for ((item, name, unit), pass) in rows.into_iter().zip(planted.iter().copied()) {
        println!(
            "{}",
            gate(item, name, unit, (1, 1), (u64::from(pass), 1), "= 1", pass)
        );
    }
    if opens && planted.iter().all(|pass| *pass) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
