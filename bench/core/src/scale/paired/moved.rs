//! `moved <pack> <socket> [dir]`: memos moved between vaults, over the bench application's
//! deployment in process as `audiences.rs` plays it (docs/spec/sync/peers.yaml, Departed). Alice,
//! offline, swaps a memo of vault A with one of vault B in one call, then swaps them back: each
//! memo lists in the vault it returned to, once her device reopens its store offline, which renders
//! each row from the frames its rooms keep, and once she reconnects.
//!
//! And Alice moves two memos from A to B in one call while Bob, whom her frames have not reached,
//! moves one of them: her device still lists the other in B, whichever of the two he moved, and the
//! rooms the two devices visit as they meet stay flat as the vaults she holds grow tenfold
//! (principles.Cost).
//!
//! A field a member heard only over the link, and the room its memo left. A label the deployment
//! took while its memo stood elsewhere never shows over a later one once the memo returns, whether
//! a device or the deployment moved it, and a co-member's first label of a memo in the vault it
//! entered shows over the one it moved there with (Ranked). A memo moved twice, its second move
//! refused, stands where the first left it under the label its mover still waits on (pages.yaml,
//! Rejected). And a list line the deployment refuses leaves the memo though it moved meanwhile to a
//! vault its writer is not in (Released).
//!
//! While a move waits, its mover's device tells the members of the vault the memo left that it
//! left, and no other vault's members anything of it, read from the room frames themselves: moved
//! once, on or back, by its writer before any answer, written before and after, and across an app
//! opened again (Projected). Every such write reaches the deployment.

use std::collections::BTreeSet;
use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CallRequest, CoreAnswer, CoreEffect, CoreInput, Stand};
use value::Value;

