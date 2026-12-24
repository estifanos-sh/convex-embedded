//! `reseated <bench pack> <socket> [dir]`: a removal is owed once, for the membership it removes
//! (docs/spec/sync/keys.yaml, Removed, Generation), over the bench application's deployment in
//! process as `paired.rs` plays it. Alice creates a sealed vault and seats Bob, whose laptop his
//! phone approves. Alice removes Bob, then invites him again and his laptop seats him: the keyring
//! holds one Remove of Bob, and he stays seated. Beside it: removed a second time, he is removed
//! twice and the newest Key is wrapped to Alice alone; removed by Alice offline while his laptop
//! writes his member row again, he is removed once and the row seats him in no Key; his
//! membership moved by Alice offline to a vault he was removed from and deleted there, he sits in
//! neither; his membership moved by Alice between two vaults she holds, he sits in the one his row
//! names, the deployment taking the move or refusing it; removed, added or moved by Alice offline
//! and her store emptied before she returns, or once the write landed and its keyring entry did not,
//! as an upgrade empties it, the keyring follows his row as it does where her store is kept; and
//! removed while two of Alice's devices hold the vault, he is removed once.

use std::path::Path;
use std::process::ExitCode;

use bench_trace::gate;
use binding::CallKind;
use value::Value;

use super::ordered::{Vault, apart, booted, member, opened, watch};
use super::{Driven, Peer, URL, World, object};
use crate::scale::scratch;

const ITEM: &str = "core reseated removal";
const RUN: &str = "reseated";
/// What a row counted, its bound, and whether it held.
type Judged = (u64, String, bool);
/// Alice's watches of the members of the vault Bob's row leaves and of the one it is moved to.
const FROM: u32 = 71;
const TO: u32 = 72;
/// The function a keyring append calls.
const APPEND: &str = "_embedded/keyrings:append";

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

/// Alice holds the members of the vault Bob's row leaves and of the one it is moved to.
fn listed(world: &mut World, from: &Vault, to: &Vault) -> Result<(), String> {
    for (at, of) in [(FROM, from), (TO, to)] {
        let of = object(&[("vault", of.local.clone())]);
        watch(world, 0, at, "vaults:members", &of)?;
    }
    world.settle()
}

/// Bob sits in vault A and was removed from vault B; Alice, offline, moves his membership row
/// from A to B and deletes it there before the `Add` the move owes in B is appended: the rings of A
/// and of B, neither of which may seat him (docs/spec/sync/keys.yaml, Moved).
fn moved(pack: &str, program: &str, dir: &Path) -> Result<(Ring, Ring), String> {
    let (mut world, vault, bob) = seated(pack, program, dir)?;
    let other = opened(&mut world, 1, RUN)?;
    listed(&mut world, &vault, &other)?;
    removed(&mut world, 0, &other.local, &bob)?;
    let left = ring(&mut world, &other)?;
    if left.removals != 1 || left.members != 1 {
        return Err("Bob was not removed from the vault his row moves to".to_owned());
    }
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

/// Alice moves Bob's membership row from vault A to B, where he never sat, holding the members of
/// both, the deployment refusing the write of his row where `refused`: whether his row names B, and
/// the rings of A and of B (docs/spec/sync/keys.yaml, Moved, Owed).
fn rehomed(
    pack: &str,
    program: &str,
    dir: &Path,
    refused: bool,
) -> Result<(bool, Ring, Ring), String> {
    let (mut world, vault, bob) = seated(pack, program, dir)?;
    let other = opened(&mut world, 0, RUN)?;
    listed(&mut world, &vault, &other)?;
    let row = |world: &mut World| -> Result<serde_json::Value, String> {
        world
            .socket
            .rows("vaultMembers")?
            .into_iter()
            .find(|row| row["user"].as_str() == Some(bob.as_str()))
            .ok_or_else(|| "the deployment holds no membership of Bob's".to_owned())
    };
    if refused {
        let held = row(&mut world)?;
        let id = held["_id"].as_str().ok_or("a row with no id")?;
        world.socket.refuse("vaultMembers", id)?;
    }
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
    world.settle()?;
    let moved = row(&mut world)?["vault"].as_str() == other.hosted.as_str();
    Ok((moved, ring(&mut world, &vault)?, ring(&mut world, &other)?))
}

/// The membership write Alice's device makes offline ([`upgraded`]).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Unsent {
    /// Bob's row deleted.
    Removed,
    /// Bob's row inserted again once he was removed.
    Added,
    /// Bob's row moved to a vault he never sat in.
    Moved,
}

