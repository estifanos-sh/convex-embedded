//! The core audit's wrong answers, each held to none at `n` and `10n` rows on a local table run
//! through the kernel's own plans:
//!
//! - C1 `creation range`: `by_creation_time` bounded by `gt`, `gte`, `lt`, `lte` and `eq` on
//!   `_creationTime`, each way and paged, against the creation times sorted
//!   (docs/spec/principles.yaml, Convex);
//! - C4 `by_id range`: `by_id` bounded by `gt`, `gte`, `lt`, `lte` and `eq` on `_id`, each way and
//!   paged, against the ids sorted as Convex's index sorts them, by the text of the id
//!   (convex-backend `crates/common/src/index.rs`, `IndexKey::to_bytes`), over minted ids and over
//!   the hosted ids of rows a played deployment landed;
//! - C2 `staged search`: a mutation patching every second stored row in descending id order, then
//!   searching, reads each row as the mutation left it
//!   (docs/spec/search/consistency.yaml, Staged).

use std::path::Path;
use std::process::ExitCode;

use binding::CallKind;
use value::{Object, Value};

use super::device::Driven;

fn arguments(fields: &[(&str, Value)]) -> Value {
    let mut args = Object::new();
    for (name, value) in fields {
        args.insert(*name, value.clone());
    }
    Value::Object(args)
}

fn text(held: &str) -> Value {
    Value::String(held.to_owned())
}

fn answer(driven: &mut Driven, kind: CallKind, name: &str, args: &Value) -> Result<Value, String> {
    driven
        .call(kind, name, args)?
        .ok_or_else(|| format!("{name} did not settle"))
}

fn times(held: Option<&Value>) -> Result<Vec<f64>, String> {
    held.and_then(Value::as_array)
        .ok_or_else(|| "an answer is not an array".to_owned())?
        .iter()
        .map(|time| match time {
            Value::Float64(time) => Ok(*time),
            _ => Err("an answer holds a value that is not a time".to_owned()),
        })
        .collect()
}

fn wrong(got: &[f64], expected: &[f64]) -> u64 {
    let apart = got
        .iter()
        .zip(expected)
        .filter(|(got, expected)| got.total_cmp(expected).is_ne())
        .count();
    (apart + got.len().abs_diff(expected.len())) as u64
}

fn created(pack: &str, dir: &Path, n: u32) -> Result<u64, String> {
    let mut driven = Driven::open(pack, &dir.join(format!("found-created-{n}")))?;
    for at in 0..n {
        let title = arguments(&[("title", text(&format!("row {at}")))]);
        answer(&mut driven, CallKind::Mutation, "local/finds:add", &title)?;
    }
    let none = Value::Object(Object::new());
    let all = times(Some(&answer(
        &mut driven,
        CallKind::Query,
        "local/finds:times",
        &none,
    )?))?;
    let at = *all
        .get(all.len() / 2)
        .ok_or_else(|| "no row was added".to_owned())?;
    let held = |keep: &dyn Fn(f64) -> bool| -> Vec<f64> {
        all.iter().copied().filter(|time| keep(*time)).collect()
    };
    let reversed = |mut rows: Vec<f64>| {
        rows.reverse();
        rows
    };
    let ranged = answer(
        &mut driven,
        CallKind::Query,
        "local/finds:ranged",
        &arguments(&[("at", Value::Float64(at))]),
    )?;
    let Value::Object(ranged) = ranged else {
        return Err("ranged answered no object".to_owned());
    };
    let gt = held(&|time| time > at);
    let lt = held(&|time| time < at);
    let mut apart = 0;
    for (name, expected) in [
        ("gt", gt.clone()),
        ("gte", held(&|time| time >= at)),
        ("lt", lt.clone()),
        ("lte", held(&|time| time <= at)),
        ("eq", held(&|time| time.total_cmp(&at).is_eq())),
        ("gtDesc", reversed(gt.clone())),
        ("ltDesc", reversed(lt)),
    ] {
        apart += wrong(&times(ranged.get(name))?, &expected);
    }
    let mut paged = Vec::new();
    let mut cursor = Value::Null;
    for _ in 0..=n {
        let page = answer(
            &mut driven,
            CallKind::Query,
            "local/finds:paged",
            &arguments(&[
                ("at", Value::Float64(at)),
                (
                    "paginationOpts",
                    arguments(&[
                        ("numItems", Value::Float64(8.0)),
                        ("cursor", cursor.clone()),
                    ]),
                ),
            ]),
        )?;
        let Value::Object(page) = page else {
            return Err("paged answered no object".to_owned());
        };
        paged.extend(times(page.get("page"))?);
        if page.get("isDone") == Some(&Value::Boolean(true)) {
            break;
        }
        cursor = page
            .get("continueCursor")
            .cloned()
            .ok_or_else(|| "a page names no cursor".to_owned())?;
    }
    Ok(apart + wrong(&paged, &gt))
}