use super::audiences::{joined, listed, opened, vaults};
use super::ordered::watch;
use super::{World, object, request};
use crate::scale::scratch;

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
pub(super) fn memos(world: &mut World, at: [&String; 2]) -> Result<[String; 2], String> {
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
/// asked none like it before: where its device lacks another's row, `unheld` offline and `barred`
/// where the deployment throws, the reader no member of its vault (docs/spec/queries/watches.yaml,
/// Named).
pub(super) fn read(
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
    let answer = match world.loaded(at, CallKind::Query, query, &args) {
        Err(refused) if refused.contains("EMBEDDED_UNHELD") => return Ok("unheld".to_owned()),
        Err(refused) if refused.contains("Server Error") => return Ok("barred".to_owned()),
        answer => answer?,
    };
    let text = answer.as_ref().and_then(|row| row.get("memo")).cloned();
    Ok(match text.or(answer) {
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

/// The watch of `vaults:turned`, or of `vaults:shelf`.
const TURNED: u32 = 70;
/// The watch of B's memos.
const SHELF: u32 = 71;

/// Alice watches `vaults:turned` of a memo in A over the memos of B, where the deployment holds one
/// her device never read; with neither device reaching the deployment, Bob's label turns it to B
/// over their link. The answers she is shown that are no answer of the deployment's: the label with
/// no memo under it, the range no copy of hers covers (docs/spec/queries/watches.yaml, Rebuilt).
fn turned(at: (&str, &str, &Path)) -> Result<usize, String> {
    let (mut world, [a, b], [memo, _]) = pair(at, "turned")?;
    let like = another(&mut world, &b)?;
    let args = object(&[
        ("memo", Value::String(memo.clone())),
        ("vault", Value::String(b.clone())),
    ]);
    for at in 0..2 {
        world.peer_mut(at)?.driven.published = Some(Vec::new());
        watch(&mut world, at, TURNED, "vaults:turned", &args)?;
    }
    let rows = world.socket.rows("memos")?;
    let numbered = |n: f64| {
        (rows.iter().find(|row| row["n"] == n))
            .map(|row| (row["_id"].clone(), row["vault"].clone()))
            .ok_or("the deployment holds no such memo")
    };
    let (own, left) = numbered(0.0)?;
    let (beside, _) = numbered(1.0)?;
    // Each under the text of a memo of the vault it enters (docs/spec/fields/sealed.yaml, Audience).
    for args in [
        serde_json::json!({ "memo": beside, "vault": b, "like": like }),
        serde_json::json!({ "memo": like, "vault": left, "like": own }),
    ] {
        world.socket.write("vaults:place", &args)?;
    }
    world.settle()?;
    let mut shown = vec![turns(&world)?];
    for at in 0..2 {
        world.network(at, false)?;
    }
    world.settle()?;
    relabel(&mut world, 1, &memo, "on")?;
    world.settle()?;
    shown.push(turns(&world)?);
    let heard = labelled(&mut world, 0, (&a, &memo))?;
    if heard != "on" {
        return Err(format!(
            "bob's label never reached alice over the link: {heard}"
        ));
    }
    for at in [1, 0] {
        world.network(at, true)?;
        world.settle()?;
    }
    shown.push(turns(&world)?);
    world.socket.close();
    println!(
        "turned: online, labelled over the link, returned: {}",
        shown.join(", ")
    );
    if shown.first().is_none_or(|first| first != "none 0")
        || shown.last().is_none_or(|last| last != "on 1")
    {
        return Err(format!("the label never turned the list: {shown:?}"));
    }
    Ok(shown.iter().filter(|shown| *shown == "on 0").count())
}

/// Bob adds a memo a line, which the deployment takes before he is cut off from its answer, and
/// rewrites it, neither frame naming the index the deployment gave his writer. Alice, who `heard`
/// both by their link before the line landed on her device, or the second once it had and she was
/// away, returns while he is still away and leaves again: how many of her reads of the memo's lines,
/// away again and once both returned, miss his rewrite (docs/spec/sync/peers.yaml, Tied).
fn lined(at: (&str, &str, &Path), heard: bool) -> Result<usize, String> {
    let name = if heard {
        "lined, heard"
    } else {
        "lined, landed"
    };
    let (mut world, [a, _], [memo, _]) = pair(at, &name.replace(", ", "-"))?;
    let memo = memo.as_str();
    let line = |text: &str, rest: (&str, Value)| {
        object(&[
            ("memo", Value::String(memo.to_owned())),
            ("line", Value::String(text.to_owned())),
            rest,
        ])
    };
    let add = |text: &str| line(text, ("run", Value::String("moved-lined".to_owned())));
    let lines = |world: &mut World| read(world, 0, "vaults:lines", (&a, memo));
    world.call(0, CallKind::Mutation, "vaults:addLine", &add("alices-line"))?;
    world.settle()?;
    // A held query that returns the row, so each device follows its list.
    let row = object(&[
        ("memo", Value::String(memo.to_owned())),
        ("vault", Value::String(a.clone())),
        ("read", Value::Float64(0.0)),
    ]);
    for at in 0..2 {
        watch(&mut world, at, TURNED, "vaults:opened", &row)?;
    }
    world.settle()?;
    let rewrite = |world: &mut World| {
        let args = line("bobs-rewrite", ("nested", Value::Boolean(false)));
        // His calls answer with a push the deployment has yet to read.
        world.loaded(1, CallKind::Mutation, "vaults:reline", &args)?;
        world.settle()
    };
    if heard {
        world.refuse(0, true)?;
    } else {
        world.background(0)?;
    }
    world.socket.withhold("embedded:push");
    world.loaded(1, CallKind::Mutation, "vaults:addLine", &add("bobs-line"))?;
    world.settle()?;
    if heard {
        rewrite(&mut world)?;
    }
    world.socket.ran_first()?;
    world.refuse(1, true)?;
    if heard {
        let shown = lines(&mut world)?;
        if shown != "bobs-rewrite" {
            return Err(format!("alice heard {shown} over the link"));
        }
        world.refuse(0, false)?;
    } else {
        world.foreground(0)?;
        world.settle()?;
    }
    let landed = lines(&mut world)?;
    world.refuse(0, true)?;
    let mut shown = Vec::new();
    if !heard {
        rewrite(&mut world)?;
        let unread = lines(&mut world)?;
        if unread == landed {
            return Err(format!("alice heard no rewrite over the link: {unread}"));
        }
        world.refuse(0, false)?;
        world.refuse(0, true)?;
    }
    shown.push(lines(&mut world)?);
    for at in [1, 0] {
        world.refuse(at, false)?;
    }
    shown.push(lines(&mut world)?);
    world.socket.close();
    println!("moved {name}: landed {landed}, then {}", shown.join(" | "));
    if landed != "alices-line,bobs-line" {
        return Err(format!(
            "alice's answer landed {landed}, not bob's line after hers"
        ));
    }
    Ok(shown
        .iter()
        .filter(|shown| *shown != "bobs-rewrite")
        .count())
}

/// The label and the count of memos Alice's [`TURNED`] watch last published.
fn turns(world: &World) -> Result<String, String> {
    under(world, "label")
}

/// The `field` of the row Alice's [`TURNED`] watch last published and the count of memos under it.
fn under(world: &World, field: &str) -> Result<String, String> {
    let alice = world.peers.first().ok_or("no alice")?;
    let answer = (alice.driven.published.iter().flatten().rev())
        .find(|publication| publication.subscribers.contains(&TURNED))
        .and_then(|publication| publication.answer.as_ref());
    let Some(CoreAnswer::Returned { value }) = answer else {
        return Ok(format!("{answer:?}"));
    };
    let value = Value::decode(value).map_err(|error| format!("{error:?}"))?;
    let label = (value.get("row").and_then(|row| row.get(field))).and_then(Value::as_str);
    let under = value
        .get("under")
        .and_then(Value::as_array)
        .map_or(0, <[Value]>::len);
    Ok(format!("{} {under}", label.unwrap_or("none")))
}

/// What Alice hears of Bob over their link, and then that the deployment refused.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Heard {
    Nothing,
    /// A line of the memo she holds.
    Line,
    /// A memo beside it, which the deployment never held.
    Insert,
}

/// Alice's watch of `vaults:shelf` lists the two memos of the vault a ledger row stands in, A. Her
/// device holds B's one memo too, by its own list. Cut off from the deployment, she hears what `told`
/// says of B over their link, and then that the deployment refused it. No write of a memo is then
/// unreleased, so once she moves the ledger row to B her own run answers the memo her store holds
/// there (docs/spec/queries/watches.yaml, Rebuilt; docs/spec/sync/peers.yaml, Released). Whether
/// the watch, cut off or once she returns, shows anything else.
fn shelved(at: (&str, &str, &Path), told: Heard) -> Result<usize, String> {
    let name = match told {
        Heard::Nothing => "shelved",
        Heard::Line => "shelved-line",
        Heard::Insert => "shelved-insert",
    };
    let (mut world, [a, b], _) = pair(at, name)?;
    let beside = another(&mut world, &b)?;
    let list = object(&[("vault", Value::String(b.clone()))]);
    for at in 0..2 {
        watch(&mut world, at, SHELF, "vaults:memos", &list)?;
    }
    let ledger = world.call(
        0,
        CallKind::Mutation,
        "vaults:referenced",
        &object(&[
            ("vault", Value::String(a)),
            ("n", Value::Float64(0.0)),
            ("length", Value::Float64(0.0)),
            ("also", Value::Array(Vec::new())),
            ("named", Value::Array(Vec::new())),
        ]),
    )?;
    world.settle()?;
    let line = |world: &mut World, at: usize, line: &str| {
        let args = object(&[
            ("memo", Value::String(beside.clone())),
            ("line", Value::String(line.to_owned())),
            ("run", Value::String(name.to_owned())),
        ]);
        world.call(at, CallKind::Mutation, "vaults:addLine", &args)?;
        world.settle()
    };
    let reads = |world: &mut World, memo: &str, wanted: &str| {
        let lines = read(world, 0, "vaults:lines", (&b, memo))?;
        if lines == wanted {
            return Ok(());
        }
        Err(format!(
            "alice reads {lines:?} of memo {memo}, wanted {wanted:?}"
        ))
    };
    line(&mut world, 0, "alice")?;
    world.peer_mut(0)?.driven.published = Some(Vec::new());
    let args = object(&[("ledger", ledger.clone())]);
    watch(&mut world, 0, TURNED, "vaults:shelf", &args)?;
    world.settle()?;
    let online = under(&world, "vault")?;
    for at in 0..2 {
        world.refuse(at, true)?;
    }
    let heard = match told {
        Heard::Nothing => None,
        Heard::Line => {
            line(&mut world, 1, "bob")?;
            Some((beside.clone(), "alice,bob", "alice"))
        }
        Heard::Insert => {
            let args = object(&[
                ("vault", Value::String(b.clone())),
                ("n", Value::Float64(3.0)),
                ("text", Value::String("bob".to_owned())),
                ("run", Value::String(name.to_owned())),
            ]);
            let made = world.call(1, CallKind::Mutation, "vaults:memo", &args)?;
            world.settle()?;
            let made = made
                .as_str()
                .ok_or("bob's insert named no memo")?
                .to_owned();
            Some((made, "", "unheld"))
        }
    };
    if let Some((memo, held, refused)) = heard {
        reads(&mut world, &memo, held)?;
        let run = serde_json::json!({ "run": name });
        world.socket.write("notes:flag", &run)?;
        world.refuse(1, false)?;
        reads(&mut world, &memo, refused)?;
    }
    let args = object(&[("ledger", ledger), ("vault", Value::String(b.clone()))]);
    world.call(0, CallKind::Mutation, "vaults:reshelve", &args)?;
    world.settle()?;
    let offline = under(&world, "vault")?;
    world.refuse(0, false)?;
    let returned = under(&world, "vault")?;
    world.socket.close();
    println!("{name}: online {online}, moved offline {offline}, returned {returned}");
    Ok([offline, returned]
        .iter()
        .filter(|shown| **shown == online || !shown.ends_with(" 1"))
        .count())
}

/// A write of a memo's `lines`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum List {
    /// One more line.
    Line(&'static str),
    /// No line, its key kept.
    Empty,
    /// Its key removed.
    Gone,
}

/// What Bob writes of a memo's `lines` while the deployment is out of reach, and how it ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Begun {
    /// The list's first line, taken.
    Taken,
    /// The list's first line, refused.
    Refused,
    /// The removal of a list holding Alice's line, refused.
    Removed,
    /// The list's first line, refused once the deployment took an empty list from Alice.
    Restated,
    /// The removal of a list holding Alice's line, refused once the deployment took hers.
    Unstated,
}

/// Alice and Bob hold a memo. Cut off from the deployment, Bob writes its `lines` as `ends` says, which
/// she hears over their link, the row taking the key it held none of (docs/spec/fields/log.yaml,
/// Removed; docs/spec/sync/peers.yaml, Placed). He returns and the deployment takes the write or
/// refuses it, which she hears while still cut off, and she returns. Where the deployment took a write
/// of hers meanwhile, she was never cut off, so she shows its copy and not his write
/// (docs/spec/sync/peers.yaml, Switched). How many reads of either show the row's `lines` otherwise
/// than it stands, hers of his write aside where he removes the list or she was not cut off.
fn begun(at: (&str, &str, &Path), ends: Begun) -> Result<usize, String> {
    let name = match ends {
        Begun::Taken => "begun",
        Begun::Refused => "begun-refused",
        Begun::Removed => "begun-removed",
        Begun::Restated => "begun-restated",
        Begun::Unstated => "begun-unstated",
    };
    let (mut world, [_, b], _) = pair(at, name)?;
    let memo = another(&mut world, &b)?;
    let list = object(&[("vault", Value::String(b.clone()))]);
    for at in 0..2 {
        watch(&mut world, at, SHELF, "vaults:memos", &list)?;
    }
    world.settle()?;
    let write = |world: &mut World, at: usize, list: List| {
        let mut args = vec![
            ("memo", Value::String(memo.clone())),
            ("run", Value::String(name.to_owned())),
        ];
        let path = if let List::Line(line) = list {
            args.push(("line", Value::String(line.to_owned())));
            "vaults:addLine"
        } else {
            args.push(("empty", Value::Boolean(list == List::Empty)));
            "vaults:unline"
        };
        world.call(at, CallKind::Mutation, path, &object(&args))?;
        world.settle()
    };
    let removes = matches!(ends, Begun::Removed | Begun::Unstated);
    if removes {
        write(&mut world, 0, List::Line("alice"))?;
    }
    let meanwhile = match ends {
        Begun::Taken | Begun::Refused | Begun::Removed => None,
        Begun::Restated => Some(List::Empty),
        Begun::Unstated => Some(List::Gone),
    };
    let ended = match ends {
        Begun::Taken => "bob",
        Begun::Refused | Begun::Unstated => "none",
        Begun::Removed => "alice",
        Begun::Restated => "",
    };
    world.refuse(1, true)?;
    match meanwhile {
        Some(list) => write(&mut world, 0, list)?,
        None => world.refuse(0, true)?,
    }
    let (list, stands) = if removes {
        (List::Gone, "none")
    } else {
        (List::Line("bob"), "bob")
    };
    write(&mut world, 1, list)?;
    let mut shown = vec![(rowed(&mut world, 1, &memo)?, stands)];
    let heard = rowed(&mut world, 0, &memo)?;
    if removes || meanwhile.is_some() {
        println!("{name}: alice shows {heard} of it");
    } else {
        shown.push((heard, stands));
    }
    if ends != Begun::Taken {
        let run = serde_json::json!({ "run": name });
        world.socket.write("notes:flag", &run)?;
    }
    for at in [1, 0] {
        world.refuse(at, false)?;
        shown.push((rowed(&mut world, 1, &memo)?, ended));
        shown.push((rowed(&mut world, 0, &memo)?, ended));
    }
    world.socket.close();
    Ok(shown
        .iter()
        .filter(|(lines, wanted)| lines != wanted)
        .count())
}

/// The lines `memo`'s row holds on device `at`, joined by commas, or `none` where it has no such key.
fn rowed(world: &mut World, at: usize, memo: &str) -> Result<String, String> {
    let args = object(&[("memo", Value::String(memo.to_owned()))]);
    let row = world.call(at, CallKind::Query, "vaults:memoGet", &args)?;
    let Some(lines) = row.get("lines") else {
        return Ok(if row.get("_id").is_some() {
            "none"
        } else {
            "absent"
        }
        .to_owned());
    };
    let lines = lines.as_array().ok_or("a memo's lines are no list")?;
    Ok((lines.iter())
        .filter_map(|line| line.get("text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join(","))
}

/// Prints the [`shelved`] row of each thing Alice hears, and whether all pass.
fn shelves(at: (&str, &str, &Path)) -> bool {
    let mut pass = true;
    for (told, gate) in [
        (
            Heard::Nothing,
            "a list turned offline to a vault whose memo the device holds shows the memo, none of its writes unreleased (docs/spec/queries/watches.yaml, Rebuilt)",
        ),
        (
            Heard::Line,
            "the same once a co-member's line of that memo, heard over the link, was refused (docs/spec/sync/peers.yaml, Released)",
        ),
        (
            Heard::Insert,
            "the same once a memo a co-member inserted there, heard over the link, was refused (docs/spec/sync/peers.yaml, Released)",
        ),
    ] {
        pass &= match shelved(at, told) {
            Ok(found) => {
                bench_trace::exact("P8", gate, "answers without the memo", count(found), 0)
            }
            Err(error) => {
                eprintln!("RED shelved: {error}");
                false
            }
        };
    }
    pass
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
    another(&mut world, &b)?;
    for n in 0..BUSY {
        relabel(&mut world, 1, &beside, &format!("beside {n}"))?;
        world.settle()?;
    }
    let enter = |world: &mut World, vault: &String| match mover {
        Mover::Device => world
            .call(
                0,
                CallKind::Mutation,
                "vaults:moveEach",
                &each(&[(&memo, vault)]),
            )
            .map(drop),
        Mover::Deployment => place(world, vault),
    };
    world.refuse(1, true)?;
    relabel(&mut world, 1, &memo, "early")?;
    world.settle()?;
    enter(&mut world, &b)?;
    world.settle()?;
    world.refuse(1, false)?;
    relabel(&mut world, 0, &memo, "late")?;
    enter(&mut world, &a)?;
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

/// Alice labels `memo` of vault `a`, which she lists, once for each of `labels`, then moves it where
/// `refused`, as the deployment moves it to `b`, which she does not list: her list's answer drops
/// the memo while her writes wait. The deployment then takes the labels and refuses the move, on a
/// socket that has carried no list's answer since. The last label.
fn lagging<'l>(
    world: &mut World,
    ([a, b], memo): (&[String; 2], &str),
    labels: &[&'l str],
    refused: bool,
) -> Result<&'l str, String> {
    const RUN: &str = "moved-dropped";
    another(world, b)?;
    watch(
        world,
        0,
        1,
        "vaults:memos",
        &object(&[("vault", Value::String(a.clone()))]),
    )?;
    let named = |field: &'static str, value: &str| {
        [
            ("memo", Value::String(memo.to_owned())),
            (field, Value::String(value.to_owned())),
            ("run", Value::String(RUN.to_owned())),
        ]
    };
    for label in labels {
        let args = object(&named("label", label)[..2]);
        ran(world.peer_mut(0)?, "vaults:relabel", &args)?;
    }
    if refused {
        world
            .socket
            .write("notes:flag", &serde_json::json!({ "run": RUN }))?;
        ran(
            world.peer_mut(0)?,
            "vaults:moveUnless",
            &object(&named("vault", b)),
        )?;
    }
    place(world, b)?;
    let session = world.peer(0)?.session;
    world.socket.seat(session);
    let peer = world.peers.first_mut().ok_or("no such device")?;
    world.socket.moved(&mut peer.driven)?;
    world.socket.stalled.insert(session);
    world.settle()?;
    let last = labels.last().copied().unwrap_or("none");
    let held = world.socket.rows("memos")?;
    if !held.iter().any(|row| {
        row["n"] == 0.0
            && row["vault"] == b.as_str()
            && row["label"].as_str().unwrap_or("none") == last
    }) {
        return Err("the deployment did not take the move and the labels".to_owned());
    }
    Ok(last)
}

/// [`lagging`], alone: one if the memo does not stand on her device as it did, under the last label,
/// or once a move is refused stands there at all; and one if it is still there once her list answers
/// again.
fn dropped(
    (pack, program, dir): (&str, &str, &Path),
    labels: &[&str],
    refused: bool,
) -> Result<(usize, usize), String> {
    let name = format!("dropped, {} labels, refused {refused}", labels.len());
    let (mut world, pay) = opened(pack, program, &dir.join(name.replace([',', ' '], "-")))?;
    let vaults = <[String; 2]>::try_from(vaults(&mut world, &pay, (2, 1), "moved")?)
        .map_err(|_| "not two vaults".to_owned())?;
    let [memo, _] = memos(&mut world, [&vaults[0], &vaults[0]])?;
    let last = lagging(&mut world, (&vaults, &memo), labels, refused)?;
    let wanted = if refused { "absent" } else { last };
    let mut wrong = [0, 0];
    for (slot, when, wanted) in [(0, "lagging", wanted), (1, "listed again", "absent")] {
        world.network(0, false)?;
        // A row laid without its vault fails the read's membership check.
        let shown = labelled(&mut world, 0, (&vaults[0], &memo)).unwrap_or_else(|error| error);
        println!("moved {name}, {when}: shown {shown}, wanted {wanted}");
        wrong[slot] += usize::from(shown != wanted);
        world.refuse(0, true)?;
        world.refuse(0, false)?;
        world.network(0, true)?;
    }
    Ok((wrong[0], wrong[1]))
}

/// [`lagging`] beside Bob, out of the deployment's reach since before the move, who then labels the
/// memo where he holds it, which Alice hears by their link: one if her device misses his label.
fn relabelled(at: (&str, &str, &Path)) -> Result<usize, String> {
    let (mut world, vaults, [memo, _]) = pair(at, "relabelled")?;
    if listed(&mut world, 1, (&vaults[0], &memo))? != Some(true) {
        return Err("bob does not list the memo".to_owned());
    }
    world.refuse(1, true)?;
    lagging(&mut world, (&vaults, &memo), &["first"], false)?;
    world.streamed = Some(Vec::new());
    relabel(&mut world, 1, &memo, "bobs-label")?;
    world.settle()?;
    if !told(&world, (Some(1), 0), &memo)
        .0
        .iter()
        .any(|write| write.field == "label")
    {
        return Err("alice did not hear bob's label".to_owned());
    }
    world.network(0, false)?;
    mislabelled(
        &mut world,
        (0, "relabelled"),
        (&vaults[0], &memo),
        "bobs-label",
    )
}

/// Alice, out of the deployment's reach, writes a memo in A, moves it to B, labels it and opens her
/// app again. The reads of it by id wrong on her device before the deployment answers, after each of
/// the last three; and the reads and lists of it wrong once it answered, there and at the deployment.
fn unanswered(at: (&str, &str, &Path)) -> Result<(usize, usize), String> {
    let (mut world, [a, b], _) = pair(at, "unanswered")?;
    world.refuse(0, true)?;
    let args = object(&[
        ("vault", Value::String(a.clone())),
        ("n", Value::Float64(2.0)),
        ("text", Value::String("unanswered".to_owned())),
    ]);
    let Value::String(memo) = world.call(0, CallKind::Mutation, "vaults:memo", &args)? else {
        return Err("vaults:memo answered no id".to_owned());
    };
    if labelled(&mut world, 0, (&a, &memo))? != "none" {
        return Err("the memo does not show where it was written".to_owned());
    }
    let into = each(&[(&memo, &b)]);
    world.call(0, CallKind::Mutation, "vaults:moveEach", &into)?;
    let mut hidden = mislabelled(&mut world, (0, "unanswered"), (&b, &memo), "none")?;
    let args = object(&[
        ("memo", Value::String(memo.clone())),
        ("label", Value::String("later".to_owned())),
    ]);
    // A label of a memo the device shows nowhere waits for the deployment, so it may not settle yet.
    world.loaded(0, CallKind::Mutation, "vaults:relabel", &args)?;
    hidden += mislabelled(
        &mut world,
        (0, "unanswered, labelled"),
        (&b, &memo),
        "later",
    )?;
    world.restart_between(0, true, &|_| Ok(()))?;
    hidden += mislabelled(
        &mut world,
        (0, "unanswered, reopened"),
        (&b, &memo),
        "later",
    )?;
    world.refuse(0, false)?;
    let mut lost = mislabelled(
        &mut world,
        (0, "unanswered, answered"),
        (&b, &memo),
        "later",
    )?;
    lost += usize::from(listed(&mut world, 0, (&b, &memo))? != Some(true));
    let held = world.socket.rows("memos")?;
    lost += usize::from(
        !held
            .iter()
            .any(|row| row["n"] == 2.0 && row["vault"] == b.as_str() && row["label"] == "later"),
    );
    Ok((hidden, lost))
}

/// The label Alice gives a memo she wrote in A and moved to B before the deployment answered either,
/// as those answers reach her and the label waits: the reads of it wrong on her device then and once
/// her app opens again, and those wrong once the label is answered too.
fn labelled_between(at: (&str, &str, &Path)) -> Result<(usize, usize), String> {
    let (mut world, [a, b], _) = pair(at, "between")?;
    let args = object(&[
        ("vault", Value::String(a)),
        ("n", Value::Float64(2.0)),
        ("text", Value::String("unanswered".to_owned())),
    ]);
    let peer = world.peer_mut(0)?;
    let call = peer.driven.next_call();
    let stand = Stand::Provider {
        provider: peer.provider,
    };
    peer.driven.drive(vec![CoreInput::Call {
        call,
        request: CallRequest {
            stand,
            ..request(CallKind::Mutation, "vaults:memo", &args)
        },
    }])?;
    let Some(CoreAnswer::Returned { value }) = peer.driven.settled(call) else {
        return Err("vaults:memo did not run".to_owned());
    };
    let Ok(Value::String(memo)) = Value::decode(&value) else {
        return Err("vaults:memo answered no id".to_owned());
    };
    ran(world.peer_mut(0)?, "vaults:moveEach", &each(&[(&memo, &b)]))?;
    let label = |label: &str| {
        object(&[
            ("memo", Value::String(memo.clone())),
            ("label", Value::String(label.to_owned())),
        ])
    };
    world.socket.seat(world.peer(0)?.session);
    let peer = world.peers.first_mut().ok_or("no such device")?;
    let answers = world
        .socket
        .answering_late(&mut peer.driven, &|asked| matches!(asked, "push" | "query"))?;
    if answers.is_empty() {
        return Err("the deployment answered no memo".to_owned());
    }
    ran(world.peer_mut(0)?, "vaults:relabel", &label("later"))?;
    world.peer_mut(0)?.driven.drive(answers)?;
    world.peer_mut(0)?.driven.wire.clear();
    world.refuse(0, true)?;
    let mut hidden = mislabelled(&mut world, (0, "between"), (&b, &memo), "later")?;
    world.restart_between(0, true, &|_| Ok(()))?;
    hidden += mislabelled(&mut world, (0, "between, reopened"), (&b, &memo), "later")?;
    world.refuse(0, false)?;
    let lost = mislabelled(&mut world, (0, "between, answered"), (&b, &memo), "later")?;
    Ok((hidden, lost))
}

/// What device `from`, or every device, told device `to` of `memo` since the world kept its streams:
/// each write once, and the messages naming it that are no room frame.
fn told(
    world: &World,
    (from, to): (Option<usize>, usize),
    memo: &str,
) -> (Vec<remote::link::room::Named>, usize) {
    let mut writes: Vec<remote::link::room::Named> = Vec::new();
    let mut unread = 0;
    for (by, at, bytes) in world.streamed.iter().flatten() {
        if *at != to || from.is_some_and(|from| from != *by) {
            continue;
        }
        let (frames, whole) = remote::link::room::told(bytes);
        let named = |part: &[u8]| part == memo.as_bytes();
        unread += usize::from(!whole && bytes.windows(memo.len()).any(named));
        for write in frames.into_iter().flatten() {
            if write.row == memo && !writes.contains(&write) {
                writes.push(write);
            }
        }
    }
    (writes, unread)
}

/// Whether `write` says only that its row left the room.
fn left(write: &remote::link::room::Named) -> bool {
    write.motion == remote::link::room::Motion::Depart
        && write.field.is_empty()
        && write.value.is_none()
}

/// Alice moves a memo from A to B, then on to C or back to A, out of the deployment's reach, a label
/// after each move and after her app opens again; the deployment holds the memo or its insert waits
/// too. What any device tells Bob, a member of all three, past the memo leaving A, and the reads of
/// it wrong on her device.
fn onward(
    (pack, program, dir): (&str, &str, &Path),
    copied: bool,
    last: usize,
) -> Result<(usize, usize), String> {
    let name = format!("onward {}, copied {copied}", ["back", "", "on"][last]);
    let (mut world, vaults) = beside((pack, program), &dir.join(name.replace([',', ' '], "-")), 1)?;
    if !copied {
        world.refuse(0, true)?;
    }
    let [a, b, _] = &vaults;
    let args = object(&[
        ("vault", Value::String(a.clone())),
        ("n", Value::Float64(2.0)),
        ("text", Value::String("unanswered".to_owned())),
    ]);
    world.streamed = Some(Vec::new());
    let Value::String(memo) = world.call(0, CallKind::Mutation, "vaults:memo", &args)? else {
        return Err("vaults:memo answered no id".to_owned());
    };
    world.settle()?;
    if told(&world, (Some(0), BOB), &memo).0.is_empty() {
        return Err("bob heard nothing of the memo alice wrote".to_owned());
    }
    world.refuse(0, true)?;
    world.streamed = Some(Vec::new());
    let last = vaults.get(last).ok_or("no such vault")?;
    let mut hidden = 0;
    for (vault, label) in [(b, "moved"), (last, "again")] {
        // A memo the device shows nowhere is not found, so on such a device the call fails.
        let into = each(&[(&memo, vault)]);
        world
            .loaded(0, CallKind::Mutation, "vaults:moveEach", &into)
            .ok();
        relabel(&mut world, 0, &memo, label).ok();
        world.settle()?;
        hidden += mislabelled(&mut world, (0, &name), (vault, &memo), label)?;
    }
    world.restart_between(0, true, &|_| Ok(()))?;
    hidden += mislabelled(&mut world, (0, "onward, reopened"), (last, &memo), "again")?;
    relabel(&mut world, 0, &memo, "later").ok();
    world.settle()?;
    hidden += mislabelled(&mut world, (0, "onward, labelled"), (last, &memo), "later")?;
    let (heard, unread) = told(&world, (None, BOB), &memo);
    println!(
        "moved {name}: told {} and {unread} unread",
        heard
            .iter()
            .map(|write| format!("{:?} {}", write.motion, write.field))
            .collect::<Vec<_>>()
            .join(", ")
    );
    if !heard.iter().any(left) {
        return Err("bob was not told the memo left".to_owned());
    }
    let early = heard.len() - 1 + unread;
    world.refuse(0, false)?;
    hidden += mislabelled(&mut world, (0, "onward, answered"), (last, &memo), "later")?;
    let held = world.socket.rows("memos")?;
    hidden +=
        usize::from(!held.iter().any(|row| {
            row["n"] == 2.0 && row["vault"] == last.as_str() && row["label"] == "later"
        }));
    Ok((early, hidden))
}

/// How the deployment ends the move of a memo Alice wrote before and after.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ends {
    Taken,
    Refused,
    /// Refused, her store emptied before she returned (docs/spec/storage/outbox.md, Reconcile).
    Emptied,
    /// Taken, and the memo moved back in a second move.
    Returned,
}

impl Ends {
    const fn name(self) -> &'static str {
        match self {
            Self::Taken => "waiting, taken",
            Self::Refused => "waiting, refused",
            Self::Emptied => "waiting, emptied and refused",
            Self::Returned => "waiting, returned",
        }
    }
}

/// Alice's emptied store comes back into the deployment's reach: `memo` lands in it from `vault`'s
/// list before the deployment decides what the store replays. It then holds the members her next
/// label reads by their page alone.
fn replayed(world: &mut World, (vault, memo): (&str, &str)) -> Result<(), String> {
    world.socket.withhold("embedded:push");
    world.refuse(0, false)?;
    world.settle()?;
    // Her device opens the vault: it links to the members of one whose row it holds alone.
    let args = object(&[("vault", Value::String(vault.to_owned()))]);
    super::ordered::watch(world, 0, 1, "vaults:named", &args)?;
    listed(world, 0, (vault, memo))?;
    if world.socket.withholds() == 0 {
        return Err("the emptied store sent no write again".to_owned());
    }
    let session = world.peer(0)?.session;
    world.socket.seat(session);
    let alice = world.peers.first_mut().ok_or("no such device")?;
    world.socket.unwithhold(&mut alice.driven)?;
    world.settle()?;
    world
        .call(0, CallKind::Query, "vaults:members", &args)
        .map(drop)
}

/// Alice's emptied store lands a memo of A and never A's own row: the reads of it by A's hosted id,
/// in reach and out of it, that are not the deployment's.
fn unopened_vault(at: (&str, &str, &Path)) -> Result<usize, String> {
    let (mut world, [a, _], [memo, _]) = pair(at, "unopened")?;
    relabel(&mut world, 0, &memo, "first")?;
    let alice = world.peer_mut(0)?;
    alice.driven.corrupted();
    alice.driven.drive(Vec::new())?;
    world.settle()?;
    let (memo, _) = taken_lines(&mut world, &a, &[])?;
    let args = object(&[("vault", Value::String(a.clone()))]);
    world.call(0, CallKind::Query, "vaults:members", &args)?;
    listed(&mut world, 0, (&a, &memo))?;
    let online = mislabelled(&mut world, (0, "unopened, online"), (&a, &memo), "first")?;
    world.network(0, false)?;
    let offline = mislabelled(&mut world, (0, "unopened, offline"), (&a, &memo), "first")?;
    Ok(online + offline)
}

/// Alice moves a memo out of the deployment's reach, her store is emptied, and the move it replays
/// is refused before the memo lands in it again: one if the memo's revisions then lack the refusal
/// her device's refused writes hold.
fn unfiled_refusal(at: (&str, &str, &Path)) -> Result<usize, String> {
    const RUN: &str = "moved-unfiled";
    let (mut world, [a, b], [memo, _]) = pair(at, "unfiled")?;
    world
        .socket
        .write("notes:flag", &serde_json::json!({ "run": RUN }))?;
    world.settle()?;
    world.refuse(0, true)?;
    let args = object(&[
        ("memo", Value::String(memo.clone())),
        ("vault", Value::String(b)),
        ("run", Value::String(RUN.to_owned())),
    ]);
    world.call(0, CallKind::Mutation, "vaults:moveUnless", &args)?;
    world.settle()?;
    let alice = world.peer_mut(0)?;
    alice.driven.corrupted();
    alice.driven.drive(Vec::new())?;
    world.settle()?;
    world.refuse(0, false)?;
    if listed(&mut world, 0, (&a, &memo))?.is_none() {
        return Err("the refused memo's vault did not list".to_owned());
    }
    let refused = world.loaded(0, CallKind::Query, "vaults:called", &object(&[]))?;
    let held = matches!(
        refused.as_ref().and_then(|cards| cards.get("page")),
        Some(Value::Array(cards)) if !cards.is_empty()
    );
    if !held {
        return Err(format!("alice's device holds no refusal: {refused:?}"));
    }
    let (hosted, _) = taken_lines(&mut world, &a, &[])?;
    let kept = rejected(
        &mut world,
        0,
        "vaults:memoRevisions",
        ("memo", Value::String(hosted)),
    )?;
    println!("moved unfiled: the memo's refusals {}", kept.join(", "));
    Ok(usize::from(kept.is_empty()))
}

/// The first memo's id at the deployment, and how many of the lines `wrote` it lacks there, one
/// more where it stands in another vault than `home`.
fn taken_lines(world: &mut World, home: &str, wrote: &[&str]) -> Result<(String, usize), String> {
    let held = world.socket.rows("memos")?;
    let row = held
        .iter()
        .find(|row| row["n"] == 0.0)
        .ok_or("the deployment holds no memo")?;
    let theirs = row["_id"].as_str().ok_or("a memo of no id")?.to_owned();
    let text = row["lines"].to_string();
    let unsent = wrote.iter().filter(|line| !text.contains(**line)).count()
        + usize::from(row["vault"] != home);
    Ok((theirs, unsent))
}

/// Alice adds a memo of A a line and moves it to B out of the deployment's reach, adds it another
/// and opens her app again; the deployment then ends the move as `ends`. What any device tells Bob, in
/// A alone, past the memo leaving, or Carol, in B alone; the lines the deployment lacks once all are
/// sent; and the reads wrong on her device, and on a member's of the vault it ends in as she labels
/// it by their link.
fn waiting(
    (pack, program, dir): (&str, &str, &Path),
    ends: Ends,
) -> Result<(usize, usize, usize), String> {
    const RUN: &str = "moved-waiting";
    let name = ends.name();
    let dir = dir.join(name.replace([',', ' '], "-"));
    let (mut world, [a, b], [memo, _]) = apart((pack, program), &dir)?;
    if matches!(ends, Ends::Refused | Ends::Emptied) {
        world
            .socket
            .write("notes:flag", &serde_json::json!({ "run": RUN }))?;
        world.settle()?;
    }
    world.refuse(0, true)?;
    let add = |world: &mut World, line: &str| {
        let args = object(&[
            ("memo", Value::String(memo.clone())),
            ("line", Value::String(line.to_owned())),
            ("run", Value::String("moved-lines".to_owned())),
        ]);
        world.call(0, CallKind::Mutation, "vaults:addLine", &args)?;
        world.settle()
    };
    let into = |world: &mut World, vault: &str, run: &str| {
        let args = object(&[
            ("memo", Value::String(memo.clone())),
            ("vault", Value::String(vault.to_owned())),
            ("run", Value::String(run.to_owned())),
        ]);
        world.call(0, CallKind::Mutation, "vaults:moveUnless", &args)?;
        world.settle()
    };
    let lined = |world: &mut World, when: &str, vault: &str, wanted: &[&str]| {
        let shown = read(world, 0, "vaults:lines", (vault, &memo))?;
        println!("moved {name}, {when}: {shown}, wanted {}", wanted.join(","));
        Ok::<_, String>(usize::from(
            shown.split(',').collect::<BTreeSet<_>>() != wanted.iter().copied().collect(),
        ))
    };
    world.streamed = Some(Vec::new());
    add(&mut world, "before")?;
    if told(&world, (Some(0), BOB), &memo).0.is_empty() {
        return Err("bob heard nothing of the memo alice wrote".to_owned());
    }
    world.streamed = Some(Vec::new());
    into(&mut world, &b, RUN)?;
    add(&mut world, "moved")?;
    let mut wrote = vec!["before", "moved"];
    let mut wrong = lined(&mut world, "moved", &b, &wrote)?;
    let mut shown = &b;
    if ends == Ends::Returned {
        into(&mut world, &a, "moved-back")?;
        add(&mut world, "back")?;
        wrote.push("back");
        shown = &a;
        wrong += lined(&mut world, "back", shown, &wrote)?;
    }
    if ends == Ends::Emptied {
        let alice = world.peer_mut(0)?;
        alice.driven.corrupted();
        alice.driven.drive(Vec::new())?;
        world.settle()?;
    } else {
        world.restart_between(0, true, &|_| Ok(()))?;
        wrong += lined(&mut world, "reopened", shown, &wrote)?;
    }
    let mut early = 0;
    for at in [BOB, CAROL, DAVE] {
        let (heard, unread) = told(&world, (None, at), &memo);
        early += unread
            + heard
                .iter()
                .filter(|write| at == CAROL || !left(write))
                .count();
    }
    world.streamed = None;
    if ends == Ends::Emptied {
        replayed(&mut world, (&a, &memo))?;
    }
    world.refuse(0, false)?;
    let (home, member) = if ends == Ends::Taken {
        (&b, CAROL)
    } else {
        (&a, BOB)
    };
    wrong += lined(&mut world, "answered", home, &wrote)?;
    let (theirs, unsent) = taken_lines(&mut world, home, &wrote)?;
    if listed(&mut world, member, (home, &memo))? != Some(true) {
        return Err("a member does not hold the memo where it ended".to_owned());
    }
    world.refuse(member, true)?;
    world.refuse(0, true)?;
    relabel(&mut world, 0, &memo, "after")?;
    world.settle()?;
    for (at, id) in [(0, &memo), (member, &theirs)] {
        wrong += mislabelled(&mut world, (at, name), (home, id), "after")?;
    }
    println!("moved {name}: {early} told early, {unsent} unsent, {wrong} wrong");
    Ok((early, unsent, wrong))
}

/// The members of the vaults a memo moves between, by their device.
const BOB: usize = 1;
const CAROL: usize = 2;
const DAVE: usize = 3;

/// Alice's world with Bob beside her in vaults A, B and C, and Carol in the one at `carols`
/// alone.
fn beside(
    (pack, program): (&str, &str),
    dir: &Path,
    carols: usize,
) -> Result<(World, [String; 3]), String> {
    let (mut world, pay) = opened(pack, program, dir)?;
    for (user, session) in [("bob", 2), ("carol", 3)] {
        let driven = super::Driven::apart(pack, &dir.join(user))?;
        let mut peer = super::Peer::new(user, session, driven);
        peer.token = super::token(user);
        peer.boot()?;
        world.peers.push(peer);
    }
    world.settle()?;
    let vaults = <[String; 3]>::try_from(vaults(&mut world, &pay, (3, 1), "moved")?)
        .map_err(|_| "not three vaults".to_owned())?;
    for (watch, vault) in (1..).zip(&vaults) {
        joined(&mut world, BOB, (vault, watch))?;
    }
    joined(
        &mut world,
        CAROL,
        (vaults.get(carols).ok_or("no such vault")?, 1),
    )?;
    Ok((world, vaults))
}

/// Bob, out of the deployment's reach, writes a memo in vault `from`, A, and moves it to `into`, B, which Alice hears by
/// their link alone, and she labels it: the reads of it in B on her device, and what she tells
/// Carol, who is in B alone, of it.
fn theirs(
    (pack, program, dir): (&str, &str, &Path),
    (from, into): (usize, usize),
) -> Result<usize, String> {
    let (mut world, vaults) = beside((pack, program), &dir.join(format!("theirs-{into}")), into)?;
    let [Some(a), Some(b)] = [from, into].map(|at| vaults.get(at).cloned()) else {
        return Err("no such vault".to_owned());
    };
    world.refuse(0, true)?;
    world.refuse(1, true)?;
    let args = object(&[
        ("vault", Value::String(a.clone())),
        ("n", Value::Float64(2.0)),
        ("text", Value::String("unanswered".to_owned())),
    ]);
    let Value::String(memo) = world.call(BOB, CallKind::Mutation, "vaults:memo", &args)? else {
        return Err("vaults:memo answered no id".to_owned());
    };
    world.settle()?;
    let before = labelled(&mut world, 0, (&a, &memo))?;
    if before != "none" {
        return Err(format!("alice reads bob's memo in A as {before}"));
    }
    world.streamed = Some(Vec::new());
    world.call(
        BOB,
        CallKind::Mutation,
        "vaults:moveEach",
        &each(&[(&memo, &b)]),
    )?;
    world.settle()?;
    let shown = labelled(&mut world, 0, (&b, &memo))?;
    relabel(&mut world, 0, &memo, "alices").ok();
    world.settle()?;
    let bobs = told(&world, (Some(BOB), CAROL), &memo).0;
    let (heard, unread) = told(&world, (Some(0), CAROL), &memo);
    let after = labelled(&mut world, 0, (&b, &memo))?;
    println!(
        "moved theirs: alice reads it in B as {shown}, then {after}; carol told {} by bob, {} by alice and {unread} unread",
        bobs.len(),
        heard.len(),
    );
    let there =
        |shown: &str| usize::from(!["absent", "elsewhere", "unheld", "barred"].contains(&shown));
    Ok(there(&shown) + there(&after) + bobs.len() + heard.len() + unread)
}

/// Alice's world with Bob in vault A alone, Carol in vault B alone and Dave, who relays, in both,
/// and two memos of hers, the first in A and the second in B.
pub(super) fn apart(
    (pack, program): (&str, &str),
    dir: &Path,
) -> Result<(World, [String; 2], [String; 2]), String> {
    let (mut world, pay) = opened(pack, program, dir)?;
    for (user, session) in [("bob", 2), ("carol", 3), ("dave", 4)] {
        let driven = super::Driven::apart(pack, &dir.join(user))?;
        let mut peer = super::Peer::new(user, session, driven);
        peer.token = super::token(user);
        peer.boot()?;
        world.peers.push(peer);
    }
    world.settle()?;
    let [a, b] = <[String; 2]>::try_from(vaults(&mut world, &pay, (2, 1), "moved")?)
        .map_err(|_| "not two vaults".to_owned())?;
    for (member, vault, watch) in [(BOB, &a, 1), (CAROL, &b, 1), (DAVE, &a, 1), (DAVE, &b, 2)] {
        joined(&mut world, member, (vault, watch))?;
    }
    let memos = memos(&mut world, [&a, &b])?;
    if listed(&mut world, BOB, (&a, &memos[0]))? != Some(true)
        || listed(&mut world, CAROL, (&b, &memos[1]))? != Some(true)
    {
        return Err("a member does not hold its vault's memo".to_owned());
    }
    Ok((world, [a, b], memos))
}

/// Bob labels a memo of vault A, adds it a line and rewrites its sealed text, which Alice hears by
/// their link alone; she moves the memo to B and labels it again. The writes of the memo any device
/// tells Carol, and those it tells Bob past the memo's leaving, until the deployment takes the move:
/// Carol gets the memo from the deployment then, later than a peer would have brought it. And the
/// reads of it by id on Alice's own device that miss what she did.
fn arrived((pack, program, dir): (&str, &str, &Path)) -> Result<(usize, usize), String> {
    const RUN: &str = "moved-arrived";
    let (mut world, [a, b], [memo, beside]) = apart((pack, program), &dir.join("arrived"))?;
    let first = object(&[
        ("memo", Value::String(memo.clone())),
        ("line", Value::String("alices-line".to_owned())),
        ("run", Value::String(RUN.to_owned())),
    ]);
    world.call(0, CallKind::Mutation, "vaults:addLine", &first)?;
    world.settle()?;
    for at in [0, BOB] {
        if listed(&mut world, at, (&a, &memo))? != Some(true) {
            return Err(format!("device {at} does not hold the memo"));
        }
    }
    world.refuse(0, true)?;
    world.refuse(BOB, true)?;
    relabel(&mut world, BOB, &memo, "bobs-label")?;
    for (name, field, text) in [
        ("vaults:addLine", "line", "bobs-line"),
        ("vaults:rewriteFlagged", "text", "bobs-text"),
    ] {
        let mut args = vec![
            ("memo", Value::String(memo.clone())),
            (field, Value::String(text.to_owned())),
            ("run", Value::String(RUN.to_owned())),
        ];
        if field == "text" {
            args.push(("vault", Value::String(a.clone())));
        }
        world.call(BOB, CallKind::Mutation, name, &object(&args))?;
    }
    world.settle()?;
    let heard = [
        labelled(&mut world, 0, (&a, &memo))?,
        read(&mut world, 0, "vaults:lines", (&a, &memo))?,
        read(&mut world, 0, "vaults:opened", (&a, &memo))?,
    ];
    if [&heard[0], &heard[2]] != ["bobs-label", "bobs-text"]
        || !heard[1].split(',').any(|line| line == "bobs-line")
    {
        return Err(format!("alice heard of bob's writes only {heard:?}"));
    }
    world.streamed = Some(Vec::new());
    world.call(
        0,
        CallKind::Mutation,
        "vaults:moveEach",
        &each(&[(&memo, &b)]),
    )?;
    world.settle()?;
    let entered = labelled(&mut world, 0, (&b, &memo))?;
    relabel(&mut world, 0, &memo, "alices-label")?;
    relabel(&mut world, 0, &beside, "beside")?;
    world.settle()?;
    let label = labelled(&mut world, 0, (&b, &memo))?;
    println!("moved arrived: its mover reads it in B: {entered}, then {label}");
    if told(&world, (None, CAROL), &beside).0.is_empty() {
        return Err("carol heard nothing of the vault alice wrote in".to_owned());
    }
    let (carol, carol_unread) = told(&world, (None, CAROL), &memo);
    let (bob, bob_unread) = told(&world, (None, BOB), &memo);
    let holds = listed(&mut world, CAROL, (&b, &memo))? != Some(false);
    let departed = bob.iter().any(left);
    let past: Vec<&str> = (bob.iter().filter(|write| !left(write)))
        .map(|write| write.field.as_str())
        .collect();
    let fields: Vec<&str> = carol.iter().map(|write| write.field.as_str()).collect();
    println!(
        "moved arrived: carol told {} and {carol_unread} unread, holds it: {holds}; bob told it left: {departed}, and {} and {bob_unread} unread",
        fields.join(","),
        past.join(","),
    );
    if !departed {
        return Err("bob was not told the memo left".to_owned());
    }
    let unseen = usize::from(
        ["absent", "elsewhere", "loading", "unheld", "barred"].contains(&entered.as_str()),
    ) + usize::from(label != "alices-label");
    Ok((
        carol.len() + carol_unread + usize::from(holds) + past.len() + bob_unread,
        unseen,
    ))
}

/// The codes device `at` keeps `memo`'s refused writes under (docs/spec/mutations/revisions.yaml,
/// Archive).
pub(super) fn refusals(world: &mut World, at: usize, memo: &str) -> Result<Vec<String>, String> {
    let memo = ("memo", Value::String(memo.to_owned()));
    rejected(world, at, "vaults:memoRevisions", memo)
}

/// The codes device `at` keeps the refused writes of the row `named` under, as `path` lists them.
fn rejected(
    world: &mut World,
    at: usize,
    path: &str,
    named: (&str, Value),
) -> Result<Vec<String>, String> {
    let kept = world.loaded(at, CallKind::Query, path, &object(&[named]))?;
    let Some(Value::Array(kept)) = kept else {
        return Err(format!("{path} answered {kept:?}"));
    };
    Ok(kept
        .iter()
        .filter_map(|each| each.as_str()?.strip_prefix("rejected:"))
        .map(str::to_owned)
        .collect())
}

/// What Alice does about a memo's sealed text before she moves the memo.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Texts {
    /// Nothing: she hears Bob's.
    Theirs,
    /// She wrote her own, and hears Bob's over it.
    Own,
    /// And labels the memo once she heard his.
    Labelled,
    /// And opens her app again.
    Reopened,
    /// And moves the memo on from B, to a vault of hers alone.
    Onward,
}

/// Bob rewrites a memo's sealed text in A out of the deployment's reach, over Alice's own waiting
/// text if she wrote one, and she hears his by their link alone. She moves the memo to B, where Bob
/// is no member, and returns before him: whether the deployment lacks her move; the writes neither
/// taken nor kept with their code, hers and, once he returns, his; and the times the memo opens
/// where she left it, on her device or Carol's, to his text, or once taken to another than the one
/// Alice wrote or the deployment held.
fn resealed(
    (pack, program, dir): (&str, &str, &Path),
    texts: Texts,
) -> Result<(usize, usize, usize), String> {
    let name = match texts {
        Texts::Theirs => "resealed theirs",
        Texts::Own => "resealed own",
        Texts::Labelled => "resealed labelled",
        Texts::Reopened => "resealed reopened",
        Texts::Onward => "resealed onward",
    };
    let (mut world, [a, b], [memo, _]) = apart((pack, program), &dir.join(name.replace(' ', "-")))?;
    let onward = if texts == Texts::Onward {
        let pay = object(&[
            ("owner", Value::String("alice".to_owned())),
            ("salary", Value::Float64(1.0)),
        ]);
        vaults(&mut world, &pay, (1, 1), "beyond")?.pop()
    } else {
        None
    };
    if listed(&mut world, 0, (&a, &memo))? != Some(true) {
        return Err("alice does not hold the memo".to_owned());
    }
    world.refuse(0, true)?;
    world.refuse(BOB, true)?;
    let writes = [(0, "alices-text"), (BOB, "bobs-text")];
    for (at, text) in &writes[usize::from(texts == Texts::Theirs)..] {
        let args = object(&[
            ("memo", Value::String(memo.clone())),
            ("vault", Value::String(a.clone())),
            ("text", Value::String((*text).to_owned())),
            ("run", Value::String("moved-resealed".to_owned())),
        ]);
        world.call(*at, CallKind::Mutation, "vaults:rewriteFlagged", &args)?;
        world.settle()?;
    }
    if texts == Texts::Labelled {
        relabel(&mut world, 0, &memo, "alices-label")?;
        world.settle()?;
    }
    if texts == Texts::Reopened {
        world.restart_between(0, true, &|_| Ok(()))?;
    }
    let heard = read(&mut world, 0, "vaults:opened", (&a, &memo))?;
    if heard != "bobs-text" {
        return Err(format!("alice reads {heard}, not the text bob wrote last"));
    }
    for vault in std::iter::once(&b).chain(&onward) {
        world.call(
            0,
            CallKind::Mutation,
            "vaults:moveEach",
            &each(&[(&memo, vault)]),
        )?;
        world.settle()?;
    }
    let into = onward.as_ref().unwrap_or(&b);
    let text = if texts == Texts::Theirs {
        "memo"
    } else {
        "alices-text"
    };
    let readers: &[usize] = if onward.is_some() { &[0] } else { &[0, CAROL] };
    let (mut taken, mut lost, mut wrong) = (false, 0, 0);
    for when in ["both away", "bob away", "bob returned"] {
        match when {
            "bob away" => world.refuse(0, false)?,
            "bob returned" => world.refuse(BOB, false)?,
            _ => {}
        }
        world.settle()?;
        if when == "bob away" {
            taken = (world.socket.rows("memos")?.iter())
                .any(|row| row["n"] == 0.0 && row["vault"] == into.as_str());
            let kept = refusals(&mut world, 0, &memo)?.join(",");
            println!("moved {name}: taken {taken}, alice keeps {kept}");
            lost += usize::from(!taken && kept.is_empty());
        }
        for at in readers {
            let shown = read(&mut world, *at, "vaults:opened", (into, &memo))?;
            println!("moved {name}, {when}: {at} opens {shown}, wanted {text}");
            wrong += usize::from(shown == "bobs-text" || taken && shown != text);
        }
    }
    let kept = refusals(&mut world, BOB, &memo)?.join(",");
    println!("moved {name}: bob keeps {kept}");
    lost += usize::from(taken && kept.is_empty());
    Ok((usize::from(!taken), lost, wrong))
}

/// How Alice's device stands as she moves a memo whose sealed text the deployment holds.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Starts {
    /// Her app opens again, and nothing has answered it yet.
    Reopened,
    /// Her app opens again out of the deployment's reach, and returns once she moved it.
    Away,
}

