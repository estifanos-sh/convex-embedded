//! `keystrokes <pack> <socket> [dir]`: what one keystroke into a row of a long list costs the core while every
//! page of the list is watched, at `n` and `10n` rows, over the bench application's pack. The
//! bench application's deployment in process (`heavy.rs`) holds the rows and answers each page's open and watch
//! (docs/spec/sync/pages.yaml, Watch), so every page pins and a keystroke reads its page
//! through the own-write overlay (docs/spec/queries/pagination.yaml, Unpinned keeps an unpinned
//! page loading online). The keystrokes are counted online, with the network then turned off, and
//! over rows only the device wrote, which no deployment pins and the store answers.
//!
//! The list is `watch:paged`, a page of 64 rows of one run at a time under the index's equality
//! on `run`, each page watched from the cursor the one before it continued at, as a long note's
//! blocks are watched a page at a time; a keystroke is one `watch:bump` of the first row, its
//! body one character longer. A write reaches only the page whose window holds its row
//! (docs/spec/queries/pagination.yaml, Reached), and that page's run reads to its pinned end
//! (docs/spec/queries/pagination.yaml, Reached), so a keystroke's work is flat as the list grows.
//!
//! Each count is printed per keystroke with no page watched and with every page watched in each
//! venue.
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
//!
//! The renders a keystroke into a collaborative title takes are counted with three readers open.
//!
//! The deployment's page reruns are counted over a write to the first row of each page in turn,
//! every page watched and each write pushed and answered: a write reruns the one page whose range
//! holds its row, at every size.

use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

