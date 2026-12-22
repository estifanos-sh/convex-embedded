//! `keyed <pack> <socket> [dir]`: a device's first key arriving over calls it never sent, over the
//! bench application's deployment in process as `paired.rs` plays it. A device whose keychain
//! refuses every read holds no device key, so its replica writes keyless; it calls offline, and the
//! app opens again offline with its keychain readable, then comes online: its replica rotates to the
//! keyed writer once the calls it owed as the key arrived are answered (docs/spec/sync/reclaim.yaml, Rotate;
//! docs/spec/fields/ids.yaml, Owner), so the deployment admits the keyless writer with the call and
//! refuses none of it.
//!
//! - `core first key`: the call lands once, under the keyless writer, and the keyed writer is
//!   admitted after it.
//! - `core first key gated`: the same, the call's answer late, and before it lands a call made as a
//!   provider whose sign-in the host never answers, so it waits through the row: the rotation waits
//!   only for the calls the keyless writer owed when the key arrived, never for the waiting one.
//! - `core first key later`: the same, the call's answer late, and before it lands a call made
//!   after the key arrived, then the app opens again before the first call's answer: the later call
//!   goes under the keyed writer only, so one keyless writer pushes a call and the deployment
//!   admits both (docs/spec/sync/reclaim.yaml, Keyed).
//! - `core first key fenced`: the same with no second open, the first call's answer released after
//!   the later call.
//! - `core first key copied`: as `later`, its store copied at the second open; once both calls
//!   land the copy is put back and opens online, pushing them again: each is applied once.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bench_trace::gate;
use binding::CallKind;
use value::Value;

use super::{Driven, Keychain, Peer, Socket, World, object};

const RUN: &str = "keyed";

/// What the device does between its key arriving and the first call's answer.
#[derive(Clone, Copy, PartialEq, Eq)]
enum After {
    Nothing,
    Gated,
    Later,
    Fenced,
    Copied,
}

/// The calls the deployment refused, the writers it admitted, the rows the call stands as and
/// whether the store writes under a keyed writer once the world is quiet, and the keyless writers
/// that pushed a call.
fn measured(pack: &str, program: &str, dir: &Path, after: After) -> Result<Measured, String> {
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
    alice.keychain = Keychain::Refused;
    alice.boot()?;
    world.peers.push(alice);
    world.settle()?;
    world.network(0, false)?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    let ran = peer
        .driven
        .call(CallKind::Mutation, "attachments:attach", &attach(0.0))?;
    if ran.is_none() {
        return Err("attachments:attach did not run offline".to_owned());
    }
    peer.keychain = Keychain::Read;
    world.restart_between(0, false, &|_| Ok(()))?;
    if after != After::Nothing {
        world.late = Some((0, "push", Vec::new()));
    }
    world.network(0, true)?;
    keyed(&mut world, after)?;
    let refused = world.socket.refused()?.len() as u64;
    let admitted = world
        .socket
        .pushes()?
        .iter()
        .filter_map(|push| push["tabled"]["written"]["admissions"].as_u64())
        .sum();
    let rows = world
        .socket
        .rows("attachments")?
        .iter()
        .filter(|row| row["run"] == RUN)
        .count() as u64;
    let pushed = world
        .socket
        .pushes()?
        .iter()
        .filter(|push| push["sent"].as_u64() > Some(0))
        .filter_map(|push| push["replica"].as_str().map(str::to_owned))
        .collect::<BTreeSet<_>>();
    let misminted = misminted(&mut world.socket, &pushed)?;
    let standing = world
        .peers
        .first()
        .ok_or("no device")?
        .driven
        .core
        .standing();
    let keyed = std::cell::RefCell::new(None);
    world.restart_between(0, true, &|path| {
        keyed.replace(writes_keyed(path, &standing)?);
        Ok(())
    })?;
    world.socket.close();
    let keyed = keyed.into_inner();
    let keyless = pushed
        .iter()
        .filter(|replica| !replica.contains('.'))
        .count() as u64;
    Ok(Measured {
        refused,
        admitted,
        rows,
        keyed: u64::from(keyed.is_some()),
        keyless,
        misminted,
    })
}

/// docs/spec/sync/reclaim.yaml, Keyed; docs/spec/fields/ids.yaml, Prefix: the rows not minted
/// under the writer their call ran under, the first call's under a keyless writer, every later
/// one's under a keyed writer the deployment filed under the first call's identity, the keyed
/// writers read off the replicas the pushes named.
fn misminted(socket: &mut Socket, pushed: &BTreeSet<String>) -> Result<u64, String> {
    let keyed: BTreeSet<String> = pushed
        .iter()
        .filter_map(|replica| {
            let (id, key) = replica.split_once('.')?;
            let key = <[u8; 32]>::try_from(value::Hex::decode(key)?).ok()?;
            Some(value::Hex::encode(
                &sequence::Writer::owner(id, Some(&key)).prefix(),
            ))
        })
        .collect();
    let filed: BTreeMap<String, serde_json::Value> = socket
        .rows("admissions")?
        .iter()
        .filter_map(|row| Some((row["prefix"].as_str()?.to_owned(), row["identity"].clone())))
        .collect();
    let minted: Vec<(f64, String)> = socket
        .rows("attachments")?
        .iter()
        .filter(|row| row["run"] == RUN)
        .filter_map(|row| {
            let lineage = row["embedded"]["lineage"].as_str()?;
            let prefix = lineage.split_once('|')?.1.get(..16)?.to_owned();
            Some((row["n"].as_f64()?, prefix))
        })
        .collect();
    let first = minted
        .iter()
        .find(|(n, _)| *n == 0.0)
        .and_then(|(_, prefix)| filed.get(prefix));
    Ok(minted
        .iter()
        .filter(|(n, prefix)| {
            if *n == 0.0 {
                keyed.contains(prefix)
            } else {
                !keyed.contains(prefix) || filed.get(prefix) != first
            }
        })
        .count() as u64)
}