/// Alice moves a memo of A to B as her device `starts`: hers and Carol's opens of it there to
/// another text than its own once the deployment took the move, and one if it neither took the move
/// nor her device kept it.
fn started((pack, program, dir): (&str, &str, &Path), starts: Starts) -> Result<usize, String> {
    let name = match starts {
        Starts::Reopened => "started reopened",
        Starts::Away => "started away",
    };
    let (mut world, [a, b], [memo, _]) = apart((pack, program), &dir.join(name.replace(' ', "-")))?;
    match starts {
        Starts::Reopened => world.relaunched(0, true, &mut |mut driven| {
            driven.relaunch_between(true, &|_| Ok(()))?;
            Ok(driven)
        })?,
        Starts::Away => {
            world.refuse(0, true)?;
            world.restart_between(0, true, &|_| Ok(()))?;
        }
    }
    let moves = each(&[(&memo, &b)]);
    world.loaded(0, CallKind::Mutation, "vaults:moveEach", &moves)?;
    world.refuse(0, false)?;
    listed(&mut world, 0, (&a, &memo))?;
    world.settle()?;
    let taken = (world.socket.rows("memos")?.iter())
        .any(|row| row["n"] == 0.0 && row["vault"] == b.as_str());
    let kept = refusals(&mut world, 0, &memo)?.join(",");
    println!("moved {name}: taken {taken}, alice keeps {kept}");
    if !taken {
        return Ok(usize::from(kept.is_empty()));
    }
    Ok(unopened(&mut world, name, (&b, &memo), "memo"))
}

