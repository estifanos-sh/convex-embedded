//! `borne <pack> <socket> [dir]`: the device's prediction of the root a run's push carries
//! (docs/spec/runtime/limits/transactions.yaml, Replay; docs/spec/sync/keys.yaml, Borne), over the
//! bench application's deployment in process as `paired.rs` plays it. Alice's device watches vaults
//! a run no device made inserted, which no device roots. Offline, it finds by halving the most index
//! ranges a run seating her once and twice spends that it accepts, each probe her first seat in a
//! vault of its own, whose push carries that vault's root, and in a vault whose root her device
//! already signed, which carries none: the first's most is the second's less `rootIndexRanges`,
//! once a vault however many of its memberships the run inserts, and online as offline; a seat a
//! nested call made that threw, caught, holds back nothing. Her first seal in a vault the
//! deployment inserted, by moving her memo there, waits for her sender record, and the write after
//! it settles (docs/spec/sync/keys.yaml, Ordered).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::ExitCode;

use bench_trace::gate;
use binding::{CallKind, CoreInput};
use value::{Limits, Value};

use super::{Driven, Peer, Socket, World, object, request};
use crate::scale::scratch;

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
        frames: BTreeMap::new(),
        opened: BTreeMap::new(),
        texts: BTreeMap::new(),
        late: None,
    };
    let mut alice = Peer::new("alice", 1, Driven::apart(pack, &dir.join("alice"))?);
    alice.boot()?;
    world.peers.push(alice);
    world.settle()?;
    Ok(world)
}

/// A probe's run: Alice seated so many times, or once by a nested call that throws, caught.
#[derive(Clone, Copy)]
enum Probe {
    Seat(f64),
    Caught,
}

impl Probe {
    /// The run's function and arguments in `vault`, spending `count` index ranges.
    fn call(self, vault: &str, count: u32) -> (&'static str, Value) {
        let vault = ("vault", Value::String(vault.to_owned()));
        let count = ("count", Value::Float64(f64::from(count)));
        match self {
            Self::Seat(seats) => (
                "vaults:seat",
                object(&[vault, ("seats", Value::Float64(seats)), count]),
            ),
            Self::Caught => ("vaults:caught", object(&[vault, count])),
        }
    }
}

