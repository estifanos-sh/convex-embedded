//! `downed <notes pack> <socket> [dir]`: what one link-down costs the device of a user who holds
//! many rooms, real kernel cores over the notes demo's pack and its deployment's functions in
//! process, as `spaced.rs` plays them. Alice creates private spaces online, each its own audience
//! and so its own room, loads her whole space list a page of 64 at a time as the app does,
//! creates her last [`LAST`] under it until she holds `n`, then her network goes.
//!
//! Gated, from a size whose store already holds segments: the allocations the link-down's turns
//! make and the segment blocks they reach, cached or read, grow at most linearly as her rooms
//! grow tenfold, for a departure touches only the rows of the rooms it departs, each found by its
//! room (docs/spec/sync/peers.yaml, Replaced, Departed; principles.Cost). And no write
//! transaction of hers fetches a block twice that it holds: what its lookups read and the first two
//! blocks of each scan (docs/spec/storage/segments.md, Admission), counted by transaction and
//! block, apart from maintenance. The reads alone are reported, not held to a growth, for the
//! smaller store fits the block cache's fixed budget and the larger does not. And the last rooms
//! she creates cost what they write, whatever she already holds: their allocations and the
//! documents the deployment reads for them stay flat, and the store's work for one, its lookups,
//! scans and the entries those step onto, grows by less than one for each further room she holds:
//! that work and not the segment blocks it reaches, which rise with every flush and fall with
//! every merge. Her host observes what the app's does, her peers and not her keys, whose report
//! only devtools' tab reads, whole whenever it moved (docs/spec/sync/keys.yaml, Observed). The
//! store's own maintenance is in no count but the blocks a link-down reaches and the store's work
//! for a creation: a step pays the merge debt of every commit before it
//! (docs/spec/storage/maintenance.md, Debt), so which turn it lands in says nothing of that turn.
//!
//! Gated from [`LANDED`] rooms: the rooms a landing visits, each room a landed row is tried
//! against or looked up in, stay flat for one more space and grow linearly as she deletes a page
//! of every space offline, each delete still pending as the page's earlier update lands: a row
//! lands in the rooms its own scope names and the rooms whose render stands on it, which a row
//! with no document left still has (Released, Scope), so her other rooms see none of it. And the
//! rooms one row lands in stay flat as it moves through rooms tenfold, each placing a co-member's
//! plain write on it while the device holds no document of it and then letting that write go: a
//! room whose last cell on a row went no longer stands on it; nor does a room unseated after it
//! landed a unit of a row it never held a cell on. And once those deletes finished their scheduled
//! jobs, an offline edit of a fresh page of each space and its removal settle in at most one round
//! for each distinct expiry of the finished jobs her store holds: a finished job's expiry is a wake
//! of its own (docs/spec/mutations/scheduler.yaml, Retention), an offline device steps its clock to
//! each wake its core asks, and a wake expires every job due by then. And the rooms a fresh page's
//! creation and update visit stay flat as her rooms grow tenfold: a turn walks only the rooms with
//! work due (docs/spec/sync/peers.yaml, Room; principles.Cost). And a row 29 or 299 other rooms
//! land a unit of keeps its units and their links once its first room is cleared of it, as an
//! unseat passes every row its room met: whether another room still holds a row is the store's own
//! link of it (Released, Departed).

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use crate::HEAP;
use binding::{CallKind, CoreInput};
use storage::room::{Render, Room, Shown};
use value::Value;

use super::followed::alone;
use super::grown::{answer, answers};
use super::{World, object, page_rows, paginated, request};

const ROOMS: u64 = 300;
/// The rooms the landings are counted from.
const LANDED: u64 = 30;
const SPACES: u32 = 1000;
/// The last creations the per-room cost is taken over, few enough that the list's last page never
/// lists past twice its 64 and splits.
const LAST: u64 = 65;

/// What a stretch of the device's turns did, or the thread's totals so far.
#[derive(Clone, Copy, Default)]
struct Work {
    allocations: u64,
    reads: u64,
    bytes: u64,
}

impl Work {
    fn now() -> Self {
        let segments = storage::FILES.read()[lsm::counted::Class::Segment as usize];
        Self {
            allocations: HEAP.thread().blocks,
            reads: segments.reads,
            bytes: segments.fetched,
        }
    }