/// How many of Alice's device and Carol's do not open `memo` in `vault` to `text`.
fn unopened(world: &mut World, name: &str, at: (&str, &str), text: &str) -> usize {
    let mut wrong = 0;
    for device in [0, CAROL] {
        let shown = read(world, device, "vaults:opened", at).unwrap_or_else(|error| error);
        println!("moved {name}: device {device} opens {shown}, wanted {text}");
        wrong += usize::from(shown != text);
    }
    wrong
}

/// How a memo moves that its mover's device does not hold.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Handed {
    /// By a call that writes its vault alone, her app waiting on it.
    Heard,
    /// And her app closed before the deployment answered it.
    Left,
    /// By a call another nests.
    Nested,
    /// By a call that first gives it the text of a memo of the vault it moves to.
    Like,
    /// By a call that first gives it the text of another memo of the vault it leaves.
    Under,
    /// By a call that inserts it in the vault it moves to and deletes it from the one it leaves.
    Remade,
    /// To a vault that seals nothing.
    Opened,
    /// From a vault that seals nothing to another.
    Keyless,
}

impl Handed {
    const fn name(self) -> &'static str {
        match self {
            Self::Heard => "handed, heard",
            Self::Left => "handed, left",
            Self::Nested => "handed, nested",
            Self::Like => "handed, like",
            Self::Under => "handed, under",
            Self::Remade => "handed, remade",
            Self::Opened => "handed, opened",
            Self::Keyless => "handed, keyless",
        }
    }

    fn call(self, (memo, like, vault): (&str, &str, &str)) -> (&'static str, Value) {
        let memo = ("memo", Value::String(memo.to_owned()));
        let into = ("vault", Value::String(vault.to_owned()));
        match self {
            Self::Heard | Self::Left | Self::Opened | Self::Keyless => {
                let moved = object(&[memo, into]);
                (
                    "vaults:moveEach",
                    object(&[("moves", Value::Array(vec![moved]))]),
                )
            }
            Self::Nested => ("vaults:moveNested", object(&[memo, into])),
            Self::Under => (
                "vaults:moveUnder",
                object(&[memo, ("like", Value::String(like.to_owned())), into]),
            ),
            Self::Remade => ("vaults:moveRemade", object(&[memo, into])),
            Self::Like => (
                "vaults:moveLike",
                object(&[memo, ("like", Value::String(like.to_owned()))]),
            ),
        }
    }
}

