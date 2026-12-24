//! `looked <pack> <socket> [dir]`: one call naming more hosted ids its store never held than a
//! query's bytes read hold whole documents of, over the bench application's deployment in process
//! as `paired.rs` plays it. Alice creates a keyed vault with its first sealed pay (`vaults:create`), which roots its
//! keyring, another client writes `ROWS` `owned` rows
//! her device never holds, and she seals a pay to the vault naming every one: her call's one lookup
//! reads each row by one point read and answers each, so the call is refused `EMBEDDED_UNHELD` as
//! plain Convex would run it, never refused before it is sent (docs/spec/fields/sealed.yaml,
//! Looked).
//!
//! `shared`: `GROWN` vaults no device holds, each grown past `bytesRead` / `GROWN` bytes, and two
//! calls of hers made in one turn, the first naming every one, the second only the first: the
//! first's lookup is refused on the read limit, so the first is refused `limitExceeded`, and the
//! second, whose own lookup reads one vault, is asked again and refused `EMBEDDED_UNHELD`, as plain
//! Convex runs each.
//!
//! `copied`: plain code copies the row of Alice's vault with the lineage it states, and a device of
//! hers that holds neither row seals a pay to each: the lookup of the vault answers its lineage, and
//! that of the copy, which no keyring roots, answers `null`.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CallRequest, CoreAnswer, CoreInput, Stand};
use value::Value;

use super::{Driven, Peer, World, object, request};

const RUN: &str = "looked";
/// More rows than `bytesRead` / `documentBytes` whole documents, each a small one.
const ROWS: u32 = 20;
/// Vaults whose bytes together pass Convex's 16 MiB `bytesRead`, each grown by [`PAD`].
const GROWN: usize = 20;
const PAD: u64 = 950_000;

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
    let mut world = World::open(program)?;
    world.socket.heard = Some(Vec::new());
    world.alice(pack, dir)?;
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

/// The lineage the lookups of Alice's vault and of plain code's copy of its row each answer a device
/// of hers that holds neither, and the one the vault's row states.
fn copied(
    pack: &str,
    program: &str,
    dir: &Path,
) -> Result<([serde_json::Value; 2], String), String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    let pay = object(&[
        ("owner", Value::String("alice".to_owned())),
        ("salary", Value::Float64(1.0)),
    ]);
    world.call(
        0,
        CallKind::Mutation,
        "vaults:create",
        &object(&[
            ("run", Value::String("copied".to_owned())),
            ("pay", pay.clone()),
        ]),
    )?;
    world.settle()?;
    let vaults = |world: &mut World| -> Result<Vec<serde_json::Value>, String> {
        let mut rows = world.socket.rows("vaults")?;
        rows.retain(|row| row["run"] == "copied");
        Ok(rows)
    };
    let honest = vaults(&mut world)?
        .pop()
        .ok_or("the deployment holds no vault")?;
    let lineage = honest["embedded"]["lineage"]
        .as_str()
        .ok_or("alice's vault states no lineage")?
        .to_owned();
    let mut copy = honest.clone();
    let row = copy.as_object_mut().ok_or("a vault row is no object")?;
    row.remove("_id");
    row.remove("_creationTime");
    world.socket.insert("vaults", &[copy])?;
    let copy = vaults(&mut world)?
        .into_iter()
        .find(|row| row["_id"] != honest["_id"])
        .ok_or("the deployment holds no copy")?;
    let mut second = Peer::new("alice", 2, Driven::apart(pack, &dir.join("second"))?);
    second.boot()?;
    world.peers.push(second);
    world.settle()?;
    let mut answers = Vec::with_capacity(2);
    for row in [honest, copy] {
        let vault = row["_id"].as_str().ok_or("a vault row has no id")?;
        let args = object(&[
            ("vault", Value::String(vault.to_owned())),
            ("pay", pay.clone()),
            ("owned", Value::Array(Vec::new())),
        ]);
        world.socket.heard = Some(Vec::new());
        // The device holds neither row, so the call is refused whatever its lookup answers.
        world
            .call(1, CallKind::Mutation, "secrets:named", &args)
            .ok();
        let looked = (world.socket.heard.take().into_iter().flatten())
            .filter_map(|frame| serde_json::from_str::<serde_json::Value>(&frame).ok())
            .find_map(|frame| {
                (frame["modifications"].as_array()?.iter())
                    .find_map(|each| each["value"]["looked"].get(0).cloned())
            })
            .ok_or("the call looked up no row")?;
        answers.push(looked);
    }
    world.socket.close();
    let answers = answers
        .try_into()
        .map_err(|_| "two rows were not looked up".to_owned())?;
    Ok((answers, lineage))
}