    const fn since(self, before: Self) -> Self {
        Self {
            allocations: self.allocations - before.allocations,
            reads: self.reads - before.reads,
            bytes: self.bytes - before.bytes,
        }
    }

    const fn plus(self, more: Self) -> Self {
        Self {
            allocations: self.allocations + more.allocations,
            reads: self.reads + more.reads,
            bytes: self.bytes + more.bytes,
        }
    }
}

/// The store's maintenance, told by the phases it enters: a step the core hands out and the share
/// a commit pays at once (docs/spec/storage/maintenance.md, Unit, Backpressure).
struct Maintained {
    /// Each phase open now, and the totals its maintenance began at.
    open: Vec<Option<Work>>,
    done: Work,
}

thread_local! {
    static MAINTAINED: RefCell<Maintained> = RefCell::new(Maintained {
        open: Vec::with_capacity(64),
        done: Work::default(),
    });
}

impl Maintained {
    fn enter(label: &'static str) {
        MAINTAINED.with_borrow_mut(|held| {
            let begins = matches!(label, "store maintenance" | "lsm backpressure")
                && held.open.iter().all(Option::is_none);
            held.open.push(begins.then(Work::now));
        });
    }

    fn leave() {
        MAINTAINED.with_borrow_mut(|held| {
            if let Some(began) = held.open.pop().flatten() {
                held.done = held.done.plus(Work::now().since(began));
            }
        });
    }

    fn done() -> Work {
        MAINTAINED.with_borrow(|held| held.done)
    }
}

/// What `run` did beside the store's maintenance, and what that maintenance did.
fn worked(run: impl FnOnce() -> Result<(), String>) -> Result<(Work, Work), String> {
    let (began, kept) = (Work::now(), Maintained::done());
    run()?;
    let maintained = Maintained::done().since(kept);
    Ok((Work::now().since(began).since(maintained), maintained))
}

/// One size's costs: the link-down's, and the last [`LAST`] creations' with the documents the
/// deployment read for them.
struct Downed {
    down: Work,
    /// The distinct segment blocks, partitions and filters the link-down reached.
    reached: u64,
    /// The blocks the link-down's write transactions held.
    held: u64,
    /// The blocks a write transaction of the link-down fetched again though it holds them.
    again: u64,
    created: Work,
    /// The store's work for one of the last creations.
    stored: u64,
    documents: u64,
    /// The bytes of the `peers` reports the creations sent.
    reported: u64,
}

/// The lookups and scans Alice's store was asked so far, and the entries its scans stepped onto.
fn stored(world: &World) -> Result<u64, String> {
    let core = &world.peers.first().ok_or("no such device")?.driven.core;
    Ok(core.store_operations() + core.store_steps())
}

/// The documents the deployment's runs read so far, every kind summed.
fn documents(world: &mut World) -> Result<u64, String> {
    Ok(world
        .socket
        .kinds()?
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(_, counts)| counts.get("read")?.as_u64())
        .sum())
}

/// Holds Alice's space list, each page of 64 opened where the one before it ended until one is
/// done, as `usePaginatedQuery` loads it: the pages' watches.
fn listed(world: &mut World) -> Result<std::ops::Range<u32>, String> {
    let mut cursor = Value::Null;
    for watch in SPACES.. {
        let first = world.peers.first_mut().ok_or("no such device")?;
        let opts = object(&[("numItems", Value::Float64(64.0)), ("cursor", cursor)]);
        let provider = first.provider;
        first.driven.drive(vec![CoreInput::Watch {
            watch,
            provider,
            request: request(
                CallKind::Query,
                "spaces:list",
                &object(&[("paginationOpts", opts)]),
            ),
            hosted: true,
        }])?;
        world.settle()?;
        let page = answer(world, watch).ok_or("a page of her list never answered")?;
        if page.get("isDone") == Some(&Value::Boolean(true)) {
            return Ok(SPACES..watch + 1);
        }
        cursor = page.get("continueCursor").cloned().unwrap_or(Value::Null);
    }
    Err("her list never ended".to_owned())
}

