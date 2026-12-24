//! `aged <pack> <socket> <store> [write|open]`: a store one build wrote, opened by another
//! (docs/spec/storage/layout.md, Emptied; docs/spec/storage/migration.md), over the bench
//! application's deployment in process as `paired.rs` plays it.
//!
//! `write` leaves in `<store>/<n>`, at `n` and `10n`, a closed store whose unsent writes the
//! deployment lacks, the host's slots and markers beside it (`host.json`) and the deployment's
//! tables (`tables.json`). Alice's vault seats Bob and `n` notes of hers have landed; offline she
//! sets the `run` of each note, creates `n` more, writes `n` memos sealed to the vault, `n` memos
//! the deployment will refuse, `n` rows of a local table, and removes Bob.
//!
//! `open` runs under any build over a copy of such a store. It opens offline, then online: each
//! write is missing where the deployment neither took it nor refused it to the device, twice where
//! the deployment holds it more than once. The binary, pack and socket are one build's; the store
//! may be any other's. With neither named, one build does both.

#![expect(
    clippy::use_debug,
    reason = "a red row says what each store ended with"
)]

use std::path::Path;
use std::process::ExitCode;

use bench_trace::gate;
use binding::CallKind;
use value::Value;

use super::ordered::{booted, member, opened};
use super::{Peer, World, object};
use crate::scale::device::{Driven, entropy_past};
use crate::scale::heavy::Socket;
use crate::scale::scratch;

const ITEM: &str = "core aged store";
const RUN: &str = "aged";
const N: u32 = 4;
/// Past every core's open, turn and deployment draw of the process that wrote the store: one drawn
/// again would mint an id the store or the deployment holds.
const OPENS: u64 = 1 << 20;
const STEP: u32 = 1 << 20;

fn text(text: impl Into<String>) -> Value {
    Value::String(text.into())
}

fn count(count: u32) -> Value {
    Value::Float64(f64::from(count))
}

fn memo(vault: &Value, n: u32, run: Option<&str>) -> Value {
    let mut fields = vec![
        ("vault", vault.clone()),
        ("n", count(n)),
        ("text", text(format!("memo {n}"))),
    ];
    fields.extend(run.map(|run| ("run", text(run))));
    object(&fields)
}

fn written(pack: &str, program: &str, to: &Path, n: u32) -> Result<(), String> {
    let scratch = scratch(None, "aged");
    let mut world = booted(pack, program, &scratch, &["bob"])?;
    let vault = opened(&mut world, 1, RUN)?;
    let bob = member(&mut world, &vault.local, "bob")?;
    let notes = (0..n)
        .map(|_| world.call(0, CallKind::Mutation, "notes:create", &object(&[])))
        .collect::<Result<Vec<_>, _>>()?;
    world.settle()?;
    world.network(0, false)?;
    let mut call = |name: &str, args: &Value| world.call(0, CallKind::Mutation, name, args);
    for (at, note) in notes.into_iter().enumerate() {
        let run = text(format!("edited {at}"));
        call("notes:rerun", &object(&[("id", note), ("run", run)]))?;
    }
    for at in 0..n {
        let born = [
            ("run", text(format!("made {at}"))),
            ("text", text("offline")),
            ("items", count(1)),
        ];
        call("notes:born", &object(&born))?;
        call("vaults:memo", &memo(&vault.local, at, None))?;
        call("vaults:memo", &memo(&vault.local, n + at, Some(RUN)))?;
    }
    let local = object(&[("title", text(RUN)), ("n", count(n))]);
    call("local/finds:addMany", &local)?;
    let removal = object(&[("vault", vault.local.clone()), ("user", text(bob))]);
    call("vaults:remove", &removal)?;
    std::fs::remove_dir_all(to).ok();
    std::fs::create_dir_all(to).map_err(|error| error.to_string())?;
    let tables = std::path::absolute(to.join("tables.json")).map_err(|error| error.to_string())?;
    world.socket.export(&tables)?;
    let alice = world.peer(0)?;
    let host = serde_json::json!({ "slots": alice.slots, "markers": alice.markers });
    std::fs::write(to.join("host.json"), host.to_string()).map_err(|error| error.to_string())?;
    world.restart_between(0, false, &|db| super::copied::backup(db, to))?;
    world.socket.close();
    Ok(())
}

/// What became of the writes a store held.
#[derive(Default)]
struct Aged {
    /// Notes' `run`s, notes, memos and a removal the deployment neither took nor refused.
    missing: u64,
    /// Writes to be refused of which the device heard no refusal.
    unheard: u64,
    /// Notes and memos the deployment holds beyond the one each write makes.
    twice: u64,
    /// Rows of the local table the device lacks.
    local: u64,
    /// Whether the open emptied the store.
    emptied: u64,
}