/// What becomes of Alice's store before she reaches the deployment again ([`upgraded`]).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Store {
    /// It is kept.
    Kept,
    /// It is emptied, the write still queued.
    Emptied,
    /// It is emptied once the deployment took the write and none of its keyring entries.
    Landed,
}

/// The rows seating `user` in the vault the deployment holds.
fn sits(world: &mut World, of: &Vault, user: &str) -> Result<usize, String> {
    let rows = world.socket.rows("vaultMembers")?;
    Ok(rows
        .iter()
        .filter(|row| {
            row["user"].as_str() == Some(user) && row["vault"].as_str() == of.hosted.as_str()
        })
        .count())
}

/// Alice makes `unsent` offline and relaunches, her store as `store` says, its outbox kept, then
/// returns and shows the vaults again: Bob's rows of the vault and of the other, and their rings
/// (docs/spec/sync/keys.yaml, Owed; docs/spec/principles.yaml, `NoLoss`).
fn upgraded(
    pack: &str,
    program: &str,
    dir: &Path,
    unsent: Unsent,
    store: Store,
) -> Result<[(usize, Ring); 2], String> {
    let (mut world, vault, bob) = seated(pack, program, dir)?;
    let other = opened(&mut world, 0, RUN)?;
    listed(&mut world, &vault, &other)?;
    if unsent == Unsent::Added {
        removed(&mut world, 0, &vault.local, &bob)?;
    }
    world.network(0, false)?;
    let (of, user) = (vault.local.clone(), Value::String(bob.clone()));
    let (name, args) = match unsent {
        Unsent::Removed => ("vaults:remove", object(&[("vault", of), ("user", user)])),
        Unsent::Added => (
            "vaults:sit",
            object(&[
                ("vault", of),
                ("user", user),
                ("sits", Value::Boolean(true)),
                ("run", Value::String(RUN.to_owned())),
            ]),
        ),
        Unsent::Moved => (
            "vaults:rehome",
            object(&[("from", of), ("to", other.local.clone()), ("user", user)]),
        ),
    };
    world.call(0, CallKind::Mutation, name, &args)?;
    if store == Store::Landed {
        world.socket.withhold(APPEND);
        world.network(0, true)?;
        world.network(0, false)?;
        if world.socket.unread() == 0 {
            return Err("the write left no keyring entry unread".to_owned());
        }
        let landed = match unsent {
            Unsent::Removed => [0, 0],
            Unsent::Added => [1, 0],
            Unsent::Moved => [0, 1],
        };
        let sits = [
            sits(&mut world, &vault, &bob)?,
            sits(&mut world, &other, &bob)?,
        ];
        if sits != landed {
            return Err(format!(
                "his rows {sits:?} of {landed:?} once the write landed"
            ));
        }
    }
    if store != Store::Kept {
        world.peer(0)?.driven.unlaid()?;
    }
    world.restart_between(0, false, &|_| Ok(()))?;
    listed(&mut world, &vault, &other)?;
    world.network(0, true)?;
    world.settle()?;
    let mut held = |of: &Vault| -> Result<(usize, Ring), String> {
        Ok((sits(&mut world, of, &bob)?, ring(&mut world, of)?))
    };
    Ok([held(&vault)?, held(&other)?])
}