/// Two vaults that seal nothing and a memo of the first, all Alice's.
pub(super) fn keyless(world: &mut World) -> Result<([String; 2], String), String> {
    let mut vaults = [String::new(), String::new()];
    for (vault, run) in vaults.iter_mut().zip(["keyless0", "keyless1"]) {
        let args = object(&[("run", Value::String(run.to_owned()))]);
        world.call(0, CallKind::Mutation, "vaults:keyless", &args)?;
        world.settle()?;
        let rows = world.socket.rows("vaults")?;
        let made = rows.iter().find(|row| row["run"] == run);
        made.and_then(|row| row["_id"].as_str())
            .ok_or("no keyless vault")?
            .clone_into(vault);
    }
    let [memo, _] = memos(world, [&vaults[0], &vaults[0]])?;
    Ok((vaults, memo))
}

/// Alice's app calls `path`, waiting on it.
fn asked(world: &mut World, path: &str, args: &Value) -> Result<u32, String> {
    let peer = world.peer_mut(0)?;
    let call = peer.driven.next_call();
    let stand = Stand::Provider {
        provider: peer.provider,
    };
    peer.driven.drive(vec![CoreInput::Call {
        call,
        request: CallRequest {
            stand,
            ..request(CallKind::Mutation, path, args)
        },
    }])?;
    Ok(call)
}