use binding::{CallKind, CoreAnswer, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;
use bench_trace::phases;

use crate::HEAP;

const RUN: &str = "keystrokes";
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
    /// The live log's folds the keystrokes made, no hide among them (docs/spec/storage/maintenance.md, Called).
    folded: u64,
    /// The key buffers the store keeps once the keystrokes end, and the bytes they hold.
    spared: (u64, u64),
    /// The reads, writes and scans of the keystrokes, by the keyspace each lies in.
    keyspaces: std::collections::BTreeMap<String, [u64; 3]>,
    /// The commit's allocations by phase of the store, `[entries, allocations, bytes]` each, over
    /// the keystrokes.
    phases: phases::Totals,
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

/// Where the keystrokes are typed.
#[derive(Clone, Copy, PartialEq)]
enum Venue {
    /// No page watched, the rows the device seeded itself.
    Unwatched,
    /// Every page pinned by the deployment, the network up.
    Online,
    /// Every page pinned, then the network turned off.
    Offline,
    /// Every page watched over rows the device wrote offline, which no deployment answers, so
    /// the store answers them unpinned.
    Device,
}

/// `count` rows, every page of their list watched unless `venue` is [`Venue::Unwatched`], then
/// `keystrokes` keystrokes into the first after one that warms its page.
fn typed(
    pack: &str,
    program: &str,
    dir: &Path,
    count: u32,
    venue: Venue,
    keystrokes: u32,
) -> Result<Typed, String> {
    let watched = venue != Venue::Unwatched;
    let pinned = matches!(venue, Venue::Online | Venue::Offline);
    let mut driven = Driven::opened(pack, dir, pinned, &|_| Ok(()))?;
    let mut deployment = if pinned {
        Some(Socket::open(program)?)
    } else {
        None
    };
    if let Some(socket) = deployment.as_mut() {
        for from in (0..count).step_by(SEEDED) {
            socket.write(
                SEED,
                &serde_json::json!({
                    "run": RUN,
                    "count": SEEDED.min(usize::try_from(count - from).unwrap_or(SEEDED)),
                    "bytes": 64,
                    "from": from,
                }),
            )?;
        }
        socket.answer(&mut driven)?;
    } else {
        driven.drive(vec![CoreInput::Network { online: false }])?;
        driven.call(
            CallKind::Mutation,
            SEED,
            &object(vec![
                ("run", Value::String(RUN.to_owned())),
                ("count", Value::Float64(f64::from(count))),
                ("bytes", Value::Float64(64.0)),
            ]),
        )?;
    }
    driven.published = Some(Vec::new());
    if watched {
        paged(&mut driven, deployment.as_mut())?;
    }
    if venue == Venue::Offline {
        driven.drive(vec![CoreInput::Network { online: false }])?;
        if let Some(socket) = deployment.as_mut() {
            socket.answer(&mut driven)?;
        }
    }
    let mut body = String::from("0:");
    let mut keystroke = |driven: &mut Driven| {
        body.push('a');
        let args = object(vec![
            ("run", Value::String(RUN.to_owned())),
            ("n", Value::Float64(0.0)),
            ("body", Value::String(body.clone())),
        ]);
        let called = driven.call(CallKind::Mutation, "watch:bump", &args);
        driven.wire.clear();
        called.map(drop)
    };
    keystroke(&mut driven)?;
    driven.published = Some(Vec::new());
    let operations = driven.core.store_operations();
    let runs = driven.core.watch_runs();
    let folded = driven.core.store_idled();
    phases::clear();
    let started = Instant::now();
    let (usage, typed) = HEAP.measure(|| {
        for _ in 0..keystrokes {
            keystroke(&mut driven)?;
        }
        Ok::<(), String>(())
    });
    let micros = started.elapsed().as_micros();
    let phases = phases::take();
    typed?;
    let published = driven.published.take().unwrap_or_default();
    let operations = driven.core.store_operations() - operations;
    let runs = driven.core.watch_runs() - runs;
    let folded = driven.core.store_idled() - folded;
    let keyspaces = keystroked(&mut driven, &mut keystroke, keystrokes)?;
    if let Some(socket) = deployment {
        socket.close();
    }
    Ok(Typed {
        phases,
        keyspaces,
        blocks: usage.blocks,
        bytes: usage.allocated,
        operations,
        runs,
        publishes: u64::try_from(published.len()).unwrap_or(u64::MAX),
        published: published
            .iter()
            .map(|publication| publication.bytes.unwrap_or(0))
            .sum(),
        micros,
        folded,
        spared: driven.core.store_spared(),
    })
}

/// Watches every page of the list, each from the cursor the one before it continued at, the
/// deployment answering each where there is one; the pages watched.
fn paged(driven: &mut Driven, mut deployment: Option<&mut Socket>) -> Result<u32, String> {
    let mut cursor = Value::Null;
    for page in 1.. {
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
        if let Some(socket) = deployment.as_deref_mut() {
            socket.answer(driven)?;
        }
        let answer = answered(driven, page).ok_or("a page answered nothing")?;
        if answer.get("isDone") == Some(&Value::Boolean(true)) {
            return Ok(page);
        }
        cursor = answer
            .get("continueCursor")
            .cloned()
            .ok_or("a page has no continueCursor")?;
    }
    Err("the list never ended".to_owned())
}

/// The deployment's reruns of the list's pages once `count` rows are seeded and every page is
/// watched, over one write to the first row of each page in turn, sent and answered: a write
/// reruns the one page whose range holds its row, never a page that ends before it or starts past
/// it (convex-backend `reads.rs`, `writes_overlap_by_index`). The pages written and the writes
/// that reran other than exactly one page.
fn reran(pack: &str, program: &str, dir: &Path, count: u32) -> Result<[u64; 2], String> {
    let mut driven = Driven::opened(pack, dir, true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    for from in (0..count).step_by(SEEDED) {
        socket.write(
            SEED,
            &serde_json::json!({
                "run": RUN,
                "count": SEEDED.min(usize::try_from(count - from).unwrap_or(SEEDED)),
                "bytes": 64,
                "from": from,
            }),
        )?;
    }
    socket.answer(&mut driven)?;
    driven.published = Some(Vec::new());
    let pages = paged(&mut driven, Some(&mut socket))?;
    let (mut edits, mut strays) = (0, 0);
    for page in 0..pages {
        let first = f64::from(page) * PAGE;
        if first >= f64::from(count) {
            break;
        }
        edits += 1;
        let before = socket.pulled("open")?[0];
        driven.call(
            CallKind::Mutation,
            "watch:bump",
            &object(vec![
                ("run", Value::String(RUN.to_owned())),
                ("n", Value::Float64(first)),
                ("body", Value::String(format!("{first}: edited"))),
            ]),
        )?;
        socket.answer(&mut driven)?;
        if socket.pulled("open")?[0] - before != 1 {
            strays += 1;
        }
    }
    socket.close();
    Ok([edits, strays])
}

/// The store steps a point watch's open costs once `count` rows are seeded and watched as one
/// page: `count` point watches, each reading one row of that live page, opened and answered in
/// turn. A device run asks whether a row it read is held only by a page asleep
/// (docs/spec/sync/pages.yaml, Unreturned), which costs that row's memberships, never the page's
/// other rows. The steps per open.
fn narrow(pack: &str, program: &str, dir: &Path, count: u32) -> Result<u64, String> {
    let mut driven = Driven::opened(pack, dir, true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    for from in (0..count).step_by(SEEDED) {
        socket.write(
            SEED,
            &serde_json::json!({
                "run": RUN,
                "count": SEEDED.min(usize::try_from(count - from).unwrap_or(SEEDED)),
                "bytes": 64,
                "from": from,
            }),
        )?;
    }
    socket.answer(&mut driven)?;
    driven.published = Some(Vec::new());
    let args = object(vec![
        ("run", Value::String(RUN.to_owned())),
        (
            "paginationOpts",
            object(vec![
                ("numItems", Value::Float64(f64::from(count))),
                ("cursor", Value::Null),
            ]),
        ),
    ]);
    driven.drive(vec![CoreInput::Watch {
        watch: 1,
        provider: 0,
        request: request(CallKind::Query, "watch:paged", &args),
        hosted: true,
    }])?;
    socket.answer(&mut driven)?;
    let steps = driven.core.store_steps();
    for at in 0..count {
        let args = object(vec![
            ("run", Value::String(RUN.to_owned())),
            ("n", Value::Float64(f64::from(at))),
        ]);
        driven.drive(vec![CoreInput::Watch {
            watch: at + 2,
            provider: 0,
            request: request(CallKind::Query, "watch:body", &args),
            hosted: true,
        }])?;
        socket.answer(&mut driven)?;
    }
    let steps = driven.core.store_steps() - steps;
    socket.close();
    Ok(per(steps, count))
}

/// A body view of row 0 of a run, opened ahead of the run's list so its run comes first in a
/// turn, and a view of row 0 itself left, whose page no longer counts; the deployment then moves
/// row 0 out of the run. In the turn the list's new answer lands, before its held copy is filed
/// again, row 0 is one no counted page returns, so the body view answers the deployment's copy,
/// `null`, and never runs over the left page's copy of row 0 (docs/spec/queries/watches.yaml,
/// Upgraded). The body view's answers after the move that showed row 0's body, and whether its
/// last answer was other than `null`.
fn stale(pack: &str, program: &str, dir: &Path) -> Result<[u64; 2], String> {
    let mut driven = Driven::opened(pack, dir, true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let run = || Value::String(STALE.to_owned());
    socket.write(
        SEED,
        &serde_json::json!({ "run": STALE, "count": 4, "bytes": 64 }),
    )?;
    socket.answer(&mut driven)?;
    driven.published = Some(Vec::new());
    let watch = |watch: u32, name: &str, args: &Value| CoreInput::Watch {
        watch,
        provider: 0,
        request: request(CallKind::Query, name, args),
        hosted: true,
    };
    let list = object(vec![
        ("run", run()),
        (
            "paginationOpts",
            object(vec![
                ("numItems", Value::Float64(16.0)),
                ("cursor", Value::Null),
            ]),
        ),
    ]);
    driven.drive(vec![
        watch(
            2,
            "watch:body",
            &object(vec![("run", run()), ("n", Value::Float64(0.0))]),
        ),
        watch(1, "watch:paged", &list),
    ])?;
    socket.answer(&mut driven)?;
    let first = answered(&driven, 1)
        .and_then(|answer| answer.get("page")?.as_array()?.first()?.get("_id").cloned())
        .ok_or("the list answered no row 0")?;
    driven.drive(vec![watch(3, "watch:get", &object(vec![("id", first)]))])?;
    socket.answer(&mut driven)?;
    driven.drive(vec![CoreInput::Unwatch { watch: 3 }])?;
    socket.answer(&mut driven)?;
    let from = driven.published.as_ref().map_or(0, Vec::len);
    socket.write(
        "watch:move",
        &serde_json::json!({ "run": STALE, "n": 0, "into": "moved", "to": 0 }),
    )?;
    socket.moved(&mut driven)?;
    socket.answer(&mut driven)?;
    socket.close();
    let answers: Vec<Option<Value>> = driven
        .published
        .iter()
        .flatten()
        .skip(from)
        .filter(|publication| publication.subscribers.contains(&2))
        .map(|publication| match &publication.answer {
            Some(CoreAnswer::Returned { value }) => Value::decode(value).ok(),
            _ => None,
        })
        .collect();
    let shown = answers
        .iter()
        .flatten()
        .filter(|value| value.as_str().is_some())
        .count() as u64;
    println!(
        "typing stale body view: {} answers after the move, {shown} showing the moved row",
        answers.len()
    );
    let null = matches!(answers.last(), Some(Some(Value::Null)));
    Ok([shown, u64::from(!null)])
}

/// The reads, writes and scans of `keystrokes` more keystrokes, by the keyspace each lies in.
fn keystroked(
    driven: &mut Driven,
    keystroke: &mut dyn FnMut(&mut Driven) -> Result<(), String>,
    keystrokes: u32,
) -> Result<std::collections::BTreeMap<String, [u64; 3]>, String> {
    let mut failure = None;
    let keyspaces = storage::operated(&mut || {
        for _ in 0..keystrokes {
            if let Err(error) = keystroke(driven) {
                failure = Some(error);
                break;
            }
        }
        Ok(())
    })
    .map_err(|error| error.to_string())?;
    failure.map_or(Ok(keyspaces), Err)
}

fn rendered(pack: &str, dir: &Path, watches: &[&str], keystrokes: u32) -> Result<u64, String> {
    let mut driven = Driven::open(pack, dir)?;
    let run = || object(vec![("run", Value::String(RUN.to_owned()))]);
    let retitle = |at: u32| {
        object(vec![
            ("run", Value::String(RUN.to_owned())),
            ("at", Value::Float64(f64::from(at))),
            ("text", Value::String("a".to_owned())),
        ])
    };
    driven.call(
        CallKind::Mutation,
        "structured:create",
        &object(vec![
            ("run", Value::String(RUN.to_owned())),
            ("name", Value::String("sheet".to_owned())),
        ]),
    )?;
    driven.drive(
        (1..)
            .zip(watches)
            .map(|(watch, name)| CoreInput::Watch {
                watch,
                provider: 0,
                request: request(CallKind::Query, name, &run()),
                hosted: false,
            })
            .collect(),
    )?;
    driven.call(CallKind::Mutation, "structured:retitle", &retitle(0))?;
    let renders = driven.core.field_renders();
    for at in 1..=keystrokes {
        driven.call(CallKind::Mutation, "structured:retitle", &retitle(at))?;
    }
    Ok(driven.core.field_renders() - renders)
}

/// The phases of the store's commit, in the order a commit enters them, the outbox's append
/// among them; every other phase is the handler's, the rerun's or the publish's.
const COMMIT: [&str; 15] = [
    "commit",
    "held",
    "fields",
    "fields_identity",
    "rows",
    "dirty",
    "named",
    "origin",
    "images",
    "hold",
    "outbox stage",
    "outbox piece buffer growth",
    "outbox lay",
    "outbox flush",
    "outbox index",
];

/// The allocations of the phases `of` names, summed, per keystroke.
fn phased(typed: &Typed, keystrokes: u32, of: &dyn Fn(&str) -> bool) -> u64 {
    per(
        typed
            .phases
            .iter()
            .filter(|(phase, _)| of(phase))
            .map(|(_, counts)| counts[1])
            .sum(),
        keystrokes,
    )
}

/// The allocations of the keystrokes but the harness's own: its reads of the core's replies and
/// its decodes of what they settled, which apply each publication to the answer it holds.
fn product(typed: &Typed) -> u64 {
    typed.blocks
        - typed
            .phases
            .iter()
            .filter(|(phase, _)| phase.starts_with("harness"))
            .map(|(_, counts)| counts[1])
            .sum::<u64>()
}

/// The allocations of the store's commit, per keystroke.
fn committed(typed: &Typed, keystrokes: u32) -> u64 {
    phased(typed, keystrokes, &|phase| COMMIT.contains(&phase))
}

fn per(total: u64, keystrokes: u32) -> u64 {
    total / u64::from(keystrokes)
}

fn report(label: &str, size: u32, typed: &Typed, keystrokes: u32) {
    for (keyspace, [reads, writes, scans]) in &typed.keyspaces {
        println!(
            "typing {size} rows, {label}: {keyspace}: {} reads, {} writes, {} scans per keystroke",
            per(*reads, keystrokes),
            per(*writes, keystrokes),
            per(*scans, keystrokes),
        );
    }
    for (phase, [entries, blocks, bytes]) in &typed.phases {
        println!(
            "typing {size} rows, {label}: phase {phase}: {} entries, {} allocations, {} bytes per keystroke",
            per(*entries, keystrokes),
            per(*blocks, keystrokes),
            per(*bytes, keystrokes),
        );
    }
    println!(
        "typing {size} rows, {label}: of {} allocations a keystroke, the store's commit {}, the other phases (handler, page reads, publish) {}, the rest in no phase",
        per(typed.blocks, keystrokes),
        committed(typed, keystrokes),
        phased(typed, keystrokes, &|phase| !COMMIT.contains(&phase)),
    );
    println!(
        "typing {size} rows, {label}: {} allocations the product made, the harness's reads and decodes left out",
        per(product(typed), keystrokes),
    );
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

/// What computing the edits of one keystroke into the first of `rows` rows scans: the bytes of
/// the next answer it walks.
fn scanned(rows: u32) -> Result<u64, String> {
    let (previous, next) = (listed(rows, "abc"), listed(rows, "abcd"));
    let (edits, bytes) = kernel::diff_scanned(&previous, &next)
        .ok_or("a keystroke's answers could not be diffed")?;
    if edits != 1 {
        return Err(format!("a keystroke's edits were {edits}, not one splice"));
    }
    Ok(bytes as u64)
}

/// What `keystrokes` keystrokes into a row whose body is `size` bytes cost the outbox's appends,
/// typed into its title when `title`: bytes read back, allocations, bytes allocated and bytes
/// written, per keystroke.
fn appended(size: usize, title: bool) -> Result<([u64; 4], phases::Totals), String> {
    let keystrokes = 20;
    let mut usage = None;
    let mut split = Vec::new();
    let typed = bench_store::probe::typed(size, keystrokes, title, &mut |appends| {
        phases::clear();
        let (used, appended) = HEAP.measure(appends);
        split = phases::take();
        usage = Some(used);
        appended
    })
    .map_err(|error| error.to_string())?;
    let usage = usage.ok_or("the probe measured nothing")?;
    let per = |total: u64| total / keystrokes as u64;
    let split = split
        .into_iter()
        .map(|(label, counts)| (label, counts.map(per)))
        .collect();
    Ok((
        [
            per(typed.fetched),
            per(usage.blocks),
            per(usage.allocated),
            per(typed.written),
        ],
        split,
    ))
}

fn outboxed() -> Result<bool, String> {
    let n = 16 * 1024;
    let mut pass = true;
    for (title, shape) in [(false, "into a body"), (true, "into a title beside a body")] {
        let ((small, small_phases), (large, large_phases)) =
            (appended(n, title)?, appended(10 * n, title)?);
        for (size, split) in [(n, &small_phases), (10 * n, &large_phases)] {
            for (phase, [entries, blocks, bytes]) in split {
                println!(
                    "typing outbox {shape}, {size} bytes: phase {phase}: {entries} entries, {blocks} allocations, {bytes} bytes allocated per keystroke"
                );
            }
        }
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
        if !title {
            let held = small[2] <= 8 * n / 5 && large[2] <= 8 * n * 10 / 5;
            println!(
                "{}",
                super::gate(
                    "S9",
                    &format!(
                        "outbox bytes allocated per keystroke {shape} (floor 1x the body, 1.6x)"
                    ),
                    "bytes",
                    (n, 10 * n),
                    (small[2], large[2]),
                    "<= 1.6x body",
                    held,
                )
            );
            pass &= held;
        }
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

/// The bytes the store's commit allocates a keystroke typed into a note whose plain text is
/// `size` bytes, by `notes:edit`, which writes the row whole (the `rows` phase, its own).
#[expect(
    clippy::cast_precision_loss,
    reason = "a note's char offset, far below 2^52"
)]
fn rewritten(pack: &str, dir: &Path, size: usize) -> Result<u64, String> {
    let keystrokes = 20;
    let mut driven = Driven::open(pack, &dir.join(format!("rewritten-{size}")))?;
    let id = driven.note()?;
    let call = driven.next_call();
    let set = object(vec![
        ("id", id.clone()),
        ("plain", Value::String("a".repeat(size))),
    ]);
    driven.drive(vec![CoreInput::Call {
        call,
        request: request(CallKind::Mutation, "notes:set", &set),
    }])?;
    driven.drive(Vec::new())?;
    let mut bytes = 0;
    for k in 0..keystrokes {
        let edit = object(vec![
            ("id", id.clone()),
            ("pos", Value::Float64((size / 2 + k) as f64)),
            ("remove", Value::Float64(0.0)),
            ("text", Value::String("z".to_owned())),
            ("plain", Value::Boolean(true)),
        ]);
        let call = driven.next_call();
        phases::clear();
        driven.drive(vec![CoreInput::Call {
            call,
            request: request(CallKind::Mutation, "notes:edit", &edit),
        }])?;
        bytes += phases::take()
            .iter()
            .find(|(phase, _)| *phase == "rows")
            .map_or(0, |(_, [_, _, bytes])| *bytes);
        driven.drive(Vec::new())?;
    }
    Ok(bytes / keystrokes as u64)
}

/// A keystroke's commit of a row it rewrites whole allocates the row it writes, encoded once and
/// staged once, and the row it stands on, read once: each byte the row grows by costs it at most
/// three, whatever its keys cost apart from the row (docs/spec/principles.yaml, Cost).
fn rewrites(pack: &str, dir: &Path) -> Result<bool, String> {
    let n = 16 * 1024;
    let (small, large) = (rewritten(pack, dir, n)?, rewritten(pack, dir, 10 * n)?);
    let held = large.saturating_sub(small) <= 3 * 9 * n as u64;
    println!(
        "{}",
        super::gate(
            "Typing",
            "bytes a keystroke's commit allocates rewriting its row whole (3 a byte the row grows by)",
            "bytes",
            (n as u64, 10 * n as u64),
            (small, large),
            "grows <= 3x the row's growth",
            held,
        )
    );
    Ok(held)
}

const SEED: &str = "watch:seed";

/// The run [`stale`] seeds.
const STALE: &str = "stale";
/// The rows one seeding call of the deployment inserts.
const SEEDED: usize = 500;

fn seeded(pack: &str, dir: &Path) -> Result<(), String> {
    let mut driven = Driven::opened(pack, &dir.join("probe"), false, &|_| Ok(()))?;
    driven.drive(vec![CoreInput::Network { online: false }])?;
    let args = object(vec![
        ("run", Value::String(RUN.to_owned())),
        ("count", Value::Float64(0.0)),
        ("bytes", Value::Float64(64.0)),
    ]);
    match driven.call(CallKind::Mutation, SEED, &args) {
        Ok(Some(_)) => Ok(()),
        Ok(None) => Err(format!("{SEED} never settled over the pack {pack}")),
        Err(failure) => Err(format!(
            "{failure}: build the bench application's pack with `vp build --config bench/node.config.ts` in packages/embedded and pass bench/linear/convex/_embedded/contract.pack"
        )),
    }
}

fn renders(pack: &str, dir: &Path) -> Result<bool, String> {
    let watches = [
        "structured:snapshot",
        "structured:outline",
        "structured:listing",
    ];
    let typed_n = 30;
    let none = rendered(pack, &dir.join("rendered-none"), &[], typed_n)?;
    let (small, large) = (
        rendered(pack, &dir.join("rendered-n"), &watches, typed_n)?,
        rendered(pack, &dir.join("rendered-10n"), &watches, 10 * typed_n)?,
    );
    println!("typing renders, no watch: {none} over {typed_n} keystrokes");
    let held = small <= u64::from(typed_n) && large <= u64::from(10 * typed_n);
    println!(
        "{}",
        super::gate(
            "Rendered",
            "renders per keystroke",
            "renders",
            (u64::from(typed_n), u64::from(10 * typed_n)),
            (small, large),
            "<= keystrokes",
            held,
        )
    );
    Ok(held)
}

/// The keystroke's writes, watch runs and allocations (the harness's own left out, [`product`])
/// at `n` and `10n` rows against 1.6x their floors
/// and the operations of a watched page's rerun
/// beyond the commit's: the rerun reads every row its page returns under Convex's semantics
/// (docs/spec/queries/pagination.yaml, Reached), one index scan with the key past the pinned end,
/// the page's 64 bodies and a result digest, a floor of 66 and 1.6x of the page and its two
/// extra reads, and the commit's operations are held to 1.6x of its floor of 10. That floor
/// keeps the read of the row's base: the base is the row as the first push the queue holds of it
/// left it, which the run never reads (it reads the row with every queued patch applied), and
/// holding whole rows from one commit to the next is per-row state memory does not hold
/// (docs/spec/storage/outbox.md, Base, Index) and would trade bounded memory for one read. A keystroke
/// patches a row its device already holds, so its writes' floor is a patch's 4 (the row, its
/// dirty head, the queue's header and the field counter), not an insert's 6. Its push is appended
/// to the queue without reading it; the commit then moves what four readers of the queue hold, each
/// reading it once: the sealer its newest push and that push, the status its oldest and the field
/// writer its front, so the queue's scans' floor is 4. The outbox's records are read twice: the
/// commit the row's base it diffs against, its runtimes held from the commit before, and the
/// sealer's queue the new push's envelope for its inserts and deletes, never the push whole
/// (docs/spec/storage/outbox.md, Append, Base; docs/spec/sync/keys.yaml, Borne;
/// docs/spec/sync/push.yaml, Queued; principles.Cost).
fn floors(
    name: &str,
    n: u32,
    keystrokes: u32,
    unwatched: &[Typed],
    small: &Typed,
    large: &Typed,
) -> bool {
    let writes = |typed: &Typed| {
        typed
            .keyspaces
            .values()
            .map(|counts| counts[1])
            .sum::<u64>()
    };
    let scans = |typed: &Typed| {
        typed
            .keyspaces
            .get("RemoteEnvelopes")
            .map_or(0, |counts| counts[2])
    };
    let records = |typed: &Typed| typed.keyspaces.get("Origin").map_or(0, |counts| counts[0]);
    let mut pass = true;
    for (item, what, unit, ceiling, at, at_m) in [
        (
            "S3",
            "store writes",
            "writes",
            6,
            writes(small),
            writes(large),
        ),
        ("B3", "watch runs", "runs", 1, small.runs, large.runs),
        (
            "B3",
            "push queue scans",
            "scans",
            4,
            scans(small),
            scans(large),
        ),
        (
            "B3",
            "outbox record reads",
            "reads",
            2,
            records(small),
            records(large),
        ),
        (
            "B3",
            "product allocations",
            "allocations",
            1040,
            product(small),
            product(large),
        ),
    ] {
        pass &= super::within(
            item,
            &format!("{what} per keystroke {name} (floor 1.6x {ceiling})"),
            unit,
            u64::from(n),
            ceiling,
            per(at, keystrokes),
            per(at_m, keystrokes),
        );
    }
    if let [bare, bare_large] = unwatched {
        let extra = |watched: &Typed, bare: &Typed| {
            per(watched.operations, keystrokes).saturating_sub(per(bare.operations, keystrokes))
        };
        pass &= super::within(
            "B3",
            &format!(
                "store operations a watched page's rerun adds per keystroke {name} (floor 66, 1.6x)"
            ),
            "operations",
            u64::from(n),
            105,
            extra(small, bare),
            extra(large, bare_large),
        );
    }
    pass
}

#[expect(
    clippy::too_many_lines,
    reason = "a harness: one run from open to its counts"
)]
fn gates(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    seeded(pack, dir)?;
    bench_trace::phased();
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
    pass &= rewrites(pack, dir)?;
    let rows = 1_000;
    pass &= super::flat(
        "Typing",
        "allocations computing a keystroke's edits",
        "allocations",
        u64::from(rows),
        edited(rows)?,
        edited(10 * rows)?,
    );
    pass &= super::within(
        "B1",
        "bytes a keystroke's publish diff scans (floor 250 B)",
        "bytes",
        u64::from(rows),
        400,
        scanned(rows)?,
        scanned(10 * rows)?,
    );
    pass &= renders(pack, dir)?;
    let (n, keystrokes) = (200, 20);
    let [at_n, at_m] =
        [n, 10 * n].map(|count| reran(pack, program, &dir.join(format!("reran-{count}")), count));
    let ([edits, strays], [edits_m, strays_m]) = (at_n?, at_m?);
    println!(
        "typing page edits, {n} and {} rows: {edits} and {edits_m} pages edited, {strays} and {strays_m} rerunning other than one page",
        10 * n
    );
    pass &= super::none(
        "Typing",
        "writes to one page rerunning other than exactly that page, every page watched",
        "writes",
        u64::from(n),
        strays,
        strays_m,
    );
    let [shown, unanswered] = stale(pack, program, &dir.join("stale"))?;
    pass &= super::none(
        "Typing",
        "answers of a view showing a row its list dropped while no counted page holds it",
        "answers",
        1,
        shown,
        shown,
    );
    pass &= super::none(
        "Typing",
        "views whose last answer after the move is not the deployment's",
        "views",
        1,
        unanswered,
        unanswered,
    );
    let points = 100;
    let [narrow_n, narrow_m] = [points, 10 * points]
        .map(|count| narrow(pack, program, &dir.join(format!("narrow-{count}")), count));
    let (narrow_n, narrow_m) = (narrow_n?, narrow_m?);
    println!(
        "typing narrow watches, {points} and {} points of one live page: {narrow_n} and {narrow_m} store steps an open",
        10 * points
    );
    pass &= super::flat(
        "Typing",
        "store steps a point watch's open costs over one live page",
        "steps",
        u64::from(points),
        narrow_n,
        narrow_m,
    );
    let mut unwatched = Vec::new();
    for size in [n, 10 * n] {
        let typed = typed(
            pack,
            program,
            &dir.join("unwatched"),
            size,
            Venue::Unwatched,
            keystrokes,
        )?;
        report("no page watched", size, &typed, keystrokes);
        unwatched.push(typed);
    }
    if let [small, large] = &unwatched[..] {
        pass &= super::within(
            "B3",
            "store operations of the commit per keystroke, no page watched (floor 10, 1.6x)",
            "operations",
            u64::from(n),
            16,
            per(small.operations, keystrokes),
            per(large.operations, keystrokes),
        );
        pass &= super::within(
            "S4",
            "store commit allocations per keystroke, no page watched (floor 15, 1.6x)",
            "allocations",
            u64::from(n),
            24,
            committed(small, keystrokes),
            committed(large, keystrokes),
        );
    }
    let (few, many) = (
        typed(
            pack,
            program,
            &dir.join("few"),
            n,
            Venue::Online,
            keystrokes,
        )?,
        typed(
            pack,
            program,
            &dir.join("many"),
            n,
            Venue::Online,
            10 * keystrokes,
        )?,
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
    for (venue, label, name) in [
        (Venue::Online, "every page pinned, online", "online"),
        (Venue::Offline, "every page pinned, offline", "offline"),
        (Venue::Device, "every page unpinned, offline", "device"),
    ] {
        let small = typed(pack, program, &dir.join("n"), n, venue, keystrokes)?;
        let large = typed(pack, program, &dir.join("10n"), 10 * n, venue, keystrokes)?;
        report(label, n, &small, keystrokes);
        report(label, 10 * n, &large, keystrokes);
        pass &= floors(name, n, keystrokes, &unwatched, &small, &large);
        // docs/spec/storage/maintenance.md, Called
        pass &= super::none(
            "B3",
            &format!("live log folds {keystrokes} keystrokes make with no hide, {name}"),
            "folds",
            u64::from(n),
            small.folded,
            large.folded,
        );
        for (what, unit, small, large) in [
            ("watch runs", "runs", small.runs, large.runs),
            ("allocations", "allocations", small.blocks, large.blocks),
            (
                "store operations",
                "operations",
                small.operations,
                large.operations,
            ),
            ("published bytes", "bytes", small.published, large.published),
        ] {
            pass &= super::flat(
                "Typing",
                &format!("{what} per keystroke {name}"),
                unit,
                u64::from(n),
                per(small, keystrokes),
                per(large, keystrokes),
            );
        }
    }
    Ok(pass)
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench-core scale keystrokes <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let Some(program) = args.get(1) else {
        eprintln!("usage: bench-core scale keystrokes <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("typing-harness"),
        std::path::PathBuf::from,
    );
    let gated = gates(pack, program, &dir);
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
