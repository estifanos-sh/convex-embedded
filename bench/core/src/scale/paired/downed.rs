//! `downed <notes pack> <socket> [dir]`: what one link-down costs the device of a user who holds
//! many rooms, real kernel cores over the notes demo's pack and its deployment's functions in
//! process, as `spaced.rs` plays them. Alice creates `n` private spaces online, each its own
//! audience and so its own room, holding her space list as the app does, then her network goes.
//!
//! Gated: the allocations the link-down's turns make and the segment blocks they fetch grow at
//! most linearly as her rooms grow tenfold, for a departure touches only the rows of the rooms it
//! departs, each found by its room (docs/spec/sync/peers.yaml, Released, Departed;
//! principles.Cost), so no cost moves out of memory into reads. And the rooms a landing visits,
//! each room a landed row is tried against or looked up in, stay flat for one more space and grow
//! linearly as she deletes a page of every space offline, each delete still pending as the page's
//! earlier update lands: a row lands in the rooms its own scope names and the rooms whose render
//! stands on it, which a row with no document left still has (Released, Scope), so her other rooms
//! see none of it. And the rooms one row lands in stay flat as it moves through rooms tenfold,
//! each placing a co-member's plain write on it while the device holds no document of it and then
//! letting that write go: a room whose last cell on a row went no longer stands on it; nor does a
//! room unseated after it landed a unit of a row it never held a cell on. And once those deletes
//! finished their scheduled jobs, an offline edit of a fresh page of each space and its removal
//! settle in at most one round for each distinct expiry of the finished jobs her store holds: a
//! finished job's expiry is a wake of its own (docs/spec/mutations/scheduler.yaml, Retention), an
//! offline device steps its clock to each wake its core asks, and a wake expires every job due by
//! then.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use crate::HEAP;
use binding::{CallKind, CoreInput};
use storage::room::{Render, Room, Shown};
use value::Value;

use super::{Driven, Peer, Socket, World, object, paginated, request, token};

const ROOMS: u64 = 30;
const SPACES: u32 = 41;

