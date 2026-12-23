//! `resident <notes pack> <socket.mjs> [dir]`: what the device keeps for each row a held list
//! holds, as the web demo's space list holds them (`demos/notes/web/src/space-list.tsx`):
//! `pages:list` and `pages:edits` loaded a page of 64 at a time over a space of `n` and `10n`
//! pages, every page held, as `usePaginatedQuery` holds every page it loaded
//! (docs/spec/queries/pagination.yaml, Paginated).
//!
//! The device's live heap after the scroll, less what it held before it, less the answers the
//! harness keeps as a host does and less what the store's block cache grew by, which its budget
//! bounds whatever the rows (docs/spec/storage/lsm.yaml, Bounded) and which is reported apart, is
//! divided by the rows the lists hold. It is read once a hide folded the live log, which a scroll
//! alone never asks and whose backlog bounds it whatever the rows (Woken, Bounded): the bytes that
//! log's memtables held are a row of their own, within that backlog. One watch of `spaces:get`, which
//! returns no page row, answered and closed before the scroll warms the device (the pack's install
//! among what it leaves), as does a first hide, whose fold leaves the store's one write buffer; its
//! bytes are reported apart too. Plain Convex's client keeps each loaded page's answer
//! and nothing else, so its cost of a held row is that page's answer bytes divided by its rows. Both
//! are reported, and one row gates growth alone (docs/engineering/shape.yaml, Gates): a held
//! row costs no more at `10n` than twice what it costs at `n`.
//!
//! Two more rows count the point shapes the watches' read index touches
//! (docs/spec/runtime/dispatch.yaml, Readers), at `SCANS` and `10 * SCANS` scans of one equality:
//! wiring one run's scans whose second equalities descend, and closing the readers of one scan
//! with the last filed first. Each touches at most twice as many shapes a scan at `10n`. One more
//! counts the field entries a row's record touches as one watch files `FIELDS` and `10 * FIELDS`
//! disclosed fields of it, refiles them as as many others, hears a change to all of them and
//! closes, and as as many watches each disclose and show one field of it and close: at most twice
//! as many a field at `10n`.
//!
//! One more counts the text bytes the scope encodes a watch as `FIELDS` and `10 * FIELDS` watches of
//! one page ending at a short pin are held and released beside one whose pin is as many bytes
//! wide: at most twice as many at `10n`, for a pin is digested once as it is formed
//! (docs/spec/runtime/dispatch.yaml, Scoped).
//!
//! Two more hold a page ending at a pin of `n` and of `10n` bytes and then one of the same result
//! ending at a short pin, the first released: the bytes the kernel's scope and the driver's keep are
//! at most twice as many at `10n`, for neither keeps a subscription nothing holds
//! (docs/spec/runtime/dispatch.yaml, Scoped; docs/spec/sync/remote.yaml, Scoped).
//!
//! The asked rows hold, beside a first, `ASKED` watches of `pages:search`, none hosted, each
//! with a query of its own of `n` and of `10n` bytes: the live bytes the longer arguments add,
//! less the harness's copy of them, are one a byte, for the core holds a watch's request once
//! (docs/spec/runtime/kernel.yaml, Subscribed; Principle 7). As many more subscribers of the
//! first's own request, all of a client whose provider has no source, add none: each keeps
//! only what it was made as, until that provider's first source makes it again.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bench_trace::{HEAP, gate};
use binding::{CallKind, CoreAnswer, CoreInput};
use value::Value;

use super::followed::{alone, seeded};
use super::{World, object, request};

const SIZES: [usize; 2] = [500, 5_000];
const PAGE: f64 = 64.0;
const LISTS: [&str; 2] = ["pages:list", "pages:edits"];
/// The first watch; step `k` holds list `i` as `WATCHES + 2k + i`.
const WATCHES: u32 = 1000;
/// The live log's backlog, past which a commit folds it (docs/spec/storage/lsm.yaml, Bounded).
const BACKLOG: u64 = 4 * 1024 * 1024;
const SCANS: u32 = 1_000;
const FIELDS: u32 = 100;
/// The watches of the asked row, and the first of them.
const ASKED: u32 = 8;
const ASKING: u32 = 100;
/// The watches whose fixed cost is reported, opened after as many.
const HOLDING: u32 = 64;
/// The bytes of each asked watch's query.
const QUERIES: [usize; 2] = [10_000, 100_000];

