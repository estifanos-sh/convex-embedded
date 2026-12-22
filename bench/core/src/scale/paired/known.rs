//! `known <notes pack> <pack> <socket> [dir]`: what a held page's reads hand a device reopened from its
//! store, real kernel cores over the notes demo's pack and the bench application's deployment in
//! process, as `spaced.rs` and `dormant.rs` play them.
//!
//! Gated, over the notes demo: Alice holds her space list over `n` spaces as the app does,
//! relaunches and opens it again, then creates one more space. The bytes the create's rerun hands
//! her device, per row the page returns, are under half of what the first open handed per row:
//! the reopened watch names the fingerprints its page holds, so each row she held comes back as
//! its member alone. Gated, over the bench application: Alice relaunches holding a list, and the
//! deployment edits one of its rows away and back, so the watch's answer names that row alone
//! under the fingerprint it named as it subscribed, which the page replaced meanwhile: the list
//! shows the edit, then a newer answer shows the row's first body again, and no failure is traced
//! (docs/spec/sync/pages.yaml, Known; principles.Cost).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bench_trace::gate;
use binding::{CallKind, CoreAnswer, CoreInput};
use value::Value;

use super::{Driven, Peer, Socket, World, object, paginated, request, token};

const SPACES: u32 = 41;
const LIST: u32 = 42;
const ALICE: u32 = 1;
const SPACED: u64 = 100;

/// The bytes of the page answers handed Alice's device so far.
fn handed(world: &mut World) -> Result<u64, String> {
    Ok(world
        .socket
        .handed(ALICE)?
        .get("open")
        .copied()
        .unwrap_or(0))
}

fn create(world: &mut World, at: u64) -> Result<(), String> {
    world
        .call(
            0,
            CallKind::Mutation,
            "spaces:create",
            &object(&[
                ("kind", Value::String("private".to_owned())),
                ("name", Value::String(format!("Team {at}"))),
            ]),
        )
        .map(|_| ())
}

fn watched(world: &mut World, watch: u32, name: &str, args: &Value) -> Result<(), String> {
    let peer = world.peers.first_mut().ok_or("no such device")?;
    let provider = peer.provider;
    peer.driven.drive(vec![CoreInput::Watch {
        watch,
        provider,
        request: request(CallKind::Query, name, args),
        hosted: true,
    }])?;
    world.settle()
}

fn relaunched(world: &mut World) -> Result<(), String> {
    world.relaunched(0, true, &mut |mut driven| {
        driven.relaunch_between(true, &|_| Ok(()))?;
        Ok(driven)
    })?;
    world.settle()
}

/// The bytes Alice's list over `spaces` spaces handed her device at its first open, at its open
/// once she relaunched, and at the rerun of one more create.
fn reopened(pack: &str, program: &str, dir: &Path, spaces: u64) -> Result<[u64; 3], String> {
    let mut world = World::on(Socket::serving(program, "notes", 0)?);
    let dir = dir.join(format!("known-{spaces}"));
    let mut alice = Peer::new("alice", ALICE, Driven::apart(pack, &dir)?);
    alice.token = token("alice");
    alice.boot()?;
    world.peers.push(alice);
    world.settle()?;
    for at in 0..spaces {
        create(&mut world, at)?;
    }
    world.settle()?;
    let listing = paginated(&[]);
    let before = handed(&mut world)?;
    watched(&mut world, SPACES, "spaces:list", &listing)?;
    let opened = handed(&mut world)?;
    relaunched(&mut world)?;
    watched(&mut world, SPACES, "spaces:list", &listing)?;
    let again = handed(&mut world)?;
    create(&mut world, spaces)?;
    world.settle()?;
    let rerun = handed(&mut world)?;
    world.socket.close();
    std::fs::remove_dir_all(&dir).ok();
    Ok([opened - before, again - opened, rerun - again])
}

/// The `n` and body of each row a list's answer returns.
fn rows(answer: &CoreAnswer) -> Option<Rows> {
    let CoreAnswer::Returned { value } = answer else {
        return None;
    };
    Some(
        Value::decode(value)
            .ok()?
            .as_array()?
            .iter()
            .filter_map(|row| {
                let Value::Float64(n) = row.get("n")? else {
                    return None;
                };
                Some((*n, row.get("body")?.as_str()?.to_owned()))
            })
            .collect(),
    )
}

/// The `n` and body of each row of a list's answer.
type Rows = Vec<(f64, String)>;