/// What Alice's link-down holding `rooms` spaces, her deletes and her removals cost.
struct Downed {
    /// The allocations and segment blocks fetched of the link-down.
    down: (u64, u64),
    /// The rooms one more space's landing visits before it, and those her deletes' landings visit
    /// after.
    visited: (u64, u64),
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

/// [`Downed`] of Alice's world holding `rooms` spaces.
fn downed(pack: &str, program: &str, dir: &Path, rooms: u64) -> Result<Downed, String> {
    let mut world = World {
        socket: Socket::serving(program, "notes", 0)?,
        peers: Vec::new(),
        links: BTreeMap::new(),
        dialers: BTreeSet::new(),
        next: 1,
        dials: 0,
        dialed: BTreeMap::new(),
        unlinked: 0,
        transmitted: 0,
        keyed: (0, 0),
        sent: BTreeMap::new(),
        late: None,
    };
    let mut alice = Peer::new(
        "alice",
        1,
        Driven::apart(pack, &dir.join(format!("downed-{rooms}")))?,
    );
    alice.token = token("alice");
    alice.boot()?;
    world.peers.push(alice);
    world.settle()?;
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
    let fetched = storage::FILES.read()[2].fetched;
    let (usage, downed) = HEAP.measure(|| world.network(0, false));
    downed?;
    let fetched = storage::FILES.read()[2].fetched - fetched;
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
    Ok(Downed {
        down: (usage.blocks, fetched),
        visited: (visited, deleted),
        removed: removed(&mut world, &spaces)?,
    })
}

/// Alice edits a fresh page of each of `spaces` and removes every space offline, then returns:
/// [`Downed::removed`].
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
/// (docs/spec/sync/peers.yaml, Released, Placed, Ranked).
fn withdrawn(dir: &Path, moves: u64) -> Result<u64, String> {
    let failed = |error: storage::StorageError| error.to_string();
    let path = crate::fixture::fresh(dir, &format!("withdrawn-{moves}"));
    let inputs = crate::fixture::inputs::Inputs::open(&path).map_err(failed)?;
    let store = storage::EmbeddedStore::open(
        &path,
        "selector",
        "identity",
        inputs.entropy,
        crate::KEY,
        inputs.now,
    )
    .map_err(failed)?;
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
    store
        .migration()
        .prepare(&storage::StoreSchema {
            hash: "0".repeat(64),
            tables: vec![table],
        })
        .map_err(failed)?;
    let row = crate::fixture::convex_id(0);
    let unit = crate::fixture::convex_id(1);
    let landing = storage::room::UnitLanded {
        ts: Some(1),
        marks: sequence::room::Marks::default(),
        cells: vec![("icon".to_owned(), None)],
        minted: Vec::new(),
        epoch: None,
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

pub(in crate::scale) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale downed <notes pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/downed"),
        PathBuf::from,
    );
    let (small, large) = match (
        downed(pack, program, &dir, ROOMS),
        downed(pack, program, &dir, 10 * ROOMS),
    ) {
        (Ok(small), Ok(large)) => (small, large),
        (Err(error), _) | (_, Err(error)) => {
            eprintln!("downed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let name = "rooms: a link-down touches only the rows of the rooms it departs";
    let allocations = bench_trace::linear(
        "P7",
        name,
        "allocations a link-down",
        ROOMS,
        small.down.0,
        large.down.0,
    );
    let blocks = bench_trace::linear(
        "P7",
        name,
        "segment blocks a link-down fetches",
        ROOMS,
        small.down.1,
        large.down.1,
    );
    let visited = bench_trace::flat(
        "P7",
        "rooms: a space's landing visits only the rooms its rows name",
        "rooms one more space's landing visits",
        ROOMS,
        small.visited.0,
        large.visited.0,
    );
    let deleted = bench_trace::linear(
        "P7",
        "rooms: a deleted page's landing visits only the room its space names",
        "rooms her pending page deletes' landings visit",
        ROOMS,
        small.visited.1,
        large.visited.1,
    );
    let count = |n: usize| u64::try_from(n).unwrap_or(u64::MAX);
    for removed in [&small.removed, &large.removed] {
        println!(
            "downed removed {{\"deadlines\":{},\"rounds\":{}}}",
            removed.deadlines, removed.rounds
        );
    }
    let woken = bench_trace::none(
        "P3",
        "scheduler: every offline wake passes a finished job's deadline still due",
        "busy settle rounds of Alice's offline removals whose clock passes no deadline still due",
        ROOMS,
        count(small.removed.idle),
        count(large.removed.idle),
    ) & bench_trace::none(
        "P3",
        "scheduler: an offline wake expires the deadlines its clock passed and no later one",
        "busy settle rounds after which the store's next expiry is not the first deadline still due",
        ROOMS,
        count(small.removed.strayed),
        count(large.removed.strayed),
    ) & bench_trace::none(
        "P3",
        "scheduler: an offline device expires every finished job's deadline it steps past",
        "finished jobs' deadlines still due as Alice returns from her offline removals",
        ROOMS,
        count(small.removed.left),
        count(large.removed.left),
    );
    let (small, large) = match (withdrawn(&dir, ROOMS), withdrawn(&dir, 10 * ROOMS)) {
        (Ok(small), Ok(large)) => (small, large),
        (Err(error), _) | (_, Err(error)) => {
            eprintln!("withdrawn: {error}");
            return ExitCode::FAILURE;
        }
    };
    let withdrawn = bench_trace::flat(
        "P7",
        "rooms: a row a room let go of lands in no room it moved through",
        "rooms a row withdrawn from every room it moved through lands in",
        ROOMS,
        small,
        large,
    );
    if allocations && blocks && visited && deleted && woken && withdrawn {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