fn texts(held: Option<&Value>) -> Result<Vec<String>, String> {
    held.and_then(Value::as_array)
        .ok_or_else(|| "an answer is not an array".to_owned())?
        .iter()
        .map(|id| match id {
            Value::String(id) => Ok(id.clone()),
            _ => Err("an answer holds a value that is not an id".to_owned()),
        })
        .collect()
}

fn mismatch(got: &[String], expected: &[String]) -> u64 {
    let apart = got
        .iter()
        .zip(expected)
        .filter(|(got, expected)| got != expected)
        .count();
    (apart + got.len().abs_diff(expected.len())) as u64
}

/// The functions a `by_id` check calls: the ranges around an id, and a page of the rows past it.
struct Ids {
    ranged: &'static str,
    /// Whether one call answers every range: a replicated query reads at most 2,048 documents.
    whole: bool,
    paged: &'static str,
}

const LOCAL: Ids = Ids {
    ranged: "local/finds:idRanged",
    whole: true,
    paged: "local/finds:idPaged",
};

const HOSTED: Ids = Ids {
    ranged: "watch:idRange",
    whole: false,
    paged: "watch:idPaged",
};

fn by_id(pack: &str, dir: &Path, n: u32) -> Result<u64, String> {
    let mut driven = Driven::open(pack, &dir.join(format!("found-by-id-{n}")))?;
    for at in 0..n {
        let title = arguments(&[("title", text(&format!("row {at}")))]);
        answer(&mut driven, CallKind::Mutation, "local/finds:add", &title)?;
    }
    let none = Value::Object(Object::new());
    let sorted = texts(Some(&answer(
        &mut driven,
        CallKind::Query,
        "local/finds:ids",
        &none,
    )?))?;
    ranged(&mut driven, &LOCAL, sorted, n)
}

/// `by_id` over the rows a played deployment hosted, read from the store offline.
fn by_id_hosted(pack: &str, dir: &Path, n: u32) -> Result<u64, String> {
    let (mut driven, ids) = super::stand::hosted(pack, &dir.join(format!("found-hosted-{n}")), n)?;
    ranged(&mut driven, &HOSTED, ids, n)
}

