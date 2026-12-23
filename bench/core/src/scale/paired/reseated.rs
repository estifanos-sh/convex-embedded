//! `reseated <bench pack> <socket> [dir]`: a removal is owed once, for the seat it removes
//! (docs/spec/sync/keys.yaml, Added, Generation), over the bench application's deployment in
//! process as `paired.rs` plays it. Alice creates a sealed vault and seats Bob, whose laptop his
//! phone approves; Alice removes Bob, then invites him again and his laptop seats him. The vault's
//! keyring then holds one Remove of Bob, and he stays seated: the removal Alice owed for his first
//! seat never removes the second.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bench_trace::gate;
use binding::CallKind;
use value::Value;

use super::ordered::{booted, member, opened};
use super::{Driven, Peer, URL, World, object};

const ITEM: &str = "core reseated removal";
const RUN: &str = "reseated";

/// What the vault's keyring holds once Bob is seated again.
struct Reseated {
    /// The keyring's Remove entries.
    removes: u64,
    /// Whether the keyring seats Alice and Bob.
    seated: bool,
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

fn reseated(pack: &str, program: &str, dir: &Path) -> Result<Reseated, String> {
    let mut world = booted(pack, program, dir, &["bob"])?;
    let vault = opened(&mut world, 1, RUN)?;
    let bob = member(&mut world, &vault.local, "bob")?;
    let mut laptop = Peer::new("bob", 3, Driven::apart(pack, &dir.join("bob-laptop"))?);
    laptop.boot()?;
    world.peers.push(laptop);
    world.settle()?;
    let state = world.call(2, CallKind::Query, "_embedded/keys:state", &object(&[]))?;
    let request = state
        .get("request")
        .and_then(Value::as_str)
        .ok_or("bob's laptop asks no approval")?;
    world.call(
        1,
        CallKind::Mutation,
        "_embedded/keys:unlock",
        &object(&[("value", Value::String(request.to_owned()))]),
    )?;
    world.settle()?;
    world.call(
        0,
        CallKind::Mutation,
        "vaults:remove",
        &object(&[("vault", vault.local.clone()), ("user", Value::String(bob))]),
    )?;
    world.settle()?;
    invite(&mut world, &vault.local, 2)?;
    world.settle()?;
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
    let removes = ring["removals"]
        .as_u64()
        .ok_or("the vault's keyring counts no removals")?;
    let seated = ring["members"].as_u64() == Some(2);
    Ok(Reseated { removes, seated })
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale reseated <bench pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args
        .get(2)
        .map_or_else(
            || std::env::temp_dir().join("device-harness"),
            PathBuf::from,
        )
        .join(format!("reseated-{}", std::process::id()));
    let (removes, bound, held) = match reseated(pack, program, &dir) {
        Ok(Reseated { removes, seated }) => (
            removes,
            format!("= 1, seated {seated}"),
            removes == 1 && seated,
        ),
        Err(error) => (0, error, false),
    };
    println!(
        "{}",
        gate(
            ITEM,
            "a member removed and seated again is removed once and stays seated",
            "removes",
            (1, 1),
            (removes, removes),
            &bound,
            held,
        )
    );
    if held {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