/// One size's scroll: the device's live bytes it added, the answer bytes plain's client keeps,
/// and the rows the lists hold.
struct Held {
    live: u64,
    /// The bytes the store's block cache grew by, bounded by its budget whatever the rows
    /// (docs/spec/storage/lsm.yaml, Bounded), kept out of `live`.
    cached: u64,
    /// The bytes the live log's memtables held before the hide that folded them, bounded by its
    /// backlog whatever the rows (docs/spec/storage/lsm.yaml, Bounded), kept out of `live`.
    logged: u64,
    /// The bytes the warm-up's watch and hide, before the scroll, left.
    warmed: u64,
    answers: u64,
    rows: u64,
    /// The bytes and rows of `pages:list`'s pages alone: a row's own encoded size.
    listed: (u64, u64),
}

impl Held {
    fn per_row(bytes: u64, rows: u64) -> u64 {
        bytes / rows.max(1)
    }
}

/// The bytes the store's block cache holds (docs/spec/storage/lsm.yaml, Bounded).
fn cached(world: &World) -> u64 {
    world
        .peers
        .first()
        .map_or(0, |peer| peer.driven.core.store_memory()[1])
}

/// The bytes the live log's memtables hold.
fn logged(world: &World) -> u64 {
    world
        .peers
        .first()
        .map_or(0, |peer| peer.driven.core.store_memory()[0])
}

/// The app hidden, which folds its live log, and shown again: the bytes the log's memtables held
/// (docs/spec/storage/lsm.yaml, Woken).
fn folded(world: &mut World) -> Result<u64, String> {
    let held = logged(world);
    for visible in [false, true] {
        let peer = world.peers.first_mut().ok_or("no device")?;
        let edge = peer.shown(visible);
        peer.driven.drive(edge)?;
        world.settle()?;
    }
    let left = logged(world);
    if left > held / 10 {
        return Err(format!(
            "a hide left {left} of the {held} bytes the live log held"
        ));
    }
    Ok(held)
}

/// The bytes one watch of `spaces:get`, which returns no page row, leaves once answered and
/// closed, and a first hide: the pack's install, the first fold's write buffer and whatever else
/// a first run warms.
fn warm(world: &mut World, space: &Value) -> Result<u64, String> {
    let first = HEAP.process().live;
    let peer = world.peers.first_mut().ok_or("no device")?;
    let provider = peer.provider;
    peer.driven.published = Some(Vec::new());
    peer.driven.drive(vec![CoreInput::Watch {
        watch: WATCHES - 1,
        provider,
        request: request(
            CallKind::Query,
            "spaces:get",
            &object(&[("id", space.clone())]),
        ),
        hosted: true,
    }])?;
    world.settle()?;
    {
        let peer = world.peers.first_mut().ok_or("no device")?;
        let published = peer.driven.published.take().unwrap_or_default();
        let answered = published
            .iter()
            .rev()
            .find(|publication| publication.subscribers.contains(&(WATCHES - 1)))
            .and_then(|publication| match &publication.answer {
                Some(CoreAnswer::Returned { value }) => Value::decode(value).ok(),
                _ => None,
            });
        if answered
            .as_ref()
            .and_then(|value| value.get("space"))
            .is_none()
        {
            return Err("spaces:get answered no space before the scroll".to_owned());
        }
    }
    let peer = world.peers.first_mut().ok_or("no device")?;
    peer.driven
        .drive(vec![CoreInput::Unwatch { watch: WATCHES - 1 }])?;
    world.settle()?;
    folded(world)?;
    Ok(u64::try_from(HEAP.process().live - first).unwrap_or_default())
}

