//! `unfiled <pack> <socket> [dir]`: a write whose insert names an id the deployment refuses to
//! file (docs/spec/fields/ids.yaml, Prefix), over the bench application's deployment in process as
//! `paired.rs` plays it. Alice's device, offline, creates a note, which names the id it minted;
//! before it is back, the deployment comes to hold one of:
//!
//! - **duplicate**: that very id, filed to another row;
//! - **shared**: another root's writer whose admission row holds the prefix her writer mints under,
//!   as two writers' hashes that meet leave it (docs/spec/mutations/admission.yaml, Marked).
//!
//! Back online, her insert is refused and kept as a `rejected` revision, the deployment files no
//! row of it, and the edit of another note she makes next lands.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CoreInput};
use value::Value;

use super::{World, object};

#[derive(Clone, Copy)]
enum Run {
    Duplicate,
    Shared,
}

impl Run {
    const fn name(self) -> &'static str {
        match self {
            Self::Duplicate => "duplicate",
            Self::Shared => "shared",
        }
    }
}

struct Unfiled {
    /// The refusal codes of the `rejected` revisions Alice's device lists.
    kept: Vec<String>,
    /// The `embedded:push` calls her insert's record took, and the component calls in them.
    pushes: usize,
    calls: u64,
    /// The notes the deployment holds, the one another client made among them.
    notes: usize,
    /// The other note's text there once she edited it.
    edited: String,
    /// The pushes the deployment failed whole.
    failed: usize,
}

/// The prefix and counter of a minted id's text: its table, then 16 hex digits of each and a check.
fn parts(id: &str) -> Result<(String, u32), String> {
    let (table, hex) = id.rsplit_once('|').ok_or_else(|| format!("minted {id}"))?;
    let (Some(random), Some(counter)) = (hex.get(..16), hex.get(16..32)) else {
        return Err(format!("minted {id}"));
    };
    let counter = u32::from_str_radix(counter, 16).map_err(|error| format!("{id}: {error}"))?;
    Ok((format!("{table}|{random}"), counter))
}

fn network(world: &mut World, online: bool) -> Result<(), String> {
    let alice = world.peers.get_mut(0).ok_or("no alice")?;
    alice.online = online;
    alice.driven.drive(vec![CoreInput::Network { online }])?;
    world.settle()
}

fn measured(pack: &str, program: &str, dir: &Path, run: Run) -> Result<Unfiled, String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    let other = world.socket.write("notes:create", &serde_json::json!({}))?;
    let other = Value::String(
        other
            .as_str()
            .ok_or("notes:create returned no id")?
            .to_owned(),
    );
    let held = object(&[("id", other.clone())]);
    world.call(0, CallKind::Query, "history:get", &held)?;
    if world
        .socket
        .rows("admissions")?
        .iter()
        .any(|row| row["ended"].is_null())
    {
        return Err("alice's writer was admitted before her first write".to_owned());
    }
    network(&mut world, false)?;
    let Value::String(minted) = world.call(0, CallKind::Mutation, "notes:create", &object(&[]))?
    else {
        return Err("notes:create returned no id".to_owned());
    };
    let (prefix, counter) = parts(&minted)?;
    let (table, random) = prefix.rsplit_once('|').ok_or("a prefix of no table")?;
    match run {
        Run::Duplicate => world.socket.insert(
            "mints",
            &[serde_json::json!({
                "table": table,
                "prefix": prefix,
                "last": f64::from(counter),
                "ids": [held.get("id").and_then(Value::as_str)],
            })],
        )?,
        Run::Shared => world.socket.insert(
            "admissions",
            &[serde_json::json!({
                "writer": "ff".repeat(16),
                "root": "ff".repeat(16),
                "prefix": random,
                "clock": 0.0,
                "readyThrough": 0.0,
                "collection": "idle",
                "claimed": { "kind": "none" },
                "minted": { "kind": "none" },
                "amendable": { "kind": "none" },
            })],
        )?,
    }
    let before = world.socket.pushes()?.len();
    network(&mut world, true)?;
    let pushes = world.socket.pushes()?.split_off(before);
    world.call(
        0,
        CallKind::Mutation,
        "notes:set",
        &object(&[("id", other), ("plain", Value::String("after".to_owned()))]),
    )?;
    let kept = world
        .call(0, CallKind::Query, "vaults:called", &object(&[]))?
        .get("page")
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |page| {
            page.iter().filter_map(super::oracle::rejected).collect()
        });
    let notes = world.socket.rows("notes")?;
    let unfiled = Unfiled {
        kept,
        pushes: pushes.len(),
        calls: pushes
            .iter()
            .filter_map(|push| push["calls"].as_u64())
            .sum(),
        notes: notes.len(),
        edited: notes
            .iter()
            .filter_map(|note| note["plain"].as_str())
            .collect(),
        failed: world.socket.failed.len(),
    };
    println!(
        "unfiled {}: minted {minted}; rejected {}; pushes {}",
        run.name(),
        serde_json::Value::from(world.socket.rejected()?),
        serde_json::json!(
            pushes
                .iter()
                .map(|push| serde_json::json!({ "components": push["components"], "read": push["read"], "written": push["written"] }))
                .collect::<Vec<_>>()
        )
    );
    world.socket.close();
    Ok(unfiled)
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale unfiled <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness").join("unfiled"),
        PathBuf::from,
    );
    let mut green = true;
    for run in [Run::Duplicate, Run::Shared] {
        let dir = dir.join(run.name());
        let measured = measured(pack, program, &dir, run);
        std::fs::remove_dir_all(&dir).ok();
        let ran = match measured {
            Ok(ran) => ran,
            Err(error) => {
                eprintln!("unfiled {}: {error}", run.name());
                return ExitCode::FAILURE;
            }
        };
        println!(
            "unfiled {} {}",
            run.name(),
            serde_json::json!({ "kept": ran.kept, "pushes": ran.pushes, "calls": ran.calls, "notes": ran.notes, "edited": ran.edited, "failed": ran.failed })
        );
        for (what, count, bound) in [
            (
                "rejected revisions kept of the refused insert",
                ran.kept.len() as u64,
                1,
            ),
            ("notes filed of it", ran.notes as u64 - 1, 0),
            ("edits after it lost", u64::from(ran.edited != "after"), 0),
            ("pushes the deployment failed whole", ran.failed as u64, 0),
        ] {
            green &= bench_trace::exact(
                "core unfiled insert",
                &format!("{}: {what}", run.name()),
                "writes",
                count,
                bound,
            );
        }
    }
    if green {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