/// The costs of Alice's last creations and her link-down holding `rooms` spaces.
fn downed(pack: &str, program: &str, dir: &Path, rooms: u64) -> Result<Downed, String> {
    let mut world = alone(pack, program, "notes", &dir.join(format!("downed-{rooms}")))?;
    let first = world.peers.first_mut().ok_or("no device")?;
    first.driven.published = Some(Vec::new());
    first.driven.drive(vec![CoreInput::Observe {
        peers: true,
        keys: false,
        spans: false,
    }])?;
    let create = |world: &mut World, at: u64| {
        world
            .call(
                0,
                CallKind::Mutation,
                "spaces:create",
                &object(&[
                    ("kind", Value::String("private".to_owned())),
                    ("name", Value::String(format!("Team {at}"))),
                ]),
            )
            .map(|_| ())
    };
    let began = Instant::now();
    for at in 0..rooms - LAST {
        create(&mut world, at)?;
    }
    let most = began.elapsed();
    let pages = listed(&mut world)?;
    let read = documents(&mut world)?;
    let began = Instant::now();
    let mut created = Work::default();
    let asked = stored(&world)?;
    let carried = world.peer(0)?.carried;
    for at in rooms - LAST..rooms {
        created = created.plus(worked(|| create(&mut world, at))?.0);
    }
    let stored = (stored(&world)? - asked) / LAST;
    let last = began.elapsed();
    let documents = documents(&mut world)? - read;
    let reported = world.peer(0)?.carried - carried;
    let shown: usize = answers(&world, pages)
        .into_values()
        .filter_map(page_rows)
        .map(|rows| rows.len())
        .sum();
    if shown as u64 != rooms {
        return Err(format!("her list shows {shown} of her {rooms} spaces"));
    }
    let reached = lsm::counted::SPANS.reached();
    let (held, again) = (lsm::counted::SPANS.held(), lsm::counted::SPANS.reheld());
    lsm::counted::SPANS.begin();
    let turned = worked(|| world.network(0, false));
    lsm::counted::SPANS.end();
    let (down, maintained) = turned?;
    let reached = lsm::counted::SPANS.reached() - reached;
    let held = lsm::counted::SPANS.held() - held;
    let again = lsm::counted::SPANS.reheld() - again;
    if lsm::counted::SPANS.full() {
        return Err("the link-down reached more blocks than the bench counts".to_owned());
    }
    println!(
        "downed {}",
        serde_json::json!({
            "rooms": rooms,
            "ms a room, the last created": last.as_millis() / u128::from(LAST),
            "ms a room, those before": most.as_millis() / u128::from(rooms - LAST),
            "segment reads a room, the last created": created.reads / LAST,
            "store work a room, the last created": stored,
            "link-down blocks reached": reached,
            "link-down blocks held": held,
            "link-down reads": down.reads,
            "link-down bytes": down.bytes,
            "maintenance reads": maintained.reads,
            "maintenance bytes": maintained.bytes,
            "maintenance allocations": maintained.allocations,
        })
    );
    Ok(Downed {
        down,
        reached,
        held,
        again,
        created,
        stored,
        documents,
        reported,
    })
}

/// What Alice's landings visit as she holds a size's spaces, and what her removals cost.
struct Landings {
    /// The rooms one more space's landing visits, and those her deletes' landings visit.
    visited: (u64, u64),
    /// The rooms the round trips of a fresh page's creation and update visit.
    roomed: u64,
    /// Her offline edits and removals.
    removed: Removed,
}

/// Alice's offline edits and removals over the finished jobs her store holds as she goes offline
/// (docs/spec/mutations/scheduler.yaml, Retention).
#[derive(Default)]
struct Removed {
    /// The distinct expiries of those jobs.
    deadlines: usize,
    /// The busy settle rounds her calls took.
    rounds: usize,
    /// The busy rounds whose clock passed no deadline still due.
    idle: usize,
    /// The busy rounds after which the store's next expiry was not the first deadline still due.
    strayed: usize,
    /// The deadlines the store still holds as she returns.
    left: usize,
}