/// The rows of a membership write queued as its device's store is emptied ([`upgraded`]).
fn upgrades(pack: &str, program: &str, dir: &Path, line: &mut dyn FnMut(&str, Judged)) {
    let of = |(rows, ring): &(usize, Ring)| (*rows, ring.members, ring.wrapped);
    for (what, unsent, expected) in [
        (
            "a member removed offline leaves the vault's keyring, the newest Key wrapped to those who stay",
            Unsent::Removed,
            [(0, 1, 1), (0, 1, 1)],
        ),
        (
            "a member removed and added again offline sits in the vault's keyring, the newest Key wrapped to him",
            Unsent::Added,
            [(1, 2, 2), (0, 1, 1)],
        ),
        (
            "a member moved offline to another vault leaves the keyring of the one and sits in the other's",
            Unsent::Moved,
            [(0, 1, 1), (1, 2, 2)],
        ),
    ] {
        for (when, store) in [
            ("once his remover's app relaunched", Store::Kept),
            (
                "though the store was emptied before the write was sent",
                Store::Emptied,
            ),
            (
                "though the store was emptied once the write landed and its keyring entry did not",
                Store::Landed,
            ),
        ] {
            let at = format!("upgraded-{}-{}", unsent as u8, store as u8);
            line(
                &format!("{what}, {when}"),
                apart(dir, &at, |dir| upgraded(pack, program, dir, unsent, store)).map_or_else(
                    |error| (0, error, false),
                    |rings| {
                        let held = [of(&rings[0]), of(&rings[1])];
                        (
                            rings[0].1.removals,
                            format!("his rows, members and wraps of each {held:?} of {expected:?}"),
                            held == expected,
                        )
                    },
                ),
            );
        }
    }
}

/// Alice's laptop, device 3, holds the vault too when her phone removes Bob.
fn devices(pack: &str, program: &str, dir: &Path) -> Result<Ring, String> {
    let (mut world, vault, bob) = seated(pack, program, dir)?;
    approved(&mut world, pack, dir, "alice", 4, 0)?;
    removed(&mut world, 0, &vault.local, &bob)?;
    ring(&mut world, &vault)
}

/// The rows of a membership moved between two vaults ([`moved`], [`rehomed`]).
fn moves(pack: &str, program: &str, dir: &Path, line: &mut dyn FnMut(&str, Judged)) {
    line(
        "a membership moved to a vault its member was removed from and deleted there seats him in neither",
        apart(dir, "moved", |dir| moved(pack, program, dir)).map_or_else(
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
    for (name, refused) in [
        (
            "a membership a member's device moves to another vault it holds is the deployment's: his row names the new vault, whose keyring seats him, and the old one's removes him",
            false,
        ),
        (
            "a move of a membership the deployment refuses leaves him in the keyring of the vault his row still names, and in no other's, no Key of which is wrapped to him",
            true,
        ),
    ] {
        let at = if refused { "unmoved" } else { "rehomed" };
        line(
            name,
            apart(dir, at, |dir| rehomed(pack, program, dir, refused)).map_or_else(
                |error| (0, error, false),
                |(moved, from, to)| {
                    let (stays, sits) = if refused { (2, 1) } else { (1, 2) };
                    (
                        from.removals,
                        format!(
                            "row moved {moved}; from: members {} of {stays}, newest Key wrapped {} of {stays}; to: members {} of {sits}, wrapped {} of {sits}",
                            from.members, from.wrapped, to.members, to.wrapped
                        ),
                        moved != refused
                            && (from.members, from.wrapped) == (stays, stays)
                            && (to.members, to.wrapped) == (sits, sits),
                    )
                },
            ),
        );
    }
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale reseated <bench pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = scratch(args.get(2), "reseated");
    let mut held = true;
    let mut line = |name: &str, (at, bound, pass): Judged| {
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
    moves(pack, program, &dir, &mut line);
    upgrades(pack, program, &dir, &mut line);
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
