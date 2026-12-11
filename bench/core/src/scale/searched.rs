//! `searched <pack> [dir]`: C5 `search page depth` (docs/spec/search/cost.yaml, Search;
//! docs/spec/search/rank.yaml, Cursor): `n` rows a search matches, walked to its end in pages of
//! 20 from each page's cursor. Each page reads the bodies of the rows it returns, so the walk
//! reads `n` bodies at `n` and `10n` alike a row: a cursor that stood on an offset read every
//! page's skipped rows again.

use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::Ordering;

use binding::CallKind;
use value::{Object, Value};

use super::device::Driven;

const PAGE: f64 = 20.0;

fn arguments(fields: &[(&str, Value)]) -> Value {
    let mut args = Object::new();
    for (name, value) in fields {
        args.insert(*name, value.clone());
    }
    Value::Object(args)
}

/// The walk's stored bodies read, its engine lookups, scans and entries stepped, and the rows it
/// returned, over `n` matching rows.
fn walked(pack: &str, dir: &Path, n: u32) -> Result<(u64, u64, u64), String> {
    let mut driven = Driven::open(pack, &dir.join(format!("searched-{n}")))?;
    driven.call(
        CallKind::Mutation,
        "local/finds:addMany",
        &arguments(&[
            ("title", Value::String("needle".to_owned())),
            ("n", Value::Float64(f64::from(n))),
        ]),
    )?;
    let work = |driven: &Driven| driven.core.store_operations() + driven.core.store_steps();
    let (bodies, engine) = (storage::SEARCHED[0].load(Ordering::Relaxed), work(&driven));
    let mut seen = Vec::new();
    let mut cursor = Value::Null;
    for _ in 0..=n {
        let page = driven
            .call(
                CallKind::Query,
                "local/finds:searched",
                &arguments(&[
                    ("query", Value::String("needle".to_owned())),
                    (
                        "paginationOpts",
                        arguments(&[("numItems", Value::Float64(PAGE)), ("cursor", cursor)]),
                    ),
                ]),
            )?
            .ok_or_else(|| "searched did not settle".to_owned())?;
        let Value::Object(page) = page else {
            return Err("searched answered no object".to_owned());
        };
        for time in page
            .get("page")
            .and_then(Value::as_array)
            .unwrap_or_default()
        {
            if let Value::Float64(time) = time {
                seen.push(*time);
            }
        }
        if page.get("isDone") == Some(&Value::Boolean(true)) {
            break;
        }
        cursor = page
            .get("continueCursor")
            .cloned()
            .ok_or_else(|| "a page names no cursor".to_owned())?;
    }
    let returned = seen.len() as u64;
    seen.sort_by(f64::total_cmp);
    seen.dedup();
    if seen.len() != n as usize || returned != u64::from(n) {
        return Err(format!(
            "a walk of {n} matching rows returned {returned}, {} distinct",
            seen.len()
        ));
    }
    Ok((
        storage::SEARCHED[0].load(Ordering::Relaxed) - bodies,
        work(&driven) - engine,
        returned,
    ))
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench-core scale searched <pack> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("searched-scale"),
        std::path::PathBuf::from,
    );
    let measured = (|| -> Result<bool, String> {
        let (small, large) = (walked(pack, &dir, 100)?, walked(pack, &dir, 1_000)?);
        println!(
            "search page depth: engine work {} at 100, {} at 1000",
            small.1, large.1
        );
        Ok(super::linear(
            "C5",
            "search page depth",
            "stored bodies a walk in pages of 20 reads",
            100,
            small.0,
            large.0,
        ))
    })();
    std::fs::remove_dir_all(&dir).ok();
    match measured {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("searched: {error}");
            ExitCode::FAILURE
        }
    }
}
