//! `audiences <pack> <socket> [dir]`: calls naming audience rows of 950 KiB, over the bench
//! application's deployment in process as `paired.rs` plays it, Alice's vaults each keyed
//! (`vaults:create`) and holding a plain `run` of 950 KiB. One call seals a pay to a vault beside a
//! plain `pad` of 15.5 MiB (`vaults:padded`): her push hands its run the vault it read only while
//! its crossing's arguments still fit (docs/spec/fields/sealed.yaml, Rooted). Another writes nine
//! vaults' `pages`, sealing a pay to each (`vaults:nine`): plain Convex reads each vault once, by
//! its patch, 8.35 MiB within its 16 MiB `bytesRead`, and so does her push (docs/spec/fields/log.yaml,
//! Hold; principles.Convex).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bench_trace::gate;
use binding::CallKind;
use value::Value;

use super::{Driven, Peer, Socket, World, object};

const RUN: &str = "audiences";
/// The vaults `vaults:nine` writes: 8.35 MiB, read once within Convex's 16 MiB, twice past it.
const NINE: usize = 9;
/// The vault's `run`: 950 KiB, too large to cross beside the pad.
const BYTES: usize = 950 * 1024;
/// The call's plain argument: within Convex's 16 MiB argument limit by more than the call's own
/// envelope, within it by less than the vault.
const PAD: usize = 15 * 1024 * 1024 + 512 * 1024;

/// The deployment with Alice booted on it, and the pay her calls seal.
fn opened(pack: &str, program: &str, dir: &Path) -> Result<(World, Value), String> {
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
        late: None,
    };
    let mut alice = Peer::new("alice", 1, Driven::apart(pack, &dir.join("alice"))?);
    alice.boot()?;
    world.peers.push(alice);
    world.settle()?;
    let pay = object(&[
        ("owner", Value::String("alice".to_owned())),
        ("salary", Value::Float64(1.0)),
    ]);
    Ok((world, pay))
}

/// Each vault of `count` Alice creates, its `run` of [`BYTES`], by its deployment id.
fn vaults(world: &mut World, pay: &Value, count: usize, run: &str) -> Result<Vec<String>, String> {
    for n in 0..count {
        let named = format!("{run}{n}{}", "r".repeat(BYTES));
        world.call(
            0,
            CallKind::Mutation,
            "vaults:create",
            &object(&[("run", Value::String(named)), ("pay", pay.clone())]),
        )?;
        world.settle()?;
    }
    Ok(world
        .socket
        .rows("vaults")?
        .iter()
        .filter(|row| {
            row["run"]
                .as_str()
                .is_some_and(|named| named.starts_with(run))
        })
        .filter_map(|row| row["_id"].as_str().map(str::to_owned))
        .collect())
}

/// The vaults of nine whose `pages` the deployment holds written once `vaults:nine` settled, and
/// the call's answer.
fn nine(pack: &str, program: &str, dir: &Path) -> Result<(u64, String), String> {
    let (mut world, pay) = opened(pack, program, &dir.join("nine"))?;
    let named = vaults(&mut world, &pay, NINE, "nine")?;
    let mut args: Vec<(String, Value)> = Vec::new();
    for (n, vault) in named.iter().enumerate() {
        args.push((format!("v{n}"), Value::String(vault.clone())));
        args.push((format!("p{n}"), pay.clone()));
    }
    let fields: Vec<(&str, Value)> = args
        .iter()
        .map(|(name, value)| (name.as_str(), value.clone()))
        .collect();
    let answered = match world.call(0, CallKind::Mutation, "vaults:nine", &object(&fields)) {
        Ok(_) => "returned".to_owned(),
        Err(refused) => refused,
    };
    world.settle()?;
    let written = world
        .socket
        .rows("vaults")?
        .iter()
        .filter(|row| named.iter().any(|vault| row["_id"] == vault.as_str()))
        .filter(|row| {
            row["pages"]
                .as_array()
                .is_some_and(|pages| !pages.is_empty())
        })
        .count();
    world.socket.close();
    Ok((written as u64, answered))
}

/// The secret's `n` the deployment holds once the call settled, the call's answer, and the
/// mutations the deployment refused, each by its code, then those it applied.
fn measured(pack: &str, program: &str, dir: &Path) -> Result<(i64, String, Vec<String>), String> {
    let (mut world, pay) = opened(pack, program, &dir.join("padded"))?;
    let run = format!("{RUN}{}", "r".repeat(BYTES));
    world.call(
        0,
        CallKind::Mutation,
        "vaults:create",
        &object(&[("run", Value::String(run)), ("pay", pay.clone())]),
    )?;
    world.settle()?;
    let vault = world
        .socket
        .rows("vaults")?
        .iter()
        .find(|row| row["run"].as_str().is_some_and(|run| run.starts_with(RUN)))
        .and_then(|row| row["_id"].as_str().map(str::to_owned))
        .ok_or("the deployment holds no vault")?;
    let secret = world
        .socket
        .rows("secrets")?
        .iter()
        .find(|row| row["vault"] == vault.as_str())
        .and_then(|row| row["_id"].as_str().map(str::to_owned))
        .ok_or("the deployment holds no secret")?;
    let answered = match world.call(
        0,
        CallKind::Mutation,
        "vaults:padded",
        &object(&[
            ("secret", Value::String(secret.clone())),
            ("vault", Value::String(vault)),
            ("pay", pay),
            ("pad", Value::String("p".repeat(PAD))),
        ]),
    ) {
        Ok(_) => "returned".to_owned(),
        Err(refused) => refused,
    };
    world.settle()?;
    let n = world
        .socket
        .rows("secrets")?
        .iter()
        .find(|row| row["_id"] == secret.as_str())
        .and_then(|row| row["n"].as_i64())
        .unwrap_or(-1);
    let mut ended: Vec<String> = world
        .socket
        .refused()?
        .iter()
        .map(|each| format!("{} {}", each["path"], each["code"]))
        .collect();
    ended.extend(
        world
            .socket
            .applied()?
            .iter()
            .map(|each| format!("applied {}", each["path"])),
    );
    world.socket.close();
    Ok((n, answered, ended))
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale audiences <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || {
            std::env::temp_dir()
                .join("device-harness")
                .join("audiences")
        },
        PathBuf::from,
    );
    let padded = measured(pack, program, &dir);
    let nine = nine(pack, program, &dir);
    std::fs::remove_dir_all(&dir).ok();
    let ((n, answered, ended), (written, wrote)) = match (padded, nine) {
        (Ok(padded), Ok(nine)) => (padded, nine),
        (Err(error), _) | (_, Err(error)) => {
            eprintln!("audiences: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "audiences {}",
        serde_json::json!({ "n": n, "answered": answered, "ended": ended, "nine": written, "wrote": wrote })
    );
    let landed = u64::from(answered == "returned" && n == 1);
    let passes = [
        (
            "calls near the argument limit naming an audience row past its room that landed",
            "calls",
            landed,
            1,
        ),
        (
            "vaults of nine 950 KiB a call names as audiences and writes that it wrote",
            "vaults",
            written,
            NINE as u64,
        ),
    ]
    .map(|(name, unit, count, bound)| {
        let pass = count == bound;
        println!(
            "{}",
            gate(
                "core audience rows",
                name,
                unit,
                (1, 1),
                (count, count),
                &format!("= {bound}"),
                pass
            )
        );
        pass
    });
    if passes.into_iter().all(|pass| pass) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
