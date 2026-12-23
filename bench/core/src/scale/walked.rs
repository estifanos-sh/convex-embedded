//! `walked <pack> [dir]`: what a device's run of a query answering a page of `n` stored rows
//! allocates in its engine, a byte of the page, at 100 and 1,000 rows. The shim reads the
//! handler's answer as convex-js's `convexToJson` does, building no path text for a value it
//! accepts and sorting no stored row's fields, which are in Convex's order already
//! (docs/spec/runtime/shim.yaml, Spelled; docs/spec/runtime/value.yaml, Names; principles.Cost).
//! Two gates: a byte of the page at 100 rows costs no more than `BOUND` engine bytes, and a byte
//! costs no more at 1,000 rows than twice what it does at 100 (principles.Typed).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::CallKind;
use value::{Object, Value};

use super::device::Driven;

const SIZES: [usize; 2] = [100, 1_000];
/// The engine bytes a byte of the page at 100 rows may cost its run: the walk's 23 rounded up.
const BOUND: u64 = 24;

fn object(entries: Vec<(&str, Value)>) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(key, value);
    }
    Value::Object(object)
}

/// The engine bytes the page's run allocated, the rows it answered and the page's bytes.
fn walked(pack: &str, dir: &Path, n: usize) -> Result<(u64, usize, usize), String> {
    let mut driven = Driven::open(pack, &dir.join(format!("walked-{n}")))?;
    let paper = driven
        .call(
            CallKind::Mutation,
            "papers:create",
            &object(vec![("run", Value::String("walked".to_owned()))]),
        )?
        .ok_or("papers:create did not settle")?;
    let texts = (0..n)
        .map(|at| Value::String(format!("block {at} of the paper, a line of prose")))
        .collect();
    driven.call(
        CallKind::Mutation,
        "papers:seed",
        &object(vec![
            ("paper", paper.clone()),
            ("texts", Value::Array(texts)),
        ]),
    )?;
    #[expect(
        clippy::cast_precision_loss,
        reason = "a page's size is far below 2^52"
    )]
    let items = n as f64;
    let args = object(vec![
        ("paper", paper),
        (
            "paginationOpts",
            object(vec![
                ("numItems", Value::Float64(items)),
                ("cursor", Value::Null),
            ]),
        ),
    ]);
    driven.call(CallKind::Query, "papers:page", &args)?;
    let before = driven.core.script_allocated();
    let page = driven
        .call(CallKind::Query, "papers:page", &args)?
        .ok_or("papers:page did not settle")?;
    let spent = driven.core.script_allocated() - before;
    let rows = match page.get("page") {
        Some(Value::Array(rows)) => rows.len(),
        other => return Err(format!("papers:page answered {other:?}")),
    };
    Ok((spent, rows, page.size()))
}

pub(super) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench-core scale walked <pack> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("device-harness").join("walked"),
        PathBuf::from,
    );
    let measured: Result<Vec<(u64, usize, usize)>, String> =
        SIZES.iter().map(|&n| walked(pack, &dir, n)).collect();
    std::fs::remove_dir_all(&dir).ok();
    let measured = match measured {
        Ok(measured) => measured,
        Err(error) => {
            eprintln!("walked: {error}");
            return ExitCode::FAILURE;
        }
    };
    let [
        (small, small_rows, small_bytes),
        (large, large_rows, large_bytes),
    ] = measured[..]
    else {
        return ExitCode::FAILURE;
    };
    let whole = small_rows == SIZES[0] && large_rows == SIZES[1];
    let per = |spent: u64, bytes: usize| spent / (bytes as u64).max(1);
    let (small_per, large_per) = (per(small, small_bytes), per(large, large_bytes));
    let facts = serde_json::json!({
        "allocated": [small, large],
        "rows": [small_rows, large_rows],
        "page bytes": [small_bytes, large_bytes],
        "a byte": [small_per, large_per],
    });
    let walked = whole && small_per <= BOUND;
    let grown = whole && large_per <= small_per.saturating_mul(2);
    println!(
        "gate {}",
        serde_json::json!({
            "gate": format!("a device's run of a page of 100 stored rows allocates no more than {BOUND} engine bytes a byte of the page (docs/spec/runtime/shim.yaml, Spelled)"),
            "pass": walked,
            "facts": facts,
        })
    );
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "a device's run of a page of stored rows allocates no more a byte of the page at 1,000 rows than twice what it does at 100 (principles.Cost)",
            "pass": grown,
            "facts": facts,
        })
    );
    if walked && grown {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
