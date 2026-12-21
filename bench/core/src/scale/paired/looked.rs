//! `looked <pack> <socket> [dir]`: one call naming more hosted ids its store never held than a
//! query's bytes read hold whole documents of, over the bench application's deployment in process
//! as `paired.rs` plays it. Alice creates a keyed vault with its first sealed pay (`vaults:create`), which roots its
//! keyring, another client writes `ROWS` `owned` rows
//! her device never holds, and she seals a pay to the vault naming every one: her call's one lookup
//! reads each row by one point read and answers each, so the call is refused `EMBEDDED_UNHELD` as
//! plain Convex would run it, never refused before it is sent (docs/spec/fields/sealed.yaml,
//! Looked).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bench_trace::gate;
use binding::CallKind;
use value::Value;

use super::{Driven, Peer, Socket, World, object};

const RUN: &str = "looked";
/// More rows than `bytesRead` / `documentBytes` whole documents, each a small one.
const ROWS: u32 = 20;

/// What the deployment and the device showed.
struct Looked {
    /// The call's answer: its code, or `returned`.
    answered: String,
    /// The rows the lookups named, the runs that failed and the point reads they made.
    named: u64,
    failed: u64,
    gets: u64,
}

fn measured(pack: &str, program: &str, dir: &Path) -> Result<Looked, String> {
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
    world.socket.heard = Some(Vec::new());
    let mut alice = Peer::new("alice", 1, Driven::apart(pack, &dir.join("alice"))?);
    alice.boot()?;
    world.peers.push(alice);
    world.settle()?;
    let pay = object(&[
        ("owner", Value::String("alice".to_owned())),
        ("salary", Value::Float64(1.0)),
    ]);
    world.call(
        0,
        CallKind::Mutation,
        "vaults:create",
        &object(&[("run", Value::String(RUN.to_owned())), ("pay", pay.clone())]),
    )?;
    world.settle()?;
    let vault = world
        .socket
        .rows("vaults")?
        .iter()
        .find(|row| row["run"] == RUN)
        .and_then(|row| row["_id"].as_str())
        .map(|id| Value::String(id.to_owned()))
        .ok_or("the deployment holds no vault")?;
    let mut owned = Vec::new();
    for n in 0..ROWS {
        let id = world
            .socket
            .write("raw:owns", &serde_json::json!({ "run": RUN, "n": n }))?;
        owned.push(Value::String(
            id.as_str().ok_or("raw:owns returned no id")?.to_owned(),
        ));
    }
    let answered = match world.call(
        0,
        CallKind::Mutation,
        "secrets:named",
        &object(&[
            ("vault", vault),
            ("pay", pay),
            ("owned", Value::Array(owned)),
        ]),
    ) {
        Ok(_) => "returned".to_owned(),
        Err(refused) => refused,
    };
    let lookups = world.socket.pulls("lookup")?;
    let count = |key: &str| lookups[key].as_u64().unwrap_or_default();
    let looked = Looked {
        answered,
        named: count("named"),
        failed: count("failed"),
        gets: count("gets"),
    };
    world.socket.close();
    Ok(looked)
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale looked <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness").join("looked"),
        PathBuf::from,
    );
    let measured = measured(pack, program, &dir);
    std::fs::remove_dir_all(&dir).ok();
    let looked = match measured {
        Ok(looked) => looked,
        Err(error) => {
            eprintln!("looked: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "looked {}",
        serde_json::json!({ "answered": looked.answered, "named": looked.named, "failed": looked.failed, "gets": looked.gets })
    );
    let rows = u64::from(ROWS);
    let passes = [
        (
            "calls naming more small rows than whole documents fit refused other than EMBEDDED_UNHELD",
            "calls",
            u64::from(!looked.answered.contains("EMBEDDED_UNHELD")),
            0,
        ),
        (
            "rows the call's lookups named",
            "rows",
            looked.named,
            rows,
        ),
        (
            "point reads the call's lookups made",
            "reads",
            looked.gets,
            rows,
        ),
        ("lookup runs that failed", "runs", looked.failed, 0),
    ]
    .map(|(name, unit, count, bound)| {
        let pass = count == bound;
        println!(
            "{}",
            gate(
                "core looked",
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
