//! `reached <bench pack> <socket> [dir]`: an invitee draws no sender record before his `Invited`
//! is answered, so no append of his waits on it (docs/spec/sync/keys.yaml, Ordered, Invited), over
//! the bench application's deployment in process as `paired.rs` plays it. Bob unlocks Alice's
//! invite and seals a memo at once: his device holds no Key of the vault until his `Invited` is
//! ordered and wrapped to him, so it refuses the write and draws no record.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bench_trace::gate;
use binding::CallKind;
use value::Value;

use super::ordered::{apart, booted, opened};
use super::{URL, object};

const ITEM: &str = "core unseated record";
const RUN: &str = "reached";

/// Bob seals at once after unlocking: his device's refusal of the memo, if any.
fn unseated(pack: &str, program: &str, dir: &Path) -> Result<Option<String>, String> {
    let mut world = booted(pack, program, dir, &["bob"])?;
    let vault = opened(&mut world, 0, RUN)?;
    world.call(
        0,
        CallKind::Mutation,
        "_embedded/keys:invite",
        &object(&[
            ("audience", vault.local.clone()),
            ("url", Value::String(URL.to_owned())),
        ]),
    )?;
    world.settle()?;
    let link = world
        .peers
        .first()
        .and_then(|alice| alice.shares.last())
        .and_then(|link| link.split_once('#'))
        .map(|(_, link)| link.to_owned())
        .ok_or("no invite link")?;
    world.call(
        1,
        CallKind::Mutation,
        "_embedded/keys:unlock",
        &object(&[("value", Value::String(link))]),
    )?;
    world.call(
        1,
        CallKind::Mutation,
        "vaults:seat",
        &object(&[
            ("vault", vault.local.clone()),
            ("seats", Value::Float64(1.0)),
            ("count", Value::Float64(0.0)),
        ]),
    )?;
    let refused = world
        .call(
            1,
            CallKind::Mutation,
            "vaults:memo",
            &object(&[
                ("vault", vault.local.clone()),
                ("n", Value::Float64(1.0)),
                ("text", Value::String("bob's".to_owned())),
            ]),
        )
        .err();
    world.settle()?;
    Ok(refused)
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale reached <bench pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args
        .get(2)
        .map_or_else(
            || std::env::temp_dir().join("device-harness"),
            PathBuf::from,
        )
        .join(format!("reached-{}", std::process::id()));
    let (at, bound, unseated) = match apart(&dir, "unseated", |dir| unseated(pack, program, dir)) {
        Ok(Some(refused)) => (
            0,
            format!("refused on his device: {refused}"),
            refused.contains("names no audience"),
        ),
        Ok(None) => (1, "his device took the memo".to_owned(), false),
        Err(error) => (1, error, false),
    };
    println!(
        "{}",
        gate(
            ITEM,
            "an invitee seals nothing before his Invited is answered: his device refuses the write",
            "records",
            (1, 1),
            (at, at),
            &bound,
            unseated,
        )
    );
    if unseated {
        return ExitCode::SUCCESS;
    }
    ExitCode::FAILURE
}
