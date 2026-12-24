//! `reseated <bench pack> <socket> [dir]`: a removal is owed once, for the membership it removes
//! (docs/spec/sync/keys.yaml, Removed, Generation), over the bench application's deployment in
//! process as `paired.rs` plays it. Alice creates a sealed vault and seats Bob, whose laptop his
//! phone approves. Alice removes Bob, then invites him again and his laptop seats him: the keyring
//! holds one Remove of Bob, and he stays seated. Beside it: removed a second time, he is removed
//! twice and the newest Key is wrapped to Alice alone; removed by Alice offline while his laptop
//! writes his member row again, he is removed once and the row seats him in no Key; his
//! membership moved by Alice offline to a vault he was removed from and deleted there, he sits in
//! neither; and removed while two of Alice's devices hold the vault, he is removed once.

use std::path::Path;
use std::process::ExitCode;

use bench_trace::gate;
use binding::CallKind;
use value::Value;

use super::ordered::{Vault, apart, booted, member, opened};
use super::{Driven, Peer, URL, World, object};
use crate::scale::scratch;

const ITEM: &str = "core reseated removal";
const RUN: &str = "reseated";

/// The vault's keyring as the deployment holds it.
struct Ring {
    removals: u64,
    members: u64,
    generations: u64,
    /// The wraps of its newest Key.
    wrapped: u64,
}

fn ring(world: &mut World, vault: &Vault) -> Result<Ring, String> {
    let rings: Vec<serde_json::Value> = world
        .socket
        .rows("keyrings")?
        .into_iter()
        .filter(|ring| {
            ring["table"] == "vaults"
                && (ring["row"].as_str() == vault.local.as_str()
                    || ring["row"].as_str() == vault.hosted.as_str())
        })
        .collect();
    let [ring] = rings.as_slice() else {
        return Err(format!("the vault has {} keyrings, not one", rings.len()));
    };
    let count = |field: &str| {
        ring[field]
            .as_u64()
            .ok_or_else(|| format!("the vault's keyring counts no {field}"))
    };
    let wrapped = world
        .socket
        .rows("wraps")?
        .into_iter()
        .filter(|wrap| wrap["keyring"] == ring["_id"] && wrap["key"] == ring["status"]["key"])
        .count();
    Ok(Ring {
        removals: count("removals")?,
        members: count("members")?,
        generations: count("generations")?,
        wrapped: u64::try_from(wrapped).map_err(|error| error.to_string())?,
    })
}

pub(super) fn approved(
    world: &mut World,
    pack: &str,
    dir: &Path,
    user: &'static str,
    session: u32,
    by: usize,
) -> Result<(), String> {
    let mut device = Peer::new(
        user,
        session,
        Driven::apart(pack, &dir.join(format!("{user}-{session}")))?,
    );
    device.boot()?;
    world.peers.push(device);
    world.settle()?;
    let at = world.peers.len() - 1;
    unlocked(world, at, by)?;
    world.settle()
}

/// The device at `by` approves the one at `at` of its account (docs/spec/sync/keys.yaml, Unlocked).
pub(super) fn unlocked(world: &mut World, at: usize, by: usize) -> Result<(), String> {
    let state = world.call(at, CallKind::Query, "_embedded/keys:state", &object(&[]))?;
    let request = state
        .get("request")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("device {at} asks no approval"))?;
    let value = object(&[("value", Value::String(request.to_owned()))]);
    world
        .call(by, CallKind::Mutation, "_embedded/keys:unlock", &value)
        .map(drop)
}

fn removed(world: &mut World, at: usize, vault: &Value, user: &str) -> Result<(), String> {
    world.call(
        at,
        CallKind::Mutation,
        "vaults:remove",
        &object(&[
            ("vault", vault.clone()),
            ("user", Value::String(user.to_owned())),
        ]),
    )?;
    world.settle()
}