/// The lists scrolled to their ends over a space of `n` pages, every page held.
fn scrolled(pack: &str, program: &str, dir: &Path, n: usize) -> Result<Held, String> {
    let mut world = alone(pack, program, "notes", &dir.join(format!("resident-{n}")))?;
    world.socket.heard = None;
    let space = seeded(&mut world, n)?.0;
    let warmed = warm(&mut world, &space)?;
    let before = HEAP.process().live;
    let cache = cached(&world);
    let mut cursors = [Some(Value::Null), Some(Value::Null)];
    let mut answers = 0;
    let mut rows = 0;
    let mut listed = (0, 0);
    for step in 0u32.. {
        if cursors.iter().all(Option::is_none) {
            break;
        }
        let peer = world.peers.first_mut().ok_or("no device")?;
        peer.driven.published = Some(Vec::new());
        let provider = peer.provider;
        let mut watches = Vec::new();
        for (at, name) in (0u32..).zip(LISTS) {
            let Some(Some(cursor)) = cursors.get(at as usize) else {
                continue;
            };
            let opts = object(&[
                ("numItems", Value::Float64(PAGE)),
                ("cursor", cursor.clone()),
            ]);
            watches.push(CoreInput::Watch {
                watch: WATCHES + 2 * step + at,
                provider,
                request: request(
                    CallKind::Query,
                    name,
                    &object(&[("space", space.clone()), ("paginationOpts", opts)]),
                ),
                hosted: true,
            });
        }
        peer.driven.drive(watches)?;
        world.settle()?;
        let peer = world.peers.first_mut().ok_or("no device")?;
        let published = peer.driven.published.take().unwrap_or_default();
        for (at, cursor) in (0u32..).zip(cursors.iter_mut()) {
            if cursor.is_none() {
                continue;
            }
            let watch = WATCHES + 2 * step + at;
            let Some(bytes) = published
                .iter()
                .rev()
                .find(|publication| publication.subscribers.contains(&watch))
                .and_then(|publication| match &publication.answer {
                    Some(CoreAnswer::Returned { value }) => Some(value),
                    _ => None,
                })
            else {
                return Err(format!(
                    "{} answered no page at step {step}",
                    LISTS[at as usize]
                ));
            };
            let page = Value::decode(bytes).map_err(|error| error.to_string())?;
            let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
            answers += size;
            if let Some(Value::Array(page)) = page.get("page") {
                let count = u64::try_from(page.len()).unwrap_or(u64::MAX);
                rows += count;
                if at == 0 {
                    listed.0 += size;
                    listed.1 += count;
                }
            }
            *cursor = match page.get("isDone") {
                Some(Value::Boolean(true)) => None,
                _ => Some(
                    page.get("continueCursor")
                        .cloned()
                        .ok_or("a page has no continueCursor")?,
                ),
            };
        }
    }
    let logged = folded(&mut world)?;
    // The harness keeps each watch's last answer as a host does; that is plain's share, not the
    // device's.
    let cached = cached(&world).saturating_sub(cache);
    let live = u64::try_from(HEAP.process().live - before)
        .unwrap_or_default()
        .saturating_sub(answers)
        .saturating_sub(cached);
    world.socket.close();
    Ok(Held {
        live,
        cached,
        logged,
        warmed,
        answers,
        rows,
        listed,
    })
}

/// The live bytes the core holds for `ASKED` subscribers opened after a first, their queries `size`
/// bytes each, less the harness's own copy of their arguments, and those arguments' bytes: each of
/// a query of its own, or `shared`, all of the first's, as a client whose provider has no source.
fn asked(
    pack: &str,
    program: &str,
    dir: &Path,
    size: usize,
    shared: bool,
) -> Result<(i64, i64), String> {
    let name = format!("asked-{size}-{shared}");
    let mut world = alone(pack, program, "notes", &dir.join(name))?;
    let space = seeded(&mut world, 1)?.0;
    warm(&mut world, &space)?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    let mut provider = peer.provider;
    if shared {
        let arrive = peer.driven.next_call();
        peer.driven.drive(vec![CoreInput::Arrive {
            call: arrive,
            hosted: true,
        }])?;
        let Some(CoreAnswer::Provider { provider: arrived }) = peer.driven.settled(arrive) else {
            return Err("arrive numbered no provider".to_owned());
        };
        provider = arrived;
    }
    peer.driven.published = Some(Vec::new());
    let mut before = HEAP.process().live;
    let mut bytes = 0;
    for at in 0..=ASKED {
        let opts = object(&[("numItems", Value::Float64(PAGE)), ("cursor", Value::Null)]);
        let query = char::from_digit(if shared { 10 } else { at + 10 }, 36)
            .unwrap_or('a')
            .to_string();
        let mut asked = request(
            CallKind::Query,
            "pages:search",
            &object(&[
                ("space", space.clone()),
                ("query", Value::String(query.repeat(size))),
                ("paginationOpts", opts),
            ]),
        );
        // As a decoded input holds them, with no room left over.
        asked.args.shrink_to_fit();
        bytes += i64::try_from(asked.args.len()).unwrap_or(i64::MAX);
        peer.driven.drive(vec![CoreInput::Watch {
            watch: ASKING + at,
            provider,
            request: asked,
            hosted: false,
        }])?;
        // The first leaves what one run's script holds, whatever watches follow it.
        if at == 0 {
            (before, bytes) = (HEAP.process().live, 0);
        }
    }
    let answered = peer
        .driven
        .published
        .take()
        .unwrap_or_default()
        .iter()
        .filter(|publication| matches!(publication.answer, Some(CoreAnswer::Returned { .. })))
        .count();
    if answered != 1 + ASKED as usize {
        return Err(format!("{answered} of 1 + {ASKED} asked watches answered"));
    }
    let live = HEAP.process().live - before - bytes;
    world.socket.close();
    Ok((live, bytes))
}

