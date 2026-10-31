//! `typing <pack> [dir]`: what one keystroke into a row of a long list costs the core while every
//! page of the list is watched, at `n` and `10n` rows, over the bench application's pack on a
//! device offline, whose store answers every page (docs/spec/queries/pagination.yaml, Unpinned,
//! keeps an unpinned page reading its own write loading online). The list is `watch:paged`, a page of 64 rows of one run at a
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
//! spelled, read back and built into a field's key allocate once a key and nothing else. The key
//! buffers the store keeps between operations are counted after `k` and `10k` keystrokes, which
//! leave as many.
//!
//! A keystroke's outbox append is counted alone too, into a row whose body is `n` and `10n`
//! bytes: typed into the body, and into the title beside it. An append reads nothing back and
//! allocates a count of blocks the row's size does not move; into the title it allocates bytes
//! the body does not move, and into the body the bytes of the field it rewrites
//! (docs/spec/storage/outbox.md, Append).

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
    /// The key buffers the store keeps once the keystrokes end, and the bytes they hold.
    spared: (u64, u64),
}

/// The value the last answer handed `watch` holds.
fn answered(driven: &Driven, watch: u32) -> Option<Value> {
    driven
        .published
        .iter()
        .flatten()
        .rev()
        .find(|publication| publication.subscribers.contains(&watch))
        .and_then(|publication| match &publication.answer {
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
    driven.drive(vec![CoreInput::Network { online: false }])?;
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
            .map(|publication| publication.bytes.unwrap_or(0))
            .sum(),
        micros,
        spared: driven.core.store_spared(),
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

/// What `keystrokes` keystrokes into a row whose body is `size` bytes cost the outbox's appends,
/// typed into its title when `title`: bytes read back, allocations, bytes allocated and bytes
/// written, per keystroke.
fn appended(size: usize, title: bool) -> Result<[u64; 4], String> {
    let keystrokes = 20;
    let mut usage = None;
    let typed = storage::typed(size, keystrokes, title, &mut |appends| {
        let (used, appended) = HEAP.measure(appends);
        usage = Some(used);
        appended
    })
    .map_err(|error| error.to_string())?;
    let usage = usage.ok_or("the probe measured nothing")?;
    let per = |total: u64| total / keystrokes as u64;
    Ok([
        per(typed.fetched),
        per(usage.blocks),
        per(usage.allocated),
        per(typed.written),
    ])
}

fn outboxed() -> Result<bool, String> {
    let n = 16 * 1024;
    let mut pass = true;
    for (title, shape) in [(false, "into a body"), (true, "into a title beside a body")] {
        let (small, large) = (appended(n, title)?, appended(10 * n, title)?);
        println!(
            "typing outbox {shape}, {n} and {} bytes: {} and {} bytes read, {} and {} allocations, {} and {} bytes allocated, {} and {} bytes written per keystroke",
            10 * n,
            small[0],
            large[0],
            small[1],
            large[1],
            small[2],
            large[2],
            small[3],
            large[3],
        );
        let n = n as u64;
        pass &= super::none(
            "Typing",
            &format!("outbox bytes read per keystroke {shape}"),
            "bytes",
            n,
            small[0],
            large[0],
        );
        pass &= super::flat(
            "Typing",
            &format!("outbox allocations per keystroke {shape}"),
            "allocations",
            n,
            small[1],
            large[1],
        );
        let bytes = if title { super::flat } else { super::linear };
        pass &= bytes(
            "Typing",
            &format!("outbox bytes allocated per keystroke {shape}"),
            "bytes",
            n,
            small[2],
            large[2],
        );
    }
    Ok(pass)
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
    pass &= outboxed()?;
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
    let (few, many) = (
        typed(pack, &dir.join("few"), n, true, keystrokes)?,
        typed(pack, &dir.join("many"), n, true, 10 * keystrokes)?,
    );
    println!(
        "typing key buffers kept, {keystrokes} and {} keystrokes: {} and {} buffers of {} and {} bytes",
        10 * keystrokes,
        few.spared.0,
        many.spared.0,
        few.spared.1,
        many.spared.1,
    );
    pass &= super::flat(
        "Typing",
        "key buffers the store keeps across keystrokes",
        "buffers",
        u64::from(keystrokes),
        few.spared.0,
        many.spared.0,
    );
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
