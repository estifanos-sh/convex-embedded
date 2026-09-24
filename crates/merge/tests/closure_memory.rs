//! What an engine retains for concurrent contexts: one cut per distinct authored clock, shared by
//! every group authored on it, never a copy of the clock per group.

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
};

use merge::{
    checkpoint::{actor_clock_root, context_digest, ActorClockLeaf, CausalScope},
    protocol::{CanonicalValue, Container, ContainerKind, Group, Operation},
    Engine,
};

thread_local! {
    static LIVE: Cell<usize> = const { Cell::new(0) };
    static PEAK: Cell<usize> = const { Cell::new(0) };
}

struct Tracking;

unsafe impl GlobalAlloc for Tracking {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        LIVE.with(|live| {
            let now = live.get().wrapping_add(layout.size());
            live.set(now);
            PEAK.with(|peak| peak.set(peak.get().max(now)));
        });
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        LIVE.with(|live| live.set(live.get().wrapping_sub(layout.size())));
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static GLOBAL: Tracking = Tracking;

fn actor(index: u64) -> [u8; 16] {
    let mut actor = [0u8; 16];
    actor[0] = 0xd0;
    actor[8..].copy_from_slice(&(index + 1).to_be_bytes());
    actor
}

/// Every actor writes once a round, every group of a round on the clock the round before closed:
/// `actors × rounds` concurrent groups over `rounds` distinct cuts. Returns the bytes retained.
fn concurrent_rounds(actors_count: u64, rounds: u64) -> usize {
    let scope = CausalScope {
        lineage_key: [0; 32],
        epoch: 1,
    };
    let actors: Vec<([u8; 16], String)> = (0..actors_count)
        .map(|index| (actor(index), merge::bytes::hex(&actor(index))))
        .collect();
    let live = || LIVE.with(Cell::get);
    let mut engine = Engine::new(
        "1",
        &[Container {
            id: String::new(),
            kind: ContainerKind::Map,
        }],
    )
    .expect("engine");
    let empty = live();
    let mut context: Vec<ActorClockLeaf> = Vec::new();
    for round in 0..rounds {
        let root = context_digest(&scope, &actor_clock_root(&context).expect("clock"));
        for (_, id) in &actors {
            let group = Group {
                id: format!("{id}:{round}"),
                actor_id: id.clone(),
                counter: round.to_string(),
                epoch: "1".to_owned(),
                dependency_group_ids: Vec::new(),
                context_root: Some(root),
                context: context.clone(),
                operations: vec![Operation::MapAssign {
                    id: format!("{id}:{round}:0"),
                    container_id: String::new(),
                    key: id.clone(),
                    value: CanonicalValue::Null,
                }],
            };
            engine.deliver(&group).expect("delivers");
            assert!(engine.applied(&group.id), "{} was not applied", group.id);
        }
        context = actors
            .iter()
            .map(|(actor, _)| ActorClockLeaf {
                actor: *actor,
                through_counter: round,
                terminal_height: round + 1,
            })
            .collect();
    }
    let retained = live() - empty;
    let groups = usize::try_from(actors_count * rounds).expect("fits");
    eprintln!(
        "closure memory: A={actors_count} groups={groups} cuts={rounds} retained={retained} \
         per_group={} peak={}",
        retained / groups,
        PEAK.with(Cell::get)
    );
    retained
}

/// 1,024 actors for 20 rounds: 20,480 groups over 20 cuts of 1,024 leaves.
#[test]
#[cfg_attr(debug_assertions, ignore = "release cost gate")]
fn retained_bytes_follow_distinct_cuts_not_groups_times_actors() {
    let (actors, rounds) = (1_024, 20);
    let retained = concurrent_rounds(actors, rounds);
    let groups = usize::try_from(actors * rounds).expect("fits");
    let cut = usize::try_from(actors).expect("fits") * std::mem::size_of::<ActorClockLeaf>();
    // A copy of the clock per group is at least one cut's leaves per group; a shared cut costs
    // each group a reference.
    assert!(
        retained < groups * cut / 4,
        "retained {retained} bytes for {groups} groups over {rounds} cuts of {actors} leaves"
    );
}

/// The certification scale through the whole engine: 4,096 actors for 25 rounds, 102,400
/// groups by default; `CLOSURE_ACTORS` and `CLOSURE_ROUNDS` measure another shape. Measured on
/// demand, not gated.
#[test]
#[ignore = "certification measurement"]
fn peak_memory_at_4096_actors_and_100k_groups() {
    let read = |name: &str, default: u64| {
        std::env::var(name)
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(default)
    };
    concurrent_rounds(read("CLOSURE_ACTORS", 4_096), read("CLOSURE_ROUNDS", 25));
}

/// An author offline for a long run over a 4,096-actor clock: each of its groups is one leaf past
/// its predecessor's cut and arrives after a sibling moved the receiver on, so every group claims
/// a distinct context. The engine keeps each such cut as its base's with one leaf changed, not as
/// a fresh copy of 4,096 leaves.
fn offline_run(wide: u64) -> usize {
    const RUN: u64 = 1_000;
    let scope = CausalScope {
        lineage_key: [0; 32],
        epoch: 1,
    };
    let actors: Vec<([u8; 16], String)> = (0..wide)
        .map(|index| (actor(index), merge::bytes::hex(&actor(index))))
        .collect();
    let group = |id: &str, counter: u64, context: &[ActorClockLeaf]| Group {
        id: format!("{id}:{counter}"),
        actor_id: id.to_owned(),
        counter: counter.to_string(),
        epoch: "1".to_owned(),
        dependency_group_ids: Vec::new(),
        context_root: Some(context_digest(
            &scope,
            &actor_clock_root(context).expect("clock"),
        )),
        context: context.to_vec(),
        operations: vec![Operation::MapAssign {
            id: format!("{id}:{counter}:0"),
            container_id: String::new(),
            key: id.to_owned(),
            value: CanonicalValue::Null,
        }],
    };
    let mut engine = Engine::new(
        "1",
        &[Container {
            id: String::new(),
            kind: ContainerKind::Map,
        }],
    )
    .expect("engine");
    for (_, id) in &actors {
        engine.deliver(&group(id, 0, &[])).expect("delivers");
    }
    let base: Vec<ActorClockLeaf> = actors
        .iter()
        .map(|(actor, _)| ActorClockLeaf {
            actor: *actor,
            through_counter: 0,
            terminal_height: 1,
        })
        .collect();
    engine
        .deliver(&group(&actors[0].1, 1, &base))
        .expect("the sibling delivers");
    let offline = &actors[1];
    let run: Vec<Group> = (1..=RUN)
        .map(|counter| {
            let mut context = base.clone();
            if counter > 1 {
                context[1] = ActorClockLeaf {
                    actor: offline.0,
                    through_counter: counter - 1,
                    terminal_height: counter,
                };
            }
            group(&offline.1, counter, &context)
        })
        .collect();
    let before = LIVE.with(Cell::get);
    for each in &run {
        engine.deliver(each).expect("delivers");
        assert!(engine.applied(&each.id), "{} was not applied", each.id);
    }
    let retained = LIVE.with(Cell::get) - before;
    let per_group = retained / usize::try_from(RUN).expect("fits");
    eprintln!("offline run: A={wide} groups={RUN} retained={retained} per_group={per_group}");
    per_group
}

/// The run over 4,096 actors retains what it retains over 64, plus each delta's path: a cut kept
/// whole would add 4,096 leaves of 32 bytes to every group.
#[test]
#[cfg_attr(debug_assertions, ignore = "release cost gate")]
fn an_offline_run_retains_its_deltas_not_its_cuts() {
    let narrow = offline_run(64);
    let wide = offline_run(4_096);
    assert!(
        wide < narrow + 2 * 1024,
        "an offline group retained {wide} bytes over 4,096 actors and {narrow} over 64"
    );
}