/// The live bytes the device keeps for each of `HOLDING` watches of `pages:list` that hold the same
/// one row, each asking a page of its own length, less the harness's copies of their arguments and
/// answers: what a watch costs whatever it holds. Reported, not gated.
fn holding(pack: &str, program: &str, dir: &Path) -> Result<u64, String> {
    let mut world = alone(pack, program, "notes", &dir.join("holding"))?;
    let space = seeded(&mut world, 1)?.0;
    warm(&mut world, &space)?;
    let mut held = 0;
    let mut watching = |world: &mut World, from: u32, to: u32| -> Result<(), String> {
        let peer = world.peers.first_mut().ok_or("no device")?;
        let provider = peer.provider;
        peer.driven.published = Some(Vec::new());
        let mut watches = Vec::new();
        for at in from..to {
            let items = Value::Float64(f64::from(at + 1));
            let opts = object(&[("numItems", items), ("cursor", Value::Null)]);
            let mut asked = request(
                CallKind::Query,
                "pages:list",
                &object(&[("space", space.clone()), ("paginationOpts", opts)]),
            );
            asked.args.shrink_to_fit();
            held += asked.args.len() as u64;
            watches.push(CoreInput::Watch {
                watch: ASKING + at,
                provider,
                request: asked,
                hosted: true,
            });
        }
        peer.driven.drive(watches)?;
        world.settle()?;
        let peer = world.peers.first_mut().ok_or("no device")?;
        let published = peer.driven.published.take().unwrap_or_default();
        for watch in from..to {
            held += published
                .iter()
                .rev()
                .find(|publication| publication.subscribers.contains(&(ASKING + watch)))
                .and_then(|publication| match &publication.answer {
                    Some(CoreAnswer::Returned { value }) => Some(value.len() as u64),
                    _ => None,
                })
                .ok_or("a holding watch answered nothing")?;
        }
        Ok(())
    };
    watching(&mut world, 0, HOLDING)?;
    folded(&mut world)?;
    let before = HEAP.process().live;
    let cache = cached(&world);
    watching(&mut world, HOLDING, 2 * HOLDING)?;
    folded(&mut world)?;
    let cached = cached(&world).saturating_sub(cache);
    let live = u64::try_from(HEAP.process().live - before)
        .unwrap_or_default()
        .saturating_sub(held / 2)
        .saturating_sub(cached);
    world.socket.close();
    Ok(live / u64::from(HOLDING))
}

/// The asked rows: the bytes the core holds for each 100 the arguments grew by.
fn once(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let mut stands = true;
    for (shared, name, bound, held) in [
        (
            false,
            "bytes the core holds for each 100 of a watch's arguments",
            "one copy, 90 to 110",
            90..=110,
        ),
        (
            true,
            "bytes the core holds for each 100 of the arguments a sourceless client's subscribers share",
            "no copy, -10 to 10",
            -10..=10,
        ),
    ] {
        let small = asked(pack, program, dir, QUERIES[0], shared)?;
        let large = asked(pack, program, dir, QUERIES[1], shared)?;
        let grown = 100 * (large.0 - small.0) / (large.1 - small.1);
        let pass = held.contains(&grown);
        stands &= pass;
        println!(
            "{}",
            gate(
                "resident",
                name,
                "bytes",
                (QUERIES[0] as u64, QUERIES[1] as u64),
                (grown, grown),
                bound,
                pass,
            )
        );
    }
    Ok(stands)
}