/// [`Landings`] of Alice's world holding `rooms` spaces.
fn landings(pack: &str, program: &str, dir: &Path, rooms: u64) -> Result<Landings, String> {
    let mut world = alone(
        pack,
        program,
        "notes",
        &dir.join(format!("landings-{rooms}")),
    )?;
    let first = world.peers.first_mut().ok_or("no such device")?;
    let provider = first.provider;
    first.driven.drive(vec![CoreInput::Watch {
        watch: SPACES,
        provider,
        request: request(CallKind::Query, "spaces:list", &paginated(&[])),
        hosted: true,
    }])?;
    world.settle()?;
    let mut spaces = Vec::new();
    for at in 0..rooms {
        spaces.push(world.call(
            0,
            CallKind::Mutation,
            "spaces:create",
            &object(&[
                ("kind", Value::String("private".to_owned())),
                ("name", Value::String(format!("Team {at}"))),
            ]),
        )?);
    }
    world.settle()?;
    let visited = kernel::LANDED.load(std::sync::atomic::Ordering::Relaxed);
    world.call(
        0,
        CallKind::Mutation,
        "spaces:create",
        &object(&[
            ("kind", Value::String("private".to_owned())),
            ("name", Value::String(format!("Team {rooms}"))),
        ]),
    )?;
    world.settle()?;
    let visited = kernel::LANDED.load(std::sync::atomic::Ordering::Relaxed) - visited;
    let roomed = updated(&mut world, spaces.first().cloned().ok_or("no space")?)?;
    world.network(0, false)?;
    world.network(0, true)?;
    world.settle()?;
    let mut pages = Vec::new();
    for id in spaces.clone() {
        pages.push(world.call(
            0,
            CallKind::Mutation,
            "pages:create",
            &object(&[
                ("space", id),
                ("parent", Value::Null),
                ("after", Value::Null),
                ("title", Value::String(String::new())),
            ]),
        )?);
    }
    world.network(0, false)?;
    for id in pages {
        world.loaded(
            0,
            CallKind::Mutation,
            "pages:update",
            &object(&[("id", id.clone()), ("icon", Value::String("x".to_owned()))]),
        )?;
        for name in ["pages:trash", "pages:purge"] {
            world.loaded(0, CallKind::Mutation, name, &object(&[("id", id.clone())]))?;
        }
    }
    let deleted = kernel::LANDED.load(std::sync::atomic::Ordering::Relaxed);
    world.network(0, true)?;
    world.settle()?;
    let deleted = kernel::LANDED.load(std::sync::atomic::Ordering::Relaxed) - deleted;
    Ok(Landings {
        visited: (visited, deleted),
        roomed,
        removed: removed(&mut world, &spaces)?,
    })
}

/// [`Landings::roomed`]: Alice creates a page in `space` and updates it, both round trips settled
/// (docs/spec/sync/peers.yaml, Room).
fn updated(world: &mut World, space: Value) -> Result<u64, String> {
    let visited = kernel::VISITED.load(std::sync::atomic::Ordering::Relaxed);
    let page = world.call(
        0,
        CallKind::Mutation,
        "pages:create",
        &object(&[
            ("space", space),
            ("parent", Value::Null),
            ("after", Value::Null),
            ("title", Value::String(String::new())),
        ]),
    )?;
    world.settle()?;
    world.call(
        0,
        CallKind::Mutation,
        "pages:update",
        &object(&[("id", page), ("icon", Value::String("z".to_owned()))]),
    )?;
    world.settle()?;
    Ok(kernel::VISITED.load(std::sync::atomic::Ordering::Relaxed) - visited)
}

/// Alice edits a fresh page of each of `spaces` and removes every space offline, then returns:
/// [`Landings::removed`].
fn removed(world: &mut World, spaces: &[Value]) -> Result<Removed, String> {
    let mut pages = Vec::new();
    for space in spaces {
        pages.push(world.call(
            0,
            CallKind::Mutation,
            "pages:create",
            &object(&[
                ("space", space.clone()),
                ("parent", Value::Null),
                ("after", Value::Null),
                ("title", Value::String(String::new())),
            ]),
        )?);
    }
    world.network(0, false)?;
    let deadlines = expiries(world)?;
    if deadlines.is_empty() {
        return Err("Alice's store holds no finished job to expire offline".to_owned());
    }
    let mut due = deadlines.clone();
    let bound = deadlines.len() + 1;
    let mut removed = Removed::default();
    for (space, page) in spaces.iter().zip(pages) {
        let edit = object(&[("id", page), ("icon", Value::String("y".to_owned()))]);
        let removal = object(&[("id", space.clone())]);
        for (name, args) in [("pages:update", edit), ("spaces:remove", removal)] {
            let mut woken = |world: &mut World| {
                let core = &world.peers.first().ok_or("no such device")?.driven;
                let now = crate::scale::device::now(core.step).now_ms();
                let mut passed = 0;
                while due.first().is_some_and(|at| *at <= now) {
                    due.pop_first();
                    passed += 1;
                }
                if passed == 0 {
                    removed.idle += 1;
                }
                let next = core
                    .core
                    .store_expiry()
                    .map_err(|error| error.to_string())?;
                if next != due.first().copied() {
                    removed.strayed += 1;
                }
                Ok(())
            };
            removed.rounds += world
                .loaded_within(0, CallKind::Mutation, name, &args, (bound, &mut woken))?
                .1;
        }
    }
    removed.deadlines = deadlines.len();
    removed.left = expiries(world)?.intersection(&deadlines).count();
    world.network(0, true)?;
    Ok(removed)
}

