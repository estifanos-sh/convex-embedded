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
//!
//! A field a member heard only over the link, and the room its memo left. A label the deployment
//! took while its memo stood elsewhere never shows over a later one once the memo returns, whether
//! a device or the deployment moved it, and a co-member's first label of a memo in the vault it
//! entered shows over the one it moved there with (Ranked). A memo moved twice, its second move
//! refused, stands where the first left it under the label its mover still waits on (pages.yaml,
//! Rejected). And a list line the deployment refuses leaves the memo though it moved meanwhile to a
//! vault its writer is not in (Released).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CallRequest, CoreAnswer, CoreInput, Stand};
use value::Value;

use super::audiences::{joined, listed, opened, vaults};
use super::{World, object, request};

/// The labels Bob writes in the vault before its frames fall behind: his next frame there ranks
/// above any a quiet vault's members write.
const BUSY: usize = 6;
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

/// `memo`'s label as device `at` reads it by id in `vault` (`vaults:placed`).
fn labelled(world: &mut World, at: usize, named: (&str, &str)) -> Result<String, String> {
    read(world, at, "vaults:placed", named)
}

/// What device `at`'s `query` of `memo` in `vault` answers, numbered by the calls it made so it
/// asked none like it before.
fn read(
    world: &mut World,
    at: usize,
    query: &str,
    (vault, memo): (&str, &str),
) -> Result<String, String> {
    let read = world.peer_mut(at)?.driven.next_call();
    let args = object(&[
        ("memo", Value::String(memo.to_owned())),
        ("vault", Value::String(vault.to_owned())),
        ("read", Value::Float64(f64::from(read))),
    ]);
    Ok(match world.loaded(at, CallKind::Query, query, &args)? {
        Some(Value::String(label)) => label,
        Some(other) => return Err(format!("{query} answered {other:?}")),
        None => "loading".to_owned(),
    })
}

/// One if device `at` reads `memo` elsewhere than in `vault` or under another label than `wanted`.
fn mislabelled(
    world: &mut World,
    (at, when): (usize, &str),
    (vault, memo): (&str, &str),
    wanted: &str,
) -> Result<usize, String> {
    let shown = labelled(world, at, (vault, memo))?;
    println!("moved {when}: shown {shown}, wanted {wanted}");
    Ok(usize::from(shown != wanted))
}

fn relabel(world: &mut World, at: usize, memo: &str, label: &str) -> Result<(), String> {
    world
        .call(
            at,
            CallKind::Mutation,
            "vaults:relabel",
            &object(&[
                ("memo", Value::String(memo.to_owned())),
                ("label", Value::String(label.to_owned())),
            ]),
        )
        .map(drop)
}

/// Alice's world with Bob beside her, both in vaults A and B, and a memo of hers in A.
pub(super) fn pair(
    (pack, program, dir): (&str, &str, &Path),
    name: &str,
) -> Result<(World, [String; 2], [String; 2]), String> {
    let (mut world, pay) = opened(pack, program, &dir.join(name))?;
    let mut bob = super::Peer::new(
        "bob",
        2,
        super::Driven::apart(pack, &dir.join(format!("{name}-bob")))?,
    );
    bob.token = super::token("bob");
    bob.boot()?;
    world.peers.push(bob);
    world.settle()?;
    let [a, b] = <[String; 2]>::try_from(vaults(&mut world, &pay, (2, 1), "moved")?)
        .map_err(|_| "not two vaults".to_owned())?;
    joined(&mut world, 1, (&a, 1))?;
    joined(&mut world, 1, (&b, 2))?;
    let memos = memos(&mut world, [&a, &a])?;
    Ok((world, [a, b], memos))
}

/// Who moves the memo out of the vault and back.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mover {
    Device,
    Deployment,
}

