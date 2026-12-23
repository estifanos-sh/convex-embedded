//! `stale <bench pack> <socket> [dir]`: what a device whose kept keyring predates a removal sends
//! the removed member over a room link once it opens warm (docs/spec/sync/sealer.yaml, Needed;
//! docs/spec/sync/peers.yaml, Room), over the bench application's deployment in process as
//! `paired.rs` plays it. Alice's phone creates a sealed vault and seats Bob; her laptop, which her
//! phone approves, writes a memo in it, so the three share its room. The laptop and Bob's device
//! leave for the background; while they are away the phone removes Bob. The laptop then opens
//! again, warm, and writes twice: the room frames and links it gives Bob are counted, against a
//! control whose laptop stayed present for the removal. Online it frames Bob nothing; out of the
//! deployment's reach, a socket that misses its answers included, it frames him what it writes on
//! its kept log until reach returns and the read answers, and nothing where a peer carries the
//! `Remove` (docs/spec/sync/sealer.yaml, Needed).

use std::path::Path;
use std::process::ExitCode;

use bench_trace::gate;
use binding::{CallKind, CoreInput};
use value::Value;

use super::ordered::{booted, member, opened};
use super::{Driven, Peer, World, object, request};
use crate::scale::scratch;

const ITEM: &str = "core stale room";
const RUN: &str = "stale";
const LEARNT: &str = "a device that read or was handed a removal frames the removed member nothing";
// docs/spec/sync/sealer.yaml, Needed: out of reach it seals against the kept log.
const LIMIT: &str = "a device out of the deployment's reach that never learnt of a removal frames the removed member its writes";
const LANDS: &str = "every write made after a removal the device missed lands";
const HANDED: &str = "every write made out of reach after a removal a link handed the device lands";
// docs/spec/sync/peers.yaml, Room: a link carries a wrap only between devices of one account.
const OWN: &str = "a link hands an audience's newest wrap to a device of its own account alone";

/// What the laptop gave Bob, counted from the removal.
struct Seen {
    /// Room frames through its two writes after it opened again.
    before: u64,
    /// Links between it and Bob opened since the removal, by who dialed: the laptop, Bob.
    links: (u64, u64),
    /// Stream bytes it sent Bob over them, through its two writes.
    spoken: u64,
    /// Room frames once in reach again and read, with a third write after it, out of reach
    /// before ([`Away::Missed`], [`Away::Unreached`]).
    after: u64,
    /// The effects of its two writes after the removal its own reads show at the end, in reach:
    /// the vault's marks 7 and the memo numbered 1.
    landed: u64,
    /// How each of its two writes after the removal answered, where one failed.
    failed: String,
    /// Audience wraps the phone's links carried the laptop, and every device's carried Bob, and
    /// the tips marked wrapless every device's links carried Bob.
    wraps: (u64, u64, u64),
}

fn frames(world: &World) -> u64 {
    world.frames.get(&(2, 1)).copied().unwrap_or_default()
}