/// What Alice's list showed as the deployment edited a row she held away and back after her
/// relaunch.
struct Reverted {
    /// The list's last answer once the row was edited away.
    edited: Option<Rows>,
    /// The list's last answer once the row was edited back, where it came after `edited`.
    last: Option<Rows>,
    /// The failures her core traced or ended with.
    failed: Vec<String>,
}

/// How many answers Alice's list published, and the rows of the last.
fn listed(world: &World) -> Result<(usize, Option<Rows>), String> {
    let answers = world
        .peer(0)?
        .driven
        .published
        .iter()
        .flatten()
        .filter(|publication| publication.subscribers.contains(&LIST))
        .filter_map(|publication| publication.answer.as_ref())
        .collect::<Vec<_>>();
    Ok((
        answers.len(),
        answers.last().and_then(|answer| rows(answer)),
    ))
}

fn reverted(pack: &str, program: &str, dir: &Path) -> Result<Reverted, String> {
    let mut world = World::open(program)?;
    let dir = dir.join("known-reverted");
    let mut alice = Peer::new("alice", ALICE, Driven::apart(pack, &dir)?);
    alice.boot()?;
    world.peers.push(alice);
    world.settle()?;
    let insert = |world: &mut World, n: u32, body: &str| {
        world.socket.write(
            "reads:insert",
            &serde_json::json!({ "run": "known", "n": n, "body": body }),
        )
    };
    let row = insert(&mut world, 1, "x")?;
    let row = row.as_str().ok_or("the insert returned no id")?.to_owned();
    insert(&mut world, 2, "y")?;
    let listing = object(&[("run", Value::String("known".to_owned()))]);
    watched(&mut world, LIST, "reads:listed", &listing)?;
    relaunched(&mut world)?;
    watched(&mut world, LIST, "reads:listed", &listing)?;
    let mut edit = |body: &str| -> Result<(usize, Option<Rows>), String> {
        world.socket.write(
            "reads:edit",
            &serde_json::json!({ "id": row, "body": body }),
        )?;
        world.settle()?;
        listed(&world)
    };
    let (seen, edited) = edit("z")?;
    let (now, last) = edit("x")?;
    let peer = world.peer(0)?;
    let failed = peer.traces.iter().chain(&peer.ended).cloned().collect();
    world.socket.close();
    std::fs::remove_dir_all(&dir).ok();
    Ok(Reverted {
        edited,
        last: last.filter(|_| now > seen),
        failed,
    })
}

pub(in crate::scale) fn run(args: &[String]) -> ExitCode {
    let (Some(notes), Some(pack), Some(program)) = (args.first(), args.get(1), args.get(2)) else {
        eprintln!("usage: bench-core scale known <notes pack> <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(3).map_or_else(
        || std::env::temp_dir().join("device-harness/known"),
        PathBuf::from,
    );
    let measured = reopened(notes, program, &dir, SPACED)
        .and_then(|bytes| Ok((bytes, reverted(pack, program, &dir)?)));
    let (
        [opened, again, rerun],
        Reverted {
            edited,
            last,
            failed,
        },
    ) = match measured {
        Ok(measured) => measured,
        Err(error) => {
            eprintln!("known: {error}");
            return ExitCode::FAILURE;
        }
    };
    let shown = |rows: &Option<Rows>| {
        rows.iter()
            .flatten()
            .map(|(_, body)| body.as_str())
            .collect::<Vec<_>>()
            .join(",")
    };
    eprintln!(
        "known: open {opened} bytes over {SPACED} spaces, reopen {again}, rerun {rerun}; \
         edited list [{}], reverted list [{}], failures [{}]",
        shown(&edited),
        shown(&last),
        failed.join("; ")
    );
    let cheap = 2 * rerun * SPACED < opened * (SPACED + 1);
    println!(
        "{}",
        gate(
            "P7",
            "known: a reopened page's rerun hands each row it holds as its member alone",
            "rerun bytes a row, against the open's",
            (SPACED, SPACED + 1),
            (opened, rerun),
            "rerun < open / 2",
            cheap,
        )
    );
    let list = |body: &str| Some(vec![(1.0, body.to_owned()), (2.0, "y".to_owned())]);
    let read = edited == list("z") && last == list("x") && failed.is_empty();
    println!(
        "{}",
        gate(
            "P8",
            "known: a watch naming a row alone under a print its page replaced reads it again",
            "failures traced, rows the newer answer shows",
            (0, 2),
            (
                failed.len() as u64,
                last.as_ref().map_or(0, Vec::len) as u64
            ),
            "no failure, the edit shown and then the first body in a newer answer",
            read,
        )
    );
    if cheap && read {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