fn invite(world: &mut World, vault: &Value, at: usize) -> Result<(), String> {
    world.call(
        0,
        CallKind::Mutation,
        "_embedded/keys:invite",
        &object(&[
            ("audience", vault.clone()),
            ("url", Value::String(URL.to_owned())),
        ]),
    )?;
    let link = world
        .peers
        .first()
        .and_then(|alice| alice.shares.last())
        .and_then(|link| link.split_once('#'))
        .map(|(_, link)| link.to_owned())
        .ok_or("no invite link")?;
    world.call(
        at,
        CallKind::Mutation,
        "_embedded/keys:unlock",
        &object(&[("value", Value::String(link))]),
    )?;
    world.settle()?;
    world.call(
        at,
        CallKind::Mutation,
        "vaults:seat",
        &object(&[
            ("vault", vault.clone()),
            ("seats", Value::Float64(1.0)),
            ("count", Value::Float64(0.0)),
        ]),
    )?;
    world.settle()
}

/// Alice's vault with Bob seated from his phone and his laptop, device 2.
fn seated(pack: &str, program: &str, dir: &Path) -> Result<(World, Vault, String), String> {
    let mut world = booted(pack, program, dir, &["bob"])?;
    let vault = opened(&mut world, 1, RUN)?;
    let bob = member(&mut world, &vault.local, "bob")?;
    approved(&mut world, pack, dir, "bob", 3, 1)?;
    Ok((world, vault, bob))
}

/// Alice removes Bob and his laptop seats him again.
fn reseated(pack: &str, program: &str, dir: &Path) -> Result<Ring, String> {
    let (mut world, vault, bob) = seated(pack, program, dir)?;
    removed(&mut world, 0, &vault.local, &bob)?;
    invite(&mut world, &vault.local, 2)?;
    ring(&mut world, &vault)
}

/// Alice removes Bob, seats him again, and removes him a second time: the second Remove and Key,
/// and the newest Key wrapped to Alice alone. Returns the ring once he is seated again and at the
/// end.
fn twice(pack: &str, program: &str, dir: &Path) -> Result<(Ring, Ring), String> {
    let (mut world, vault, bob) = seated(pack, program, dir)?;
    removed(&mut world, 0, &vault.local, &bob)?;
    invite(&mut world, &vault.local, 2)?;
    let again = ring(&mut world, &vault)?;
    let bob = member(&mut world, &vault.local, "bob")?;
    removed(&mut world, 0, &vault.local, &bob)?;
    Ok((again, ring(&mut world, &vault)?))
}

/// Alice removes Bob offline while his laptop writes his member row again online, before her
/// Remove lands: the ring, the deployment holding the member row of Bob he wrote, which no
/// `Invited` backs (docs/spec/sync/keys.yaml, Admitted, Invited).
fn offline(pack: &str, program: &str, dir: &Path) -> Result<Ring, String> {
    let (mut world, vault, bob) = seated(pack, program, dir)?;
    world.network(0, false)?;
    world.call(
        0,
        CallKind::Mutation,
        "vaults:remove",
        &object(&[("vault", vault.local.clone()), ("user", Value::String(bob))]),
    )?;
    world.call(
        2,
        CallKind::Mutation,
        "vaults:seat",
        &object(&[
            ("vault", vault.local.clone()),
            ("seats", Value::Float64(1.0)),
            ("count", Value::Float64(0.0)),
        ]),
    )?;
    world.settle()?;
    world.network(0, true)?;
    world.settle()?;
    member(&mut world, &vault.local, "bob")?;
    ring(&mut world, &vault)
}