/// The distinct expiries of the finished jobs Alice's store holds.
fn expiries(world: &World) -> Result<BTreeSet<i64>, String> {
    world
        .peers
        .first()
        .ok_or("no such device")?
        .driven
        .core
        .store_expiries()
        .map_err(|error| error.to_string())
}

/// Each of `moves` rooms, seated in turn, lands a unit of one row before any frame writes there,
/// then places a plain write on another row the store holds no document of and lets it go, and is
/// unseated: the links it left wrong, the plain row's still standing once the write went and the
/// unit row's missing before the unseat, and the unit row's left after every unseat
/// (docs/spec/sync/peers.yaml, Switched, Placed, Ranked).
fn withdrawn(dir: &Path, moves: u64) -> Result<u64, String> {
    let failed = |error: storage::StorageError| error.to_string();
    let store = paged(dir, &format!("withdrawn-{moves}")).map_err(failed)?;
    let row = crate::fixture::convex_id(0);
    let unit = crate::fixture::convex_id(1);
    let landing = storage::room::UnitLanded {
        ts: Some(1),
        marks: sequence::room::Marks::default(),
        cells: vec![("icon".to_owned(), None)],
        minted: Vec::new(),
    }
    .encode();
    let me = sequence::room::Author {
        account: 1,
        device: 1,
    };
    let render = |shown: Shown| Render {
        table: "pages".to_owned(),
        row: row.clone(),
        id: row.clone(),
        whose: storage::room::Whose::Foreign,
        standing: false,
        cells: vec![("icon".to_owned(), shown)],
    };
    let mut missed = 0;
    for at in 0..moves {
        let name = format!("room-{at}");
        let scope = sequence::room::Scope::Audience {
            audience: name.clone(),
        };
        let handle = store.rooms().seat(Room::new(me, scope));
        store
            .rooms()
            .event(|event| {
                event.order((handle, &name), |order| {
                    order.facts.land(("pages", &unit, ""), landing.clone());
                })
            })
            .map_err(failed)?;
        for shown in [
            Shown::Value(Some(Value::String("x".to_owned()))),
            Shown::Landed,
        ] {
            let render = render(shown);
            store
                .rooms()
                .event(|event| {
                    event.order((handle, &name), |order| {
                        order.facts.render(std::slice::from_ref(&render))
                    })
                })
                .map_err(failed)?;
        }
        missed += store.rooms().rowing("pages", &row).map_err(failed)?.len();
        let linked = store.rooms().rowing("pages", &unit).map_err(failed)?;
        missed += usize::from(!linked.contains(&name));
        store
            .rooms()
            .event(|event| event.clear(&name, me, &[]))
            .map_err(failed)?;
        store.rooms().close(handle);
    }
    let rooms = missed + store.rooms().rowing("pages", &unit).map_err(failed)?.len();
    Ok(u64::try_from(rooms).unwrap_or(u64::MAX))
}