/// The scroll's rows: a held row's live bytes at either size and beside plain's, and the live log's
/// within its backlog.
fn kept(small: &Held, large: &Held) -> bool {
    let sizes = (
        u64::try_from(SIZES[0]).unwrap_or_default(),
        u64::try_from(SIZES[1]).unwrap_or_default(),
    );
    for (n, held) in SIZES.iter().zip([small, large]) {
        println!(
            "resident {}",
            serde_json::json!({
                "pages": n,
                "rows held": held.rows,
                "device bytes a row": Held::per_row(held.live, held.rows),
                "block cache bytes": held.cached,
                "live log bytes": held.logged,
                "warm-up bytes": held.warmed,
                "plain bytes a row": Held::per_row(held.answers, held.rows),
                "a row's encoded bytes": Held::per_row(held.listed.0, held.listed.1),
            })
        );
    }
    let device = (
        Held::per_row(small.live, small.rows),
        Held::per_row(large.live, large.rows),
    );
    let grown = device.1 <= 2 * device.0;
    println!(
        "{}",
        gate(
            "resident",
            "live bytes the device keeps per held row",
            "bytes a row",
            sizes,
            device,
            "<= 2x",
            grown,
        )
    );
    let bounded = small.logged.max(large.logged) <= BACKLOG;
    println!(
        "{}",
        gate(
            "resident",
            "live log bytes before a hide folds them",
            "bytes",
            sizes,
            (small.logged, large.logged),
            "<= 4 MiB",
            bounded,
        )
    );
    grown && bounded
}

pub(in crate::scale) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale resident <notes pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/resident"),
        PathBuf::from,
    );
    let outcome = SIZES
        .iter()
        .map(|n| scrolled(pack, program, &dir, *n))
        .collect::<Result<Vec<_>, String>>();
    let once = once(pack, program, &dir);
    match holding(pack, program, &dir) {
        Ok(bytes) => println!("resident {}", serde_json::json!({ "bytes a watch": bytes })),
        Err(error) => eprintln!("resident holding: {error}"),
    }
    std::fs::remove_dir_all(&dir).ok();
    let once = match once {
        Ok(once) => once,
        Err(error) => {
            eprintln!("RED resident asked: {error}");
            false
        }
    };
    let [small, large] = match outcome.as_deref() {
        Ok([small, large]) => [small, large],
        Ok(_) => return ExitCode::FAILURE,
        Err(error) => {
            eprintln!("RED resident: {error}");
            return ExitCode::FAILURE;
        }
    };
    if shaped() & once & kept(small, large) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// The three sparse rows: one row held by n watches in one role and one watch in another, and one
/// value n watches scan for under one field and one watch under another, a lookup of the other
/// touching a logarithm of the holders, not each of them.
fn sparse() -> bool {
    let sizes = (u64::from(SCANS), 10 * u64::from(SCANS));
    let (small, large) = (kernel::Sparse::new(SCANS), kernel::Sparse::new(10 * SCANS));
    let rows = [
        (
            "holders a hearing of one row touches, n readers beside one hearer",
            (small.heard(), large.heard()),
        ),
        (
            "holders a write to one row touches, n hearers beside one reader",
            (small.reached(), large.reached()),
        ),
        (
            "shapes a write to one value touches, n scans of it under one field beside one under another",
            (small.scanned(), large.scanned()),
        ),
    ];
    let mut pass = true;
    for (name, ((at, hits), (at_m, hits_m))) in rows {
        let grown = hits == 1 && hits_m == 1 && at_m <= 2 * at.max(1);
        pass &= grown;
        println!(
            "{}",
            gate(
                "resident",
                name,
                "holders",
                sizes,
                (at, at_m),
                "<= 2x",
                grown
            )
        );
    }
    pass
}

/// The row: text bytes a watch encodes, held and released beside one watch of a wide end pin.
fn pinned() -> bool {
    let sizes = (u64::from(FIELDS), 10 * u64::from(FIELDS));
    let per = (
        kernel::Pinned::new(FIELDS).encoded() / sizes.0,
        kernel::Pinned::new(10 * FIELDS).encoded() / sizes.1,
    );
    let grown = per.0 > 0 && per.1 <= 2 * per.0;
    println!(
        "{}",
        gate(
            "resident",
            "text bytes a watch encodes held and released beside one wide end pin",
            "bytes a watch",
            sizes,
            per,
            "<= 2x",
            grown
        )
    );
    grown
}