/// How Alice's `call` ended: taken, unanswered, or the code and reason it was refused with.
fn outcome(world: &mut World, call: u32) -> Result<String, String> {
    Ok(match world.peer_mut(0)?.driven.settled(call) {
        Some(CoreAnswer::Returned { .. }) => "taken".to_owned(),
        Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => {
            let said = |name: &str| {
                (failure.data.as_ref())
                    .and_then(|data| data.get(name))
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            };
            format!(
                "{}:{}",
                (failure.code.clone().or_else(|| said("code"))).unwrap_or_default(),
                said("reason").unwrap_or_else(|| "no reason".to_owned())
            )
        }
        _ => "unanswered".to_owned(),
    })
}

/// Alice's store is emptied and, before a list brings a memo of A back, she moves it to B as
/// `handed` says. Whether the move ends otherwise than it must: refused `EMBEDDED_REJECTED` as
/// `moved` to its caller, or kept so on her device where none is left, or
/// `EMBEDDED_INVALID_ARGUMENT` into a vault that seals nothing, the deployment's memo as it was; or, where the run leaves no text sealed to A, taken and opened by the members of B.
fn handed((pack, program, dir): (&str, &str, &Path), handed: Handed) -> Result<usize, String> {
    let name = handed.name();
    let dir = dir.join(name.replace([',', ' '], "-"));
    let (mut world, [mut a, mut b], [mut memo, mut like]) = apart((pack, program), &dir)?;
    if handed == Handed::Under {
        like = another(&mut world, &a)?;
    }
    if handed == Handed::Keyless {
        ([a, b], memo) = keyless(&mut world)?;
    } else if handed == Handed::Opened {
        ([_, b], _) = keyless(&mut world)?;
    }
    let row = |world: &mut World| -> Result<serde_json::Value, String> {
        let rows = world.socket.rows("memos")?;
        let held = (rows.into_iter()).find(|row| {
            row["n"] == 0.0 && (row["vault"] == a.as_str() || row["vault"] == b.as_str())
        });
        held.ok_or_else(|| "the deployment holds no memo".to_owned())
    };
    let before = row(&mut world)?;
    (before["_id"].as_str())
        .ok_or("a memo without an id")?
        .clone_into(&mut memo);
    let alice = world.peer_mut(0)?;
    alice.driven.corrupted();
    alice.driven.drive(Vec::new())?;
    world.settle()?;
    if handed == Handed::Left {
        world.refuse(0, true)?;
    }
    let (path, args) = handed.call((&memo, &like, &b));
    let call = asked(&mut world, path, &args)?;
    if handed == Handed::Left {
        world.restart_between(0, true, &|_| Ok(()))?;
        world.refuse(0, false)?;
    }
    listed(&mut world, 0, (&a, &memo))?;
    world.settle()?;
    let ended = if handed == Handed::Left {
        kept(&mut world, path)?
    } else {
        outcome(&mut world, call)?
    };
    let after = row(&mut world)?;
    println!(
        "moved {name}: ends {ended}, stands {}",
        after["vault"] == a.as_str()
    );
    match handed {
        Handed::Heard | Handed::Left | Handed::Nested | Handed::Under | Handed::Remade => Ok(
            usize::from(ended != "EMBEDDED_REJECTED:moved" || after != before),
        ),
        Handed::Keyless => Ok(usize::from(
            ended != "taken"
                || read(&mut world, 0, "vaults:opened", (&b, &memo))?.as_str() != "memo",
        )),
        Handed::Opened => Ok(usize::from(
            ended != "EMBEDDED_INVALID_ARGUMENT:no reason" || after != before,
        )),
        Handed::Like => {
            Ok(usize::from(ended != "taken") + unopened(&mut world, name, (&b, &memo), "memo"))
        }
    }
}

/// Another memo of `vault`, by the id the deployment gave it.
pub(super) fn another(world: &mut World, vault: &str) -> Result<String, String> {
    let args = object(&[
        ("vault", Value::String(vault.to_owned())),
        ("n", Value::Float64(2.0)),
        ("text", Value::String("beside".to_owned())),
    ]);
    world.call(0, CallKind::Mutation, "vaults:memo", &args)?;
    world.settle()?;
    let rows = world.socket.rows("memos")?;
    let made = rows.iter().find(|row| row["n"] == 2.0);
    Ok(made
        .and_then(|row| row["_id"].as_str())
        .ok_or("the deployment holds no second memo")?
        .to_owned())
}

/// The deployment's own mutation moves the memo numbered 0 into `vault` under the text of another
/// memo there, as a move that leaves nothing sealed to the vault it left must.
pub(super) fn place(world: &mut World, vault: &str) -> Result<(), String> {
    let rows = world.socket.rows("memos")?;
    let memo = (rows.iter().find(|row| row["n"] == 0.0)).ok_or("the deployment holds no memo")?;
    let like = (rows
        .iter()
        .find(|row| row["n"] != 0.0 && row["vault"] == vault))
    .ok_or("the vault holds no other memo")?;
    let args = serde_json::json!({ "memo": memo["_id"], "vault": vault, "like": like["_id"] });
    world.socket.write("vaults:place", &args).map(drop)
}

/// The deployment's own mutation moves a memo of A to B: one unless it is refused as `moved` and the
/// memo stands as it did.
fn placed((pack, program, dir): (&str, &str, &Path)) -> Result<usize, String> {
    let (mut world, [_, b], _) = apart((pack, program), &dir.join("placed"))?;
    let before = world.socket.rows("memos")?;
    let memo = before.iter().find(|row| row["n"] == 0.0).ok_or("no memo")?["_id"].clone();
    let answer = world.socket.write(
        "vaults:place",
        &serde_json::json!({ "memo": memo, "vault": b }),
    );
    let refused = answer.err().unwrap_or_default();
    println!("moved placed: refused [{refused}]");
    let stands = world.socket.rows("memos")? == before;
    Ok(usize::from(
        !(refused.contains("EMBEDDED_REJECTED") && refused.contains("moved") && stands),
    ))
}

/// Alice's file rows, 0 and 2 in A and 1 in B, the first of each vault opened by the vault's other
/// member, so that a file Carol cannot open is the move's doing.
fn furnished(world: &mut World, name: &str, [a, b]: [&str; 2]) -> Result<(), String> {
    for (member, vault, n) in [(Some(BOB), a, 0.0), (Some(CAROL), b, 1.0), (None, a, 2.0)] {
        let named = super::ordered::Vault {
            local: Value::String(vault.to_owned()),
            hosted: Value::String(vault.to_owned()),
            secret: Value::Null,
        };
        super::ordered::filed(world, 0, &named, n)?;
        world.settle()?;
        if let Some(member) = member
            && !linked(world, member, (vault, n))?
        {
            return Err(format!(
                "{name}: device {member} opens no file of its vault"
            ));
        }
    }
    Ok(())
}

/// What a row of sealed files names as Alice moves it from A to B.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Files {
    /// A file sealed to A.
    Held,
    /// The same, into a vault that seals nothing.
    Opened,
    /// Another file of A her call names first.
    Under,
    /// A file sealed to A, her call inserting the row in B and deleting it from A.
    Remade,
    /// None as she moves it, and one Bob names meanwhile, sealed to A.
    Met,
    /// None.
    Empty,
    /// A file her call names, sealed to B.
    Renewed,
}

impl Files {
    /// The call that moves the row `id` into `vault`, `like` another row of the vault it leaves.
    fn call(
        self,
        world: &mut World,
        (id, like, vault): (Value, Value, &str),
    ) -> Result<(&'static str, Value), String> {
        let mut args = vec![("id", id), ("vault", Value::String(vault.to_owned()))];
        let path = match self {
            Self::Renewed => {
                args.push(("file", super::ordered::stored(world, 0)?));
                "vaults:moveFiled"
            }
            Self::Under => {
                args.push(("like", like));
                "vaults:moveFileUnder"
            }
            Self::Remade => "vaults:moveFileRemade",
            Self::Held | Self::Opened | Self::Met | Self::Empty => "vaults:moveFile",
        };
        Ok((path, object(&args)))
    }
}

/// Whether the move of a row of `files` ends otherwise than it must: refused
/// `EMBEDDED_INVALID_ARGUMENT`, the row where it stood, while it names a file sealed to A; else
/// taken, and a file it names opened by Carol, a member of B. `handed`, the deployment runs the
/// move, Alice's store emptied.
fn attached(
    (pack, program, dir): (&str, &str, &Path),
    files: Files,
    handed: bool,
) -> Result<usize, String> {
    let name = match files {
        Files::Held => "file held",
        Files::Opened => "file opened",
        Files::Under => "file under",
        Files::Remade => "file remade",
        Files::Met => "file met",
        Files::Empty => "file empty",
        Files::Renewed => "file renewed",
    };
    let dir = dir.join(format!("{}-{handed}", name.replace(' ', "-")));
    let (mut world, [a, b], _) = apart((pack, program), &dir)?;
    furnished(&mut world, name, [&a, &b])?;
    let n = if matches!(files, Files::Met | Files::Empty) {
        let args = object(&[
            ("vault", Value::String(a.clone())),
            ("n", Value::Float64(3.0)),
        ]);
        world.call(0, CallKind::Mutation, "vaults:fileless", &args)?;
        world.settle()?;
        3.0
    } else {
        0.0
    };
    let into = if files == Files::Opened {
        let ([into, _], _) = keyless(&mut world)?;
        into
    } else {
        b.clone()
    };
    let numbered = |world: &mut World, n: f64| -> Result<serde_json::Value, String> {
        let rows = world.socket.rows("sealedFiles")?;
        (rows.into_iter().find(|row| row["n"] == n))
            .ok_or_else(|| "the deployment holds no file row".to_owned())
    };
    let row = |world: &mut World| numbered(world, n);
    let named = |row: &serde_json::Value| -> Result<Value, String> {
        let id = row["_id"].as_str().ok_or("a file row without an id")?;
        Ok(Value::String(id.to_owned()))
    };
    let listing = object(&[("vault", Value::String(a.clone()))]);
    world.loaded(BOB, CallKind::Query, "vaults:attached", &listing)?;
    let id = named(&row(&mut world)?)?;
    let like = named(&numbered(&mut world, 2.0)?)?;
    let (path, args) = files.call(&mut world, (id.clone(), like, &into))?;
    if handed {
        let alice = world.peer_mut(0)?;
        alice.driven.corrupted();
        alice.driven.drive(Vec::new())?;
        world.settle()?;
    } else {
        world.loaded(0, CallKind::Query, "vaults:attached", &listing)?;
        world.refuse(0, true)?;
    }
    let call = asked(&mut world, path, &args)?;
    world.settle()?;
    let away = outcome(&mut world, call)?;
    if files == Files::Met {
        let file = super::ordered::stored(&mut world, BOB)?;
        let named = [
            ("vault", Value::String(a.clone())),
            ("id", id.clone()),
            ("file", file),
        ];
        world.call(BOB, CallKind::Mutation, "vaults:rename", &object(&named))?;
        world.settle()?;
        if row(&mut world)?["file"].is_null() {
            return Err("the deployment did not take bob's file".to_owned());
        }
    }
    world.refuse(0, false)?;
    // A forwarded move is answered once the device's next answers land.
    world.loaded(0, CallKind::Query, "vaults:attached", &listing)?;
    world.settle()?;
    let ended = if away == "unanswered" {
        outcome(&mut world, call)?
    } else {
        away.clone()
    };
    if ended == "unanswered" {
        return Err(format!("{name}: the move was never answered"));
    }
    let moved = row(&mut world)?["vault"] == into.as_str();
    println!("moved {name}, handed {handed}: away {away}, ends {ended}, moved {moved}");
    let stands = match files {
        Files::Held | Files::Opened | Files::Under | Files::Remade => {
            // The deployment answers a call its device's run refuses, which waits for it away
            // (docs/spec/mutations/online.yaml, Deployment, Offline).
            !moved
                && (handed || away == "unanswered")
                && ended == "EMBEDDED_INVALID_ARGUMENT:no reason"
        }
        // Her device answered the move before the deployment refused it, and keeps it under its
        // settlement's code (docs/spec/errors/codes.yaml, Settled).
        Files::Met => {
            let kept = rejected(&mut world, 0, "vaults:fileRevisions", ("file", id))?;
            !moved && kept == ["EMBEDDED_REJECTED"]
        }
        Files::Empty => moved,
        Files::Renewed => moved && linked(&mut world, CAROL, (&b, n))?,
    };
    Ok(usize::from(!stands))
}

