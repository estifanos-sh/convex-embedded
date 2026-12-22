//! `reserved <notes pack> <socket> [dir]`: a component query that answers in parts reads a part
//! past its first only while one more document as large as Convex allows fits what its
//! transaction has left (docs/spec/runtime/limits/transactions.yaml, Reserved).
//!
//! Keyrings: one `_embedded/keyrings:reads` batch of Alice's published keys, each 100 KB but the
//! last, of 900 KB, read once the batch has used more of Convex's 16 MiB read limit than leaves
//! room for it and less than leaves twice an earlier one: the batch answers a prefix of its reads,
//! never failing whole (sync/remote.yaml, Keyrings).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bench_driver::scale::driver::base64;
use bench_trace::gate;

use super::devices::{join, reached, world};
use super::token;

/// The published keys before the late one, as many as leave less of Convex's 16 MiB read limit
/// than the late one reads and more than twice one of them reads.
const EARLY: usize = 160;

/// Whether a batch of Alice's published-key reads whose last outgrows every earlier one answers
/// a prefix of them, each answered (sync/remote.yaml, Keyrings).
fn keyrings(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let mut world = world(program)?;
    let dir = dir.join("keyrings");
    join(&mut world, pack, &dir, 0)?;
    let (principal, _) = reached(&mut world)?;
    let docs: Vec<serde_json::Value> = (0..=EARLY)
        .map(|at| {
            let bytes = if at < EARLY { 100_000 } else { 900_000 };
            serde_json::json!({
                "key": format!("{at:064x}"),
                "principal": principal,
                "name": format!("late-{at:04}"),
                "public": { "$bytes": base64(&vec![7; bytes]) },
            })
        })
        .collect();
    world.socket.insert("published", &docs)?;
    world.settle()?;
    let reads: Vec<serde_json::Value> = (0..=EARLY)
        .map(|at| {
            serde_json::json!({
                "key": format!("late-{at:04}"),
                "read": { "kind": "published", "args": { "name": format!("late-{at:04}") } },
            })
        })
        .collect();
    let frame = serde_json::json!({
        "type": "ModifyQuerySet",
        "baseVersion": 1,
        "newVersion": 2,
        "modifications": [{
            "type": "Add",
            "queryId": 0,
            "udfPath": "_embedded/keyrings:reads",
            "args": [{ "reads": reads }],
        }],
    });
    let frames = world
        .socket
        .read_as(Some(&token("alice")), &frame.to_string())?;
    let answers = frames
        .iter()
        .filter_map(|text| serde_json::from_str::<serde_json::Value>(text).ok())
        .find_map(|transition| {
            transition["modifications"]
                .as_array()?
                .iter()
                .find(|modification| {
                    modification["queryId"] == 0 && modification["type"] == "QueryUpdated"
                })
                .and_then(|modification| modification["value"].as_array().cloned())
        });
    world.socket.close();
    std::fs::remove_dir_all(&dir).ok();
    Ok(answers.is_some_and(|answers| {
        !answers.is_empty()
            && answers.len() <= EARLY
            && answers.iter().all(|answer| answer.get("value").is_some())
    }))
}

pub(in crate::scale) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale reserved <notes pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/reserved"),
        PathBuf::from,
    );
    let pass = match keyrings(pack, program, &dir) {
        Ok(pass) => pass,
        Err(error) => {
            eprintln!("reserved: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "{}",
        gate(
            "P1",
            "reserved: a keyring batch whose last read outgrows every earlier one answers a prefix",
            "batches answered",
            (1, 1),
            (u64::from(pass), 1),
            "= 1",
            pass,
        )
    );
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
