//! `typing <pack> [dir]`: what one keystroke into a row of a long list costs the core while every
//! page of the list is watched, at `n` and `10n` rows, over the bench application's pack with a
//! deployment that never answers. The list is `watch:paged`, a page of 64 rows of one run at a
//! time under the index's equality on `run`, each page watched from the cursor the one before it
//! continued at, as a long note's blocks are watched a page at a time; a keystroke is one
//! `watch:bump` of the first row, its body one character longer. A write reaches only the page
//! whose window holds its row (docs/spec/queries/pagination.yaml, Reached), and that page's run
//! reads to its pinned end (docs/spec/queries/pagination.yaml, Reached), so a keystroke's work is
//! flat as the list grows.
//!
//! Each count is printed per keystroke with no page watched and with every page watched.
//!
//! A keystroke builds the key of every row and field it reads or writes, and spells and reads
//! back the deployment ids those rows hold, so the path is counted alone too: `n` and `10n` ids
//! spelled, read back and built into a field's key allocate once a key and nothing else.

use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

use binding::{CallKind, CoreAnswer, CoreInput};
use value::{Object, Value};

use super::device::{request, Driven};
use crate::HEAP;

const RUN: &str = "typing";
const PAGE: f64 = 64.0;

fn object(fields: Vec<(&str, Value)>) -> Value {
    let mut object = Object::new();
    for (name, value) in fields {
        object.insert(name, value);
    }
    Value::Object(object)
}

/// What `keystrokes` keystrokes cost together.
#[derive(Default)]
struct Typed {
    blocks: u64,
    bytes: u64,
    operations: u64,
    runs: u64,
    publishes: u64,
    published: u64,
    micros: u128,
}

/// The value the last answer handed `watch` holds.
fn answered(driven: &Driven, watch: u32) -> Option<Value> {
    driven
        .published
        .iter()
        .flatten()
        .rev()
        .find(|(subscribers, _)| subscribers.contains(&watch))
        .and_then(|(_, answer)| match answer {
            Some(CoreAnswer::Returned { value }) => Value::decode(value).ok(),
            _ => None,
        })
}

/// `count` rows, every page of their list watched when `watched`, then `keystrokes` keystrokes
/// into the first after one that warms its page.
fn typed(
    pack: &str,
    dir: &Path,
    count: u32,
    watched: bool,
    keystrokes: u32,
) -> Result<Typed, String> {
    let mut driven = Driven::open(pack, dir)?;
    driven.call(
        CallKind::Mutation,
        "watch:seed",
        &object(vec![
            ("run", Value::String(RUN.to_owned())),
            ("count", Value::Float64(f64::from(count))),
            ("bytes", Value::Float64(64.0)),
        ]),
    )?;
    driven.published = Some(Vec::new());
    let mut cursor = Value::Null;
    for page in 1.. {
        if !watched {
            break;
        }
        let args = object(vec![
            ("run", Value::String(RUN.to_owned())),
            (
                "paginationOpts",
                object(vec![("numItems", Value::Float64(PAGE)), ("cursor", cursor)]),
            ),
        ]);
        driven.drive(vec![CoreInput::Watch {
            watch: page,
            provider: 0,
            request: request(CallKind::Query, "watch:paged", &args),
            hosted: true,
        }])?;
        let answer = answered(&driven, page).ok_or("a page answered nothing")?;
        if answer.get("isDone") == Some(&Value::Boolean(true)) {
            break;
        }
        cursor = answer
            .get("continueCursor")
            .cloned()
            .ok_or("a page has no continueCursor")?;
    }
    let mut body = String::from("0:");
    let mut keystroke = |driven: &mut Driven| {
        body.push('a');
        let args = object(vec![
            ("run", Value::String(RUN.to_owned())),
            ("n", Value::Float64(0.0)),
            ("body", Value::String(body.clone())),
        ]);
        driven
            .call(CallKind::Mutation, "watch:bump", &args)
            .map(drop)
    };
    keystroke(&mut driven)?;
    driven.published = Some(Vec::new());
    let operations = driven.core.store_operations();
    let runs = driven.core.watch_runs();
    let started = Instant::now();
    let (usage, typed) = HEAP.measure(|| {
        for _ in 0..keystrokes {
            keystroke(&mut driven)?;
        }
        Ok::<(), String>(())
    });
    let micros = started.elapsed().as_micros();
    typed?;
    let published = driven.published.take().unwrap_or_default();
    Ok(Typed {
        blocks: usage.blocks,
        bytes: usage.allocated,
        operations: driven.core.store_operations() - operations,
        runs: driven.core.watch_runs() - runs,
        publishes: u64::try_from(published.len()).unwrap_or(u64::MAX),
        published: published
            .iter()
            .map(|(_, answer)| match answer {
                Some(CoreAnswer::Returned { value }) => value.len() as u64,
                _ => 0,
            })
            .sum(),
        micros,
    })
}