/// Bob's label of a memo reaches Alice by their link alone; the memo leaves the vault before the
/// deployment takes his label, is labelled again elsewhere and returns. What Alice's device, offline
/// and reopened, shows of it.
fn returned(at: (&str, &str, &Path), mover: Mover) -> Result<usize, String> {
    let name = match mover {
        Mover::Device => "returned by a device",
        Mover::Deployment => "returned by the deployment",
    };
    let (mut world, [a, b], [memo, beside]) = pair(at, &name.replace(' ', "-"))?;
    for n in 0..BUSY {
        relabel(&mut world, 1, &beside, &format!("beside {n}"))?;
        world.settle()?;
    }
    let hosted = world
        .socket
        .rows("memos")?
        .iter()
        .find(|row| row["n"] == 0.0)
        .and_then(|row| row["_id"].as_str().map(str::to_owned))
        .ok_or("the deployment holds no memo")?;
    let place = |world: &mut World, vault: &String| match mover {
        Mover::Device => world
            .call(
                0,
                CallKind::Mutation,
                "vaults:moveEach",
                &each(&[(&memo, vault)]),
            )
            .map(drop),
        Mover::Deployment => world
            .socket
            .write(
                "vaults:place",
                &serde_json::json!({ "memo": hosted, "vault": vault }),
            )
            .map(drop),
    };
    world.refuse(1, true)?;
    relabel(&mut world, 1, &memo, "early")?;
    world.settle()?;
    place(&mut world, &b)?;
    world.settle()?;
    world.refuse(1, false)?;
    relabel(&mut world, 0, &memo, "late")?;
    place(&mut world, &a)?;
    world.settle()?;
    if listed(&mut world, 0, (&a, &memo))? != Some(true) {
        return Err("the memo did not return".to_owned());
    }
    world.refuse(1, true)?;
    world.network(0, false)?;
    world.restart_between(0, false, &|_| Ok(()))?;
    mislabelled(&mut world, (0, name), (&a, &memo), "late")
}

/// Where the memo Bob labels stood before.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Before {
    /// In the vault he labels it in.
    Stayed,
    /// In another vault, labelled there.
    Moved,
    /// In another vault, labelled there after its log removed him.
    Removed,
}

/// A memo Alice labelled as `before` says stands in B, where Bob labels it while neither device
/// reaches the deployment. The devices not showing his label.
fn outranked(at: (&str, &str, &Path), before: Before) -> Result<usize, String> {
    let name = match before {
        Before::Stayed => "stayed",
        Before::Moved => "moved",
        Before::Removed => "removed",
    };
    let (mut world, [a, b], [memo, _]) = pair(at, name)?;
    let enter = |world: &mut World| {
        world.call(
            0,
            CallKind::Mutation,
            "vaults:moveEach",
            &each(&[(&memo, &b)]),
        )?;
        world.settle()
    };
    if before == Before::Stayed {
        enter(&mut world)?;
    }
    if before == Before::Removed {
        let user = world
            .socket
            .rows("vaultMembers")?
            .iter()
            .filter(|row| row["vault"] == a.as_str())
            .filter_map(|row| row["user"].as_str().map(str::to_owned))
            .find(|user| user == "bob")
            .ok_or("bob is not in A")?;
        world.call(
            0,
            CallKind::Mutation,
            "vaults:remove",
            &object(&[("vault", Value::String(a)), ("user", Value::String(user))]),
        )?;
        world.settle()?;
    }
    relabel(&mut world, 0, &memo, "first")?;
    world.settle()?;
    if before != Before::Stayed {
        enter(&mut world)?;
    }
    if listed(&mut world, 1, (&b, &memo))? != Some(true) {
        return Err("bob does not hold the memo".to_owned());
    }
    world.refuse(0, true)?;
    world.refuse(1, true)?;
    relabel(&mut world, 1, &memo, "second")?;
    world.settle()?;
    Ok(mislabelled(&mut world, (0, name), (&b, &memo), "second")?
        + mislabelled(&mut world, (1, name), (&b, &memo), "second")?)
}

/// What Alice does with the memo between hearing Bob's line and the deployment refusing it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Meanwhile {
    /// Leaves it in vault A.
    Stays,
    /// Moves it to vault B, which Bob is not in.
    Moves,
    /// Moves it there and adds a line of hers.
    MovesAndWrites,
}