/// Whether device `at` opens the file of row `n` of `vault`.
fn linked(world: &mut World, at: usize, (vault, n): (&str, f64)) -> Result<bool, String> {
    let args = object(&[("vault", Value::String(vault.to_owned()))]);
    let rows = world.loaded(at, CallKind::Query, "vaults:attached", &args)?;
    let file = match &rows {
        Some(Value::Array(rows)) => (rows.iter())
            .find(|row| row.get("n") == Some(&Value::Float64(n)))
            .and_then(|row| row.get("file")),
        _ => None,
    };
    let link = object(&[("id", file.ok_or("the vault lists no such file")?.clone())]);
    let shown = world.loaded(at, CallKind::Query, "vaults:link", &link);
    Ok(matches!(shown, Ok(Some(Value::String(_)))))
}

/// The code and reason of each refused call of `path` Alice's device keeps
/// (docs/spec/mutations/revisions.yaml, Called).
fn kept(world: &mut World, path: &str) -> Result<String, String> {
    let called = world.call(0, CallKind::Query, "vaults:called", &object(&[]))?;
    let page = called
        .get("page")
        .and_then(Value::as_array)
        .unwrap_or_default();
    Ok(page
        .iter()
        .filter(|each| each.get("path").and_then(Value::as_str) == Some(path))
        .map(|each| {
            let code = super::oracle::rejected(each).unwrap_or_default();
            let reason = ["data", "failure", "data", "reason"]
                .iter()
                .try_fold(each, |held, name| held.get(name))
                .and_then(Value::as_str)
                .unwrap_or("no reason");
            format!("{code}:{reason}")
        })
        .collect::<Vec<_>>()
        .join(","))
}

/// Alice, out of the deployment's reach, writes a memo in A, moves it and the one the deployment
/// holds to B, and labels the second. The writes told Carol of either, and those told Bob past what
/// he may hear, the unanswered memo's insert and that each left; the reads of the unanswered memo on
/// her own device that miss it in B; then, once the deployment took them all, the lists and labels
/// wrong on the three devices.
fn taken((pack, program, dir): (&str, &str, &Path)) -> Result<(usize, usize, usize), String> {
    let (mut world, [a, b], [memo, beside]) = apart((pack, program), &dir.join("taken"))?;
    world.refuse(0, true)?;
    world.streamed = Some(Vec::new());
    let args = object(&[
        ("vault", Value::String(a.clone())),
        ("n", Value::Float64(2.0)),
        ("text", Value::String("unanswered".to_owned())),
    ]);
    let Value::String(born) = world.call(0, CallKind::Mutation, "vaults:memo", &args)? else {
        return Err("vaults:memo answered no id".to_owned());
    };
    world.settle()?;
    if told(&world, (None, BOB), &born).0.is_empty() {
        return Err("bob heard nothing of the memo alice wrote in his vault".to_owned());
    }
    let mut early = told(&world, (None, CAROL), &born).0.len();
    world.streamed = Some(Vec::new());
    world.call(
        0,
        CallKind::Mutation,
        "vaults:moveEach",
        &each(&[(&memo, &b), (&born, &b)]),
    )?;
    world.settle()?;
    let unseen = mislabelled(&mut world, (0, "taken, unanswered"), (&b, &born), "none")?;
    for of in [&memo, &beside] {
        relabel(&mut world, 0, of, "alices-label")?;
    }
    world.settle()?;
    if told(&world, (None, CAROL), &beside).0.is_empty() {
        return Err("carol heard nothing of the vault alice wrote in".to_owned());
    }
    for of in [&memo, &born] {
        let (carol, carol_unread) = told(&world, (None, CAROL), of);
        let (bob, bob_unread) = told(&world, (None, BOB), of);
        if !bob.iter().any(left) {
            return Err("bob was not told a memo left".to_owned());
        }
        early += carol.len() + carol_unread + bob_unread;
        early += bob.iter().filter(|write| !left(write)).count();
    }
    world.streamed = None;
    world.refuse(0, false)?;
    let hosted: Vec<String> = [0.0, 2.0]
        .iter()
        .map(|n| {
            (world.socket.rows("memos")?.iter())
                .find(|row| row["n"] == *n && row["vault"] == b.as_str())
                .and_then(|row| row["_id"].as_str().map(str::to_owned))
                .ok_or_else(|| "the deployment did not take a move".to_owned())
        })
        .collect::<Result<_, String>>()?;
    let mut wrong = 0;
    for of in [&memo, &born] {
        wrong += usize::from(listed(&mut world, BOB, (&a, of))? != Some(false));
        wrong += usize::from(listed(&mut world, CAROL, (&b, of))? != Some(true));
    }
    for ((of, label), theirs) in [(&memo, "alices-label"), (&born, "none")]
        .into_iter()
        .zip(&hosted)
    {
        wrong += mislabelled(&mut world, (0, "taken, alice"), (&b, of), label)?;
        wrong += mislabelled(&mut world, (CAROL, "taken, carol"), (&b, theirs), label)?;
    }
    println!("moved taken: {early} writes told early, {wrong} reads wrong once taken");
    Ok((early, unseen, wrong))
}

/// Alice moves a memo from A to B and labels it before the move's answer reaches her; her device
/// takes that answer and drops, the label unsent. Carol, in B, then rewrites the memo's text out of
/// the deployment's reach, which Alice hears by their link: the reads of the memo on Alice's device
/// that miss her label, before Carol's frame, after it and once reopened.
fn crossed((pack, program, dir): (&str, &str, &Path)) -> Result<usize, String> {
    let dir = dir.join("crossed");
    let (mut world, pay) = opened(pack, program, &dir)?;
    let mut carol = super::Peer::new("carol", 2, super::Driven::apart(pack, &dir.join("carol"))?);
    carol.token = super::token("carol");
    carol.boot()?;
    world.peers.push(carol);
    world.settle()?;
    let [a, b] = <[String; 2]>::try_from(vaults(&mut world, &pay, (2, 1), "moved")?)
        .map_err(|_| "not two vaults".to_owned())?;
    joined(&mut world, 1, (&b, 1))?;
    let [memo, _] = memos(&mut world, [&a, &a])?;
    ran(world.peer_mut(0)?, "vaults:moveEach", &each(&[(&memo, &b)]))?;
    world.socket.seat(world.peer(0)?.session);
    let peer = world.peers.first_mut().ok_or("no such device")?;
    let answers = world
        .socket
        .answering_late(&mut peer.driven, &|asked| matches!(asked, "push" | "query"))?;
    if answers.is_empty() {
        return Err("the deployment answered no move".to_owned());
    }
    let label = object(&[
        ("memo", Value::String(memo.clone())),
        ("label", Value::String("alices-label".to_owned())),
    ]);
    ran(world.peer_mut(0)?, "vaults:relabel", &label)?;
    world.peer_mut(0)?.driven.drive(answers)?;
    world.peer_mut(0)?.driven.wire.clear();
    world.refuse(0, true)?;
    if listed(&mut world, 1, (&b, &memo))? != Some(true) {
        return Err("carol does not hold the memo the deployment moved".to_owned());
    }
    let landed = mislabelled(
        &mut world,
        (0, "crossed, landed"),
        (&b, &memo),
        "alices-label",
    )?;
    world.refuse(1, true)?;
    world.streamed = Some(Vec::new());
    let text = object(&[
        ("memo", Value::String(memo.clone())),
        ("vault", Value::String(b.clone())),
        ("text", Value::String("carols-text".to_owned())),
        ("run", Value::String("moved-crossed".to_owned())),
    ]);
    world.call(1, CallKind::Mutation, "vaults:rewriteFlagged", &text)?;
    world.settle()?;
    let told = world.streamed.take().unwrap_or_default();
    let names = |bytes: &[u8]| {
        bytes
            .windows(memo.len())
            .any(|part| part == memo.as_bytes())
    };
    if !told
        .iter()
        .any(|(from, to, bytes)| (*from, *to) == (1, 0) && names(bytes))
    {
        return Err("alice did not hear carol's text".to_owned());
    }
    let heard = mislabelled(
        &mut world,
        (0, "crossed, heard"),
        (&b, &memo),
        "alices-label",
    )?;
    world.restart_between(0, true, &|_| Ok(()))?;
    let reopened = mislabelled(
        &mut world,
        (0, "crossed, reopened"),
        (&b, &memo),
        "alices-label",
    )?;
    Ok(landed + heard + reopened)
}

