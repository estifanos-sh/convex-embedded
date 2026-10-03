//! Closure at certification scale: 4,096 actors writing concurrently for 25 rounds, 102,400
//! groups. Every group of a round is authored on the clock the previous round closed, so each
//! context is an antichain of 4,096 heads that share one cut, and closure joins that cut once.

use merge::checkpoint::actor_clock_root;
use merge::checkpoint::{context_digest, ActorClockLeaf};
use merge::testkit::{ClosureWork as Work, ContextClock};

const ACTORS: u64 = 4_096;
const ROUNDS: u64 = 25;

fn actor(index: u64) -> [u8; 16] {
    let mut actor = [0u8; 16];
    actor[0] = 0xc0;
    actor[8..].copy_from_slice(&(index + 1).to_be_bytes());
    actor
}

fn hex(actor: &[u8; 16]) -> String {
    merge::bytes::hex(actor)
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release cost gate")]
fn closure_work_is_the_distinct_head_cuts_at_4096_actors_and_100k_groups() {
    let mut clock = ContextClock::new(1);
    let actors: Vec<([u8; 16], String)> = (0..ACTORS)
        .map(|index| {
            let actor = actor(index);
            (actor, hex(&actor))
        })
        .collect();
    let mut context: Vec<ActorClockLeaf> = Vec::new();
    for round in 0..ROUNDS {
        let root = context_digest(
            &clock.scope(&[0; 32]),
            &actor_clock_root(&context).expect("clock"),
        );
        for (actor, id) in &actors {
            let resolved = clock
                .resolve(&[0; 32], &root, &context, false)
                .expect("a closed cut resolves");
            let height = resolved.maximum_height + 1;
            clock.apply(id, &round.to_string(), height, Some(root), &context);
            assert_eq!(height, round + 1, "{}", hex(actor));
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
    let work = clock.work();
    let groups = ACTORS * ROUNDS;
    // The first group of each round stands on this whole clock and is closed by construction; every
    // later one joins its single shared cut: empty in the first two rounds, all actors after.
    let checks = usize::try_from(ROUNDS * (ACTORS - 1)).expect("fits");
    let heads = usize::try_from((ROUNDS - 1) * (ACTORS - 1)).expect("fits");
    let leaves = usize::try_from((ROUNDS - 2) * (ACTORS - 1) * ACTORS).expect("fits");
    let stored = usize::try_from((ROUNDS - 1) * ACTORS).expect("fits");
    eprintln!(
        "closure scale: A={ACTORS} groups={groups} H={ROUNDS} K={ACTORS} R=1 L={ACTORS} \
         checks={} heads={} leaves={} stored_leaves={} stored_cut_bytes={}",
        work.checks,
        work.heads,
        work.leaves,
        work.stored,
        work.stored * 32
    );
    assert_eq!(
        work,
        Work {
            checks,
            heads,
            leaves,
            stored,
        }
    );

    let mut omitted = context.clone();
    omitted.remove(omitted.len() / 2);
    let root = context_digest(
        &clock.scope(&[0; 32]),
        &actor_clock_root(&omitted).expect("clock"),
    );
    assert!(
        clock.resolve(&[0; 32], &root, &omitted, false).is_none(),
        "a cut omitting one actor's head at scale certifies"
    );
}

fn leaf(actor: [u8; 16], counter: u64, height: u64) -> ActorClockLeaf {
    ActorClockLeaf {
        actor,
        through_counter: counter,
        terminal_height: height,
    }
}

fn hashes() -> usize {
    merge::hashing::hashes()
}

/// An author offline for a long run over a wide clock: each of its groups stands on the one
/// before, one leaf past its predecessor's cut, and arrives after a sibling moved this clock on,
/// so none is authored on this whole clock. Verifying each root costs its new leaf's path, not
/// the 1,024-leaf cut.
#[test]
fn verifying_a_root_hashes_its_new_leaves_not_its_cut() {
    const WIDE: u64 = 1_024;
    const RUN: u64 = 256;
    let mut clock = ContextClock::new(1);
    let actors: Vec<[u8; 16]> = (0..WIDE).map(actor).collect();
    let empty = context_digest(
        &clock.scope(&[0; 32]),
        &actor_clock_root(&[]).expect("clock"),
    );
    for actor in &actors {
        clock
            .resolve(&[0; 32], &empty, &[], true)
            .expect("empty cut");
        clock.apply(&hex(actor), "0", 1, Some(empty), &[]);
    }
    let base: Vec<ActorClockLeaf> = actors.iter().map(|actor| leaf(*actor, 0, 1)).collect();
    let scope = clock.scope(&[0; 32]);
    let root_of = |leaves: &[ActorClockLeaf]| {
        context_digest(&scope, &actor_clock_root(leaves).expect("clock"))
    };
    let sibling = root_of(&base);
    clock
        .resolve(&[0; 32], &sibling, &base, true)
        .expect("sibling");
    clock.apply(&hex(&actors[0]), "1", 2, Some(sibling), &base);
    let offline = actors[1];
    let run: Vec<(Vec<ActorClockLeaf>, [u8; 32])> = (1..=RUN)
        .map(|counter| {
            let mut context = base.clone();
            if counter > 1 {
                context[1] = leaf(offline, counter - 1, counter);
            }
            let root = root_of(&context);
            (context, root)
        })
        .collect();
    let before = hashes();
    for (counter, (context, root)) in (1..=RUN).zip(&run) {
        let resolved = clock
            .resolve(&[0; 32], root, context, true)
            .expect("an offline run resolves");
        assert!(!resolved.prefix_closed);
        clock.apply(
            &hex(&offline),
            &counter.to_string(),
            resolved.maximum_height + 1,
            Some(*root),
            context,
        );
    }
    let spent = hashes() - before;
    eprintln!("offline run: {RUN} groups over {WIDE} actors, {spent} hashes");
    // One leaf's path is 128 levels and its leaf; the cut's branches above it are ~log2(1,024).
    assert!(
        spent <= usize::try_from(RUN).expect("fits") * 160,
        "{spent} hashes for {RUN} one-leaf advances"
    );
}