/// Bob's line of a memo in vault A reaches Alice by their link alone, and the deployment refuses it
/// once she did `meanwhile`. How often her device shows other lines than the memo's others: while her
/// calls wait, once they are answered, and offline and reopened.
fn merged(
    (pack, program, dir): (&str, &str, &Path),
    meanwhile: Meanwhile,
) -> Result<usize, String> {
    const RUN: &str = "moved-merged";
    let name = match meanwhile {
        Meanwhile::Stays => "merged, stays",
        Meanwhile::Moves => "merged, moves",
        Meanwhile::MovesAndWrites => "merged, moves and writes",
    };
    let dir = dir.join(name.replace([',', ' '], "-"));
    let (mut world, pay) = opened(pack, program, &dir)?;
    let mut bob = super::Peer::new("bob", 2, super::Driven::apart(pack, &dir.join("bob"))?);
    bob.token = super::token("bob");
    bob.boot()?;
    world.peers.push(bob);
    world.settle()?;
    let [a, b] = <[String; 2]>::try_from(vaults(&mut world, &pay, (2, 1), "moved")?)
        .map_err(|_| "not two vaults".to_owned())?;
    joined(&mut world, 1, (&a, 1))?;
    let [memo, _] = memos(&mut world, [&a, &a])?;
    let add = |world: &mut World, at: usize, line: &str| {
        let args = object(&[
            ("memo", Value::String(memo.clone())),
            ("line", Value::String(line.to_owned())),
            ("run", Value::String(format!("{RUN}{at}"))),
        ]);
        world
            .call(at, CallKind::Mutation, "vaults:addLine", &args)
            .map(drop)
    };
    let shows = |world: &mut World, when: &str, vault: &String, wanted: &str| {
        let lines = read(world, 0, "vaults:lines", (vault, &memo))?;
        println!("moved {name}, {when}: {lines}, wanted {wanted}");
        Ok::<_, String>(usize::from(lines != wanted))
    };
    add(&mut world, 0, "alice")?;
    world.settle()?;
    for at in 0..2 {
        if listed(&mut world, at, (&a, &memo))? != Some(true) {
            return Err(format!("device {at} does not hold the memo"));
        }
    }
    world.refuse(0, true)?;
    world.refuse(1, true)?;
    add(&mut world, 1, "bob")?;
    world.settle()?;
    if shows(&mut world, "heard", &a, "alice,bob")? != 0 {
        return Err("alice did not hear bob's line".to_owned());
    }
    let home = if meanwhile == Meanwhile::Stays {
        &a
    } else {
        &b
    };
    if meanwhile != Meanwhile::Stays {
        let args = each(&[(&memo, &b)]);
        world.call(0, CallKind::Mutation, "vaults:moveEach", &args)?;
    }
    if meanwhile == Meanwhile::MovesAndWrites {
        add(&mut world, 0, "early")?;
    }
    world.socket.write(
        "notes:flag",
        &serde_json::json!({ "run": format!("{RUN}1") }),
    )?;
    world.refuse(1, false)?;
    let wanted = if meanwhile == Meanwhile::MovesAndWrites {
        "alice,early"
    } else {
        "alice"
    };
    let refused = shows(&mut world, "refused", home, wanted)?;
    world.refuse(0, false)?;
    let answered = shows(&mut world, "answered", home, wanted)?;
    if listed(&mut world, 0, (home, &memo))? != Some(true) {
        return Err("alice does not hold the memo".to_owned());
    }
    world.network(0, false)?;
    world.restart_between(0, false, &|_| Ok(()))?;
    Ok(refused + answered + shows(&mut world, "reopened offline", home, wanted)?)
}

