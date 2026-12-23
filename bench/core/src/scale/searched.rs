//! `searched <pack> [dir]`: C5 `search page depth` (docs/spec/search/cost.yaml, Search;
//! docs/spec/search/rank.yaml, Cursor): `n` rows a search matches, walked to its end in pages of
//! 20 from each page's cursor. Each page reads the bodies of the rows it returns, so the walk
//! reads `n` bodies at `n` and `10n` alike a row: a cursor that stood on an offset read every
//! page's skipped rows again. A page pinned to a later page's end hands every row to that end, and
//! refuses where Convex's candidates end before it.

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

/// One page of `local/finds:searched` from `cursor`, a row a page or `items`, pinned to `end` where
/// given: its rows' times and its continue cursor.
fn searched(
    driven: &mut Driven,
    cursor: Value,
    end: Option<Value>,
) -> Result<(Vec<f64>, Value), String> {
    paged(driven, cursor, end, 1.0)
}

fn paged(
    driven: &mut Driven,
    cursor: Value,
    end: Option<Value>,
    items: f64,
) -> Result<(Vec<f64>, Value), String> {
    let mut options = vec![("numItems", Value::Float64(items)), ("cursor", cursor)];
    if let Some(end) = end {
        options.push(("endCursor", end));
    }
    let page = driven
        .call(
            CallKind::Query,
            "local/finds:searched",
            &arguments(&[
                ("query", Value::String("needle".to_owned())),
                ("paginationOpts", arguments(&options)),
            ]),
        )?
        .ok_or_else(|| "searched did not settle".to_owned())?;
    let Value::Object(page) = page else {
        return Err("searched answered no object".to_owned());
    };
    let times = page
        .get("page")
        .and_then(Value::as_array)
        .unwrap_or_default()
        .iter()
        .filter_map(|time| match time {
            Value::Float64(time) => Some(*time),
            _ => None,
        })
        .collect();
    let cursor = page
        .get("continueCursor")
        .cloned()
        .ok_or_else(|| "a page names no cursor".to_owned())?;
    Ok((times, cursor))
}

/// The rows a search page pinned to an end hands, of three rows A, B and C walked a row a page:
/// the first page read again from its start with the second page's end pinned covers A and B, as
/// Convex's page refreshed to its end does (docs/spec/search/rank.yaml, Cursor;
/// docs/spec/queries/pagination.yaml, Pass).
fn pinned(pack: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut driven = Driven::open(pack, &dir.join("searched-pinned"))?;
    driven.call(
        CallKind::Mutation,
        "local/finds:addMany",
        &arguments(&[
            ("title", Value::String("needle".to_owned())),
            ("n", Value::Float64(3.0)),
        ]),
    )?;
    let (first, after) = searched(&mut driven, Value::Null, None)?;
    let (second, end) = searched(&mut driven, after, None)?;
    let (refreshed, _) = searched(&mut driven, Value::Null, Some(end))?;
    let covered: Vec<f64> = first.iter().chain(&second).copied().collect();
    Ok(if refreshed == covered {
        Vec::new()
    } else {
        vec![format!(
            "pages of {first:?} and {second:?}, the first pinned to the second's end, handed {refreshed:?}"
        )]
    })
}

/// `n` rows titled `title`, each newer than the last, which rank ahead of older ones at equal score.
fn added(driven: &mut Driven, title: &str, n: f64) -> Result<(), String> {
    driven.call(
        CallKind::Mutation,
        "local/finds:addMany",
        &arguments(&[
            ("title", Value::String(title.to_owned())),
            ("n", Value::Float64(n)),
        ]),
    )?;
    Ok(())
}

/// What a page pinned to an end answers other than Convex's candidates allow
/// (docs/spec/search/rank.yaml, Candidates): of rows A, B and C, long titles beside 1,000 rows that
/// do not match, walked a row a page, with 1,024 short titles that match better inserted ahead of B, the first page read again pinned to B's end refuses as a
/// search scanning too many documents does, never handing the 1,024 and stepping to B; and of 1,100
/// older matches behind A, B and C, the first page pinned to B's end hands A and B, reaching its end
/// among capped candidates, and a page of 2,000 past B's cursor answers, as a page resuming past a
/// cursor does.
fn candidates(pack: &str, dir: &Path) -> Result<[Vec<String>; 2], String> {
    let mut wrong = [Vec::new(), Vec::new()];
    let mut driven = Driven::open(pack, &dir.join("searched-outran"))?;
    added(&mut driven, "hay", 1000.0)?;
    added(&mut driven, &format!("needle{}", " hay".repeat(50)), 3.0)?;
    let (_, after) = searched(&mut driven, Value::Null, None)?;
    let (_, end) = searched(&mut driven, after, None)?;
    added(&mut driven, "needle", 1024.0)?;
    match searched(&mut driven, Value::Null, Some(end)) {
        Err(error) if error.contains("Search query scanned too many documents") => {}
        answered => wrong[0].push(format!(
            "a page pinned to an end 1,024 better matches passed answered {:?}",
            answered.map(|(times, _)| times.len())
        )),
    }
    let mut driven = Driven::open(pack, &dir.join("searched-reached"))?;
    added(&mut driven, "needle", 1100.0)?;
    added(&mut driven, "needle", 3.0)?;
    let (first, after) = searched(&mut driven, Value::Null, None)?;
    let (second, end) = searched(&mut driven, after, None)?;
    let covered: Vec<f64> = first.iter().chain(&second).copied().collect();
    match searched(&mut driven, Value::Null, Some(end.clone())) {
        Ok((times, _)) if times == covered => {}
        answered => wrong[1].push(format!(
            "a page pinned to an end it reaches among capped candidates answered {answered:?}, not {covered:?}"
        )),
    }
    if let Err(error) = paged(&mut driven, end, None, 2000.0) {
        wrong[1].push(format!("a page of 2,000 past a cursor refused: {error}"));
    }
    Ok(wrong)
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
        let wrong = pinned(pack, &dir)?;
        for wrong in &wrong {
            eprintln!("searched: {wrong}");
        }
        let pinned = bench_trace::exact(
            "",
            "a search page read again from its start with a later page's end pinned hands every row to that end",
            "checks",
            wrong.len() as u64,
            0,
        );
        let [outran, reached] = candidates(pack, &dir)?;
        let mut candidates = true;
        for (wrong, gate) in [
            (
                outran,
                "a search page pinned to an end 1,024 better matches pushed past Convex's candidates refuses as a search scanning too many documents",
            ),
            (
                reached,
                "a search page pinned to an end it reaches among capped candidates hands every row to that end, and a page past a cursor answers",
            ),
        ] {
            for wrong in &wrong {
                eprintln!("searched: {wrong}");
            }
            candidates &= bench_trace::exact("", gate, "checks", wrong.len() as u64, 0);
        }
        let (small, large) = (walked(pack, &dir, 100)?, walked(pack, &dir, 1_000)?);
        println!(
            "search page depth: engine work {} at 100, {} at 1000",
            small.1, large.1
        );
        Ok(pinned
            & candidates
            & super::linear(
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
