//! `revised <pack> [dir]`: what a device's run of a query listing a note's `n` revisions in one
//! page allocates in its engine, a revision, at 100 and 1,000 revisions: the shim names each
//! revision of the page by its `revId` once (docs/spec/sync/pages.yaml, Unreturned;
//! principles.Cost). Red when a revision allocates more than twice as much at 1,000.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::CallKind;
use value::{Object, Value};

use super::device::Driven;

const SIZES: [u32; 2] = [100, 1_000];

fn note(id: &str, items: Option<u32>) -> Value {
    let mut args = Object::new();
    args.insert("id", Value::String(id.to_owned()));
    if let Some(items) = items {
        args.insert("numItems", Value::Float64(f64::from(items)));
    }
    Value::Object(args)
}

/// The engine bytes a revision of the page allocated, and the revisions the page listed.
fn listed(pack: &str, dir: &Path, n: u32) -> Result<(u64, usize), String> {
    let mut driven = Driven::open(pack, &dir.join(format!("revised-{n}")))?;
    let created = driven.call(
        CallKind::Mutation,
        "notes:create",
        &Value::Object(Object::new()),
    )?;
    let Some(Value::String(id)) = created else {
        return Err(format!("notes:create answered {created:?}"));
    };
    for at in 0..n {
        let mut moved = Object::new();
        moved.insert("id", Value::String(id.clone()));
        moved.insert("run", Value::String(format!("revised-{at}")));
        driven.call(CallKind::Mutation, "notes:move", &Value::Object(moved))?;
        driven.call(CallKind::Mutation, "history:save", &note(&id, None))?;
    }
    let before = driven.core.script_allocated();
    let page = driven.call(CallKind::Query, "history:page", &note(&id, Some(n)))?;
    let spent = driven.core.script_allocated() - before;
    let listed = match page {
        Some(Value::Array(revisions)) => revisions.len(),
        other => return Err(format!("history:page answered {other:?}")),
    };
    Ok((spent / u64::from(n), listed))
}

pub(super) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench-core scale revised <pack> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("device-harness").join("revised"),
        PathBuf::from,
    );
    let measured: Result<Vec<(u64, usize)>, String> =
        SIZES.iter().map(|&n| listed(pack, &dir, n)).collect();
    std::fs::remove_dir_all(&dir).ok();
    let measured = match measured {
        Ok(measured) => measured,
        Err(error) => {
            eprintln!("revised: {error}");
            return ExitCode::FAILURE;
        }
    };
    let [(small, small_listed), (large, large_listed)] = measured[..] else {
        return ExitCode::FAILURE;
    };
    let whole =
        small_listed as u64 >= u64::from(SIZES[0]) && large_listed as u64 >= u64::from(SIZES[1]);
    let pass = whole && large <= small.saturating_mul(2);
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "a device's run of a page of n revisions allocates no more a revision at 1,000 than twice what it does at 100 (docs/spec/sync/pages.yaml, Unreturned; principles.Cost)",
            "pass": pass,
            "facts": { "small": small, "large": large, "listed": [small_listed, large_listed] },
        })
    );
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