#[expect(
    clippy::too_many_lines,
    reason = "one scenario: the room, the removal, the reopen and its writes"
)]
fn stale(pack: &str, program: &str, dir: &Path, away: Away) -> Result<Seen, String> {
    let mut world = booted(pack, program, dir, &["bob"])?;
    let vault = opened(&mut world, 1, RUN)?;
    let bob = member(&mut world, &vault.local, "bob")?;
    let mut laptop = Peer::new("alice", 3, Driven::apart(pack, &dir.join("alice-laptop"))?);
    laptop.boot()?;
    world.peers.push(laptop);
    world.settle()?;
    let state = world.call(2, CallKind::Query, "_embedded/keys:state", &object(&[]))?;
    let approval = state
        .get("request")
        .and_then(Value::as_str)
        .ok_or("alice's laptop asks no approval")?;
    world.call(
        0,
        CallKind::Mutation,
        "_embedded/keys:unlock",
        &object(&[("value", Value::String(approval.to_owned()))]),
    )?;
    world.settle()?;
    let memo = |n: f64, text: &str| {
        object(&[
            ("vault", vault.hosted.clone()),
            ("n", Value::Float64(n)),
            ("text", Value::String(text.to_owned())),
        ])
    };
    let peer = world.peers.get_mut(2).ok_or("no laptop")?;
    let provider = peer.provider;
    let watches = ["vaults:named", "vaults:members"]
        .into_iter()
        .zip(1..)
        .map(|(name, watch)| CoreInput::Watch {
            watch,
            provider,
            request: request(
                CallKind::Query,
                name,
                &object(&[("vault", vault.hosted.clone())]),
            ),
            hosted: true,
        })
        .collect();
    peer.driven.drive(watches)?;
    world.settle()?;
    world.call(2, CallKind::Mutation, "vaults:memo", &memo(0.0, "before"))?;
    world.settle()?;
    if frames(&world) == 0 {
        return Err("the laptop's first memo framed Bob nothing".to_owned());
    }
    if away != Away::Present {
        world.background(2)?;
        world.background(1)?;
    }
    world.call(
        0,
        CallKind::Mutation,
        "vaults:remove",
        &object(&[("vault", vault.local.clone()), ("user", Value::String(bob))]),
    )?;
    world.settle()?;
    let removed = frames(&world);
    let dialed = |world: &World| {
        (
            world.opened.get(&(2, 1)).copied().unwrap_or_default(),
            world.opened.get(&(1, 2)).copied().unwrap_or_default(),
        )
    };
    let linked = dialed(&world);
    let bytes = |world: &World| world.sent.get(&(2, 1)).copied().unwrap_or_default();
    let spoken = bytes(&world);
    if away != Away::Present {
        if away == Away::Carried {
            world.refuse(0, true)?;
        } else {
            world.background(0)?;
        }
        let relaunch = &mut |mut driven: Driven| {
            driven.relaunch_between(true, &|_| Ok(()))?;
            Ok(driven)
        };
        world.relaunched(1, false, relaunch)?;
        world.refuse(1, true)?;
        let online = matches!(away, Away::Missed | Away::Online);
        world.relaunched(2, online, relaunch)?;
        if !online {
            world.refuse(2, true)?;
        }
    }
    if away == Away::Missed {
        world.late = Some((2, "query", Vec::new()));
    }
    let heavy = object(&[
        ("reads", Value::Array(Vec::new())),
        ("after", Value::Array(Vec::new())),
        ("vault", vault.hosted.clone()),
        ("field", Value::String("marks".to_owned())),
        ("n", Value::Float64(7.0)),
    ]);
    let mut failed = Vec::new();
    for (name, args) in [("vaults:heavy", heavy), ("vaults:memo", memo(1.0, "after"))] {
        // Its answers held back, the laptop's world never quiets: what it sent is counted.
        if let Err(error) = world.loaded(2, CallKind::Mutation, name, &args)
            && away != Away::Missed
        {
            failed.push(format!(", {name} {error}"));
        }
    }
    let before = frames(&world) - removed;
    let links = dialed(&world);
    let links = (links.0 - linked.0, links.1 - linked.1);
    let spoken = bytes(&world) - spoken;
    if let Some((_, _, kept)) = world.late.take() {
        world.peer_mut(2)?.withheld.extend(kept);
    }
    world.settle()?;
    if away != Away::Present && away != Away::Online {
        world.refuse(2, false)?;
        world.network(2, true)?;
        world.call(2, CallKind::Mutation, "vaults:memo", &memo(2.0, "back"))?;
        world.settle()?;
    }
    let after = frames(&world) - removed - before;
    let one = |value: Option<&Value>| matches!(value, Some(Value::Float64(n)) if n.to_bits() == 1f64.to_bits());
    let memos = world.call(
        2,
        CallKind::Query,
        "vaults:memos",
        &object(&[("vault", vault.hosted.clone())]),
    )?;
    let memo = memos
        .as_array()
        .is_some_and(|memos| memos.iter().any(|memo| one(memo.get("n"))));
    let named = world.call(
        2,
        CallKind::Query,
        "vaults:named",
        &object(&[("vault", vault.hosted.clone())]),
    )?;
    let marks = named
        .get("marks")
        .and_then(Value::as_array)
        .is_some_and(|marks| {
            marks.iter().any(|mark| {
                mark.get("sub")
                    .and_then(Value::as_array)
                    .is_some_and(|sub| {
                        sub.iter().any(
                            |n| matches!(n, Value::Float64(n) if n.to_bits() == 7f64.to_bits()),
                        )
                    })
            })
        });
    let wrapped =
        |from: usize, to: usize| world.wrapped.get(&(from, to)).copied().unwrap_or_default();
    let wraps = (
        wrapped(0, 2).0,
        (0..world.peers.len()).map(|from| wrapped(from, 1).0).sum(),
        (0..world.peers.len()).map(|from| wrapped(from, 1).1).sum(),
    );
    Ok(Seen {
        wraps,
        before,
        links,
        after,
        spoken,
        landed: u64::from(memo) + u64::from(marks),
        failed: failed.concat(),
    })
}