/// Bob sits in vault A and was removed from vault B; Alice, offline, moves his membership row
/// from A to B and deletes it there before the `Add` the move owes in B is appended: the rings of A
/// and of B, neither of which may seat him (docs/spec/sync/keys.yaml, Moved).
fn moved(pack: &str, program: &str, dir: &Path) -> Result<(Ring, Ring), String> {
    let (mut world, vault, bob) = seated(pack, program, dir)?;
    let other = opened(&mut world, 1, RUN)?;
    removed(&mut world, 0, &other.local, &bob)?;
    world.network(0, false)?;
    world.call(
        0,
        CallKind::Mutation,
        "vaults:rehome",
        &object(&[
            ("from", vault.local.clone()),
            ("to", other.local.clone()),
            ("user", Value::String(bob.clone())),
        ]),
    )?;
    world.call(
        0,
        CallKind::Mutation,
        "vaults:remove",
        &object(&[("vault", other.local.clone()), ("user", Value::String(bob))]),
    )?;
    world.network(0, true)?;
    world.settle()?;
    Ok((ring(&mut world, &vault)?, ring(&mut world, &other)?))
}

/// Alice's laptop, device 3, holds the vault too when her phone removes Bob.
fn devices(pack: &str, program: &str, dir: &Path) -> Result<Ring, String> {
    let (mut world, vault, bob) = seated(pack, program, dir)?;
    approved(&mut world, pack, dir, "alice", 4, 0)?;
    removed(&mut world, 0, &vault.local, &bob)?;
    ring(&mut world, &vault)
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale reseated <bench pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = scratch(args.get(2), "reseated");
    let mut held = true;
    let mut line = |name: &str, (at, bound, pass): (u64, String, bool)| {
        held &= pass;
        println!(
            "{}",
            gate(ITEM, name, "removes", (1, 1), (at, at), &bound, pass)
        );
    };
    line(
        "a member removed and seated again is removed once and stays seated",
        apart(&dir, "reseated", |dir| reseated(pack, program, dir)).map_or_else(
            |error| (0, error, false),
            |r| {
                (
                    r.removals,
                    format!("= 1, members {} of 2", r.members),
                    r.removals == 1 && r.members == 2,
                )
            },
        ),
    );
    line(
        "a member removed, seated again and removed again is removed twice and wrapped no newest Key",
        apart(&dir, "twice", |dir| twice(pack, program, dir)).map_or_else(
            |error| (0, error, false),
            |(again, r)| {
                (
                    r.removals,
                    format!(
                        "= 2, members {} of 1, newest Key wrapped {} of 1, generations {} past {}",
                        r.members, r.wrapped, r.generations, again.generations
                    ),
                    r.removals == 2
                        && r.members == 1
                        && r.wrapped == 1
                        && r.generations > again.generations,
                )
            },
        ),
    );
    line(
        "a member removed offline while he writes himself a member row again is removed once, his row seating him in no Key",
        apart(&dir, "offline", |dir| offline(pack, program, dir)).map_or_else(
            |error| (0, error, false),
            |r| {
                (
                    r.removals,
                    format!(
                        "member row held, removals {}, members {}, newest Key wrapped {}",
                        r.removals, r.members, r.wrapped
                    ),
                    r.removals == 1 && r.members == 1 && r.wrapped == 1,
                )
            },
        ),
    );
    line(
        "a membership moved to a vault its member was removed from and deleted there seats him in neither",
        apart(&dir, "moved", |dir| moved(pack, program, dir)).map_or_else(
            |error| (0, error, false),
            |(from, to)| {
                (
                    from.removals,
                    format!(
                        "from: removals {}, members {} of 1; to: removals {}, members {} of 1",
                        from.removals, from.members, to.removals, to.members
                    ),
                    from.members == 1 && to.members == 1,
                )
            },
        ),
    );
    line(
        "a member removed while two devices of the remover hold the vault is removed once",
        apart(&dir, "devices", |dir| devices(pack, program, dir)).map_or_else(
            |error| (0, error, false),
            |r| {
                (
                    r.removals,
                    format!("= 1, members {} of 1", r.members),
                    r.removals == 1 && r.members == 1,
                )
            },
        ),
    );
    if held {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
