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

const ACTORS: u64 = 1_024;
const ROUNDS: u64 = 20;

fn actor(index: u64) -> [u8; 16] {
    let mut actor = [0u8; 16];
    actor[0] = 0xd0;
    actor[8..].copy_from_slice(&(index + 1).to_be_bytes());
    actor
}

/// 1,024 actors each writing once a round for 20 rounds, every group of a round on the clock the
/// round before closed: 20,480 concurrent groups over 20 distinct cuts.
#[test]
#[cfg_attr(debug_assertions, ignore = "release cost gate")]
fn retained_bytes_follow_distinct_cuts_not_groups_times_actors() {
    let scope = CausalScope {
        lineage_key: [0; 32],
        epoch: 1,
    };
    let actors: Vec<([u8; 16], String)> = (0..ACTORS)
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
    for round in 0..ROUNDS {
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
    let groups = usize::try_from(ACTORS * ROUNDS).expect("fits");
    let cut = usize::try_from(ACTORS).expect("fits") * std::mem::size_of::<ActorClockLeaf>();
    eprintln!(
        "closure memory: A={ACTORS} groups={groups} cuts={ROUNDS} retained={retained} \
         per_group={} peak={}",
        retained / groups,
        PEAK.with(Cell::get)
    );
    // A copy of the clock per group is at least one cut's leaves per group; a shared cut costs
    // each group a reference.
    assert!(
        retained < groups * cut / 4,
        "retained {retained} bytes for {groups} groups over {ROUNDS} cuts of {ACTORS} leaves"
    );
}