/// The answers of the two calls `shared` makes in one turn: the one naming every grown vault, and
/// the one naming only the first.
fn shared(pack: &str, program: &str, dir: &Path) -> Result<[String; 2], String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    let pay = object(&[
        ("owner", Value::String("alice".to_owned())),
        ("salary", Value::Float64(1.0)),
    ]);
    world.call(
        0,
        CallKind::Mutation,
        "vaults:create",
        &object(&[
            ("run", Value::String("shared".to_owned())),
            ("pay", pay.clone()),
        ]),
    )?;
    world.settle()?;
    let vault = world
        .socket
        .rows("vaults")?
        .iter()
        .find(|row| row["run"] == "shared")
        .and_then(|row| row["_id"].as_str())
        .map(|id| Value::String(id.to_owned()))
        .ok_or("the deployment holds no vault")?;
    let mut grown = Vec::with_capacity(GROWN);
    for n in 0..GROWN {
        let id = world.socket.write(
            "raw:vaulted",
            &serde_json::json!({ "run": format!("grown{n}"), "bytes": PAD }),
        )?;
        grown.push(Value::String(
            id.as_str().ok_or("raw:vaulted returned no id")?.to_owned(),
        ));
    }
    let first = grown.first().cloned().ok_or("no vault grown")?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    let stand = Stand::Provider {
        provider: peer.provider,
    };
    let mut calls = Vec::with_capacity(2);
    let mut inputs = Vec::with_capacity(2);
    for vaults in [grown, vec![first]] {
        let call = peer.driven.next_call();
        let args = object(&[
            ("vault", vault.clone()),
            ("pay", pay.clone()),
            ("owned", Value::Array(Vec::new())),
            ("vaults", Value::Array(vaults)),
        ]);
        calls.push(call);
        inputs.push(CoreInput::Call {
            call,
            request: CallRequest {
                stand: stand.clone(),
                ..request(CallKind::Mutation, "secrets:named", &args)
            },
        });
    }
    peer.driven.drive(inputs)?;
    world.settle()?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    let calls: [_; 2] = calls
        .try_into()
        .map_err(|_| "two calls were not made".to_owned())?;
    let answers = calls.map(|call| match peer.driven.settled(call) {
        Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => format!(
            "{} {}",
            failure.code.unwrap_or_default(),
            failure.refusal.unwrap_or_default()
        ),
        Some(_) => "returned".to_owned(),
        None => "unsettled".to_owned(),
    });
    world.socket.close();
    Ok(answers)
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
    let measured = measured(pack, program, &dir.join("named")).and_then(|looked| {
        let shared = shared(pack, program, &dir.join("shared"))?;
        Ok((looked, shared, copied(pack, program, &dir.join("copied"))?))
    });
    std::fs::remove_dir_all(&dir).ok();
    let (looked, [every, one], ([honest, copy], lineage)) = match measured {
        Ok(measured) => measured,
        Err(error) => {
            eprintln!("looked: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "looked shared {}",
        serde_json::json!({ "every": every, "one": one })
    );
    println!(
        "looked copied {}",
        serde_json::json!({ "honest": honest, "copy": copy })
    );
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
        (
            "calls naming every vault of a lookup refused on the read limit, refused other than limitExceeded",
            "calls",
            u64::from(!every.contains("limitExceeded")),
            0,
        ),
        (
            "calls naming one vault of another call's lookup refused on the read limit, refused other than EMBEDDED_UNHELD",
            "calls",
            u64::from(!one.contains("EMBEDDED_UNHELD")),
            0,
        ),
        (
            "lookups of a vault answering other than its lineage",
            "lookups",
            u64::from(honest != lineage.as_str()),
            0,
        ),
        (
            "lookups of a copy plain code made of a vault's row answering a lineage",
            "lookups",
            u64::from(!copy.is_null()),
            0,
        ),
    ]
    .map(|(name, unit, count, bound)| {
        bench_trace::exact("", name, unit, count, bound)
    });
    if passes.into_iter().all(|pass| pass) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
