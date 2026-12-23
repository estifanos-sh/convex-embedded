//! `moved <pack> <socket> [dir]`: one call moving two memos between vaults, over the bench
//! application's deployment in process as `audiences.rs` plays it (docs/spec/sync/peers.yaml,
//! Departed). Alice, offline, swaps a memo of vault A with one of vault B in one call, then swaps
//! them back: each room is left by one row and entered by the other in the same record, so whichever
//! room is framed first is entered by a row whose own room is not framed yet. Each memo then lists
//! in the vault it returned to, once her device reopens its store offline, which renders each row
//! from the frames its rooms keep, and once she reconnects.
//!
//! And Alice moves two memos from A to B in one call while Bob, whom her frames have not reached,
//! moves one of them, the deployment refusing them both: Bob's move of it outranks hers, for their frames stand
//! at one depth and his place in the room's log is the later (Ranked). Her device withdraws her
//! arrival of that memo alone, whichever of the two it is, so it still lists the other in B. The
//! rooms her device visits to find and withdraw it stay flat as the vaults she holds grow tenfold:
//! the room the row left and the rooms holding it (principles.Cost).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CallRequest, CoreAnswer, CoreInput, Stand};
use value::Value;

use super::audiences::{joined, listed, opened, vaults};
use super::{World, object, request};

/// The vaults Alice holds beside A and B at the smaller size.
const HELD: usize = 3;