/// What one row counts once the world is quiet.
struct Measured {
    refused: u64,
    admitted: u64,
    rows: u64,
    keyed: u64,
    keyless: u64,
    misminted: u64,
}

/// What `after` names, done once the device came online keyed with its first call's answer late.
fn keyed(world: &mut World, after: After) -> Result<(), String> {
    if matches!(after, After::Later | After::Fenced | After::Copied) {
        let peer = world.peers.first_mut().ok_or("no device")?;
        if peer
            .driven
            .call(CallKind::Mutation, "attachments:attach", &attach(1.0))?
            .is_none()
        {
            return Err("attachments:attach did not run".to_owned());
        }
        world.settle()?;
    }
    if matches!(after, After::Later | After::Copied) {
        world.restart_between(0, false, &|path| {
            if after == After::Copied {
                super::oracle::backup(path, false)?;
            }
            Ok(())
        })?;
        world.late = None;
        world.network(0, true)?;
    }
    if after == After::Copied {
        world.restart_between(0, true, &|path| super::oracle::backup(path, true))?;
    }
    if after == After::Fenced {
        let kept = world.late.take().map_or_else(Vec::new, |(_, _, kept)| kept);
        world
            .peers
            .first_mut()
            .ok_or("no device")?
            .withheld
            .extend(kept);
        world.settle()?;
    }
    if after == After::Gated {
        let kept = world.late.take().map_or_else(Vec::new, |(_, _, kept)| kept);
        world
            .peers
            .first_mut()
            .ok_or("no device")?
            .withheld
            .extend(kept);
        super::parked::gated(
            world,
            (0, super::parked::Tab::Unsigned),
            "attachments:attach",
            &attach(1.0),
        )?;
        world.settle()?;
    }
    Ok(())
}

/// docs/spec/sync/reclaim.yaml, Rotate: the replica the store at `path` writes under, where it is
/// keyed.
fn writes_keyed(path: &Path, standing: &str) -> Result<Option<String>, String> {
    let store = storage::EmbeddedStore::open(
        &path.to_string_lossy(),
        "",
        standing,
        super::super::device::entropy(),
        crate::KEY,
        super::super::device::now(1),
    )
    .map_err(|error| error.to_string())?;
    let own = store.replica().own().map_err(|error| error.to_string())?;
    store.close().map_err(|error| error.to_string())?;
    Ok(own.key.map(|_| value::Hex::encode(&own.id)))
}

fn attach(n: f64) -> Value {
    object(&[
        ("run", Value::String(RUN.to_owned())),
        ("n", Value::Float64(n)),
    ])
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale keyed <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness").join("keyed"),
        PathBuf::from,
    );
    let mut pass = true;
    for (item, after) in [
        ("core first key", After::Nothing),
        ("core first key gated", After::Gated),
        ("core first key later", After::Later),
        ("core first key fenced", After::Fenced),
        ("core first key copied", After::Copied),
    ] {
        let measured = measured(pack, program, &dir, after);
        std::fs::remove_dir_all(dir.join("alice")).ok();
        let Measured {
            refused,
            admitted,
            rows,
            keyed,
            keyless,
            misminted,
        } = match measured {
            Ok(measured) => measured,
            Err(error) => {
                eprintln!("{item}: {error}");
                return ExitCode::FAILURE;
            }
        };
        let mut gates = vec![
            ("calls the deployment refused", "calls", refused, 0),
            (
                "rows the calls stand as",
                "rows",
                rows,
                if matches!(after, After::Later | After::Fenced | After::Copied) {
                    2
                } else {
                    1
                },
            ),
            ("keyed writers the store writes under", "writers", keyed, 1),
            ("keyless writers that pushed a call", "writers", keyless, 1),
            (
                "rows minted other than under their call's writer and identity",
                "rows",
                misminted,
                0,
            ),
        ];
        if after == After::Nothing {
            gates.push((
                "writers the deployment admitted, the keyless one with its call, then the keyed one",
                "writers",
                admitted,
                2,
            ));
        }
        pass = gates
            .into_iter()
            .fold(pass, |pass, (name, unit, count, bound)| {
                let held = count == bound;
                println!(
                    "{}",
                    gate(
                        item,
                        name,
                        unit,
                        (1, 1),
                        (count, count),
                        &format!("= {bound}"),
                        held
                    )
                );
                pass && held
            });
    }
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