/// Where Alice's laptop was while her phone removed Bob, and how it opened again.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Away {
    /// Present, and online.
    Present,
    /// Away, as was Bob's device, then opened online beside Bob's out of the deployment's reach,
    /// Alice's phone gone, its writes made in the turn it opens.
    Online,
    /// [`Self::Online`], its socket answering nothing after its reads are asked until its writes
    /// are done, so it redials as a bad connection does and is out of reach between dials
    /// (docs/spec/sync/driver.yaml, Reach).
    Missed,
    /// [`Self::Online`], the laptop out of the deployment's reach until its writes are done.
    Unreached,
    /// [`Self::Unreached`], Alice's phone, which made the removal, staying open beside the laptop
    /// out of the deployment's reach, so a peer link can carry the `Remove`
    /// (docs/spec/sync/peers.yaml, Keyrings).
    Carried,
}

#[expect(clippy::too_many_lines, reason = "one row per case and check")]
pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale stale <bench pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = scratch(args.get(2), "stale");
    let mut held = true;
    let mut row = |name: &str, unit: &str, at: u64, wanted: u64, seen: &str| {
        held &= at == wanted;
        println!(
            "{}",
            gate(
                ITEM,
                name,
                unit,
                (1, 1),
                (at, at),
                &format!("= {wanted}{seen}"),
                at == wanted
            )
        );
    };
    for (away, unit) in [
        (Away::Present, "present"),
        (Away::Online, "away, opened online"),
        (
            Away::Missed,
            "away, opened online over a socket that misses its answers",
        ),
        (
            Away::Unreached,
            "away, opened out of the deployment's reach",
        ),
        (
            Away::Carried,
            "away, opened out of the deployment's reach beside the phone that removed him",
        ),
    ] {
        let seen = match stale(pack, program, &dir.join(format!("{}", away as u8)), away) {
            Ok(seen) => seen,
            Err(error) => {
                row(LEARNT, unit, u64::MAX, 0, &format!(", {error}"));
                continue;
            }
        };
        let detail = format!(
            ", links opened by the laptop {} and by Bob {}, stream bytes to Bob {}{}",
            seen.links.0, seen.links.1, seen.spoken, seen.failed
        );
        let detail = detail.as_str();
        let unit = |what: &str| format!("{what}, laptop {unit}");
        let limit = match away {
            Away::Present | Away::Online | Away::Carried => 0,
            Away::Missed => 1,
            Away::Unreached => 2,
        };
        if limit == 0 {
            row(
                LEARNT,
                &unit("room frames to the removed member"),
                seen.before,
                0,
                detail,
            );
        } else {
            row(
                LIMIT,
                &unit("room frames to the removed member"),
                seen.before,
                limit,
                detail,
            );
        }
        // A link Bob dials opens whatever the laptop holds; it admits him by speaking on it.
        if matches!(away, Away::Present | Away::Online) {
            row(
                LEARNT,
                &unit("links it opened to the removed member"),
                seen.links.0,
                0,
                detail,
            );
            row(
                LEARNT,
                &unit("stream bytes to the removed member"),
                seen.spoken,
                0,
                detail,
            );
        }
        if !matches!(away, Away::Present | Away::Online) {
            row(
                LEARNT,
                &unit("room frames to the removed member once in reach and read"),
                seen.after,
                0,
                detail,
            );
        }
        row(
            OWN,
            &unit("audience wraps carried to the removed member's device"),
            seen.wraps.1,
            0,
            detail,
        );
        row(
            OWN,
            &unit("tips marked wrapless carried to the removed member's device"),
            seen.wraps.2,
            0,
            detail,
        );
        if away == Away::Carried {
            row(
                OWN,
                &unit("phone's links that carried the laptop its account's wrap"),
                u64::from(seen.wraps.0 > 0),
                1,
                detail,
            );
        }
        row(
            if away == Away::Carried { HANDED } else { LANDS },
            &unit("effects of its two writes shown in reach"),
            seen.landed,
            2,
            detail,
        );
    }
    if held {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