/// The landings' gates, counted in rooms, and her offline removals', counted in wakes.
fn landed(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let small = landings(pack, program, dir, LANDED)?;
    let large = landings(pack, program, dir, 10 * LANDED)?;
    let mut pass = bench_trace::flat(
        "P7",
        "rooms: a space's landing visits only the rooms its rows name",
        "rooms one more space's landing visits",
        LANDED,
        small.visited.0,
        large.visited.0,
    );
    pass &= bench_trace::linear(
        "P7",
        "rooms: a deleted page's landing visits only the room its space names",
        "rooms her pending page deletes' landings visit",
        LANDED,
        small.visited.1,
        large.visited.1,
    );
    pass &= bench_trace::flat(
        "P7",
        "rooms: a page's creation and update visit only the rooms with work due",
        "rooms one page's creation and update round trips visit",
        LANDED,
        small.roomed,
        large.roomed,
    );
    let count = |n: usize| u64::try_from(n).unwrap_or(u64::MAX);
    for removed in [&small.removed, &large.removed] {
        println!(
            "downed removed {{\"deadlines\":{},\"rounds\":{}}}",
            removed.deadlines, removed.rounds
        );
    }
    pass &= bench_trace::none(
        "P3",
        "scheduler: every offline wake passes a finished job's deadline still due",
        "busy settle rounds of Alice's offline removals whose clock passes no deadline still due",
        LANDED,
        count(small.removed.idle),
        count(large.removed.idle),
    ) & bench_trace::none(
        "P3",
        "scheduler: an offline wake expires the deadlines its clock passed and no later one",
        "busy settle rounds after which the store's next expiry is not the first deadline still due",
        LANDED,
        count(small.removed.strayed),
        count(large.removed.strayed),
    ) & bench_trace::none(
        "P3",
        "scheduler: an offline device expires every finished job's deadline it steps past",
        "finished jobs' deadlines still due as Alice returns from her offline removals",
        LANDED,
        count(small.removed.left),
        count(large.removed.left),
    );
    pass &= bench_trace::flat(
        "P7",
        "rooms: a row a room let go of lands in no room it moved through",
        "rooms a row withdrawn from every room it moved through lands in",
        LANDED,
        withdrawn(dir, LANDED)?,
        withdrawn(dir, 10 * LANDED)?,
    );
    pass &= rehoming(dir);
    Ok(pass)
}

