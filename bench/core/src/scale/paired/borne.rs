//! `borne <pack> <socket> [dir]`: the device's prediction of the root a run's push carries
//! (docs/spec/runtime/limits/transactions.yaml, Replay; docs/spec/sync/keys.yaml, Borne), over the
//! bench application's deployment in process as `paired.rs` plays it. Alice's device watches vaults
//! a run no device made inserted, which no device roots. Offline, it finds by halving the most index
//! ranges a run seating her once and twice spends that it accepts, each probe her first seat in a
//! vault of its own, whose push carries that vault's root, and in a vault whose root her device
//! already signed, which carries none: the first's most is the second's less `rootIndexRanges`,
//! once a vault however many of its memberships the run inserts, and online as offline.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bench_trace::gate;
use binding::{CallKind, CoreInput};
use value::{Limits, Value};

use super::{Driven, Peer, Socket, World, object, request};

const ITEM: &str = "core borne roots";

fn opened(pack: &str, program: &str, dir: &Path) -> Result<World, String> {
    let mut world = World {
        socket: Socket::open(program)?,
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
    let mut alice = Peer::new("alice", 1, Driven::apart(pack, &dir.join("alice"))?);
    alice.boot()?;
    world.peers.push(alice);
    world.settle()?;
    Ok(world)
}

/// `vaults:seat`'s arguments.
fn seated(vault: &str, seats: f64, count: u32) -> Value {
    object(&[
        ("vault", Value::String(vault.to_owned())),
        ("seats", Value::Float64(seats)),
        ("count", Value::Float64(f64::from(count))),
    ])
}

/// Whether the device accepted the run, its push settled before the next, `Err` for any answer but
/// its typed limit refusal.
fn accepted(world: &mut World, args: &Value) -> Result<bool, String> {
    match world.call(0, CallKind::Mutation, "vaults:seat", args) {
        Ok(_) => world.settle().map(|()| true),
        Err(refused) if refused.contains("EMBEDDED_INADMISSIBLE Too many reads") => Ok(false),
        Err(other) => Err(other),
    }
}

/// `count` vaults no device roots, each watched by Alice's device from watch `first`, by deployment
/// id.
fn vaults(world: &mut World, run: &str, (count, first): (u32, u32)) -> Result<Vec<String>, String> {
    for at in 0..count {
        world.socket.write(
            "vaults:open",
            &serde_json::json!({ "run": format!("{run}{at}") }),
        )?;
    }
    world.settle()?;
    let ids: Vec<String> = world
        .socket
        .rows("vaults")?
        .iter()
        .filter(|row| {
            row["run"]
                .as_str()
                .is_some_and(|named| named.starts_with(run))
        })
        .filter_map(|row| row["_id"].as_str().map(str::to_owned))
        .collect();
    let peer = world.peers.first_mut().ok_or("no device")?;
    let provider = peer.provider;
    let mut inputs = Vec::new();
    for (at, vault) in (first..).zip(&ids) {
        inputs.push(CoreInput::Watch {
            watch: at,
            provider,
            request: request(
                CallKind::Query,
                "vaults:named",
                &object(&[("vault", Value::String(vault.clone()))]),
            ),
            hosted: true,
        });
    }
    peer.driven.drive(inputs)?;
    world.settle()?;
    Ok(ids)
}

/// The most index ranges a run seating Alice `seats` times spends that the device accepts, each
/// probe in the vault `next` hands it.
fn most(
    world: &mut World,
    seats: f64,
    next: &mut dyn FnMut() -> Result<String, String>,
) -> Result<u32, String> {
    let (mut low, mut high) = (
        0,
        u32::try_from(Limits::INDEX_RANGES).map_err(|_| "index ranges past u32")?,
    );
    if !accepted(world, &seated(&next()?, seats, low))? {
        return Err("the device refused a run spending no index range".to_owned());
    }
    while high - low > 1 {
        let mid = low + (high - low) / 2;
        if accepted(world, &seated(&next()?, seats, mid))? {
            low = mid;
        } else {
            high = mid;
        }
    }
    Ok(low)
}

/// A probe's vault: a fresh one each probe, or always the one whose root the device signed.
fn pool(vaults: Vec<String>) -> impl FnMut() -> Result<String, String> {
    let mut vaults = vaults.into_iter();
    move || {
        vaults
            .next()
            .ok_or_else(|| "the pool of vaults ran out".to_owned())
    }
}

/// The offline mosts, a seat and two each in fresh vaults, then in vaults whose root is signed.
fn offline(pack: &str, program: &str, dir: &Path) -> Result<[u32; 4], String> {
    let mut world = opened(pack, program, &dir.join("offline"))?;
    let probes = Limits::INDEX_RANGES.ilog2() + 2;
    let fresh = vaults(&mut world, "borne-fresh", (2 * probes, 1))?;
    let signed = vaults(&mut world, "borne-signed", (2, 2 * probes + 1))?;
    world.network(0, false)?;
    let (once, twice) = fresh.split_at(fresh.len() / 2);
    let mut mosts = [
        most(&mut world, 1.0, &mut pool(once.to_vec()))?,
        most(&mut world, 2.0, &mut pool(twice.to_vec()))?,
        0,
        0,
    ];
    for (at, seats) in [(2, 1.0), (3, 2.0)] {
        let vault = signed.get(at - 2).ok_or("no signed vault")?.clone();
        mosts[at] = most(&mut world, seats, &mut || Ok(vault.clone()))?;
    }
    world.socket.close();
    Ok(mosts)
}

/// Online, the mosts of her first seat in fresh vaults and in a vault whose root is signed, and
/// the deployment's refusals of the runs the device accepted while finding them.
fn online(pack: &str, program: &str, dir: &Path) -> Result<([u32; 2], Vec<String>), String> {
    let mut world = opened(pack, program, &dir.join("online"))?;
    let probes = Limits::INDEX_RANGES.ilog2() + 2;
    let mut fresh = vaults(&mut world, "borne-landing", (probes + 1, 1))?;
    let signed = fresh.pop().ok_or("no signed vault")?;
    let before = world.socket.pushes()?.len();
    let mosts = [
        most(&mut world, 1.0, &mut pool(fresh))?,
        most(&mut world, 1.0, &mut || Ok(signed.clone()))?,
    ];
    world.settle()?;
    let refusals = world
        .socket
        .pushes()?
        .iter()
        .skip(before)
        .filter_map(|push| push["refusals"].as_array())
        .flatten()
        .filter_map(|refusal| refusal.as_str().map(str::to_owned))
        .collect();
    world.socket.close();
    Ok((mosts, refusals))
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale borne <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness").join("borne"),
        PathBuf::from,
    );
    let measured = offline(pack, program, &dir)
        .and_then(|mosts| online(pack, program, &dir).map(|landed| (mosts, landed)));
    std::fs::remove_dir_all(&dir).ok();
    let ([once, twice, signed_once, signed_twice], ([online, signed_online], refusals)) =
        match measured {
            Ok(measured) => measured,
            Err(error) => {
                eprintln!("borne: {error}");
                return ExitCode::FAILURE;
            }
        };
    println!(
        "borne {}",
        serde_json::json!({
            "mosts": [once, twice, signed_once, signed_twice],
            "online": [online, signed_online],
            "refusals": refusals,
        })
    );
    let root = Limits::ROOT_INDEX_RANGES as u64;
    let mut pass = true;
    for (name, signed, fresh) in [
        ("her first seat in a vault", signed_once, once),
        ("two of her first seats in a vault", signed_twice, twice),
        ("her first seat in a vault online", signed_online, online),
    ] {
        let counted = u64::from(signed.saturating_sub(fresh));
        let ok = counted == root;
        pass &= ok;
        println!(
            "{}",
            gate(
                ITEM,
                &format!("index ranges the device holds back for {name}, as for one root"),
                "ranges",
                (1, 1),
                (counted, counted),
                &format!("= {root}"),
                ok,
            )
        );
    }
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