/// Whether the device accepted the run, its push settled before the next, `Err` for any answer but
/// its typed limit refusal.
fn accepted(world: &mut World, (name, args): (&str, Value)) -> Result<bool, String> {
    match world.call(0, CallKind::Mutation, name, &args) {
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

/// The most index ranges `probe`'s run spends that the device accepts, each probe in the vault
/// `next` hands it.
fn most(
    world: &mut World,
    probe: Probe,
    next: &mut dyn FnMut() -> Result<String, String>,
) -> Result<u32, String> {
    let (mut low, mut high) = (
        0,
        u32::try_from(Limits::INDEX_RANGES).map_err(|_| "index ranges past u32")?,
    );
    if !accepted(world, probe.call(&next()?, low))? {
        return Err("the device refused a run spending no index range".to_owned());
    }
    while high - low > 1 {
        let mid = low + (high - low) / 2;
        if accepted(world, probe.call(&next()?, mid))? {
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

/// The offline mosts, a seat, two and a caught one each in fresh vaults, then in vaults whose root
/// is signed.
fn offline(pack: &str, program: &str, dir: &Path) -> Result<[u32; 6], String> {
    let mut world = opened(pack, program, &dir.join("offline"))?;
    let probes = Limits::INDEX_RANGES.ilog2() + 2;
    let fresh = vaults(&mut world, "borne-fresh", (3 * probes, 1))?;
    let signed = vaults(&mut world, "borne-signed", (2, 3 * probes + 1))?;
    world.network(0, false)?;
    let mut mosts = [0; 6];
    for (at, probe) in [Probe::Seat(1.0), Probe::Seat(2.0), Probe::Caught]
        .into_iter()
        .enumerate()
    {
        let mut vaults = fresh.iter().skip(at).step_by(3).cloned().collect();
        mosts[at] = most(&mut world, probe, &mut pool(std::mem::take(&mut vaults)))?;
    }
    for (at, probe, vault) in [
        (3, Probe::Seat(1.0), 0),
        (4, Probe::Seat(2.0), 1),
        (5, Probe::Caught, 0),
    ] {
        let vault = signed.get(vault).ok_or("no signed vault")?.clone();
        mosts[at] = most(&mut world, probe, &mut || Ok(vault.clone()))?;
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
        most(&mut world, Probe::Seat(1.0), &mut pool(fresh))?,
        most(&mut world, Probe::Seat(1.0), &mut || Ok(signed.clone()))?,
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

/// Whether the deployment held the vault's keyring, and her memo's answer or refusal.
type Sealed = (bool, Result<(), String>);

/// Her first seat in a vault the deployment inserted, made online or offline: whether the
/// deployment holds the vault's keyring once it lands, and her memo sealed to it, answered or
/// refused (docs/spec/sync/keys.yaml, Borne).
fn sealable(pack: &str, program: &str, dir: &Path, offline: bool) -> Result<Sealed, String> {
    let mut world = opened(pack, program, &dir.join(format!("sealable-{offline}")))?;
    let vault = vaults(&mut world, "borne-sealable", (1, 1))?
        .pop()
        .ok_or("no vault")?;
    if offline {
        world.network(0, false)?;
    }
    if !accepted(&mut world, Probe::Seat(1.0).call(&vault, 0))? {
        return Err("the device refused her first seat".to_owned());
    }
    if offline {
        world.network(0, true)?;
        world.settle()?;
    }
    let keyed = world
        .socket
        .rows("keyrings")?
        .iter()
        .any(|ring| ring["table"] == "vaults" && ring["row"].as_str() == Some(vault.as_str()));
    let memo = world
        .call(
            0,
            CallKind::Mutation,
            "vaults:memo",
            &object(&[
                ("vault", Value::String(vault)),
                ("n", Value::Float64(0.0)),
                ("text", Value::String("sealed".to_owned())),
            ]),
        )
        .map(drop);
    world.settle()?;
    world.socket.close();
    Ok((keyed, memo))
}

/// What [`moved`] came to: the move's answer, the pushes of hers the deployment failed and the
/// records it refused, and her next
/// memo's answer, none while it never settles.
struct Moved {
    answered: Result<Value, String>,
    refusals: Vec<String>,
    next: Result<Option<Value>, String>,
}

/// Online, her memo in a vault she made moved into a vault the deployment inserted, once her first
/// seat there landed, then her next memo in her own vault (docs/spec/sync/keys.yaml, Borne,
/// Ordered).
fn moved(pack: &str, program: &str, dir: &Path) -> Result<Moved, String> {
    let mut world = opened(pack, program, &dir.join("moved"))?;
    let pay = object(&[
        ("owner", Value::String("alice".to_owned())),
        ("salary", Value::Float64(1.0)),
    ]);
    let made = world.call(
        0,
        CallKind::Mutation,
        "vaults:create",
        &object(&[
            ("run", Value::String("borne-made".to_owned())),
            ("pay", pay),
        ]),
    )?;
    world.settle()?;
    let Value::Object(made) = made else {
        return Err("vaults:create answered no object".to_owned());
    };
    let own = made.get("vault").cloned().ok_or("no vault made")?;
    let memo = |n: f64| {
        object(&[
            ("vault", own.clone()),
            ("n", Value::Float64(n)),
            ("text", Value::String("sealed".to_owned())),
        ])
    };
    let id = world.call(0, CallKind::Mutation, "vaults:memo", &memo(0.0))?;
    world.settle()?;
    let inserted = vaults(&mut world, "borne-moved", (1, 7))?
        .pop()
        .ok_or("no vault")?;
    if !accepted(&mut world, Probe::Seat(1.0).call(&inserted, 0))? {
        return Err("the device refused her first seat".to_owned());
    }
    let before = (world.socket.failed.len(), world.socket.rejected()?.len());
    let answered = world.call(
        0,
        CallKind::Mutation,
        "vaults:memoPadded",
        &object(&[
            ("memo", id),
            ("vault", Value::String(inserted)),
            ("length", Value::Float64(0.0)),
        ]),
    );
    world.settle()?;
    let mut refusals: Vec<String> = world.socket.failed.iter().skip(before.0).cloned().collect();
    refusals.extend(
        world
            .socket
            .rejected()?
            .iter()
            .skip(before.1)
            .map(|refused| {
                format!(
                    "{} {} {}",
                    refused["path"], refused["code"], refused["reason"]
                )
            }),
    );
    let next = world.loaded(0, CallKind::Mutation, "vaults:memo", &memo(1.0));
    world.settle()?;
    world.socket.close();
    Ok(Moved {
        answered,
        refusals,
        next,
    })
}

/// The gates of [`moved`]: whether every one passed.
fn moved_gates(moved: &Moved) -> bool {
    let answered = matches!(&moved.answered, Ok(Value::String(text)) if text == "patched");
    let next = matches!(&moved.next, Ok(Some(_)));
    let checks = [
        (
            "her move into a vault the deployment inserted, once her first seat landed, is answered",
            answered,
            format!("{:?}", moved.answered),
        ),
        (
            "the deployment fails none of her pushes and refuses none of her records that move",
            moved.refusals.is_empty(),
            moved.refusals.join("; "),
        ),
        (
            "her next memo after that move settles answered",
            next,
            format!("{:?}", moved.next),
        ),
    ];
    let mut pass = true;
    for (name, ok, found) in checks {
        pass &= ok;
        println!(
            "{}",
            gate(
                "",
                name,
                "",
                (1, 1),
                (u64::from(ok), u64::from(ok)),
                "= 1",
                ok,
            )
        );
        if !ok {
            println!("  {found}");
        }
    }
    pass
}

/// [`sealable`] online, then offline.
fn sealed(pack: &str, program: &str, dir: &Path) -> Result<[Sealed; 2], String> {
    Ok([
        sealable(pack, program, dir, false)?,
        sealable(pack, program, dir, true)?,
    ])
}

/// The gates of [`sealable`]'s runs, online then offline: whether every one passed.
fn sealed_gates(sealed: &[Sealed; 2]) -> bool {
    let checks = sealed.iter().zip(["online", "offline"]).flat_map(|((keyed, memo), how)| {
        [
            (
                format!(
                    "the deployment holds the keyring of a vault it inserted once her first seat, made {how}, lands"
                ),
                *keyed,
                String::from(if *keyed { "held" } else { "none" }),
            ),
            (
                format!("her memo in that vault, seated {how}, is answered"),
                memo.is_ok(),
                memo.as_ref().err().cloned().unwrap_or_default(),
            ),
        ]
    });
    let mut pass = true;
    for (name, ok, found) in checks {
        pass &= ok;
        println!(
            "{}",
            gate(
                "",
                &name,
                "",
                (1, 1),
                (u64::from(ok), u64::from(ok)),
                "= 1",
                ok,
            )
        );
        if !ok {
            println!("  {found}");
        }
    }
    pass
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale borne <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = scratch(args.get(2), "borne");
    let measured = std::fs::create_dir_all(dir.parent().unwrap_or(&dir))
        .and_then(|()| std::fs::create_dir(&dir))
        .map_err(|error| format!("{}: {error}", dir.display()))
        .and_then(|()| {
            let measured = offline(pack, program, &dir)
                .and_then(|mosts| online(pack, program, &dir).map(|landed| (mosts, landed)))
                .and_then(|measured| sealed(pack, program, &dir).map(|sealed| (measured, sealed)))
                .and_then(|measured| moved(pack, program, &dir).map(|moved| (measured, moved)));
            std::fs::remove_dir_all(&dir).ok();
            measured
        });
    let (
        (
            (
                [
                    once,
                    twice,
                    caught,
                    signed_once,
                    signed_twice,
                    signed_caught,
                ],
                ([online, signed_online], refusals),
            ),
            sealed,
        ),
        moved,
    ) = match measured {
        Ok(measured) => measured,
        Err(error) => {
            eprintln!("borne: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "borne {}",
        serde_json::json!({
            "mosts": [once, twice, caught, signed_once, signed_twice, signed_caught],
            "online": [online, signed_online],
            "refusals": refusals,
        })
    );
    let root = Limits::ROOT_INDEX_RANGES as u64;
    let mut pass = true;
    for (name, signed, fresh, roots) in [
        (
            "her first seat in a vault, as for one root",
            signed_once,
            once,
            1,
        ),
        (
            "two of her first seats in a vault, as for one root",
            signed_twice,
            twice,
            1,
        ),
        (
            "her first seat in a vault online, as for one root",
            signed_online,
            online,
            1,
        ),
        (
            "a seat a caught nested call made, as for none",
            signed_caught,
            caught,
            0,
        ),
    ] {
        let counted = u64::from(signed.saturating_sub(fresh));
        let ok = u64::from(signed) == u64::from(fresh) + roots * root;
        pass &= ok;
        println!(
            "{}",
            gate(
                "",
                &format!("index ranges the device holds back for {name}"),
                "ranges",
                (1, 1),
                (counted, counted),
                &format!("= {}", roots * root),
                ok,
            )
        );
    }
    pass &= sealed_gates(&sealed);
    pass &= moved_gates(&moved);
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