fn count(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

/// The arguments of `vaults:moveEach` moving each memo of `moves` into its vault.
fn each(moves: &[(&String, &String)]) -> Value {
    let moves = moves
        .iter()
        .map(|(memo, vault)| {
            object(&[
                ("memo", Value::String((*memo).clone())),
                ("vault", Value::String((*vault).clone())),
            ])
        })
        .collect();
    object(&[("moves", Value::Array(moves))])
}

/// Two memos Alice writes, the first in `at[0]` and the second in `at[1]`.
fn memos(world: &mut World, at: [&String; 2]) -> Result<[String; 2], String> {
    let mut written = [String::new(), String::new()];
    for ((slot, vault), n) in written.iter_mut().zip(at).zip([0.0, 1.0]) {
        let args = object(&[
            ("vault", Value::String(vault.clone())),
            ("n", Value::Float64(n)),
            ("text", Value::String("memo".to_owned())),
        ]);
        match world.call(0, CallKind::Mutation, "vaults:memo", &args)? {
            Value::String(memo) => *slot = memo,
            other => return Err(format!("vaults:memo answered {other:?}")),
        }
    }
    world.settle()?;
    Ok(written)
}

/// A memo and what the report calls it, a vault and what it calls it, and whether the vault lists
/// the memo.
type Wanted<'a> = ((&'a String, &'a str), (&'a String, &'a str), bool);

/// How many of `wanted` device 0's lists fail.
fn unlisted(world: &mut World, when: &str, wanted: &[Wanted<'_>]) -> Result<usize, String> {
    let mut wrong = 0;
    for ((memo, called), (vault, place), lists) in wanted {
        let shown = listed(world, 0, (vault, memo))?;
        if shown != Some(*lists) {
            let shown = shown.map_or(
                "loading",
                |shown| if shown { "listed" } else { "not listed" },
            );
            let wanted = if *lists { "listed" } else { "not listed" };
            eprintln!("moved: {when}, {called} in {place}: {shown}, wanted {wanted}");
            wrong += 1;
        }
    }
    Ok(wrong)
}

/// Alice's swap of two memos between two vaults and back, offline: the lists wrong after each, once
/// her device reopened and once she returned.
fn swapped((pack, program, dir): (&str, &str, &Path)) -> Result<usize, String> {
    let (mut world, pay) = opened(pack, program, &dir.join("swapped"))?;
    let vaults = vaults(&mut world, &pay, (2, 1), "swapped")?;
    let [a, b] = vaults.as_slice() else {
        return Err("fewer than two vaults".to_owned());
    };
    let [x, y] = memos(&mut world, [a, b])?;
    world.network(0, false)?;
    let mut wrong = 0;
    for (when, home, away) in [("swapped", b, a), ("swapped back", a, b)] {
        world.call(
            0,
            CallKind::Mutation,
            "vaults:moveEach",
            &each(&[(&x, home), (&y, away)]),
        )?;
        let name = |vault: &String| if vault == a { "A" } else { "B" };
        let wanted = [
            ((&x, "x"), (home, name(home)), true),
            ((&x, "x"), (away, name(away)), false),
            ((&y, "y"), (away, name(away)), true),
            ((&y, "y"), (home, name(home)), false),
        ];
        wrong += unlisted(&mut world, when, &wanted)?;
        if when == "swapped back" {
            world.restart_between(0, false, &|_| Ok(()))?;
            wrong += unlisted(&mut world, "reopened offline", &wanted)?;
            world.network(0, true)?;
            world.settle()?;
            wrong += unlisted(&mut world, "returned", &wanted)?;
        }
    }
    Ok(wrong)
}

/// `vaults:moveEach` with `args` on device `at`, which alone takes turns until it settles: what it
/// sends waits in the other's inbox.
fn alone(world: &mut World, at: usize, args: &Value) -> Result<(), String> {
    let peer = world.peer_mut(at)?;
    let call = peer.driven.next_call();
    let stand = Stand::Provider {
        provider: peer.provider,
    };
    peer.driven.drive(vec![CoreInput::Call {
        call,
        request: CallRequest {
            stand,
            ..request(CallKind::Mutation, "vaults:moveEach", args)
        },
    }])?;
    while world.serve(at)? {}
    match world.peer_mut(at)?.driven.settled(call) {
        Some(CoreAnswer::Returned { .. }) => Ok(()),
        Some(_) => Err("a move was refused".to_owned()),
        None => Err("a move never settled".to_owned()),
    }
}

/// Alice's move of two memos and Bob's of the one `contested` names, at once and out of the
/// deployment's reach, while Alice holds `held` vaults more: the lists of the uncontested memo
/// wrong on her device, and the rooms her device visited.
fn contested(
    (pack, program, dir): (&str, &str, &Path),
    contested: usize,
    held: usize,
) -> Result<(usize, u64), String> {
    let (mut world, pay) = opened(pack, program, &dir.join(format!("lost-{contested}-{held}")))?;
    let mut bob = super::Peer::new(
        "bob",
        2,
        super::Driven::apart(pack, &dir.join(format!("lost-{contested}-{held}-bob")))?,
    );
    bob.token = super::token("bob");
    bob.boot()?;
    world.peers.push(bob);
    world.settle()?;
    let pair = vaults(&mut world, &pay, (2, 1), "moved")?;
    vaults(&mut world, &pay, (held, 1), "beside")?;
    let [a, b] = pair.as_slice() else {
        return Err("fewer than two vaults".to_owned());
    };
    joined(&mut world, 1, (a, 1))?;
    joined(&mut world, 1, (b, 2))?;
    let memos = memos(&mut world, [a, a])?;
    let (Some(moved), Some(kept)) = (memos.get(contested), memos.get(1 - contested)) else {
        return Err("no such memo".to_owned());
    };
    for memo in &memos {
        if listed(&mut world, 1, (a, memo))? != Some(true) {
            return Err("bob does not hold a memo of A".to_owned());
        }
    }
    world.refuse(0, true)?;
    world.refuse(1, true)?;
    alone(&mut world, 0, &each(&[(&memos[0], b), (&memos[1], b)]))?;
    let crossing = std::mem::take(&mut world.peer_mut(1)?.inbox);
    alone(&mut world, 1, &each(&[(moved, b)]))?;
    world.peer_mut(1)?.inbox.splice(0..0, crossing);
    let visited = kernel::VISITED.load(std::sync::atomic::Ordering::Relaxed);
    world.settle()?;
    let visited = kernel::VISITED.load(std::sync::atomic::Ordering::Relaxed) - visited;
    println!("moved contested {contested} held {held} visited {visited}");
    let wrong = unlisted(
        &mut world,
        "contested",
        &[
            ((kept, "the uncontested memo"), (b, "B"), true),
            ((kept, "the uncontested memo"), (a, "A"), false),
        ],
    )?;
    Ok((wrong, visited))
}

pub(in crate::scale) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale moved <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/moved"),
        PathBuf::from,
    );
    let at = (pack.as_str(), program.as_str(), dir.as_path());
    let ran = swapped(at).and_then(|swapped| {
        Ok((
            swapped,
            contested(at, 0, HELD)?,
            contested(at, 1, HELD)?,
            contested(at, 0, 10 * HELD)?,
        ))
    });
    std::fs::remove_dir_all(&dir).ok();
    let (swapped, first, second, grown) = match ran {
        Ok(ran) => ran,
        Err(error) => {
            eprintln!("RED moved: {error}");
            return ExitCode::FAILURE;
        }
    };
    let pass = bench_trace::exact(
        "",
        "two memos one call swaps between two vaults, then swaps back, each list where the call put it on their mover's device, offline, reopened offline and once returned",
        "wrong lists",
        count(swapped),
        0,
    ) & bench_trace::exact(
        "",
        "a memo moved in one call with another, whose own move alone lost to a co-member's, still lists in the vault it entered on its mover's device",
        "wrong lists",
        count(first.0 + second.0),
        0,
    ) & bench_trace::exact(
        "P7",
        "rooms: a lost move's withdrawal visits only the rooms its row moved between",
        "rooms more the devices visit as one of two moves loses, for ten times the vaults beside",
        grown.1.saturating_sub(first.1),
        0,
    );
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