/// Mutation `name` run on `peer`, which takes no turn: what it sends stays on its wire.
/// Its answer may wait there behind her lists' (docs/spec/runtime/kernel.yaml, Released).
pub(super) fn ran(peer: &mut super::Peer, name: &str, args: &Value) -> Result<(), String> {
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
        None if peer.driven.wire.iter().any(|effect| {
            matches!(effect, CoreEffect::Send { message, .. }
                if message.contains("embedded:push") && message.contains(name))
        }) =>
        {
            Ok(())
        }
        other => Err(format!("{name} did not run: {other:?}")),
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

/// A gate's item, name and unit, and what was measured of it.
type Measured = (&'static str, &'static str, &'static str, u64);

/// The gates of moves the deployment decides at once, several in a call or against a co-member's.
fn decided(at: (&str, &str, &Path)) -> Result<Vec<Measured>, String> {
    let swapped = swapped(at)?;
    let first = contested(at, 0, HELD)?;
    let second = contested(at, 1, HELD)?;
    let grown = contested(at, 0, 10 * HELD)?;
    let returned = returned(at, Mover::Device)? + returned(at, Mover::Deployment)?;
    let outranked = outranked(at, Before::Stayed)?
        + outranked(at, Before::Moved)?
        + outranked(at, Before::Removed)?;
    let refused = refused(at, false)? + refused(at, true)?;
    let mut dropped = (0, 0, 0);
    for (labels, refused) in [
        (&["first"][..], false),
        (&["first", "second"], false),
        (&[], true),
        (&["first"], true),
    ] {
        let (lagging, after) = self::dropped(at, labels, refused)?;
        if refused {
            dropped.1 += lagging;
        } else {
            dropped.0 += lagging;
        }
        dropped.2 += after;
    }
    let relabelled = relabelled(at)?;
    let merged = merged(at, Meanwhile::Stays)?
        + merged(at, Meanwhile::Moves)?
        + merged(at, Meanwhile::MovesAndWrites)?;
    Ok(vec![
        (
            "",
            "two memos one call swaps between two vaults, then swaps back, each list where the call put it on their mover's device, offline, reopened offline and once returned",
            "wrong lists",
            count(swapped),
        ),
        (
            "",
            "a memo moved in one call with another, whose own move alone lost to a co-member's, still lists in the vault it entered on its mover's device",
            "wrong lists",
            count(first.0 + second.0),
        ),
        (
            "P7",
            "rooms: two devices' moves of one memo, met at once, visit only the rooms it moved between",
            "rooms more the devices visit as they meet, for ten times the vaults beside",
            grown.1.saturating_sub(first.1),
        ),
        (
            "",
            "a memo labelled in a vault as it left, labelled again elsewhere and returned, shows the later label to a member offline",
            "wrong labels",
            count(returned),
        ),
        (
            "",
            "a co-member's label of a memo in the vault it moved to shows over the one it moved there with, offline",
            "wrong labels",
            count(outranked),
        ),
        (
            "",
            "a memo whose second move is refused stands where its first left it under the label its mover's device still waits on",
            "wrong labels",
            count(refused),
        ),
        (
            "P5",
            "a memo its device's list dropped while labels of it waited stands whole under the last of them once the deployment took them, until a list answers",
            "wrong labels",
            count(dropped.0),
        ),
        (
            "P5",
            "and leaves the device where the deployment refused a move of it behind them",
            "wrong reads",
            count(dropped.1),
        ),
        (
            "P5",
            "and once that list answers without it",
            "wrong reads",
            count(dropped.2),
        ),
        (
            "P5",
            "and under a co-member's later label heard by their link before that list answers",
            "wrong labels",
            count(relabelled),
        ),
        (
            "",
            "a line the deployment refused leaves a memo another member moved meanwhile to a vault its writer is not in",
            "wrong reads",
            count(merged),
        ),
    ])
}

/// The gates of moves that wait for the deployment: what they tell the vaults' members, and what
/// their mover's device shows and sends.
fn undecided(at: (&str, &str, &Path)) -> Result<Vec<Measured>, String> {
    let mut waiting = (0, 0, 0);
    for ends in [Ends::Taken, Ends::Refused, Ends::Returned, Ends::Emptied] {
        let (early, unsent, wrong) = self::waiting(at, ends)?;
        waiting = (waiting.0 + early, waiting.1 + unsent, waiting.2 + wrong);
    }
    let unopened = self::unopened_vault(at)?;
    let unfiled = self::unfiled_refusal(at)?;
    let arrived = arrived(at)?;
    let crossed = crossed(at)?;
    let taken = taken(at)?;
    let unanswered = unanswered(at)?;
    let between = labelled_between(at)?;
    let mut onward = (0, 0);
    for (copied, last) in [(true, 2), (true, 0), (false, 2), (false, 0)] {
        let (early, hidden) = self::onward(at, copied, last)?;
        onward = (onward.0 + early, onward.1 + hidden);
    }
    let theirs = theirs(at, (0, 1))? + theirs(at, (1, 0))?;
    Ok(vec![
        (
            "P5",
            "a memo the deployment has not answered shows in the vault it moved to on its mover's device, labelled there and its app opened again",
            "wrong reads",
            count(unanswered.0),
        ),
        (
            "P5",
            "and once the deployment answers, the memo and the label stand in that vault on the device and at the deployment",
            "wrong reads",
            count(unanswered.1 + between.1),
        ),
        (
            "P5",
            "a label of a memo moved before the deployment answered it stays on its mover's device as the memo's own answer comes first, and once reopened",
            "wrong labels",
            count(between.0),
        ),
        (
            "P6",
            "a memo's mover tells the members of the vault it leaves only that it left, and those of the vault it enters nothing, until the deployment takes the move",
            "writes of a memo told a peer",
            count(arrived.0 + taken.0),
        ),
        (
            "P6",
            "and no more as it moves on or back while the first move waits, is written before and after, and its mover's app opens again",
            "writes of a memo told a peer",
            count(onward.0 + waiting.0),
        ),
        (
            "P6",
            "a memo a member wrote and moved, both unanswered, is told to no member of the new vault alone, by them or by a device that heard it, which shows it nowhere there",
            "wrong reads and writes told",
            count(theirs),
        ),
        (
            "P5",
            "every write of a moved memo, sent before its move was or after, reaches the deployment as the move is taken, refused or undone",
            "writes the deployment lacks",
            count(waiting.1),
        ),
        (
            "P5",
            "a moved memo shows where its mover put it under what they wrote on their device, reopened too, and where the deployment left it once answered, there and on a member's",
            "wrong reads",
            count(onward.1 + waiting.2 + arrived.1 + taken.1 + taken.2),
        ),
        (
            "P5",
            "a memo on a device that never read its vault's row, asked offline whether it stands in the vault its app names by the hosted id, answers as the deployment does",
            "wrong reads",
            count(unopened),
        ),
        (
            "P5",
            "a move an emptied store replays, refused before its memo lands there again, is among the memo's revisions once it has",
            "refusals missing",
            count(unfiled),
        ),
        (
            "P5",
            "a label its writer's device waits on stays on it as a co-member's write of the moved memo arrives over their link, and once reopened",
            "wrong labels",
            count(crossed),
        ),
    ])
}

/// The moves that leave a row under what is sealed to the vault it left.
fn sealed_apart(at: (&str, &str, &Path)) -> Result<Vec<Measured>, String> {
    let own = placed(at)?;
    let under = handed(at, Handed::Under)?;
    let remade = handed(at, Handed::Remade)?;
    let files = attached(at, Files::Held, false)?
        + attached(at, Files::Held, true)?
        + attached(at, Files::Met, false)?;
    let opened = attached(at, Files::Opened, false)? + attached(at, Files::Opened, true)?;
    let swapped = attached(at, Files::Under, false)? + attached(at, Files::Under, true)?;
    let reinserted = attached(at, Files::Remade, false)? + attached(at, Files::Remade, true)?;
    let unsealed = attached(at, Files::Empty, false)? + attached(at, Files::Renewed, false)?;
    Ok(vec![
        (
            "P5",
            "a sealed memo the deployment's own mutation moves is refused as moved, its transaction rolled back",
            "moves not refused",
            count(own),
        ),
        (
            "P5",
            "and so is one its mover's device hands to the deployment, given another text of the vault it leaves first",
            "moves not refused",
            count(under),
        ),
        (
            "P5",
            "and so is one handed over as an insert in the vault it enters and a delete from the one it leaves",
            "moves not refused",
            count(remade),
        ),
        (
            "P5",
            "a row naming a sealed file is refused a move to another vault, on its mover's device, handed to the deployment, or once a co-member named the file while the move waited",
            "moves not refused",
            count(files),
        ),
        (
            "P5",
            "and so is one moved to a vault that seals nothing, on its mover's device or handed to the deployment",
            "moves not refused",
            count(opened),
        ),
        (
            "P5",
            "and so is one its call first gives another file of the vault it leaves, on its mover's device or handed to the deployment",
            "moves not refused",
            count(swapped),
        ),
        (
            "P5",
            "and so is one moved as an insert in the vault it enters and a delete from the one it leaves, on its mover's device or handed to the deployment",
            "moves not refused",
            count(reinserted),
        ),
        (
            "P1",
            "and one naming no file moves, as does one its call gives a file sealed to the vault it enters, which that vault's member opens",
            "wrong moves",
            count(unsealed),
        ),
    ])
}

/// The gates over moves of a memo whose sealed text a co-member rewrote and the deployment lacks.
fn sealed_again(at: (&str, &str, &Path)) -> Result<Vec<Measured>, String> {
    let mut resealed = (0, 0, 0);
    for texts in [
        Texts::Theirs,
        Texts::Own,
        Texts::Labelled,
        Texts::Reopened,
        Texts::Onward,
    ] {
        let (untaken, lost, wrong) = self::resealed(at, texts)?;
        resealed = (resealed.0 + untaken, resealed.1 + lost, resealed.2 + wrong);
    }
    let held = started(at, Starts::Reopened)? + started(at, Starts::Away)?;
    let unheld =
        handed(at, Handed::Heard)? + handed(at, Handed::Nested)? + handed(at, Handed::Opened)?;
    let left = handed(at, Handed::Left)?;
    let landed = handed(at, Handed::Like)? + handed(at, Handed::Keyless)?;
    Ok(vec![
        (
            "P5",
            "a memo moved as its mover's app opens again, or away from the deployment, opens in its new vault to its text or is kept refused",
            "texts sealed to the vault it left",
            count(held),
        ),
        (
            "P5",
            "a move its device hands to the deployment, for it does not hold the memo, is refused as moved, by itself or nested, or as invalid into a vault that seals nothing, and writes nothing",
            "moves not refused",
            count(unheld),
        ),
        (
            "P5",
            "and once no caller is left is kept on that device as a rejected revision with its code",
            "refusals not kept",
            count(left),
        ),
        (
            "P1",
            "and lands where it leaves no text sealed to the vault it left: the memo written first with text of the vault it enters, or moved between vaults that seal nothing",
            "wrong moves and texts",
            count(landed),
        ),
        (
            "P1",
            "a member's move of a memo lands though a co-member's rewrite of its sealed text, heard over their link, still waits for the deployment",
            "moves the deployment did not take",
            count(resealed.0),
        ),
        (
            "P5",
            "and that move and that rewrite are each taken or kept on their writer's device as a rejected revision with its code",
            "writes neither taken nor kept",
            count(resealed.1),
        ),
        (
            "P6",
            "and in its new vault the memo opens to the text the deployment held or its mover wrote, never to the co-member's, before they return and after",
            "wrong texts",
            count(resealed.2),
        ),
    ])
}

pub(in crate::scale) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale moved <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = scratch(args.get(2), "moved");
    let at = (pack.as_str(), program.as_str(), &*dir);
    // Printed before the moves run, which end the whole run where one fails.
    let mut pass = match turned(at) {
        Ok(found) => bench_trace::exact(
            "P8",
            "a co-member's label heard over the link, which turns a list to a vault whose memo the device never read, leaves the list the deployment's answer until the next lands (docs/spec/queries/watches.yaml, Rebuilt)",
            "answers of the label with no memo under it",
            count(found),
            0,
        ),
        Err(error) => {
            eprintln!("RED turned: {error}");
            false
        }
    };
    pass &= match lined(at, true).and_then(|heard| Ok(heard + lined(at, false)?)) {
        Ok(found) => bench_trace::exact(
            "P9",
            "a co-member's rewrite of a line of theirs the deployment took, heard over the link before that line lands or after, under no index, shows on that line offline, once the device has read the deployment since, and once it lands (docs/spec/sync/peers.yaml, Tied)",
            "reads that miss the rewrite",
            count(found),
            0,
        ),
        Err(error) => {
            eprintln!("RED lined: {error}");
            false
        }
    };
    pass &= shelves(at);
    for (ends, gate) in [
        (
            Begun::Taken,
            "a co-member's first line of a memo whose list no write has started, heard over the link, shows offline and once the devices return (docs/spec/sync/peers.yaml, Placed)",
        ),
        (
            Begun::Refused,
            "the same line, refused, leaves the memo's row with no key for the list on either device (docs/spec/fields/log.yaml, Removed)",
        ),
        (
            Begun::Removed,
            "a removal of a memo's list, refused, leaves the list as it stood on either device (docs/spec/fields/log.yaml, Removed)",
        ),
        (
            Begun::Restated,
            "a first line refused after the deployment took an empty list leaves the empty list on either device (docs/spec/fields/log.yaml, Removed)",
        ),
        (
            Begun::Unstated,
            "a removal refused after the deployment took another leaves no key for the list on either device (docs/spec/fields/log.yaml, Removed)",
        ),
    ] {
        pass &= match begun(at, ends) {
            Ok(found) => bench_trace::exact(
                "P9",
                gate,
                "reads that show the lines otherwise",
                count(found),
                0,
            ),
            Err(error) => {
                eprintln!("RED {gate}: {error}");
                false
            }
        };
    }
    let ran = decided(at).and_then(|mut gates| {
        gates.extend(undecided(at)?);
        gates.extend(sealed_again(at)?);
        gates.extend(sealed_apart(at)?);
        Ok(gates)
    });
    let gates = match ran {
        Ok(gates) => gates,
        Err(error) => {
            eprintln!("RED moved: {error}");
            return ExitCode::FAILURE;
        }
    };
    for (item, gate, unit, found) in gates {
        pass &= bench_trace::exact(item, gate, unit, found, 0);
    }
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