fn aged(pack: &str, program: &str, from: &Path, dir: &Path, n: u32) -> Result<Aged, String> {
    super::copied::backup(&from.join("device.db"), dir)?;
    let host = std::fs::read(from.join("host.json")).map_err(|error| error.to_string())?;
    let host: serde_json::Value =
        serde_json::from_slice(&host).map_err(|error| error.to_string())?;
    let unread = |error: serde_json::Error| error.to_string();
    entropy_past(OPENS);
    let mut world = World::on(Socket::serving(program, "bench", OPENS)?);
    let tables =
        std::path::absolute(from.join("tables.json")).map_err(|error| error.to_string())?;
    world.socket.import(&tables)?;
    let run = serde_json::json!({ "run": RUN });
    world.socket.write("notes:flag", &run)?;
    let mut alice = Peer::new("alice", 1, Driven::over(pack, dir, STEP)?);
    alice.slots = serde_json::from_value(host["slots"].clone()).map_err(unread)?;
    alice.markers = serde_json::from_value(host["markers"].clone()).map_err(unread)?;
    alice.online = false;
    alice.boot()?;
    world.peers.push(alice);
    world.settle()?;
    world.network(0, true)?;
    let mut found = Aged::default();
    let mut holds = |held: usize| {
        found.missing += u64::from(held == 0);
        found.twice += held.saturating_sub(1) as u64;
    };
    let notes = world.socket.rows("notes")?;
    let memos = world.socket.rows("memos")?;
    for at in 0..n {
        for run in [format!("edited {at}"), format!("made {at}")] {
            holds(notes.iter().filter(|row| row["run"] == run).count());
        }
        let held = |row: &&serde_json::Value| row["n"].as_f64() == Some(f64::from(at));
        holds(memos.iter().filter(held).count());
    }
    let seated = world.socket.rows("vaultMembers")?;
    let bob =
        |row: &serde_json::Value| (row["user"].as_str()).is_some_and(|user| user.contains("bob"));
    found.missing += u64::from(seated.iter().any(bob));
    let peer = world.peer(0)?;
    let refused = |held: &&String| held.starts_with("vaults:memo ");
    let heard = peer.rejections.iter().filter(refused).count() as u64;
    found.unheard = u64::from(n).saturating_sub(heard);
    found.emptied = peer.driven.core.empties();
    world.network(0, false)?;
    let local = world.call(0, CallKind::Query, "local/finds:ids", &object(&[]))?;
    let local = local.as_array().map_or(0, |rows| rows.len() as u64);
    found.local = u64::from(n).saturating_sub(local);
    if found.missing + found.unheard + found.twice + found.local > 0 {
        let peer = world.peer(0)?;
        eprintln!(
            "aged {n}: ended {:?} traces {:?} causes {:?} rejections {:?}",
            peer.ended, peer.traces, peer.unpushed, peer.rejections
        );
    }
    world.socket.close();
    Ok(found)
}

/// A gate's name and the count it reads.
type Read = (&'static str, fn(&Aged) -> u64);

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (pack, program, store, writes, opens) = match args {
        [pack, program, store] => (pack, program, store, true, true),
        [pack, program, store, phase] if phase == "write" => (pack, program, store, true, false),
        [pack, program, store, phase] if phase == "open" => (pack, program, store, false, true),
        _ => {
            eprintln!("usage: bench-core scale aged <bench pack> <socket> <store> [write|open]");
            return ExitCode::FAILURE;
        }
    };
    let at = |n: u32| Path::new(store).join(n.to_string());
    let wrote = if writes {
        [N, 10 * N]
            .into_iter()
            .try_for_each(|n| written(pack, program, &at(n), n))
    } else {
        Ok(())
    };
    if let Err(error) = wrote {
        eprintln!("aged: {error}");
        return ExitCode::FAILURE;
    }
    if !opens {
        return ExitCode::SUCCESS;
    }
    let dir = scratch(None, "aged");
    let read = |n: u32| aged(pack, program, &at(n), &dir.join(n.to_string()), n);
    let (small, large) = match read(N).and_then(|small| Ok((small, read(10 * N)?))) {
        Ok(read) => read,
        Err(error) => {
            eprintln!("aged: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "aged: opens that emptied the store {} and {}",
        small.emptied, large.emptied
    );
    let gates: [Read; 4] = [
        ("unsent writes neither landed nor refused", |at| at.missing),
        ("refused writes the device heard no refusal of", |at| {
            at.unheard
        }),
        ("unsent writes landed twice", |at| at.twice),
        ("local rows the device lacks", |at| at.local),
    ];
    let mut held = true;
    for (check, count) in gates {
        let (small, large) = (count(&small), count(&large));
        let pass = small == 0 && large == 0;
        held &= pass;
        let sizes = (u64::from(N), u64::from(10 * N));
        println!(
            "{}",
            gate(
                ITEM,
                &format!("a store another build wrote: {check}"),
                "writes",
                sizes,
                (small, large),
                "= 0",
                pass
            )
        );
    }
    if held {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
