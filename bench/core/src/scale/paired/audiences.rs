//! `audiences <pack> <socket> [dir]`: a call whose plain argument comes near Convex's argument
//! limit, naming an audience row too large to fit beside it, over the bench application's
//! deployment in process as `paired.rs` plays it. Alice creates a keyed vault (`vaults:create`)
//! holding a plain `run` of 950 KiB, then sets its secret's `n` in a call that seals a pay to it
//! beside a plain `pad` of 15 MiB (`vaults:padded`): her push hands its run the vault it read only
//! while its crossing's arguments still fit, so the call lands as plain Convex runs it
//! (docs/spec/fields/sealed.yaml, Rooted; docs/spec/runtime/limits/transactions.yaml).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bench_trace::gate;
use binding::CallKind;
use value::Value;

use super::{Driven, Peer, Socket, World, object};

const RUN: &str = "audiences";
/// The vault's `run`: 950 KiB, too large to cross beside the pad.
const BYTES: usize = 950 * 1024;
/// The call's plain argument: within Convex's 16 MiB argument limit by more than the call's own
/// envelope, within it by less than the vault.
const PAD: usize = 15 * 1024 * 1024 + 512 * 1024;

/// The secret's `n` the deployment holds once the call settled, the call's answer, and the
/// mutations the deployment refused, each by its code, then those it applied.
fn measured(pack: &str, program: &str, dir: &Path) -> Result<(i64, String, Vec<String>), String> {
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
    let measured = measured(pack, program, &dir);
    std::fs::remove_dir_all(&dir).ok();
    let (n, answered, ended) = match measured {
        Ok(measured) => measured,
        Err(error) => {
            eprintln!("audiences: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "audiences {}",
        serde_json::json!({ "n": n, "answered": answered, "ended": ended })
    );
    let landed = u64::from(answered == "returned" && n == 1);
    let pass = landed == 1;
    println!(
        "{}",
        gate(
            "core audience rows",
            "calls near the argument limit naming an audience row past its room that landed",
            "calls",
            (1, 1),
            (landed, landed),
            "= 1",
            pass
        )
    );
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
