//! Closure at certification scale: 4,096 actors writing concurrently for 25 rounds, 102,400
//! groups. Every group of a round is authored on the clock the previous round closed, so each
//! context is an antichain of 4,096 heads that share one cut, and closure joins that cut once.

use super::{actor_clock_root, context_digest, ActorClockLeaf, ContextClock, Work};

const ACTORS: u64 = 4_096;
const ROUNDS: u64 = 25;

fn actor(index: u64) -> [u8; 16] {
    let mut actor = [0u8; 16];
    actor[0] = 0xc0;
    actor[8..].copy_from_slice(&(index + 1).to_be_bytes());
    actor
}

fn hex(actor: &[u8; 16]) -> String {
    crate::bytes::hex(actor)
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
        let root = context_digest(&clock.scope, &actor_clock_root(&context).expect("clock"));
        for (actor, id) in &actors {
            let resolved = clock
                .resolve(&root, &context, false)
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
    let root = context_digest(&clock.scope, &actor_clock_root(&omitted).expect("clock"));
    assert!(
        clock.resolve(&root, &omitted, false).is_none(),
        "a cut omitting one actor's head at scale certifies"
    );
}