pub(in crate::scale) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale downed <notes pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    storage::PHASES.get_or_init(|| (Maintained::enter, Maintained::leave));
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/downed"),
        PathBuf::from,
    );
    let sizes = downed(pack, program, &dir, ROOMS)
        .and_then(|small| Ok((small, downed(pack, program, &dir, 10 * ROOMS)?)));
    let (small, large) = match sizes {
        Ok(sizes) => sizes,
        Err(error) => {
            eprintln!("RED downed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let held = |unit: &str, at: fn(&Downed) -> u64| {
        bench_trace::linear(
            "P7",
            "rooms: a link-down touches only the rows of the rooms it departs",
            unit,
            ROOMS,
            at(&small),
            at(&large),
        )
    };
    let mut pass = held("allocations a link-down", |size| size.down.allocations);
    pass &= held("segment blocks a link-down reaches", |size| size.reached);
    pass &= bench_trace::none(
        "P7",
        "rooms: a link-down fetches no block twice that its transaction holds",
        "held blocks a link-down fetches again",
        ROOMS,
        small.again,
        large.again,
    );
    let held = |unit: &str, at: fn(&Downed) -> u64| {
        bench_trace::flat(
            "P7",
            "rooms: a room is created at a cost its device's other rooms do not grow",
            unit,
            ROOMS,
            at(&small) / LAST,
            at(&large) / LAST,
        )
    };
    pass &= held("allocations a room", |size| size.created.allocations);
    pass &= held("documents the deployment reads a room", |size| {
        size.documents
    });
    pass &= bench_trace::none(
        "P7",
        "rooms: a room is created at a cost its device's other rooms do not grow",
        "store work a room's creation adds for each further room held",
        ROOMS,
        0,
        large.stored.saturating_sub(small.stored) / (9 * ROOMS),
    );
    pass &= held("bytes of peers report a room", |size| size.reported);
    if small.reported == 0 {
        eprintln!("RED downed: no creation sent a peers report, so its bytes are unmeasured");
        pass = false;
    }
    if small.held == 0 || large.held == 0 {
        eprintln!("RED downed: a link-down held no block, so what it fetches again is unmeasured");
        pass = false;
    }
    match landed(pack, program, &dir) {
        Ok(landed) => pass &= landed,
        Err(error) => {
            eprintln!("RED downed: {error}");
            pass = false;
        }
    }
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// A fresh store under `dir` as `name` holding one replicated table, `pages`.
fn paged(dir: &Path, name: &str) -> Result<storage::EmbeddedStore, storage::StorageError> {
    let path = crate::fixture::fresh(dir, name);
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store = storage::EmbeddedStore::open(
        &path,
        "selector",
        "identity",
        inputs.entropy,
        crate::KEY,
        inputs.now,
    )?;
    let table = std::sync::Arc::new(storage::TableDef {
        name: "pages".to_owned(),
        placement: storage::TablePlacement::Replicated,
        columns: Vec::new(),
        merge_fields: Vec::new(),
        document: None,
        indexes: Vec::new(),
        search_indexes: Vec::new(),
        vector_indexes: Vec::new(),
        staged_vectors: Vec::new(),
        scope: None,
    });
    store.migration().prepare(&storage::StoreSchema {
        hash: "0".repeat(64),
        tables: vec![table],
    })?;
    Ok(store)
}

/// Each of `rooms` rooms lands a unit of one row, then each is cleared of the row in turn, as an
/// unseat passes every row its room met: after each release, whether the released room still
/// links the row, whether the next room lost its link, and whether the row's units broke the rule
/// that they stay while a room holds it and go with the last, each looked up by its key; and the
/// links the releases' emptiness tests visit (docs/spec/sync/peers.yaml, Switched, Departed).
fn rehomed(dir: &Path, rooms: u64) -> Result<(u64, u64), String> {
    let failed = |error: storage::StorageError| error.to_string();
    let store = paged(dir, &format!("rehomed-{rooms}")).map_err(failed)?;
    let unit = crate::fixture::convex_id(1);
    let landing = storage::room::UnitLanded {
        ts: Some(1),
        marks: sequence::room::Marks::default(),
        cells: vec![("icon".to_owned(), None)],
        minted: Vec::new(),
    }
    .encode();
    let me = sequence::room::Author {
        account: 1,
        device: 1,
    };
    for at in 0..rooms {
        let name = format!("room-{at}");
        let scope = sequence::room::Scope::Audience {
            audience: name.clone(),
        };
        let handle = store.rooms().seat(Room::new(me, scope));
        store
            .rooms()
            .event(|event| {
                event.order((handle, &name), |order| {
                    order.facts.land(("pages", &unit, ""), landing.clone());
                })
            })
            .map_err(failed)?;
    }
    let (mut lost, mut visited) = (0, 0);
    for at in 0..rooms {
        let rowed = storage::ROWED.load(std::sync::atomic::Ordering::Relaxed);
        store
            .rooms()
            .event(|event| {
                event.clear(
                    &format!("room-{at}"),
                    me,
                    &[("pages".to_owned(), unit.clone())],
                )
            })
            .map_err(failed)?;
        visited += storage::ROWED.load(std::sync::atomic::Ordering::Relaxed) - rowed;
        let links = |room: u64| store.rooms().links(&format!("room-{room}"), "pages", &unit);
        let released = links(at).map_err(failed)?;
        let final_release = at + 1 == rooms;
        let kept = final_release || links(at + 1).map_err(failed)?;
        let held = store.rooms().units("pages", &unit).map_err(failed)?;
        lost += u64::from(released) + u64::from(!kept) + u64::from(held == final_release);
    }
    Ok((lost, visited))
}

/// Whether a row its rooms let go of one by one keeps its units and links while any still holds
/// it, drops its units with the last, and seeks one link per release, as rooms grow tenfold.
fn rehoming(dir: &Path) -> bool {
    match (rehomed(dir, LANDED), rehomed(dir, 10 * LANDED)) {
        (Ok((small, small_visited)), Ok((large, large_visited))) => {
            bench_trace::none(
                "P7",
                "rooms: a row a room lets go of keeps what the rooms still holding it stand on",
                "units and links a row's rooms lose as each lets it go, the units kept past the last",
                LANDED,
                small,
                large,
            ) & bench_trace::linear(
                "P7",
                "rooms: a row's release seeks one link of the rooms still holding it",
                "links the releases of one row by each of its rooms in turn visit",
                LANDED,
                small_visited,
                large_visited,
            )
        }
        (Err(error), _) | (_, Err(error)) => {
            eprintln!("rehomed: {error}");
            false
        }
    }
}