/// Alice moves a memo from A to B, then to C, which the deployment refuses, and where `later`
/// labels it before that answer reaches her. Her device takes the answer with every frame after it
/// in order and drops, the label unsent: what it shows of the memo in B.
fn refused((pack, program, dir): (&str, &str, &Path), later: bool) -> Result<usize, String> {
    const RUN: &str = "moved-refused";
    let name = if later {
        "refused, a label waiting"
    } else {
        "refused"
    };
    let (mut world, pay) = opened(pack, program, &dir.join(format!("refused-{later}")))?;
    let [a, b, c] = <[String; 3]>::try_from(vaults(&mut world, &pay, (3, 1), "moved")?)
        .map_err(|_| "not three vaults".to_owned())?;
    let [memo, _] = memos(&mut world, [&a, &a])?;
    let into = |vault: &String| {
        object(&[
            ("memo", Value::String(memo.clone())),
            ("vault", Value::String(vault.clone())),
            ("run", Value::String(format!("{RUN}{}", vault == &c))),
        ])
    };
    world.call(0, CallKind::Mutation, "vaults:moveUnless", &into(&b))?;
    world.settle()?;
    world.socket.write(
        "notes:flag",
        &serde_json::json!({ "run": format!("{RUN}true") }),
    )?;
    world.settle()?;
    ran(world.peer_mut(0)?, "vaults:moveUnless", &into(&c))?;
    world.socket.seat(world.peer(0)?.session);
    // The second move's answer and every frame after it, in the order the socket brings them.
    let peer = world.peers.first_mut().ok_or("no such device")?;
    let answers = world
        .socket
        .answering_late(&mut peer.driven, &|asked| matches!(asked, "push" | "query"))?;
    if answers.is_empty() {
        return Err("the deployment answered no second push".to_owned());
    }
    if later {
        let args = object(&[
            ("memo", Value::String(memo.clone())),
            ("label", Value::String("later".to_owned())),
        ]);
        ran(world.peer_mut(0)?, "vaults:relabel", &args)?;
    }
    let held = world.socket.rows("memos")?;
    let stood = held.iter().find(|row| row["n"] == 0.0);
    if stood.is_none_or(|row| row["vault"] != b.as_str()) {
        return Err("the deployment did not take the first move and refuse the second".to_owned());
    }
    world.peer_mut(0)?.driven.drive(answers)?;
    world.peer_mut(0)?.driven.wire.clear();
    world.refuse(0, true)?;
    let wanted = if later { "later" } else { "none" };
    world.network(0, false)?;
    let offline = mislabelled(&mut world, (0, name), (&b, &memo), wanted)?;
    world.refuse(0, false)?;
    world.network(0, true)?;
    let returned = mislabelled(&mut world, (0, "refused, returned"), (&b, &memo), wanted)?;
    Ok(offline + returned)
}

/// Mutation `name` run on `peer`, which takes no turn: what it sends stays on its wire.
fn ran(peer: &mut super::Peer, name: &str, args: &Value) -> Result<(), String> {
    let call = peer.driven.next_call();
    let stand = Stand::Provider {
        provider: peer.provider,
    };
    peer.driven.drive(vec![CoreInput::Call {
        call,
        request: CallRequest {
            stand,
            ..request(CallKind::Mutation, name, args)
        },
    }])?;
    match peer.driven.settled(call) {
        Some(CoreAnswer::Returned { .. }) => Ok(()),
        _ => Err(format!("{name} did not run")),
    }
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
            returned(at, Mover::Device)? + returned(at, Mover::Deployment)?,
            outranked(at, Before::Stayed)?
                + outranked(at, Before::Moved)?
                + outranked(at, Before::Removed)?,
            refused(at, false)? + refused(at, true)?,
            merged(at, Meanwhile::Stays)?
                + merged(at, Meanwhile::Moves)?
                + merged(at, Meanwhile::MovesAndWrites)?,
        ))
    });
    std::fs::remove_dir_all(&dir).ok();
    let (swapped, first, second, grown, returned, outranked, refused, merged) = match ran {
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
    ) & bench_trace::exact(
        "",
        "a memo labelled in a vault as it left, labelled again elsewhere and returned, shows the later label to a member offline",
        "wrong labels",
        count(returned),
        0,
    ) & bench_trace::exact(
        "",
        "a co-member's label of a memo in the vault it moved to shows over the one it moved there with, offline",
        "wrong labels",
        count(outranked),
        0,
    ) & bench_trace::exact(
        "",
        "a memo whose second move is refused stands where its first left it under the label its mover's device still waits on",
        "wrong labels",
        count(refused),
        0,
    ) & bench_trace::exact(
        "",
        "a line the deployment refused leaves a memo another member moved meanwhile to a vault its writer is not in",
        "wrong reads",
        count(merged),
        0,
    );
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