/// The live bytes `held` keeps.
fn weighed<T>(held: impl FnOnce() -> T) -> u64 {
    let before = HEAP.process().live;
    let held = held();
    let live = HEAP.process().live - before;
    drop(held);
    u64::try_from(live).unwrap_or_default()
}

/// The rows: bytes the readers keep of a window and a scan beside their read set, and each scope of a released
/// wide end pin beside a held short one.
fn unpinned() -> bool {
    let [small, large] = QUERIES;
    let mut pass = true;
    let beside = |held: fn(usize) -> kernel::Windowed, width: usize| {
        weighed(|| held(width)).saturating_sub(weighed(|| kernel::Windowed::read_alone(width)))
    };
    for (name, per) in [
        (
            "bytes filing a window and a scan adds beside their run's read set, ends and residuals wide",
            (
                beside(kernel::Windowed::filed, small),
                beside(kernel::Windowed::filed, large),
            ),
        ),
        (
            "bytes filing a window and a scan adds once a rerun read them again, ends and residuals wide",
            (
                beside(kernel::Windowed::rerun, small),
                beside(kernel::Windowed::rerun, large),
            ),
        ),
        (
            "bytes the kernel's scope keeps once a wide end pin left a short one's result",
            (
                weighed(|| kernel::Unpinned::new(small)),
                weighed(|| kernel::Unpinned::new(large)),
            ),
        ),
        (
            "bytes the driver's scope keeps once a wide end pin left a short one's result",
            (
                weighed(|| remote::Unpinned::new(small)),
                weighed(|| remote::Unpinned::new(large)),
            ),
        ),
    ] {
        let grown = per.0 > 0 && per.1 <= 2 * per.0;
        pass &= grown;
        println!(
            "{}",
            gate(
                "resident",
                name,
                "bytes",
                (small as u64, large as u64),
                per,
                "<= 2x",
                grown
            )
        );
    }
    pass
}

/// The two shape rows: each prints its gate line, and both pass.
fn shaped() -> bool {
    let sizes = (u64::from(SCANS), 10 * u64::from(SCANS));
    let small = kernel::Pointed::new(SCANS);
    let large = kernel::Pointed::new(10 * SCANS);
    let rows = [
        (
            "shapes a scan touches wiring one run's scans, second equalities descending",
            (small.wired(), large.wired()),
        ),
        (
            "shapes a scan touches closing the readers of one scan, last filed first",
            (small.closed(), large.closed()),
        ),
    ];
    let mut pass = fielded() & sparse() & pinned() & unpinned();
    for (name, (at, at_m)) in rows {
        let per = (at / sizes.0, at_m / sizes.1);
        let grown = per.1 <= 2 * per.0.max(1);
        pass &= grown;
        println!(
            "{}",
            gate(
                "resident",
                name,
                "shapes a scan",
                sizes,
                per,
                "<= 2x",
                grown
            )
        );
    }
    pass
}

/// The rows: field entries a field touches at `FIELDS` and `10 * FIELDS` fields of one row, filed
/// by one wide watch and by as many narrow ones.
fn fielded() -> bool {
    let sizes = (u64::from(FIELDS), 10 * u64::from(FIELDS));
    let (small, large) = (
        kernel::Fields::new(FIELDS),
        kernel::Fields::new(10 * FIELDS),
    );
    let rows = [
        (
            "field entries a field touches filing, refiling, hearing and closing one row's fields",
            (small.touched(), large.touched()),
        ),
        (
            "field entries a field touches opening and closing a watch a field of one row",
            (small.narrow(), large.narrow()),
        ),
    ];
    let mut pass = true;
    for (name, (at, at_m)) in rows {
        let per = (at / sizes.0, at_m / sizes.1);
        let grown = per.1 <= 2 * per.0.max(1);
        pass &= grown;
        println!(
            "{}",
            gate(
                "resident",
                name,
                "entries a field",
                sizes,
                per,
                "<= 2x",
                grown
            )
        );
    }
    pass
}