fn per(total: u64, keystrokes: u32) -> u64 {
    total / u64::from(keystrokes)
}

fn report(label: &str, size: u32, typed: &Typed, keystrokes: u32) {
    println!(
        "typing {size} rows, {label}: {} allocations, {} bytes, {} store operations, {} watch runs, {} publications of {} bytes, {} us per keystroke",
        per(typed.blocks, keystrokes),
        per(typed.bytes, keystrokes),
        per(typed.operations, keystrokes),
        per(typed.runs, keystrokes),
        per(typed.publishes, keystrokes),
        per(typed.published, keystrokes),
        per(u64::try_from(typed.micros).unwrap_or(u64::MAX), keystrokes),
    );
}

/// What spelling, reading back and keying `count` ids allocates past the one block each key is.
fn keyed(count: u32) -> Result<u64, String> {
    let mut out = String::with_capacity(64);
    let (usage, kept) = HEAP.measure(|| storage::keyed(count, &mut out));
    if kept != count {
        return Err(format!(
            "{} of {count} ids read back as another",
            count - kept
        ));
    }
    Ok(usage.blocks.saturating_sub(u64::from(count)))
}

/// A list answer of `rows` rows, the first's title `title`.
fn listed(rows: u32, title: &str) -> Vec<u8> {
    Value::Array(
        (0..rows)
            .map(|row| {
                object(vec![
                    ("_creationTime", Value::Float64(f64::from(row))),
                    ("_id", Value::String(format!("k{row:031}"))),
                    (
                        "title",
                        Value::String(if row == 0 {
                            title.to_owned()
                        } else {
                            format!("note {row}")
                        }),
                    ),
                ])
            })
            .collect(),
    )
    .encode()
}

/// What computing the edits of one keystroke into the first of `rows` rows allocates.
fn edited(rows: u32) -> Result<u64, String> {
    let (previous, next) = (listed(rows, "abc"), listed(rows, "abcd"));
    let (usage, edits) = HEAP.measure(|| kernel::edits(&previous, &next));
    if edits != Some(1) {
        return Err(format!(
            "a keystroke's edits were {edits:?}, not one splice"
        ));
    }
    Ok(usage.blocks)
}

fn gates(pack: &str, dir: &Path) -> Result<bool, String> {
    let ids = 10_000;
    let (few, many) = (keyed(ids)?, keyed(10 * ids)?);
    let mut pass = super::none(
        "Typing",
        "allocations keying a row past one a key",
        "allocations",
        u64::from(ids),
        few,
        many,
    );
    let rows = 1_000;
    pass &= super::flat(
        "Typing",
        "allocations computing a keystroke's edits",
        "allocations",
        u64::from(rows),
        edited(rows)?,
        edited(10 * rows)?,
    );
    let (n, keystrokes) = (200, 20);
    for size in [n, 10 * n] {
        let typed = typed(pack, &dir.join("unwatched"), size, false, keystrokes)?;
        report("no page watched", size, &typed, keystrokes);
    }
    let small = typed(pack, &dir.join("n"), n, true, keystrokes)?;
    let large = typed(pack, &dir.join("10n"), 10 * n, true, keystrokes)?;
    report("every page watched", n, &small, keystrokes);
    report("every page watched", 10 * n, &large, keystrokes);
    for (name, unit, small, large) in [
        ("watch runs per keystroke", "runs", small.runs, large.runs),
        (
            "allocations per keystroke",
            "allocations",
            small.blocks,
            large.blocks,
        ),
        (
            "store operations per keystroke",
            "operations",
            small.operations,
            large.operations,
        ),
        (
            "published bytes per keystroke",
            "bytes",
            small.published,
            large.published,
        ),
    ] {
        pass &= super::flat(
            "Typing",
            name,
            unit,
            u64::from(n),
            per(small, keystrokes),
            per(large, keystrokes),
        );
    }
    Ok(pass)
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench scale typing <pack> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("typing-harness"),
        std::path::PathBuf::from,
    );
    let gated = gates(pack, &dir);
    std::fs::remove_dir_all(&dir).ok();
    match gated {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