fn ranged(driven: &mut Driven, ids: &Ids, mut sorted: Vec<String>, n: u32) -> Result<u64, String> {
    sorted.sort();
    let at = sorted
        .get(sorted.len() / 2)
        .cloned()
        .ok_or_else(|| "no row was added".to_owned())?;
    let held = |keep: &dyn Fn(&str) -> bool| -> Vec<String> {
        sorted.iter().filter(|id| keep(id)).cloned().collect()
    };
    let reversed = |mut rows: Vec<String>| {
        rows.reverse();
        rows
    };
    let ranged = if ids.whole {
        let whole = answer(
            driven,
            CallKind::Query,
            ids.ranged,
            &arguments(&[("at", text(&at))]),
        )?;
        let Value::Object(whole) = whole else {
            return Err("idRanged answered no object".to_owned());
        };
        whole
    } else {
        let mut each = Object::new();
        for name in [
            "all", "allDesc", "gt", "gte", "lt", "lte", "eq", "gtDesc", "ltDesc",
        ] {
            let held = answer(
                driven,
                CallKind::Query,
                ids.ranged,
                &arguments(&[("at", text(&at)), ("range", text(name))]),
            )?;
            each.insert(name, held);
        }
        each
    };
    let gt = held(&|id| id > at.as_str());
    let lt = held(&|id| id < at.as_str());
    let mut apart = 0;
    for (name, expected) in [
        ("all", sorted.clone()),
        ("allDesc", reversed(sorted.clone())),
        ("gt", gt.clone()),
        ("gte", held(&|id| id >= at.as_str())),
        ("lt", lt.clone()),
        ("lte", held(&|id| id <= at.as_str())),
        ("eq", held(&|id| id == at.as_str())),
        ("gtDesc", reversed(gt.clone())),
        ("ltDesc", reversed(lt.clone())),
    ] {
        apart += mismatch(&texts(ranged.get(name))?, &expected);
    }
    for (descending, expected) in [(false, gt), (true, reversed(lt))] {
        let mut paged = Vec::new();
        let mut cursor = Value::Null;
        for _ in 0..=n {
            let page = answer(
                driven,
                CallKind::Query,
                ids.paged,
                &arguments(&[
                    ("at", text(&at)),
                    ("descending", Value::Boolean(descending)),
                    (
                        "paginationOpts",
                        arguments(&[
                            ("numItems", Value::Float64(8.0)),
                            ("cursor", cursor.clone()),
                        ]),
                    ),
                ]),
            )?;
            let Value::Object(page) = page else {
                return Err("idPaged answered no object".to_owned());
            };
            paged.extend(texts(page.get("page"))?);
            if page.get("isDone") == Some(&Value::Boolean(true)) {
                break;
            }
            cursor = page
                .get("continueCursor")
                .cloned()
                .ok_or_else(|| "a page names no cursor".to_owned())?;
        }
        apart += mismatch(&paged, &expected);
    }
    Ok(apart)
}

fn staged(pack: &str, dir: &Path, n: u32) -> Result<u64, String> {
    let mut driven = Driven::open(pack, &dir.join(format!("found-staged-{n}")))?;
    for at in 0..n {
        let title = arguments(&[("title", text(&format!("x kept {at}")))]);
        answer(&mut driven, CallKind::Mutation, "local/finds:add", &title)?;
    }
    let read = answer(
        &mut driven,
        CallKind::Mutation,
        "local/finds:patched",
        &arguments(&[("title", text("x patched")), ("query", text("x"))]),
    )?;
    let Value::Object(read) = read else {
        return Err("patched answered no object".to_owned());
    };
    let titles = |name: &str| -> Result<Vec<String>, String> {
        let mut held = read
            .get(name)
            .and_then(Value::as_array)
            .ok_or_else(|| format!("patched answered no {name}"))?
            .iter()
            .map(|title| match title {
                Value::String(title) => Ok(title.clone()),
                _ => Err("a title is not a string".to_owned()),
            })
            .collect::<Result<Vec<_>, _>>()?;
        held.sort();
        Ok(held)
    };
    let (found, expected) = (titles("found")?, titles("expected")?);
    let apart = found
        .iter()
        .zip(&expected)
        .filter(|(found, expected)| found != expected)
        .count()
        + found.len().abs_diff(expected.len());
    Ok(apart as u64)
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench-core scale found <pack> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("found-scale"),
        std::path::PathBuf::from,
    );
    let measured = (|| -> Result<bool, String> {
        let mut pass = super::none(
            "C1",
            "creation range",
            "rows a by_creation_time range reads wrongly",
            100,
            created(pack, &dir, 100)?,
            created(pack, &dir, 1_000)?,
        );
        pass &= super::none(
            "C4",
            "by_id range",
            "rows a by_id range reads wrongly",
            100,
            by_id(pack, &dir, 100)?,
            by_id(pack, &dir, 1_000)?,
        );
        pass &= super::none(
            "C4",
            "by_id range, hosted ids",
            "rows a by_id range over hosted ids reads wrongly",
            100,
            by_id_hosted(pack, &dir, 100)?,
            by_id_hosted(pack, &dir, 1_000)?,
        );
        pass &= super::none(
            "C2",
            "staged search",
            "rows a mutation's search reads other than as it left them",
            16,
            staged(pack, &dir, 16)?,
            staged(pack, &dir, 160)?,
        );
        Ok(pass)
    })();
    std::fs::remove_dir_all(&dir).ok();
    match measured {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("found: {error}");
            ExitCode::FAILURE
        }
    }
}
